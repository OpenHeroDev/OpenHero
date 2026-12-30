//! Frame hitch, draw stats, per-stage timing, and FPS logging.

use super::*;

/// With `OPENHERO_HITCHES=1`, logs every frame that took longer than 40 ms,
/// with the frame number and what the fight was doing.
pub(crate) fn log_hitches(time: Res<Time<Real>>, game: Res<Game>, mut frame: Local<u64>) {
    *frame += 1;
    let ms = time.delta_secs_f64() * 1000.0;
    if ms > 40.0 && *frame > 5 {
        let me = game.world.units.iter().find(|u| u.id == viewer::PLAYER);
        eprintln!(
            "hitch: frame {} took {:.0} ms (player has a target: {}, sim time {} ms)",
            *frame,
            ms,
            me.is_some_and(|u| u.target.is_some()),
            game.world.now,
        );
    }
}

/// The file `OPENHERO_FRAME_LOG` names, if any: every frame's length goes
/// there, one line each, so averages and 1% lows can be read off a run.
fn frame_log_path() -> Option<&'static std::path::Path> {
    static PATH: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| std::env::var_os("OPENHERO_FRAME_LOG").map(Into::into))
        .as_deref()
}

pub(crate) fn frame_log_path_set() -> bool {
    frame_log_path().is_some()
}

/// Number of steady-state frames to skip after shaders finish compiling so
/// initial pipeline warmup does not skew p50, p95, and p99 summaries.
const FRAME_LOG_WARMUP_FRAMES: u32 = 60;

/// Percentile and range summary over steady-state frame times in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FramePercentiles {
    pub(crate) count: usize,
    pub(crate) min_ms: f64,
    pub(crate) p50_ms: f64,
    pub(crate) p95_ms: f64,
    pub(crate) p99_ms: f64,
    pub(crate) max_ms: f64,
    pub(crate) mean_ms: f64,
}

/// Computes min, p50, p95, p99, max, and mean frame times using nearest-rank
/// indexing over finite samples. Returns `None` when `samples` has no finite values.
pub(crate) fn compute_percentiles(samples: &[f64]) -> Option<FramePercentiles> {
    let mut sorted: Vec<f64> = samples.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let rank = |p: f64| -> f64 {
        let idx = ((p * n as f64).ceil() as usize)
            .saturating_sub(1)
            .min(n - 1);
        sorted[idx]
    };
    let sum: f64 = sorted.iter().sum();
    Some(FramePercentiles {
        count: n,
        min_ms: sorted[0],
        p50_ms: rank(0.50),
        p95_ms: rank(0.95),
        p99_ms: rank(0.99),
        max_ms: sorted[n - 1],
        mean_ms: sum / n as f64,
    })
}

/// Formats the `# summary` line emitted at the end of an `OPENHERO_FRAME_LOG` file.
pub(crate) fn format_frame_summary(
    percentiles: &FramePercentiles,
    warmup_skipped: u32,
    draw_calls: u32,
    meshes: usize,
    textures: usize,
) -> String {
    format!(
        "# summary samples={} warmup_skipped={} p50_ms={:.2} p95_ms={:.2} p99_ms={:.2} mean_ms={:.2} min_ms={:.2} max_ms={:.2} draw_calls={} meshes={} textures={}",
        percentiles.count,
        warmup_skipped,
        percentiles.p50_ms,
        percentiles.p95_ms,
        percentiles.p99_ms,
        percentiles.mean_ms,
        percentiles.min_ms,
        percentiles.max_ms,
        draw_calls,
        meshes,
        textures,
    )
}

pub(crate) struct FrameLogState {
    writer: std::io::BufWriter<std::fs::File>,
    last_flush: f64,
    steady_frames_seen: u32,
    warmup_skipped: u32,
    samples_ms: Vec<f64>,
    last_draw_calls: u32,
    last_meshes: usize,
    last_textures: usize,
}

impl FrameLogState {
    fn new(file: std::fs::File) -> Self {
        Self {
            writer: std::io::BufWriter::new(file),
            last_flush: 0.0,
            steady_frames_seen: 0,
            warmup_skipped: 0,
            samples_ms: Vec::with_capacity(4096),
            last_draw_calls: 0,
            last_meshes: 0,
            last_textures: 0,
        }
    }

