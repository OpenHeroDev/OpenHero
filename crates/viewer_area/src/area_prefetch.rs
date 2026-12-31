//! Area-loading background prefetch workers (spawner walks, NPC look
//! pre-fetches, and area geometry/terrain/stage builds).

use super::*;

/// Each of an area's spawners' conversation (as `area_spawners_from` lists
/// them), looked up on a worker during the loading screen: the walk took
/// seconds of `show_area`'s frame.
#[derive(Resource)]
pub struct SpawnerWalk {
    pub area_id: String,
    pub conversations: Vec<Option<String>>,
    /// Each spawner's on-screen NPC name, in the same order.
    pub screen_names: Vec<Option<String>>,
    /// Each spawner's vendor packages (`npcVendorPackages`), in the same order.
    pub vendor_packages: Vec<Vec<String>>,
    /// Whether each spawner offers equipment repair (`npcVendorRepair`), in the same order.
    pub vendor_repair: Vec<bool>,
    /// The spawners and encounters that wait for a script
    /// ([`crate::area_stream::dormant`]).
    pub dormant: std::collections::HashSet<String>,
    /// The creature spawners' heads, resolved on the worker too.
    pub heads: std::sync::Arc<viewer::appearance::Heads>,
    /// The music bank and the area's zone music (by the area's name), read
    /// on the worker too; the build takes them.
    pub music: std::sync::Mutex<Option<PrefetchedMusic>>,
}

/// The music bank and an area's zone music, read on a worker.
pub struct PrefetchedMusic {
    pub area_name: String,
    pub bank: Result<swtor_world::music::MusicBank, String>,
    pub zone: Option<swtor_world::music::ZoneMusic>,
}

/// The on-screen names of the NPCs `spawners` place, in order: each string
/// table they use read once.
pub fn screen_names(
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    spawners: &[viewer::model::Spawner],
) -> Vec<Option<String>> {
    let refs: Vec<Option<(String, u64)>> = spawners
        .iter()
        .map(|s| catalog.screen_name_ref_for_spawner(install, s))
        .collect();
    let lang = viewer_talk::active_lang();
    let mut names = vec![None; refs.len()];
    let mut by_table: std::collections::HashMap<&str, Vec<(usize, u64)>> =
        std::collections::HashMap::new();
    for (at, r) in refs.iter().enumerate() {
        if let Some((table, id)) = r {
            by_table.entry(table.as_str()).or_default().push((at, *id));
        }
    }
    for (table, wanted) in by_table {
        let t = table.strip_prefix("str.").unwrap_or(table);
        let Some(Ok(bytes)) = install.read(&fmt_swtor::stb::path(&lang, t)) else {
            continue;
        };
        let Ok(entries) = fmt_swtor::stb::read(&bytes) else {
            continue;
        };
        for (at, id) in wanted {
            names[at] = fmt_swtor::stb::lookup(&entries, id)
                .first()
                .map(|e| e.text.to_string())
                .filter(|t| !t.trim().is_empty());
        }
    }
    names
}

/// Reads vendor package names and repair capability for a single spawner from its
/// spawned NPC or placeable record.
pub fn spawner_vendor_info(
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    spawner: &viewer::model::Spawner,
) -> (Vec<String>, bool) {
    use swtor_world::catalog::PrototypeSource;
    if let Ok(records) = catalog.spawned_records(install, spawner) {
        for (_, fields) in records {
            let npc = fmt_swtor::gom::known::Npc::from_fields(&fields);
            if !npc.vendor_packages.is_empty() || npc.vendor_repair {
                return (npc.vendor_packages, npc.vendor_repair);
            }
        }
    }
    if spawner.kind == viewer::model::SpawnerKind::Placeable {
        let source = swtor_world::catalog::InstallSource { catalog, install };
        if let Ok(spawner_fields) = swtor_world::catalog::spawner_fields_from(&source, spawner)
            && let Some(rows_val) =
                swtor_world::catalog::field(&spawner_fields, swtor_world::catalog::SPAWNER_ROWS)
        {
            for row in swtor_world::catalog::rows(rows_val) {
                let Some(record_name) =
                    swtor_world::catalog::object_field(row, swtor_world::catalog::SPAWNED_FQN)
                        .and_then(swtor_world::catalog::as_text)
                        .filter(|name| name.starts_with("npc."))
                else {
                    continue;
                };
                let record_id =
                    swtor_world::catalog::object_field(row, swtor_world::catalog::SPAWNED_ID)
                        .and_then(swtor_world::catalog::as_id);
                let fields = match record_id {
                    Some(id) if id != 0 => source
                        .fields_by_id(id)
                        .or_else(|_| source.fields_by_name(record_name)),
                    _ => source.fields_by_name(record_name),
                };
                if let Ok(fields) = fields {
                    let npc = fmt_swtor::gom::known::Npc::from_fields(&fields);
                    if !npc.vendor_packages.is_empty() || npc.vendor_repair {
                        return (npc.vendor_packages, npc.vendor_repair);
                    }
                }
            }
        }
    }
    (Vec::new(), false)
}