    fn record_sample(&mut self, now_secs: f64, frame_ms: f64, shaders_ready: bool) {
        use std::io::Write;
        let _ = writeln!(self.writer, "{now_secs:.3} {frame_ms:.2}");
        if !shaders_ready || self.steady_frames_seen < FRAME_LOG_WARMUP_FRAMES {
            self.warmup_skipped += 1;
            if shaders_ready {
                self.steady_frames_seen += 1;
            }
        } else {
            self.samples_ms.push(frame_ms);
        }
        if now_secs - self.last_flush >= 1.0 {
            let _ = self.writer.flush();
            self.last_flush = now_secs;
        }
    }
}

impl Drop for FrameLogState {
    fn drop(&mut self) {
        use std::io::Write;
        if let Some(percentiles) = compute_percentiles(&self.samples_ms) {
            let line = format_frame_summary(
                &percentiles,
                self.warmup_skipped,
                self.last_draw_calls,
                self.last_meshes,
                self.last_textures,
            );
            let _ = writeln!(self.writer, "{line}");
        }
        let _ = self.writer.flush();
    }
}

/// Writes `seconds_since_start frame_ms` for every frame to the
/// `OPENHERO_FRAME_LOG` file, flushed once a second, and appends a `# summary`
/// line with p50/p95/p99 frame times, draw calls, and mesh/texture counts on exit.
pub(crate) fn record_frame_times(
    time: Res<Time<Real>>,
    drawn: Option<Res<viewer::drawn::DrawnFrames>>,
    meshes: Option<Res<Assets<Mesh>>>,
    images: Option<Res<Assets<Image>>>,
    mut attempted: Local<bool>,
    mut state: Local<Option<FrameLogState>>,
) {
    let Some(path) = frame_log_path() else {
        return;
    };
    if !*attempted {
        *attempted = true;
        *state = std::fs::File::create(path).ok().map(FrameLogState::new);
    }
    let Some(log) = state.as_mut() else {
        return;
    };
    let dt = time.delta_secs_f64();
    if dt <= 0.0 {
        return;
    }
    let now = time.elapsed_secs_f64();
    let frame_ms = dt * 1000.0;
    let shaders_ready = drawn.as_deref().is_none_or(|d| d.count() >= 1);
    log.last_draw_calls = drawn.as_deref().map_or(0, |d| d.last_draw_calls());
    log.last_meshes = meshes.as_deref().map_or(0, Assets::len);
    log.last_textures = images.as_deref().map_or(0, Assets::len);
    log.record_sample(now, frame_ms, shaders_ready);
}

/// Every five seconds with `OPENHERO_FPS_LOG`: how many lights of each kind
/// draw shadow maps, and how many shadow views that makes (a point light
/// draws six, a directional light one per cascade). Then how many casters
/// each cascade draws, and how many it had before the ones whose shadow is
/// not seen were dropped. The same follows for the lamps of the rooms.
pub(crate) fn log_shadow_casters(
    time: Res<Time<Real>>,
    casters: Option<Res<viewer_lighting::shadow_casters::CascadeCasterCounts>>,
    lamp_casters: Option<Res<viewer_lighting::shadow_casters::LampCasterCounts>>,
    lamp_maps: Option<Res<bevy::pbr::SpotShadowMapCounts>>,
    room_lamps: Query<(&viewer_lighting::RoomLamp, Has<SpotLight>, &ViewVisibility)>,
    limit: Option<Res<viewer_lighting::LampShadowLimit>>,
    mut last: Local<f32>,
    directional: Query<(&DirectionalLight, Option<&bevy::light::CascadeShadowConfig>)>,
    points: Query<&PointLight>,
    spots: Query<&SpotLight>,
) {
    let now = time.elapsed_secs();
    if now - *last < 5.0 {
        return;
    }
    *last = now;
    let mut views = 0usize;
    let (mut d, mut p, mut s) = (0usize, 0usize, 0usize);
    for (light, cascades) in &directional {
        if light.shadow_maps_enabled {
            d += 1;
            views += cascades.map_or(4, |c| c.bounds.len());
        }
    }
    for light in &points {
        if light.shadow_maps_enabled {
            p += 1;
            views += 6;
        }
    }
    for light in &spots {
        if light.shadow_maps_enabled {
            s += 1;
            views += 1;
        }
    }
    println!(
        "shadows: {d} directional, {p} point, {s} spot lights cast shadows ({views} shadow views)"
    );
    if let Some(casters) = casters {
        println!(
            "shadow casters per cascade: {:?} drawn of {:?}",
            casters.drawn, casters.found
        );
    }
    let lit = room_lamps.iter().filter(|(lamp, ..)| lamp.fade > 0.0);
    let casting = lit.clone().filter(|(lamp, ..)| lamp.casts_shadows);
    println!(
        "lamps: {} placed, {} lit, {} of those cast in the game, {} have a shadow map and {} of \
         those are in view, with the limit {:?}",
        room_lamps.iter().len(),
        lit.count(),
        casting.count(),
        room_lamps.iter().filter(|(_, map, _)| *map).count(),
        room_lamps
            .iter()
            .filter(|(_, map, seen)| *map && seen.get())
            .count(),
        limit.and_then(|limit| limit.0)
    );
    if let Some(casters) = lamp_casters {
        println!(
            "shadow casters of {} lamps: {} drawn of {}",
            casters.lamps, casters.drawn, casters.found
        );
    }
    if let Some(maps) = lamp_maps {
        println!(
            "lamp shadow maps last frame: {} drawn, {} kept from an earlier frame",
            maps.drawn(),
            maps.kept()
        );
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct WorldDrawMaterials<'w, 's> {
    standard: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<StandardMaterial>,
            &'static ViewVisibility,
        ),
    >,
    vegetation: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::vegetation::VegetationMaterial>,
            &'static ViewVisibility,
        ),
    >,
    grass: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::grass::GrassMaterial>,
            &'static ViewVisibility,
        ),
    >,
    uber: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::uber::UberMaterial>,
            &'static ViewVisibility,
        ),
    >,
    terrain_hms: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::terrain_hms::HmsTerrainMaterial>,
            &'static ViewVisibility,
        ),
    >,
    terrain_splat: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::terrain_splat::TerrainSplatMaterial>,
            &'static ViewVisibility,
        ),
    >,
    water: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::water::WaterMaterial>,
            &'static ViewVisibility,
        ),
    >,
    glass: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::glass::GlassMaterial>,
            &'static ViewVisibility,
        ),
    >,
    skydome: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::skydome::SkydomeMaterial>,
            &'static ViewVisibility,
        ),
    >,
}

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct CharDrawMaterials<'w, 's> {
    skin: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::skin::SkinMaterial>,
            &'static ViewVisibility,
        ),
    >,
    hair: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::hair::HairMaterial>,
            &'static ViewVisibility,
        ),
    >,
    eye: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::eye::EyeMaterial>,
            &'static ViewVisibility,
        ),
    >,
    garment: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::garment::GarmentMaterial>,
            &'static ViewVisibility,
        ),
    >,
    garment_scrolling: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::garment_scrolling::GarmentScrollingMaterial>,
            &'static ViewVisibility,
        ),
    >,
    creature: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::creature::CreatureMaterial>,
            &'static ViewVisibility,
        ),
    >,
    uber_hueable: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::uber_hueable::UberHueableMaterial>,
            &'static ViewVisibility,
        ),
    >,
    atlas_char: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static MeshMaterial3d<viewer::atlas_char::AtlasCharMaterial>,
            &'static ViewVisibility,
        ),
    >,
}

fn count_mat<M: Material>(
    tag: u8,
    query: &Query<(&Mesh3d, &MeshMaterial3d<M>, &ViewVisibility)>,
    meshes: &mut std::collections::HashSet<AssetId<Mesh>>,
    materials: &mut std::collections::HashSet<(u8, bevy::asset::UntypedAssetId)>,
    pairs: &mut std::collections::HashSet<(AssetId<Mesh>, (u8, bevy::asset::UntypedAssetId))>,
    visible: &mut usize,
) {
    for (mesh, material, seen) in query {
        if seen.get() {
            *visible += 1;
            let mat_key = (tag, material.0.id().untyped());
            meshes.insert(mesh.0.id());
            materials.insert(mat_key);
            pairs.insert((mesh.0.id(), mat_key));
        }
    }
}

/// The material kinds [`log_draw_stats`] counts, by their tag.
const DRAW_KINDS: [&str; 17] = [
    "standard",
    "vegetation",
    "uber",
    "terrain hms",
    "terrain splat",
    "water",
    "glass",
    "skydome",
    "skin",
    "hair",
    "eye",
    "garment",
    "garment scrolling",
    "creature",
    "uber hueable",
    "atlas",
    "grass",
];