#[derive(Resource)]
pub struct SpawnerWalkBuild(pub bevy::tasks::Task<SpawnerWalk>);

pub fn start_spawner_walk(
    mut commands: Commands,
    parsed: Option<Res<ParsedAreaCache>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    install: Option<Res<viewer::SharedInstall>>,
    area_play: Option<Res<AreaPlay>>,
    area_lighting: Option<Res<AreaLighting>>,
) {
    let (Some(parsed), Some(catalog), Some(install)) = (parsed, catalog, install) else {
        return;
    };
    let sky: Vec<String> = area_lighting
        .as_deref()
        .map(|l| l.sky_anchors.keys().cloned().collect())
        .unwrap_or_default();
    let (parsed, catalog, install) = (parsed.0.clone(), catalog.0.clone(), install.0.clone());
    // The looks of the NPCs by the arrival point, and their materials,
    // wait until `AreaGeometryBuild` finishes (`PendingLookPrefetch`) so
    // the two heavy workers do not spike RAM and I/O at the same time.
    if let Some(arrival) = area_play
        .as_deref()
        .and_then(|play| {
            play.area
                .arrival()
                .and_then(|p| p.points.first())
                .map(|p| p.position)
        })
        .filter(|_| std::env::var("OPENHERO_LOOKS").map_or(true, |v| v != "0"))
    {
        commands.insert_resource(PendingLookPrefetch {
            parsed: parsed.clone(),
            catalog: catalog.clone(),
            install: install.clone(),
            arrival: Vec3::from(arrival) * viewer::model::GR2_TO_METRES,
        });
    }
    // The area's models and meshes, on a worker of their own.
    {
        let (parsed, catalog, install) = (parsed.clone(), catalog.clone(), install.clone());
        let task = bevy::tasks::AsyncComputeTaskPool::get()
            .spawn(async move { build_area_geometry(&parsed, &catalog, &install, sky) });
        commands.insert_resource(AreaGeometryBuild(task));
    }
    let area_name = area_play
        .as_deref()
        .map(|play| play.area.name.clone())
        .filter(|_| viewer_music::music_enabled());
    let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
        let started = std::time::Instant::now();
        let spawners = swtor_world::spawners::area_spawners_from(&parsed).1;
        let conversations = spawners
            .iter()
            .map(|s| catalog.conversation_spec_for_spawner(&install, s).ok())
            .collect();
        let screen_names = screen_names(&catalog, &install, &spawners);
        let mut vendor_packages = Vec::with_capacity(spawners.len());
        let mut vendor_repair = Vec::with_capacity(spawners.len());
        for s in &spawners {
            let (pkgs, repair) = spawner_vendor_info(&catalog, &install, s);
            vendor_packages.push(pkgs);
            vendor_repair.push(repair);
        }
        let dormant =
            crate::area_stream::dormant::dormant_spawners(&parsed, &catalog, &install, &spawners);
        let head_index = viewer::appearance::head_index(&install);
        let heads = std::sync::Arc::new(viewer::appearance::creature_heads(
            &install,
            &catalog,
            head_index.as_ref().ok(),
            &spawners,
        ));
        info!(
            "perf: spawner walk ({} spawners) took {:.0} ms on a worker",
            spawners.len(),
            started.elapsed().as_secs_f64() * 1000.0
        );
        // The bank is read and the zone's music found here (~35 ms of the
        // arrival's frame otherwise).
        let music = area_name.map(|area_name| {
            let bank = swtor_world::music::MusicBank::load(&install);
            let zone = bank.as_ref().ok().and_then(|bank| {
                swtor_world::music::zone_music_for_area(&install, &catalog, &area_name, bank)
            });
            PrefetchedMusic {
                area_name,
                bank,
                zone,
            }
        });
        SpawnerWalk {
            area_id: parsed.area_id.clone(),
            conversations,
            screen_names,
            vendor_packages,
            vendor_repair,
            dormant,
            heads,
            music: std::sync::Mutex::new(music),
        }
    });
    commands.insert_resource(SpawnerWalkBuild(task));
}