/// Every five seconds with `OPENHERO_RENDER_STATS=1`: how many meshes the
/// frame can see, and how many distinct meshes, materials and (mesh,
/// material) pairs they use. Bevy batches draws of one pair, so the pair
/// count is roughly the draw count; a prop with its own copy of a mesh or a
/// material breaks its batch.
pub(crate) fn log_draw_stats(
    time: Res<Time<Real>>,
    mut last: Local<f32>,
    world_mats: WorldDrawMaterials,
    char_mats: CharDrawMaterials,
    props: Query<&ViewVisibility, With<AreaProp>>,
    vram_tracker: Option<Res<viewer_area::uploads::TextureVramTracker>>,
) {
    let now = time.elapsed_secs();
    if now - *last < 5.0 {
        return;
    }
    *last = now;
    let mut meshes = std::collections::HashSet::new();
    let mut materials = std::collections::HashSet::new();
    let mut pairs = std::collections::HashSet::new();
    let mut visible = 0usize;
    count_mat(
        0,
        &world_mats.standard,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        1,
        &world_mats.vegetation,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        2,
        &world_mats.uber,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        3,
        &world_mats.terrain_hms,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        4,
        &world_mats.terrain_splat,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        5,
        &world_mats.water,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        6,
        &world_mats.glass,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        7,
        &world_mats.skydome,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        8,
        &char_mats.skin,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        9,
        &char_mats.hair,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        10,
        &char_mats.eye,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        11,
        &char_mats.garment,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        12,
        &char_mats.garment_scrolling,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        13,
        &char_mats.creature,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        14,
        &char_mats.uber_hueable,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        15,
        &char_mats.atlas_char,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    count_mat(
        16,
        &world_mats.grass,
        &mut meshes,
        &mut materials,
        &mut pairs,
        &mut visible,
    );
    let props_seen = props.iter().filter(|v| v.get()).count();
    let kinds: Vec<String> = DRAW_KINDS
        .iter()
        .enumerate()
        .map(|(tag, name)| {
            (
                materials
                    .iter()
                    .filter(|(t, _)| usize::from(*t) == tag)
                    .count(),
                name,
            )
        })
        .filter(|(n, _)| *n > 0)
        .map(|(n, name)| format!("{name} {n}"))
        .collect();
    info!(
        "draw stats: {visible} visible meshes ({props_seen} area props), {} distinct meshes, {} distinct materials ({}), {} distinct mesh+material pairs",
        meshes.len(),
        materials.len(),
        kinds.join(", "),
        pairs.len()
    );
    if let Some(tracker) = vram_tracker.as_deref() {
        info!("{}", tracker.summary_line());
    }
}

/// How long the render thread worked on its frames since [`log_fps`] last
/// asked, and how long it waited for the screen to hand it a picture to draw
/// into: microseconds worked, microseconds waited, frames.
static RENDER_WORK: std::sync::Mutex<(u64, u64, u32)> = std::sync::Mutex::new((0, 0, 0));

/// With `OPENHERO_FPS_LOG`: times the render thread's frames. Its work says
/// more than the frame rate where the desktop paces the window.
pub(crate) struct RenderWorkPlugin;

#[derive(Resource)]
struct RenderClock {
    started: std::time::Instant,
    asked: std::time::Instant,
    waited: std::time::Duration,
}

impl Plugin for RenderWorkPlugin {
    fn build(&self, app: &mut App) {
        use bevy::render::{Render, RenderSystems, view::prepare_windows};
        let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) else {
            return;
        };
        let now = std::time::Instant::now();
        render
            .insert_resource(RenderClock {
                started: now,
                asked: now,
                waited: std::time::Duration::ZERO,
            })
            .add_systems(
                Render,
                (
                    (|mut clock: ResMut<RenderClock>| clock.started = std::time::Instant::now())
                        .before(RenderSystems::ExtractCommands),
                    (|mut clock: ResMut<RenderClock>| clock.asked = std::time::Instant::now())
                        .in_set(RenderSystems::PrepareViews)
                        .before(prepare_windows),
                    (|mut clock: ResMut<RenderClock>| clock.waited = clock.asked.elapsed())
                        .in_set(RenderSystems::PrepareViews)
                        .after(prepare_windows),
                    (|clock: Res<RenderClock>| {
                        let all = clock.started.elapsed();
                        if let Ok(mut work) = RENDER_WORK.lock() {
                            work.0 += all.saturating_sub(clock.waited).as_micros() as u64;
                            work.1 += clock.waited.as_micros() as u64;
                            work.2 += 1;
                        }
                    })
                    .after(RenderSystems::PostCleanup),
                ),
            );
    }
}

/// How many material changes of each kind there were since the last line of
/// [`log_material_changes`], and how many different materials they were in.
#[derive(Resource, Default)]
struct MaterialChanges(
    std::collections::BTreeMap<&'static str, (usize, std::collections::HashSet<u64>)>,
);

fn count_material_changes<M: Asset>(
    mut changes: ResMut<MaterialChanges>,
    mut events: MessageReader<AssetEvent<M>>,
) {
    use std::hash::{Hash, Hasher};
    for event in events.read() {
        if let AssetEvent::Modified { id } | AssetEvent::Added { id } = event {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            id.hash(&mut hasher);
            let entry = changes.0.entry(std::any::type_name::<M>()).or_default();
            entry.0 += 1;
            entry.1.insert(hasher.finish());
        }
    }
}

/// Every five seconds with `OPENHERO_RENDER_STATS=1`: the materials and
/// pictures that changed. Bevy sends all materials that share a buffer to the
/// graphics card again when one of them changes, and builds their bind group
/// again, so a material that changes every frame costs far more than itself.
fn log_material_changes(
    mut changes: ResMut<MaterialChanges>,
    mut last: Local<Option<std::time::Instant>>,
) {
    let since = last.get_or_insert_with(std::time::Instant::now);
    if since.elapsed().as_secs_f32() < 5.0 {
        return;
    }
    *last = Some(std::time::Instant::now());
    let list: Vec<String> = std::mem::take(&mut changes.0)
        .into_iter()
        .map(|(name, (n, ids))| {
            let name = name.trim_end_matches('>');
            let short = name.rsplit("::").next().unwrap_or(name);
            format!("{short} {n} in {}", ids.len())
        })
        .collect();
    info!("changed in five seconds: {}", list.join(", "));
}

/// Adds [`log_material_changes`] for every material kind the world draws.
pub(crate) struct MaterialChangeLogPlugin;

impl Plugin for MaterialChangeLogPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MaterialChanges>();
        macro_rules! count {
            ($($kind:ty),* $(,)?) => {
                $(app.add_systems(Last, count_material_changes::<$kind>);)*
            };
        }
        count!(
            StandardMaterial,
            Image,
            Mesh,
            viewer::uber::UberMaterial,
            viewer::uber_hueable::UberHueableMaterial,
            viewer::vegetation::VegetationMaterial,
            viewer::grass::GrassMaterial,
            viewer::terrain_hms::HmsTerrainMaterial,
            viewer::terrain_splat::TerrainSplatMaterial,
            viewer::skydome::SkydomeMaterial,
            viewer::glass::GlassMaterial,
            viewer::water::WaterMaterial,
            viewer::opacity_fade::OpacityFadeMaterial,
            viewer::animated_uv::AnimatedUvMaterial,
            viewer::animated_vfx::AnimatedVfxMaterial,
            viewer::animated_flipbook::AnimatedFlipbookMaterial,
            viewer::skin::SkinMaterial,
            viewer::hair::HairMaterial,
            viewer::eye::EyeMaterial,
            viewer::garment::GarmentMaterial,
            viewer::creature::CreatureMaterial,
            viewer::atlas_char::AtlasCharMaterial,
            viewer::hologram::HologramMaterial,
            viewer_fx::fx::SoftParticleMaterial,
            viewer_fx::fx::ProjectorDecalMaterial,
            viewer_fx::blaster::BlasterBoltMaterial,
            viewer_fx::accum_trails::PostAccumBlendMaterial,
            viewer_fx::distortion::DistortionMaterial,
        );
        app.add_systems(Last, log_material_changes);
    }
}

/// Adds [`log_batch_sets`] to the render world.
pub(crate) struct BatchSetLogPlugin;

impl Plugin for BatchSetLogPlugin {
    fn build(&self, app: &mut App) {
        if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render.add_systems(
                bevy::render::Render,
                (log_batch_sets, log_gpu_objects).in_set(bevy::render::RenderSystems::Cleanup),
            );
        }
    }
}

/// Every five seconds with `OPENHERO_RENDER_STATS=1`: how many graphics card
/// objects and render world entities are alive. A pass costs more for each of
/// them, so a count that keeps rising while nothing moves is a leak.
pub(crate) fn log_gpu_objects(
    mut last: Local<Option<std::time::Instant>>,
    instance: Res<bevy::render::renderer::RenderInstance>,
    entities: &bevy::ecs::entity::Entities,
) {
    if last.is_some_and(|t| t.elapsed().as_secs_f32() < 5.0) {
        return;
    }
    *last = Some(std::time::Instant::now());
    let Some(report) = instance.generate_report() else {
        return;
    };
    let hub = report.hub_report();
    info!(
        "gpu objects: {} buffers, {} textures, {} texture views, {} samplers, {} bind groups, {} layouts, {} render pipelines, {} command buffers, {} render world entities",
        hub.buffers.num_kept_from_user,
        hub.textures.num_kept_from_user,
        hub.texture_views.num_kept_from_user,
        hub.samplers.num_kept_from_user,
        hub.bind_groups.num_kept_from_user,
        hub.bind_group_layouts.num_kept_from_user,
        hub.render_pipelines.num_kept_from_user,
        hub.command_buffers.num_kept_from_user,
        entities.count_spawned(),
    );
}