/// NPC looks read and their materials decoded on a worker for the creature
/// spawners within the NPC stream radius (and 10 m more) of the arrival
/// point: a superset of the ones `show_area` dresses up front.
#[derive(Resource)]
pub struct LookPrefetch {
    pub area_id: String,
    pub looks: std::collections::HashMap<String, Result<viewer_bodies::AreaLook, String>>,
    pub libraries: Vec<(swtor_world::materials::Library, usize)>,
    pub jobs: usize,
    /// The looks' heads and hands, painted on the worker.
    pub skins: Vec<viewer::materials::PreparedSkin>,
    /// The images for the libraries' maps, mips and all.
    pub images: Vec<((usize, bool), Image)>,
    /// The images for the maps the libraries left compressed for the GPU.
    pub gpu_images: Vec<((usize, bool), Image)>,
    /// Worker-built skinned meshes, cloth simulations, and weapon meshes for
    /// the arrival's looks, keyed by spawner name.
    pub prepared: std::collections::HashMap<String, viewer_bodies::PreparedNpcGeometry>,
    /// The player's materials, skins, images and meshes: the saved
    /// character's, or the default model's until there is one.
    pub player: Option<viewer_bodies::PlayerPrefetch>,
}

#[derive(Resource)]
pub struct LookPrefetchBuild(pub bevy::tasks::Task<LookPrefetch>);

/// Queued arguments for `start_look_prefetch`, held until `AreaGeometryBuild`
/// finishes so heavy geometry and NPC-look decoding do not spike RAM together.
#[derive(Resource)]
pub struct PendingLookPrefetch {
    pub parsed: std::sync::Arc<swtor_world::areas::ParsedArea>,
    pub catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    pub install: std::sync::Arc<tor_vfs::Install>,
    pub arrival: Vec3,
}

/// Runs `work` on every item, the items shared between the cores at this
/// thread's own priority. The results come back in no set order.
fn each_on_a_core<T: Send, R: Send>(items: Vec<T>, work: impl Fn(T) -> R + Sync) -> Vec<R> {
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(items.len());
    let queue = std::sync::Mutex::new(items.into_iter());
    let prio = tor_vfs::priority::Inherit::here();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    tor_vfs::priority::inherit(prio);
                    let mut done = Vec::new();
                    loop {
                        let next = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                        let Some(item) = next else {
                            break done;
                        };
                        done.push(work(item));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .flatten()
            .collect()
    })
}