/// Every five seconds with `OPENHERO_RENDER_STATS=1`: the batch sets of each
/// phase, over all views, and how many pipelines, material bind groups and
/// mesh buffers they tell apart. Bevy draws a set in one call, but pays a
/// bind group, two buffer writes and a dispatch for it every frame, so this
/// is what the render thread's time follows.
pub(crate) fn log_batch_sets(
    mut last: Local<Option<std::time::Instant>>,
    opaque: Res<
        bevy::render::render_phase::ViewBinnedRenderPhases<bevy::core_pipeline::core_3d::Opaque3d>,
    >,
    mask: Res<
        bevy::render::render_phase::ViewBinnedRenderPhases<
            bevy::core_pipeline::core_3d::AlphaMask3d,
        >,
    >,
    prepass: Res<
        bevy::render::render_phase::ViewBinnedRenderPhases<
            bevy::core_pipeline::prepass::Opaque3dPrepass,
        >,
    >,
    prepass_mask: Res<
        bevy::render::render_phase::ViewBinnedRenderPhases<
            bevy::core_pipeline::prepass::AlphaMask3dPrepass,
        >,
    >,
    shadow: Res<bevy::render::render_phase::ViewBinnedRenderPhases<bevy::pbr::Shadow>>,
) {
    if last.is_some_and(|t| t.elapsed().as_secs_f32() < 5.0) {
        return;
    }
    *last = Some(std::time::Instant::now());
    macro_rules! count {
        ($name:literal, $phases:expr) => {{
            let (mut views, mut sets, mut alone) = (0, 0, 0);
            let mut pipelines = std::collections::HashSet::new();
            let mut groups = std::collections::HashSet::new();
            let mut slabs = std::collections::HashSet::new();
            for phase in $phases.values() {
                views += 1;
                sets += phase.multidrawable_meshes.len();
                alone += phase.batchable_meshes.len() + phase.unbatchable_meshes.len();
                for key in phase.multidrawable_meshes.keys() {
                    pipelines.insert(key.pipeline);
                    groups.insert((key.pipeline, key.material_bind_group_index));
                    slabs.insert(key.slabs.clone());
                }
            }
            format!(
                "{} {sets} in {views} views ({} pipelines, {} pipeline+material groups, {} mesh buffers, {alone} alone)",
                $name,
                pipelines.len(),
                groups.len(),
                slabs.len()
            )
        }};
    }
    info!(
        "batch sets: {}; {}; {}; {}; {}",
        count!("opaque", opaque),
        count!("cut-out", mask),
        count!("depth", prepass),
        count!("cut-out depth", prepass_mask),
        count!("shadow", shadow),
    );
}

pub(crate) use openhero_state::SlowSystem;

#[derive(Resource, Default)]
pub(crate) struct StageTimings {
    pub(crate) last_end: Option<std::time::Instant>,
    pub(crate) last_mark: Option<std::time::Instant>,
    pub(crate) gap_ms: f64,
    pub(crate) pre_ms: f64,
    pub(crate) world_ms: f64,
    pub(crate) anim_ms: f64,
    pub(crate) light_ms: f64,
    pub(crate) hud_ms: f64,
    pub(crate) audio_ms: f64,
    pub(crate) post_xform_ms: f64,
    pub(crate) post_vis_ms: f64,
    pub(crate) post_light_ms: f64,
    pub(crate) post_ms: f64,
    pub(crate) samples: u32,
}

pub(crate) fn fps_log_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OPENHERO_FPS_LOG").is_some())
}

pub(crate) fn stage_mark_start(mut commands: Commands, timings: Option<ResMut<StageTimings>>) {
    let now = std::time::Instant::now();
    if let Some(mut t) = timings {
        if let Some(prev_end) = t.last_end {
            t.gap_ms += now.duration_since(prev_end).as_secs_f64() * 1000.0;
        }
        t.last_mark = Some(now);
    } else {
        commands.insert_resource(StageTimings {
            last_mark: Some(now),
            ..Default::default()
        });
    }
}

pub(crate) fn stage_mark_pre(mut timings: Option<ResMut<StageTimings>>) {
    if let Some(t) = timings.as_deref_mut()
        && let Some(prev) = t.last_mark
    {
        let now = std::time::Instant::now();
        t.pre_ms += now.duration_since(prev).as_secs_f64() * 1000.0;
        t.last_mark = Some(now);
    }
}

pub(crate) fn stage_mark_world(mut timings: Option<ResMut<StageTimings>>) {
    if let Some(t) = timings.as_deref_mut()
        && let Some(prev) = t.last_mark
    {
        let now = std::time::Instant::now();
        t.world_ms += now.duration_since(prev).as_secs_f64() * 1000.0;
        t.last_mark = Some(now);
    }
}

pub(crate) fn stage_mark_anim(mut timings: Option<ResMut<StageTimings>>) {
    if let Some(t) = timings.as_deref_mut()
        && let Some(prev) = t.last_mark
    {
        let now = std::time::Instant::now();
        t.anim_ms += now.duration_since(prev).as_secs_f64() * 1000.0;
        t.last_mark = Some(now);
    }
}

pub(crate) fn stage_mark_audio(mut timings: Option<ResMut<StageTimings>>) {
    if let Some(t) = timings.as_deref_mut()
        && let Some(prev) = t.last_mark
    {
        let now = std::time::Instant::now();
        t.audio_ms += now.duration_since(prev).as_secs_f64() * 1000.0;
        t.last_mark = Some(now);
    }
}

pub(crate) fn stage_mark_post_xform(mut timings: Option<ResMut<StageTimings>>) {
    if let Some(t) = timings.as_deref_mut()
        && let Some(prev) = t.last_mark
    {
        let now = std::time::Instant::now();
        t.post_xform_ms += now.duration_since(prev).as_secs_f64() * 1000.0;
        t.last_mark = Some(now);
    }
}

pub(crate) fn stage_mark_post_vis(mut timings: Option<ResMut<StageTimings>>) {
    if let Some(t) = timings.as_deref_mut()
        && let Some(prev) = t.last_mark
    {
        let now = std::time::Instant::now();
        t.post_vis_ms += now.duration_since(prev).as_secs_f64() * 1000.0;
        t.last_mark = Some(now);
    }
}

pub(crate) fn stage_mark_post_light(mut timings: Option<ResMut<StageTimings>>) {
    if let Some(t) = timings.as_deref_mut()
        && let Some(prev) = t.last_mark
    {
        let now = std::time::Instant::now();
        t.post_light_ms += now.duration_since(prev).as_secs_f64() * 1000.0;
        t.last_mark = Some(now);
    }
}

pub(crate) fn stage_mark_light(mut timings: Option<ResMut<StageTimings>>) {
    if let Some(t) = timings.as_deref_mut()
        && let Some(prev) = t.last_mark
    {
        let now = std::time::Instant::now();
        t.light_ms += now.duration_since(prev).as_secs_f64() * 1000.0;
        t.last_mark = Some(now);
    }
}

pub(crate) fn stage_mark_hud(mut timings: Option<ResMut<StageTimings>>) {
    if let Some(t) = timings.as_deref_mut()
        && let Some(prev) = t.last_mark
    {
        let now = std::time::Instant::now();
        t.hud_ms += now.duration_since(prev).as_secs_f64() * 1000.0;
        t.last_mark = Some(now);
    }
}