pub fn start_look_prefetch(
    commands: &mut Commands,
    parsed: std::sync::Arc<swtor_world::areas::ParsedArea>,
    catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    install: std::sync::Arc<tor_vfs::Install>,
    arrival: Vec3,
) {
    let radius = npc_stream_radius() + 10.0;
    let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
        let started = std::time::Instant::now();
        let spawners = swtor_world::spawners::area_spawners_from(&parsed).1;
        let near: Vec<&viewer::model::Spawner> = spawners
            .iter()
            .filter(|s| s.kind == viewer::model::SpawnerKind::Creature)
            .filter(|s| Vec3::from(s.position).distance_squared(arrival) <= radius * radius)
            .collect();
        let mut looks = std::collections::HashMap::new();
        let mut near_by_key = std::collections::HashMap::new();
        for spawner in near {
            let key = crate::area_stream::spawner_look_key(spawner);
            near_by_key.entry(key.clone()).or_insert(spawner);
            looks
                .entry(key)
                .or_insert_with(|| viewer_bodies::read_area_look(&install, &catalog, spawner));
        }
        // The animation sets the arrival needs, each on a worker of its own:
        // the player's body type and the nearby NPCs'. Built once for the
        // run, they cost the loading screen rather than the arrival's frame.
        let mut body_types: Vec<String> = looks
            .values()
            .filter_map(|l| l.as_ref().ok())
            .map(|look| look.outfit.body_type.clone())
            .collect();
        // The saved character, or the model shown until there is one.
        let mut player_plan = viewer_bodies::arriving_player_plan(&install, &catalog);
        body_types.extend(
            player_plan
                .iter()
                .map(|(_, look)| look.outfit.body_type.clone()),
        );
        body_types.sort();
        body_types.dedup();
        viewer_bodies::prefetch_body_sets(install.clone(), body_types);
        let jobs: Vec<_> = looks
            .values()
            .filter_map(|l| l.as_ref().ok())
            .flat_map(|look| look.material_jobs())
            .collect();
        let libraries = viewer_bodies::decode_look_materials(&install, &jobs);
        // Their heads and hands painted, and their maps' images built, here
        // too, as the streamer's worker does for the NPCs it reads: painting a
        // head took about 300 ms of the arrival's frame.
        // The skins are shared between the cores, a skin several looks share
        // is painted once, and all come from the textures just decoded.
        let read_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mut painted = std::collections::HashSet::new();
        let to_paint: Vec<_> = looks
            .values()
            .filter_map(|l| l.as_ref().ok())
            .map(|look| viewer_bodies::LookSkins::of(look, &mut painted))
            .filter(|skins| !skins.is_empty())
            .collect();
        let skins = viewer_bodies::paint_looks(&install, &to_paint, &libraries);
        let skins_ms = started.elapsed().as_secs_f64() * 1000.0;
        let maps: Vec<_> = libraries.iter().flat_map(|(lib, _)| lib.maps()).collect();
        let images = viewer::materials::prebuild_images(&maps);
        let gpu_images =
            viewer::materials::prebuild_gpu_images(libraries.iter().map(|(lib, _)| lib));
        let player = player_plan
            .as_mut()
            .map(|(who, look)| viewer_bodies::prefetch_arriving_player(&install, who, look));
        let empty_mesh_keys = std::collections::HashSet::new();
        let player_ms = started.elapsed().as_secs_f64() * 1000.0;
        let prepared: std::collections::HashMap<_, _> = each_on_a_core(
            looks
                .iter_mut()
                .filter_map(|(key, l)| Some((key, l.as_mut().ok()?)))
                .collect(),
            |(key, look)| {
                viewer_bodies::prefetch_look_models(&install, look);
                let geo =
                    viewer_bodies::prepare_npc_geometry(&install, look, &empty_mesh_keys).ok()?;
                Some((key.clone(), geo))
            },
        )
        .into_iter()
        .flatten()
        .collect();
        drop(near_by_key);
        let all_ms = started.elapsed().as_secs_f64() * 1000.0;
        info!(
            "perf: {} NPC looks ({} prepared) and {} materials read in {all_ms:.0} ms on a worker \
             (looks and materials {read_ms:.0} ms, skins {:.0} ms, player and images {:.0} ms, \
             models {:.0} ms)",
            looks.len(),
            prepared.len(),
            jobs.len(),
            skins_ms - read_ms,
            player_ms - skins_ms,
            all_ms - player_ms,
        );
        LookPrefetch {
            area_id: parsed.area_id.clone(),
            looks,
            libraries,
            jobs: jobs.len(),
            skins,
            images,
            gpu_images,
            prepared,
            player,
        }
    });
    commands.insert_resource(LookPrefetchBuild(task));
}

pub fn finish_look_prefetch(mut commands: Commands, build: Option<ResMut<LookPrefetchBuild>>) {
    let Some(mut build) = build else { return };
    if let Some(done) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(done);
        commands.remove_resource::<LookPrefetchBuild>();
    }
}

pub fn finish_spawner_walk(mut commands: Commands, build: Option<ResMut<SpawnerWalkBuild>>) {
    let Some(mut build) = build else { return };
    if let Some(walk) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(walk);
        commands.remove_resource::<SpawnerWalkBuild>();
    }
}

/// An area's own models: the area, its placements, and the problems met.
pub type AreaModels = (
    fmt_swtor::area::Area,
    Vec<viewer::model::Placed>,
    Vec<String>,
);