pub(crate) fn log_fps(
    time: Res<Time<Real>>,
    props: Query<&Visibility, With<AreaProp>>,
    chunks: Option<Res<PropChunks>>,
    terrains: Query<(&TerrainTile, &Visibility)>,
    lamps: Query<&Visibility, With<viewer_lighting::RoomLamp>>,
    walls: Option<Res<viewer_area::occluder_walls::OccluderWalls>>,
    mut timings: Option<ResMut<StageTimings>>,
    mut accum: Local<(f64, u32, f64)>,
) {
    let dt = time.delta_secs_f64();
    if dt <= 0.0 {
        return;
    }
    if let Some(t) = timings.as_deref_mut()
        && let Some(prev) = t.last_mark
    {
        let now = std::time::Instant::now();
        t.post_ms += now.duration_since(prev).as_secs_f64() * 1000.0;
        t.last_end = Some(now);
        t.samples += 1;
    }
    accum.0 += dt;
    accum.1 += 1;
    accum.2 = accum.2.max(dt * 1000.0);
    if accum.0 >= 1.0 {
        let fps = accum.1 as f64 / accum.0;
        let avg_ms = (accum.0 / accum.1 as f64) * 1000.0;
        let max_ms = accum.2;
        let mut props_vis = 0usize;
        let mut props_tot = 0usize;
        for v in &props {
            props_tot += 1;
            if *v != Visibility::Hidden {
                props_vis += 1;
            }
        }
        let mut terr_vis = 0usize;
        let mut terr_coarse = 0usize;
        let mut terr_tot = 0usize;
        for (t, v) in &terrains {
            terr_tot += 1;
            if *v != Visibility::Hidden {
                terr_vis += 1;
                if t.lod > 0 {
                    terr_coarse += 1;
                }
            }
        }
        let mut lamps_vis = 0usize;
        let mut lamps_tot = 0usize;
        for v in &lamps {
            lamps_tot += 1;
            if *v != Visibility::Hidden {
                lamps_vis += 1;
            }
        }
        let stage_str = if let Some(t) = timings.as_deref_mut()
            && t.samples > 0
        {
            let n = t.samples as f64;
            let s = format!(
                " | gap {:.1} pre {:.1} world {:.1} light {:.1} hud {:.1} anim {:.1} audio {:.1} | pxform {:.1} pvis {:.1} plight {:.1} prest {:.1}ms",
                t.gap_ms / n,
                t.pre_ms / n,
                t.world_ms / n,
                t.light_ms / n,
                t.hud_ms / n,
                t.anim_ms / n,
                t.audio_ms / n,
                t.post_xform_ms / n,
                t.post_vis_ms / n,
                t.post_light_ms / n,
                t.post_ms / n,
            );
            t.gap_ms = 0.0;
            t.pre_ms = 0.0;
            t.world_ms = 0.0;
            t.anim_ms = 0.0;
            t.light_ms = 0.0;
            t.hud_ms = 0.0;
            t.audio_ms = 0.0;
            t.post_xform_ms = 0.0;
            t.post_vis_ms = 0.0;
            t.post_light_ms = 0.0;
            t.post_ms = 0.0;
            t.samples = 0;
            s
        } else {
            String::new()
        };
        let (work, wait, frames) = RENDER_WORK
            .lock()
            .map(|mut w| std::mem::take(&mut *w))
            .unwrap_or_default();
        let each = |us: u64| us as f64 / 1000.0 / f64::from(frames.max(1));
        let stage_str = format!(
            "{stage_str} | render {:.1} wait {:.1}ms",
            each(work),
            each(wait)
        );
        let streamed = chunks.as_deref().map_or(0, |c| c.total_streamed_props);
        let behind = walls.as_deref().map(|w| w.report()).unwrap_or_default();
        println!(
            "fps: {fps:.1} (avg {avg_ms:.1} ms, max {max_ms:.1} ms){stage_str} | props {props_vis}/{props_tot} (streamed {streamed}{behind}) | terrain {terr_vis}/{terr_tot} (coarse {terr_coarse}) | lamps {lamps_vis}/{lamps_tot}"
        );
        *accum = (0.0, 0, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_percentiles_handles_empty_and_non_finite() {
        assert_eq!(compute_percentiles(&[]), None);
        assert_eq!(compute_percentiles(&[f64::NAN, f64::INFINITY]), None);
    }

    #[test]
    fn compute_percentiles_exact_on_hundred_samples() {
        let samples: Vec<f64> = (1..=100).rev().map(f64::from).collect();
        let stats = compute_percentiles(&samples).expect("non-empty finite samples");
        assert_eq!(stats.count, 100);
        assert_eq!(stats.min_ms, 1.0);
        assert_eq!(stats.p50_ms, 50.0);
        assert_eq!(stats.p95_ms, 95.0);
        assert_eq!(stats.p99_ms, 99.0);
        assert_eq!(stats.max_ms, 100.0);
        assert!((stats.mean_ms - 50.5).abs() < 1e-9);
    }

    #[test]
    fn format_frame_summary_includes_percentiles_and_counts() {
        let stats = FramePercentiles {
            count: 240,
            min_ms: 4.2,
            p50_ms: 8.5,
            p95_ms: 12.75,
            p99_ms: 16.4,
            max_ms: 21.0,
            mean_ms: 9.1,
        };
        let line = format_frame_summary(&stats, 60, 412, 185, 320);
        assert_eq!(
            line,
            "# summary samples=240 warmup_skipped=60 p50_ms=8.50 p95_ms=12.75 p99_ms=16.40 mean_ms=9.10 min_ms=4.20 max_ms=21.00 draw_calls=412 meshes=185 textures=320"
        );
    }
}