/// The area's own models and its placeables' models, read, and every unique
/// model's meshes built (tangents and all), on a worker during the loading
/// screen. `show_area` takes them instead of building them in the arrival's
/// frame, which no frame then waits on.
#[derive(Resource, Default)]
pub struct AreaGeometry {
    pub area_id: String,
    pub models: Option<Result<AreaModels, String>>,
    pub placeables: Option<(Vec<viewer::model::Placed>, Vec<String>)>,
    pub placeable_placements: Option<Vec<swtor_story::placeables::PlaceablePlacement>>,
    /// Each unique model's meshes, by the model's address.
    pub submeshes: std::collections::HashMap<usize, Vec<viewer::model::ModelMesh>>,
    /// The area's spawners and its placeables' records, read here so the
    /// arrival's frame does not read them again.
    pub spawners: Option<Vec<viewer::model::Spawner>>,
    pub infos: Option<Vec<swtor_story::placeables::PlaceableInfo>>,
    /// The area's `.hms` terrain tiles, decoded.
    pub terrain: Option<TerrainTiles>,
    /// The terrain's material textures and layer arrays, decoded, when the
    /// area has terrain.
    pub terrain_pixels: Option<(
        crate::area_stream::TerrainMaterialPixels,
        Option<crate::area_stream::TerrainLayerPixels>,
    )>,
    /// The area's placed cutscene stages, read.
    pub stages: Option<Result<Vec<swtor_story::cutscene::PlacedStage>, String>>,
    /// The terrain tiles' meshes and splat weights, made.
    pub terrain_built: Option<Vec<crate::area_stream::BuiltTile>>,
    /// The placeables that travel a looping path, by where they stand.
    pub loops: Option<Vec<([f32; 3], swtor_story::placeables::PathLoop)>>,
    /// The lifts and moving platforms.
    pub platforms: Option<Vec<swtor_story::placeables::Platform>>,
    /// The creature patrol and ambient wander routes resolved for this area.
    pub patrols: Option<Vec<swtor_story::patrols::NpcPatrolRoute>>,
    /// The placements' parts and what the player walks on, made from the
    /// area's models followed by its placeables', as `show_area` places them.
    pub walk: Option<WalkMade>,
}

/// The parts of an area's placements and its walking collision, made on the
/// loading screen's worker.
pub struct WalkMade {
    /// How many placements they were made from.
    pub placed: usize,
    /// The skybox rooms left out of the collision (lower case).
    pub sky: Vec<String>,
    pub parts: Vec<swtor_world::areas::PlacedPart>,
    pub collision: viewer::collision::Collision,
    /// Exact `walkable` collider index in `collision.instance_map` for each
    /// placement index `0..placed`, or `None` if excluded/empty.
    pub collider_map: Vec<Option<usize>>,
    /// Whether the terrain's tiles are in the collision too.
    pub with_terrain: bool,
}

/// What `swtor_world::terrain::area_tiles_from` reads.
pub type TerrainTiles = Result<
    (
        fmt_swtor::area::Area,
        Vec<swtor_world::terrain::PlacedTile>,
        Vec<String>,
    ),
    String,
>;

#[derive(Resource)]
pub struct AreaGeometryBuild(pub bevy::tasks::Task<AreaGeometry>);

fn build_area_geometry(
    parsed: &swtor_world::areas::ParsedArea,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    install: &tor_vfs::Install,
    sky: Vec<String>,
) -> AreaGeometry {
    let started = std::time::Instant::now();
    let mut models = swtor_world::areas::area_models_from(install, parsed);
    let spawners = swtor_world::spawners::area_spawners_from(parsed).1;
    let source = swtor_world::catalog::InstallSource { catalog, install };
    let (placeable_models, placeable_placements, placeable_problems) =
        swtor_story::placeables::placeable_models_with_placements(install, &source, &spawners);
    let mut placeables = (placeable_models, placeable_problems);
    let infos = swtor_story::placeables::placeable_infos(&source, &spawners);
    // Each placeable's record is read to find a looping path (0.1-0.2 s of
    // the arrival's frame on Tython).
    let loops = swtor_story::placeables::placeable_loops(&source, &spawners, &parsed.area.paths);
    let platforms =
        swtor_story::placeables::placeable_platforms(&source, &spawners, &parsed.area.paths);
    // What moves is not part of the fixed collision made below.
    swtor_story::placeables::mark_moving_models(
        &mut placeables.0,
        &placeable_placements,
        &loops,
        &platforms,
    );
    let patrols = swtor_story::patrols::area_npc_patrols(&source, &spawners, &parsed.area.paths);
    let terrain = swtor_world::terrain::area_tiles_from(parsed);
    let terrain_pixels = terrain
        .as_ref()
        .is_ok_and(|(_, tiles, _)| !tiles.is_empty())
        .then(|| {
            (
                crate::area_stream::terrain_material_pixels(install, &parsed.area_id),
                crate::area_stream::terrain_layer_pixels(install, &parsed.area_id),
            )
        });
    let stages = swtor_story::cutscene::area_stages_from(parsed);
    // Half the cores, as the rest of this worker (the loading screen's own
    // frames slowed with all of them).
    let terrain_built = terrain.as_ref().ok().map(|(_, tiles, _)| {
        let workers = std::thread::available_parallelism()
            .map(|p| p.get())
            .unwrap_or(4);
        crate::area_stream::build_terrain_tiles(tiles, (workers / 2).max(1))
    });
    let mut seen = std::collections::HashSet::new();
    let unique: Vec<std::sync::Arc<fmt_swtor::gr2::Model>> = models
        .as_ref()
        .map(|(_, placed, _)| placed.iter())
        .into_iter()
        .flatten()
        .chain(placeables.0.iter())
        .filter(|p| seen.insert(std::sync::Arc::as_ptr(&p.model) as usize))
        .map(|p| p.model.clone())
        .collect();
    // Half the cores: the spawner walk, the looks and the loading screen
    // itself run beside it, and taking every core made the loading screen's
    // own frames slow.
    let workers = std::thread::available_parallelism()
        .map(|p| (p.get() / 2).max(1))
        .unwrap_or(2)
        .min(unique.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let prio = tor_vfs::priority::Inherit::here();
    let submeshes = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    tor_vfs::priority::inherit(prio);
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(model) = unique.get(i) else { break };
                        out.push((
                            std::sync::Arc::as_ptr(model) as usize,
                            viewer::model::submeshes(model),
                        ));
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect::<std::collections::HashMap<_, _>>()
    });
    // The parts and walking collision `show_area` makes from the area's
    // models and then its placeables' (0.15-0.2 s of the arrival's frame).
    // The placeables join the area's placements for a moment, in the order
    // `show_area` puts them, and go back to their own list after.
    let walk = models.as_mut().ok().map(|(_, all, _)| {
        let own = all.len();
        all.append(&mut placeables.0);
        let parts = viewer::model::placed_parts(install, all);
        let (mut collision, collider_map) =
            crate::area_stream::walk_collision(install, all, &parts, &|room| {
                sky.iter().any(|s| s.as_str() == room)
            });
        let mut with_terrain = false;
        if let Ok((_, tiles, _)) = &terrain
            && !tiles.is_empty()
        {
            collision.add_terrain_tiles(tiles);
            with_terrain = true;
        }
        let placed = all.len();
        placeables.0 = all.split_off(own);
        WalkMade {
            placed,
            sky: sky.clone(),
            parts,
            collision,
            collider_map,
            with_terrain,
        }
    });
    info!(
        "perf: area geometry ({} placeables, {} unique models) read and built in {:.0} ms on a worker",
        placeables.0.len(),
        unique.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    AreaGeometry {
        area_id: parsed.area_id.clone(),
        models: Some(models),
        placeables: Some(placeables),
        placeable_placements: Some(placeable_placements),
        submeshes,
        spawners: Some(spawners),
        infos: Some(infos),
        terrain: Some(terrain),
        terrain_pixels,
        stages: Some(stages),
        terrain_built,
        loops: Some(loops),
        platforms: Some(platforms),
        patrols: Some(patrols),
        walk,
    }
}

pub fn finish_area_geometry(
    mut commands: Commands,
    build: Option<ResMut<AreaGeometryBuild>>,
    pending_looks: Option<Res<PendingLookPrefetch>>,
) {
    let start_pending = |commands: &mut Commands, pending: Option<Res<PendingLookPrefetch>>| {
        if let Some(pending) = pending {
            start_look_prefetch(
                commands,
                pending.parsed.clone(),
                pending.catalog.clone(),
                pending.install.clone(),
                pending.arrival,
            );
            commands.remove_resource::<PendingLookPrefetch>();
        }
    };
    let Some(mut build) = build else {
        start_pending(&mut commands, pending_looks);
        return;
    };
    if let Some(done) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut build.0)) {
        commands.insert_resource(done);
        commands.remove_resource::<AreaGeometryBuild>();
        start_pending(&mut commands, pending_looks);
    }
}
