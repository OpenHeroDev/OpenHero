//! An area's placed models, read from the install: every room's instances
//! whose asset is a `.gr2` the install holds, each model read once. No
//! window, so the viewer's assembly and a report share one walk.

use std::collections::HashMap;
use std::sync::Arc;

use fmt_swtor::area::{self, Area};
use fmt_swtor::gr2;

use crate::materials::{self, Files};
use crate::models::part_bounds;
use crate::occlusion::{Box3, Occluder};
use crate::spawners::{GR2_TO_METRES, placement_turn};

/// One model placed in an area: its room, path, where, how big, and the model.
pub struct Placed {
    pub room: String,
    pub path: String,
    /// In metres, Bevy space (the game's 10 m units times 10; both are
    /// y-up, so no axes change).
    pub position: [f32; 3],
    pub scale: [f32; 3],
    /// The instance's rotation property as stored: degrees, read as
    /// (pitch about x, yaw about y, roll about z); see
    /// `viewer::model::placement_rotation`.
    pub rotation: [f32; 3],
    pub model: Arc<gr2::Model>,
    /// An effect's own colour ([`placed_tint`]): a light's fog is drawn in
    /// the colour its placement gives it. `None` for white and for models
    /// that are not effects.
    pub tint: Option<[f32; 4]>,
    /// The environment blend an `UberEnvBlend` material on this model lays
    /// over itself: an id in the area's blend list. The instance's own
    /// `envMaterialIndex` picks it when it is above 0 (the id is one less),
    /// otherwise its room's profile does. `None` when neither names one.
    pub env_blend: Option<u32>,
    /// The placement lets the model into the sun's shadow maps
    /// ([`casts_with_style`]).
    pub casts_sun_shadow: bool,
    /// The placement lets the model into the shadow maps of lamps
    /// ([`casts_with_style`]).
    pub casts_lamp_shadow: bool,
}

/// The colour a placement gives its model (`0x1aa15a81`), as four numbers.
/// Only effect models (`art/fx/...`) are
/// coloured this way. Their `AnimatedUV`, `AnimatedVFX` and `AnimatedFlipbook`
/// materials multiply their colour by the first three numbers. The fourth can
/// be above 1, and the game's shaders do not use it. The front end's light fogs
/// are blue on the Republic side and red on the Empire's this way.
pub const PLACED_COLOUR: u32 = 0x1aa1_5a81;

pub fn placed_tint(path: &str, inst: &area::Instance) -> Option<[f32; 4]> {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    if !lower.contains("/art/fx/") {
        return None;
    }
    let colour = inst
        .props
        .iter()
        .find_map(|(p, v)| (*p == PLACED_COLOUR).then_some(v))?;
    let tint = match colour {
        area::Prop::Vec4(v) => *v,
        // Written as text ("333") it names no colour the game shows: the
        // front end's seam strips carry it and are drawn white there.
        area::Prop::Str(_) => return None,
        _ => return None,
    };
    (tint[..3].iter().any(|c| (c - 1.0).abs() > 1e-3)).then_some(tint)
}

/// A part's material name with its placement's colour carried along
/// (`name#tint:r,g,b,a`), so a coloured effect gets a material of its own.
pub fn tinted_material(name: &str, tint: Option<[f32; 4]>) -> String {
    match tint {
        Some([r, g, b, a]) => format!("{name}#tint:{r},{g},{b},{a}"),
        None => name.to_string(),
    }
}

/// A material name and the colour [`tinted_material`] put on it.
pub fn split_tint(name: &str) -> (&str, Option<[f32; 4]>) {
    let Some((base, tint)) = name.split_once("#tint:") else {
        return (name, None);
    };
    let mut out = [1.0; 4];
    for (slot, part) in out.iter_mut().zip(tint.split(',')) {
        match part.trim().parse() {
            Ok(v) => *slot = v,
            Err(_) => return (base, None),
        }
    }
    (base, Some(out))
}

/// An area's `area.dat` and all of its `{room}.dat` files parsed once so
/// models, spawners, terrain, and lighting do not re-read them.
pub struct ParsedArea {
    pub area_id: String,
    pub area_bytes: Vec<u8>,
    pub area: Area,
    #[allow(clippy::type_complexity)]
    pub rooms: Vec<(String, Option<Result<Vec<area::Instance>, String>>)>,
    /// Environment / lighting scheme name read from section 2 of each
    /// `{room}.dat`, in the same order as `rooms`.
    pub room_schemes: Vec<Option<String>>,
}

impl ParsedArea {
    /// Reads `area.dat` and parses every `{room}.dat` in parallel.
    pub fn read(install: &tor_vfs::Install, area_id: &str) -> Result<Self, String> {
        let base = area_folder(area_id);
        let area_bytes = install
            .read(&format!("{base}/area.dat"))
            .ok_or("area.dat is not in the install")?
            .map_err(|e| e.to_string())?
            .into_owned();
        let area = area::read_area(&area_bytes).map_err(|e| e.to_string())?;
        let n = area.rooms.len();
        type RoomSlot = (
            String,
            Option<Result<Vec<area::Instance>, String>>,
            Option<String>,
        );
        let mut slots: Vec<Option<RoomSlot>> = (0..n).map(|_| None).collect();
        let workers = std::thread::available_parallelism()
            .map(|p| p.get())
            .unwrap_or(4)
            .min(n.max(1));
        if workers <= 1 || n <= 2 {
            for (i, room) in area.rooms.iter().enumerate() {
                let (parsed, scheme) = match install.read(&format!("{base}/{room}.dat")) {
                    Some(Ok(bytes)) => (
                        Some(area::read_room(&bytes).map_err(|e| e.to_string())),
                        area::read_room_meta(&bytes).ok().and_then(|m| m.scheme),
                    ),
                    Some(Err(e)) => (Some(Err(e.to_string())), None),
                    None => (None, None),
                };
                slots[i] = Some((room.clone(), parsed, scheme));
            }
        } else {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let prio = tor_vfs::priority::Inherit::here();
            let per_worker = std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(workers);
                for _ in 0..workers {
                    handles.push(scope.spawn(|| {
                        tor_vfs::priority::inherit(prio);
                        let mut out = Vec::new();
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if i >= n {
                                break;
                            }
                            let room = &area.rooms[i];
                            let (parsed, scheme) = match install.read(&format!("{base}/{room}.dat"))
                            {
                                Some(Ok(bytes)) => (
                                    Some(area::read_room(&bytes).map_err(|e| e.to_string())),
                                    area::read_room_meta(&bytes).ok().and_then(|m| m.scheme),
                                ),
                                Some(Err(e)) => (Some(Err(e.to_string())), None),
                                None => (None, None),
                            };
                            out.push((i, (room.clone(), parsed, scheme)));
                        }
                        out
                    }));
                }
                handles
                    .into_iter()
                    .flat_map(|h| h.join().unwrap_or_default())
                    .collect::<Vec<_>>()
            });
            for (i, entry) in per_worker {
                slots[i] = Some(entry);
            }
        }
        let mut rooms = Vec::with_capacity(n);
        let mut room_schemes = Vec::with_capacity(n);
        for slot in slots {
            let (name, parsed, scheme) = slot.expect("room parsed");
            rooms.push((name, parsed));
            room_schemes.push(scheme);
        }
        Ok(Self {
            area_id: area_id.to_string(),
            area_bytes,
            area,
            rooms,
            room_schemes,
        })
    }
}

/// An area's placed models, read from the install: every room's instances
/// whose asset is a `.gr2` the install holds. Models are read once each.
pub fn area_models(
    install: &tor_vfs::Install,
    area_id: &str,
) -> Result<(Area, Vec<Placed>, Vec<String>), String> {
    let parsed = ParsedArea::read(install, area_id)?;
    area_models_from(install, &parsed)
}

/// Builds placed models from an already-parsed area, reading unique `.gr2`
/// files in parallel.
pub fn area_models_from(
    install: &tor_vfs::Install,
    parsed: &ParsedArea,
) -> Result<(Area, Vec<Placed>, Vec<String>), String> {
    let area = &parsed.area;
    let assets = area.asset_map();
    let mut unique_assets: Vec<(u64, &str)> = Vec::new();
    let mut seen_assets: std::collections::HashSet<u64> = Default::default();
    let (mut placed, mut problems) = (vec![], vec![]);
    for (room, instances) in &parsed.rooms {
        let Some(instances) = instances else {
            continue;
        };
        let instances = match instances {
            Ok(i) => i,
            Err(e) => {
                problems.push(format!("{room}: {e}"));
                continue;
            }
        };
        for inst in instances {
            let Some(&path) = assets.get(&inst.asset) else {
                continue;
            };
            if !path.ends_with(".gr2") {
                continue;
            }
            if seen_assets.insert(inst.asset) {
                unique_assets.push((inst.asset, path));
            }
        }
    }
    let mut cache: std::collections::HashMap<u64, Result<Arc<gr2::Model>, String>> =
        std::collections::HashMap::with_capacity(unique_assets.len());
    let workers = std::thread::available_parallelism()
        .map(|p| p.get())
        .unwrap_or(4)
        .min(unique_assets.len().max(1));
    if workers <= 1 || unique_assets.len() <= 4 {
        for (id, path) in unique_assets {
            cache.insert(id, read_model(install, path));
        }
    } else {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let prio = tor_vfs::priority::Inherit::here();
        let decoded = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for _ in 0..workers {
                handles.push(scope.spawn(|| {
                    tor_vfs::priority::inherit(prio);
                    let mut out = Vec::with_capacity(unique_assets.len() / workers + 1);
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= unique_assets.len() {
                            break;
                        }
                        let (id, path) = unique_assets[i];
                        let file = format!(
                            "/resources/{}",
                            path.replace('\\', "/").trim_start_matches('/')
                        );
                        let res = match install.read(&file) {
                            None => Err(format!("not in the install: {path}")),
                            Some(Err(error)) => Err(format!("{path}: {error}")),
                            Some(Ok(bytes)) => gr2::read(&bytes)
                                .map_err(|error| format!("{path}: could not be read ({error})")),
                        };
                        out.push((id, res));
                    }
                    out
                }));
            }
            handles
                .into_iter()
                .flat_map(|h| h.join().unwrap_or_default())
                .collect::<Vec<_>>()
        });
        for (id, res) in decoded {
            cache.insert(id, res.map(Arc::new));
        }
    }
    // Every instance by id: a model may be placed relative to a parent
    // (bridge ramps on their bridge, railings, room dressing on a shell),
    // nearly always in its own room.
    let objects: std::collections::HashMap<u64, &area::Instance> = parsed
        .rooms
        .iter()
        .filter_map(|(_, i)| i.as_ref().and_then(|r| r.as_ref().ok()))
        .flatten()
        .map(|i| (i.id, i))
        .collect();
    let room_blends = crate::lighting::room_env_blends(parsed);
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        for inst in instances {
            let Some(&path) = assets.get(&inst.asset) else {
                continue;
            };
            if !path.ends_with(".gr2") {
                continue;
            }
            let model = match cache.get(&inst.asset) {
                Some(Ok(model)) => Arc::clone(model),
                Some(Err(problem)) => {
                    problems.push(problem.clone());
                    continue;
                }
                None => continue,
            };
            let (position, rotation, scale) = if inst.parent().is_some_and(|p| p != 0) {
                let (at, turn, scale) = crate::spawners::world_placement(&objects, inst);
                (at.to_array(), crate::spawners::turn_degrees(turn), scale)
            } else {
                (
                    inst.position().unwrap_or([0.0; 3]),
                    inst.rotation().unwrap_or([0.0; 3]),
                    inst.scale().unwrap_or([1.0; 3]),
                )
            };
            placed.push(Placed {
                room: room.clone(),
                path: path.to_string(),
                position: position.map(|x| x * GR2_TO_METRES),
                scale,
                rotation,
                model,
                tint: placed_tint(path, inst),
                env_blend: instance_env_blend(inst).or_else(|| room_blends.get(room).copied()),
                casts_sun_shadow: casts_with_style(inst, SUN_SHADOW_STYLE),
                casts_lamp_shadow: casts_with_style(inst, LAMP_SHADOW_STYLE),
            });
        }
    }
    problems.sort();
    problems.dedup();
    Ok((area.clone(), placed, problems))
}

/// The instance property that picks an environment blend for one placed
/// model (`envMaterialIndex`).
const ENV_MATERIAL_INDEX: u32 = 0x50d6_785e;

/// The environment blend an instance picks for itself: its
/// `envMaterialIndex` less one, when the index is above 0. An index of 0
/// leaves the choice to the room.
fn instance_env_blend(inst: &fmt_swtor::area::Instance) -> Option<u32> {
    inst.props
        .iter()
        .find_map(|(key, value)| match (*key, value) {
            (ENV_MATERIAL_INDEX, fmt_swtor::area::Prop::Int(n)) if *n > 0 => Some(*n as u32 - 1),
            (ENV_MATERIAL_INDEX, fmt_swtor::area::Prop::Group(n)) if *n > 0 => Some(*n - 1),
            _ => None,
        })
}

/// The instance property that says how one placed model casts into the shadow
/// maps of the sun.
const SUN_SHADOW_STYLE: u32 = 0x2044_7338;
/// The same for the shadow maps of lamps.
const LAMP_SHADOW_STYLE: u32 = 0x9fdc_4087;

/// Whether an instance casts a shadow by its casting style, the whole number
/// in the property `style`. The styles 0 (none chosen), 1 (always) and 2
/// (near) cast. The styles 3 (never) and 4 (only receives) do not. An instance
/// without the property has style 1.
fn casts_with_style(inst: &area::Instance, style: u32) -> bool {
    let chosen = inst.props.iter().find_map(|(key, value)| match value {
        area::Prop::Int(n) if *key == style => Some(i64::from(*n)),
        area::Prop::Group(n) if *key == style => Some(i64::from(*n)),
        _ => None,
    });
    !matches!(chosen, Some(3 | 4))
}

/// A `.gr2` model by its path as an area or a record writes it, with either
/// slash. A file missing from the install and a file the reader cannot parse
/// are reported differently, because only the second is ours to fix.
/// An area's folder in the install: `world/areas/<id>` for an id, or a
/// folder named outright (`livecontent/systemgenerated/3758002374`, the
/// front end's character selection area) under `world/`.
pub fn area_folder(area_id: &str) -> String {
    let id = area_id.trim().trim_matches('/');
    if id.contains('/') {
        format!("/resources/world/{id}")
    } else {
        format!("/resources/world/areas/{id}")
    }
}

pub fn read_model(install: &tor_vfs::Install, path: &str) -> Result<Arc<gr2::Model>, String> {
    let file = format!(
        "/resources/{}",
        path.replace('\\', "/").trim_start_matches('/')
    );
    match install.read(&file) {
        None => Err(format!("not in the install: {path}")),
        Some(Err(error)) => Err(format!("{path}: {error}")),
        Some(Ok(bytes)) => gr2::read(&bytes)
            .map(Arc::new)
            .map_err(|error| format!("{path}: could not be read ({error})")),
    }
}

/// Reads an unskinned `.gr2` model directly into a compact [`gr2::StaticModel`]
/// using [`gr2::StaticVertex`] rows.
pub fn read_static_model(
    install: &tor_vfs::Install,
    path: &str,
) -> Result<Arc<gr2::StaticModel>, String> {
    let file = format!(
        "/resources/{}",
        path.replace('\\', "/").trim_start_matches('/')
    );
    match install.read(&file) {
        None => Err(format!("not in the install: {path}")),
        Some(Err(error)) => Err(format!("{path}: {error}")),
        Some(Ok(bytes)) => gr2::read_static(&bytes)
            .map(Arc::new)
            .map_err(|error| format!("{path}: could not be read ({error})")),
    }
}

/// Whether a model is a HeroEngine doorway fade-portal (`.../fadeportal/...`)
/// or an editor-only magenta occluder wall (`.../occluder/...`). Neither is
/// drawn in game or blocks walking.
pub fn fade_portal(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    lower.contains("/fadeportal/") || lower.contains("/occluder/")
}

/// Whether a model is a level designer's helper that the game never shows:
/// a blocking volume, a collision box or a coloured marker block. All of
/// them live under `art/static/designblockout`. They are still placed, so
/// walking collides with the blocking volumes, but no part of them is drawn.
pub fn design_helper(path: &str) -> bool {
    path.replace('\\', "/")
        .to_ascii_lowercase()
        .contains("/art/static/designblockout/")
}

/// One drawable part of one placed model: where its box sits in the world,
/// the material it names, and whether that material is solid enough to hide
/// what stands behind it. The viewer draws these; `tor occlusion` tests
/// them, so a report and a run agree part for part.
pub struct PlacedPart {
    /// Which of the area's placements ([`Placed`]) it belongs to.
    pub placement: usize,
    /// Its place among that model's parts, in the order a caller that draws
    /// one mesh per part enumerates them.
    pub index: usize,
    /// The material's name as the `.gr2` writes it.
    pub material: Option<String>,
    /// The part's own box in the world, in metres, y up.
    pub bounds: Box3,
    /// The same box as an occluder, when its material is solid.
    pub occluder: Option<Occluder>,
}

/// Every drawable part of every placement, in `placed` order and, within one
/// placement, in the order the model's meshes and their material splits come.
/// Each material's look is read once per name, and a part whose `.mat` is
/// missing or unreadable does not hide anything.
pub fn placed_parts(files: &dyn Files, placed: &[Placed]) -> Vec<PlacedPart> {
    /// One drawn, non-empty part of a model: its material, whether the
    /// material is a hidden helper, and its box in the model's own space.
    struct ModelPart {
        material: Option<String>,
        hidden: bool,
        local: Box3,
    }
    let mut solid: HashMap<String, bool> = Default::default();
    let mut hidden_file: HashMap<String, bool> = Default::default();
    // A model placed many times splits its meshes and bounds its parts once:
    // an area places a few hundred models tens of thousands of times.
    let mut by_model: HashMap<*const gr2::Model, Arc<Vec<ModelPart>>> = Default::default();
    let mut out = Vec::new();
    // A debugging aid: `OPENHERO_HIDE_MODELS=fog_box,skies` leaves out every
    // model whose path holds one of the words.
    let hide: Vec<String> = std::env::var("OPENHERO_HIDE_MODELS")
        .map(|v| {
            v.split(',')
                .filter(|w| !w.is_empty())
                .map(str::to_ascii_lowercase)
                .collect()
        })
        .unwrap_or_default();
    for (at, p) in placed.iter().enumerate() {
        if design_helper(&p.path) || fade_portal(&p.path) {
            continue;
        }
        if !hide.is_empty() {
            let lower = p.path.to_ascii_lowercase();
            if hide.iter().any(|w| lower.contains(w.as_str())) {
                continue;
            }
        }
        let turn = placement_turn(p.rotation);
        let parts = by_model
            .entry(Arc::as_ptr(&p.model))
            .or_insert_with(|| {
                let mut parts = Vec::new();
                for mesh in &p.model.meshes {
                    if !crate::models::drawn(mesh) {
                        continue;
                    }
                    for part in mesh.submeshes() {
                        if part.indices.is_empty() {
                            continue;
                        }
                        let material = part
                            .material
                            .and_then(|named| p.model.materials.get(named as usize))
                            .cloned();
                        // A hidden helper is one by its name or by its own
                        // `Visibility` (portal cards over doorways).
                        let hidden = material.as_deref().is_some_and(|name| {
                            hidden_material(name)
                                || *hidden_file.entry(name.to_string()).or_insert_with(|| {
                                    materials::flags(files, name).is_some_and(|f| f.hidden)
                                })
                        });
                        parts.push(ModelPart {
                            local: part_bounds(mesh, &part.indices),
                            material,
                            hidden,
                        });
                    }
                }
                Arc::new(parts)
            })
            .clone();
        for (index, part) in parts.iter().enumerate() {
            // A hidden helper is counted, so the next part keeps its own
            // index, but drawn nowhere.
            if part.hidden {
                continue;
            }
            // A part hides what stands behind it only when its `.mat` is
            // opaque and not a hologram, read from the file without decoding
            // a texture.
            let holds = part.material.as_deref().is_some_and(|name| {
                *solid.entry(name.to_string()).or_insert_with(|| {
                    materials::surface(files, name).is_some_and(|surface| surface.solid())
                })
            });
            out.push(PlacedPart {
                placement: at,
                index,
                material: part.material.as_deref().map(|m| tinted_material(m, p.tint)),
                bounds: Box3::placed(&part.local, p.position, turn, p.scale),
                occluder: holds.then(|| Occluder::placed(&part.local, p.position, turn, p.scale)),
            });
        }
    }
    out
}

/// Whether a material marks a helper the game never draws. The game's
/// collision proxies and design blockouts name materials such as
/// `util_collision_hidden` and `util_red_hidden`, and their textures are a
/// placeholder that reads "Converting". On the Jedi Knight's ship, two of
/// them covered the bridge's back wall. Their triangles still count for
/// walking, because the collision reads every placed triangle.
pub fn hidden_material(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    let stem = name.rsplit(['/', '\\']).next().unwrap_or(&name);
    let stem = stem.strip_suffix(".mat").unwrap_or(stem);
    stem.ends_with("_hidden")
}

/// The spawners a warzone or arena starts a team at, in the order a
/// Republic player is placed by: the Republic's respawn, the Empire's, then
/// any test seed point. Warzones and arenas have no arrival path; their
/// teams start at these.
pub const TEAM_STARTS: [&str; 3] = ["republic_respawn", "empire_respawn", "seed_point"];

/// Gives an area with no arrival path one at its first team start spawner
/// ([`TEAM_STARTS`]), so a warzone or an arena can be played. Returns the
/// spawner's name when a path was added, and `None` when the area already
/// had an arrival or has no team start.
pub fn add_team_start(area: &mut Area, spawners: &[crate::spawners::Spawner]) -> Option<String> {
    if area.arrival().is_some() {
        return None;
    }
    let start = TEAM_STARTS
        .iter()
        .find_map(|name| spawners.iter().find(|s| s.name.eq_ignore_ascii_case(name)))?;
    area.paths.push(area::Path {
        id: 0,
        name: "arrival".to_string(),
        fqn: String::new(),
        color: [0.0; 4],
        circular: false,
        smooth: false,
        points: vec![area::PathPoint {
            id: 0,
            position: start.position.map(|m| m / GR2_TO_METRES),
            rotation: [0.0; 3],
            properties: String::new(),
        }],
    });
    Some(start.name.clone())
}

/// One taxi terminal spawn point read from an area's `mapnotes.not`.
#[derive(Debug, Clone, PartialEq)]
pub struct TaxiPoint {
    pub name: String,
    /// Position in SWTOR area units (10 m each), the same space as
    /// `area.dat` path points.
    pub position: [f32; 3],
    /// Rotation from the map note, in degrees.
    pub rotation: [f32; 3],
}

/// Vertical lift in SWTOR area units (0.5 m) applied when spawning at a taxi
/// map note so the player capsule starts clear of the taxi pad floor.
const TAXI_SPAWN_LIFT: f32 = 0.05;

/// Reads an area's taxi points from `/resources/world/areas/<id>/mapnotes.not`.
/// Returns an empty list when the area has no map notes or no taxi terminals.
pub fn taxi_points(install: &tor_vfs::Install, area_id: &str) -> Vec<TaxiPoint> {
    let path = format!("{}/mapnotes.not", area_folder(area_id));
    let Some(Ok(bytes)) = install.read(&path) else {
        return Vec::new();
    };
    let Ok(notes) = fmt_swtor::mapnotes::read(&bytes) else {
        return Vec::new();
    };
    taxi_points_from_notes(&notes)
}

/// Extracts sorted, deduplicated taxi points from decoded `mapnotes.not` notes.
pub fn taxi_points_from_notes(notes: &[fmt_swtor::mapnotes::MapNote]) -> Vec<TaxiPoint> {
    let mut points: Vec<TaxiPoint> = Vec::new();
    for note in notes {
        let Some(position) = note.position else {
            continue;
        };
        let Some(fqn) = note.template_fqn.as_deref() else {
            continue;
        };
        let lower = fqn.to_ascii_lowercase();
        if !lower.contains("\\taxi\\") && !lower.contains("/taxi/") {
            continue;
        }
        // Skip duplicate notes sitting on the exact same pad (within 1 metre).
        let duplicate = points.iter().any(|existing| {
            let dx = existing.position[0] - position[0];
            let dy = existing.position[1] - position[1];
            let dz = existing.position[2] - position[2];
            dx * dx + dy * dy + dz * dz < 0.01
        });
        if duplicate {
            continue;
        }
        let name = format_taxi_name(fqn);
        points.push(TaxiPoint {
            name,
            position,
            rotation: note.rotation.unwrap_or([0.0; 3]),
        });
    }
    points.sort_by_key(|a| a.name.to_ascii_lowercase());
    points
}

/// Replaces the area's arrival path with `point`, so lighting, player spawn,
/// foe placement and NPC streaming all start at the chosen taxi pad.
pub fn set_spawn_point(area: &mut Area, point: &TaxiPoint) {
    area.paths
        .retain(|p| !p.name.eq_ignore_ascii_case("arrival"));
    area.paths.insert(
        0,
        area::Path {
            id: 0,
            name: "arrival".to_string(),
            fqn: String::new(),
            color: [0.0; 4],
            circular: false,
            smooth: false,
            points: vec![area::PathPoint {
                id: 0,
                position: [
                    point.position[0],
                    point.position[1] + TAXI_SPAWN_LIFT,
                    point.position[2],
                ],
                rotation: point.rotation.map(f32::to_radians),
                properties: String::new(),
            }],
        },
    );
}

fn format_taxi_name(template_fqn: &str) -> String {
    let file = template_fqn
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(template_fqn);
    let stem = file
        .strip_suffix(".mpn")
        .or_else(|| file.strip_suffix(".MPN"))
        .unwrap_or(file);
    let mut faction: Option<&str> = None;
    let mut words: Vec<String> = Vec::new();
    for raw in stem.split('_') {
        if raw.is_empty() {
            continue;
        }
        let lower = raw.to_ascii_lowercase();
        if lower == "rep" {
            faction = Some("Republic");
            continue;
        }
        if lower == "emp" {
            faction = Some("Empire");
            continue;
        }
        let is_numbered_prefix = |prefix: &str| {
            lower
                .strip_prefix(prefix)
                .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
        };
        if is_numbered_prefix("hub")
            || is_numbered_prefix("poi")
            || lower == "taxi"
            || lower == "mpn"
        {
            continue;
        }
        let mut chars = raw.chars();
        if let Some(first) = chars.next() {
            let mut word = first.to_ascii_uppercase().to_string();
            word.push_str(&chars.as_str().to_ascii_lowercase());
            words.push(word);
        }
    }
    let base = if words.is_empty() {
        stem.to_string()
    } else {
        words.join(" ")
    };
    match faction {
        Some(tag) => format!("{base} ({tag})"),
        None => base,
    }
}

/// Where a warzone's practice foes wait: the seed point nearest the middle
/// of the two teams' respawns, in metres. `None` when the area has no pair
/// of respawns.
pub fn warzone_middle(spawners: &[crate::spawners::Spawner]) -> Option<[f32; 3]> {
    let find = |name: &str| spawners.iter().find(|s| s.name.eq_ignore_ascii_case(name));
    let (a, b) = (find("republic_respawn")?, find("empire_respawn")?);
    let middle: [f32; 3] = std::array::from_fn(|i| (a.position[i] + b.position[i]) / 2.0);
    let distance = |p: [f32; 3]| (0..3).map(|i| (p[i] - middle[i]).powi(2)).sum::<f32>();
    spawners
        .iter()
        .filter(|s| s.name.eq_ignore_ascii_case("seed_point"))
        .map(|s| s.position)
        .min_by(|p, q| distance(*p).total_cmp(&distance(*q)))
        .or(Some(middle))
}

/// Whether an area can replace the practice arena: it needs a readable
/// area and an arrival path with at least one point. Missing area data
/// leaves the practice arena in place.
pub fn area_in_play(area: Option<&Area>) -> bool {
    area.is_some_and(|area| area.arrival().is_some())
}

/// What area play mode reports: the rooms read and the arrival path it
/// chose. Kept separate from the viewer so the choice is testable.
pub fn area_play_report(area: &Area) -> String {
    area_play_report_for_class(area, None)
}

/// Fallback arrival entry loaded from `data/travel/arrivals.txt`.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivalFallback {
    pub area_id: String,
    pub filter: String,
    pub path_or_label: String,
    pub position: Option<[f32; 3]>,
    pub yaw_deg: f32,
}

/// Parses `data/travel/arrivals.txt` rows.
///
/// Format: `area_id\tclass_or_faction\tpath_or_label[\tx\ty\tz[\tyaw_deg]]`
pub fn parse_arrivals_table(text: &str) -> Vec<ArrivalFallback> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
        if cols.len() < 3 || cols[0].is_empty() || cols[2].is_empty() {
            continue;
        }
        let position = if cols.len() >= 6 {
            match (
                cols[3].parse::<f32>(),
                cols[4].parse::<f32>(),
                cols[5].parse::<f32>(),
            ) {
                (Ok(x), Ok(y), Ok(z)) => Some([x, y, z]),
                _ => None,
            }
        } else {
            None
        };
        let yaw_deg = cols
            .get(6)
            .and_then(|v| v.parse::<f32>().ok())
            .unwrap_or(0.0);
        out.push(ArrivalFallback {
            area_id: cols[0].to_string(),
            filter: cols[1].to_ascii_lowercase(),
            path_or_label: cols[2].to_string(),
            position,
            yaw_deg,
        });
    }
    out
}

/// Loads `data/travel/arrivals.txt` once, preferring the workspace file on disk
/// and falling back to the embedded copy.
pub fn load_arrivals_table() -> &'static [ArrivalFallback] {
    static TABLE: std::sync::OnceLock<Vec<ArrivalFallback>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let text = std::fs::read_to_string("data/travel/arrivals.txt")
            .unwrap_or_else(|_| include_str!("../../../data/travel/arrivals.txt").to_string());
        parse_arrivals_table(&text)
    })
}

/// Returns `"republic"` or `"empire"` for any of the eight player classes
/// (supporting both canonical names and folder aliases).
pub fn class_faction(class: &str) -> Option<&'static str> {
    match class.trim().to_ascii_lowercase().replace(' ', "_").as_str() {
        "jedi_knight" | "jedi_consular" | "jedi_wizard" | "trooper" | "smuggler" => {
            Some("republic")
        }
        "sith_warrior" | "sith_inquisitor" | "sith_sorcerer" | "bounty_hunter"
        | "imperial_agent" | "agent" | "spy" => Some("empire"),
        _ => None,
    }
}

/// Arrival path suffix aliases for each of the eight player classes.
pub fn class_arrival_aliases(class: &str) -> Vec<String> {
    let normalized = class.trim().to_ascii_lowercase().replace(' ', "_");
    if normalized.is_empty() {
        return Vec::new();
    }
    let mut out = vec![normalized.clone()];
    match normalized.as_str() {
        "jedi_consular" => out.push("jedi_wizard".into()),
        "jedi_wizard" => out.push("jedi_consular".into()),
        "sith_inquisitor" => out.push("sith_sorcerer".into()),
        "sith_sorcerer" => out.push("sith_inquisitor".into()),
        "imperial_agent" => {
            out.push("agent".into());
            out.push("spy".into());
        }
        "agent" => {
            out.push("imperial_agent".into());
            out.push("spy".into());
        }
        "spy" => {
            out.push("imperial_agent".into());
            out.push("agent".into());
        }
        _ => {}
    }
    out
}

fn match_arrival_suffix<'a>(area: &'a Area, aliases: &[String]) -> Option<&'a area::Path> {
    if aliases.is_empty() {
        return None;
    }
    area.paths.iter().find(|p| {
        if p.points.is_empty() {
            return false;
        }
        let lower = p.name.to_ascii_lowercase();
        let Some(suffix) = lower.strip_prefix("arrival_") else {
            return false;
        };
        aliases
            .iter()
            .any(|alias| suffix == *alias || suffix.starts_with(&format!("{alias}_")))
    })
}

fn faction_arrival_aliases(faction: &str) -> Vec<String> {
    match faction {
        "republic" => vec!["republic".into(), "rep".into()],
        "empire" => vec!["empire".into(), "imperial".into(), "emp".into()],
        _ => Vec::new(),
    }
}

/// Resolves the arrival path on `area` using class- and faction-aware matching:
/// `arrival_<class>`, then `arrival_republic` / `arrival_empire`, then exact
/// `arrival`, and finally the first `arrival_*` path.
pub fn resolve_arrival_path<'a>(area: &'a Area, class: Option<&str>) -> Option<&'a area::Path> {
    if let Some(c) = class {
        let class_aliases = class_arrival_aliases(c);
        if let Some(found) = match_arrival_suffix(area, &class_aliases) {
            return Some(found);
        }
        if let Some(faction) = class_faction(c) {
            let faction_aliases = faction_arrival_aliases(faction);
            if let Some(found) = match_arrival_suffix(area, &faction_aliases) {
                return Some(found);
            }
        }
    }
    area.paths
        .iter()
        .find(|p| !p.points.is_empty() && p.name.eq_ignore_ascii_case("arrival"))
        .or_else(|| area.arrival())
}

fn path_to_taxi_point(path: &area::Path) -> Option<TaxiPoint> {
    let first = path.points.first()?;
    Some(TaxiPoint {
        name: path.name.clone(),
        position: first.position,
        rotation: first.rotation.map(f32::to_degrees),
    })
}

fn settle_with_collision(
    mut point: TaxiPoint,
    collision: Option<&crate::collision::Collision>,
    body: Option<&crate::collision::Body>,
) -> TaxiPoint {
    if let Some(col) = collision {
        let default_body = crate::collision::Body::default();
        let b = body.unwrap_or(&default_body);
        let pos = fmt_swtor::math::V3::new(point.position[0], point.position[1], point.position[2]);
        let settled = col.spawn_feet(b, pos);
        point.position = [settled.x, settled.y, settled.z];
    }
    point
}

/// Resolves an area's arrival point for `class`, checking:
/// 1. `arrival_<class>`
/// 2. `arrival_republic` / `arrival_empire`
/// 3. exact `arrival`
/// 4. `data/travel/arrivals.txt` (`table`)
/// 5. first `arrival_*` path in `area.dat`
///
/// and settling the position onto the floor via `Collision::spawn_feet` when
/// `collision` is provided.
pub fn resolve_arrival_point_with_table(
    area: &Area,
    area_id: &str,
    class: Option<&str>,
    table: &[ArrivalFallback],
    collision: Option<&crate::collision::Collision>,
    body: Option<&crate::collision::Body>,
) -> Option<TaxiPoint> {
    let primary = if let Some(c) = class {
        let class_aliases = class_arrival_aliases(c);
        match_arrival_suffix(area, &class_aliases)
            .or_else(|| {
                class_faction(c)
                    .and_then(|f| match_arrival_suffix(area, &faction_arrival_aliases(f)))
            })
            .or_else(|| {
                area.paths
                    .iter()
                    .find(|p| !p.points.is_empty() && p.name.eq_ignore_ascii_case("arrival"))
            })
    } else {
        area.paths
            .iter()
            .find(|p| !p.points.is_empty() && p.name.eq_ignore_ascii_case("arrival"))
    };

    if let Some(pt) = primary.and_then(path_to_taxi_point) {
        return Some(settle_with_collision(pt, collision, body));
    }

    // Check `data/travel/arrivals.txt` before falling back to an unrelated
    // first `arrival_*` path.
    let aliases = class.map(class_arrival_aliases).unwrap_or_default();
    let faction = class.and_then(class_faction);
    let find_entry = |filter_match: &dyn Fn(&str) -> bool| {
        table
            .iter()
            .find(|e| e.area_id == area_id && filter_match(&e.filter))
    };
    let entry = find_entry(&|f| aliases.iter().any(|a| a == f))
        .or_else(|| faction.and_then(|fac| find_entry(&|f| f == fac)))
        .or_else(|| find_entry(&|f| f == "*"));
    if let Some(entry) = entry {
        if let Some(path) = area
            .paths
            .iter()
            .find(|p| !p.points.is_empty() && p.name.eq_ignore_ascii_case(&entry.path_or_label))
            && let Some(pt) = path_to_taxi_point(path)
        {
            return Some(settle_with_collision(pt, collision, body));
        }
        if let Some(pos) = entry.position {
            let pt = TaxiPoint {
                name: entry.path_or_label.clone(),
                position: pos,
                rotation: [0.0, entry.yaw_deg, 0.0],
            };
            return Some(settle_with_collision(pt, collision, body));
        }
    }

    if let Some(pt) = area.arrival().and_then(path_to_taxi_point) {
        return Some(settle_with_collision(pt, collision, body));
    }

    collision.map(|col| {
        let default_body = crate::collision::Body::default();
        let b = body.unwrap_or(&default_body);
        let settled = col.spawn_feet(b, fmt_swtor::math::V3::ZERO);
        TaxiPoint {
            name: "spawn_feet".to_string(),
            position: [settled.x, settled.y, settled.z],
            rotation: [0.0; 3],
        }
    })
}

/// Convenience wrapper over [`resolve_arrival_point_with_table`] using
/// `data/travel/arrivals.txt`.
pub fn resolve_arrival_point(
    area: &Area,
    area_id: &str,
    class: Option<&str>,
    collision: Option<&crate::collision::Collision>,
) -> Option<TaxiPoint> {
    resolve_arrival_point_with_table(area, area_id, class, load_arrivals_table(), collision, None)
}

/// Same as [`area_play_report`], preferring a class-specific or faction-specific
/// arrival path (such as `Arrival_Bounty_Hunter` or `Arrival_Republic`) when
/// `class` is provided.
pub fn area_play_report_for_class(area: &Area, class: Option<&str>) -> String {
    let rooms = area.rooms.join(", ");
    let arrival = resolve_arrival_path(area, class);
    match arrival.and_then(|p| p.points.first().map(|point| (p, point))) {
        Some((path, point)) => {
            let [x, y, z] = point.position;
            format!(
                "area {}: {} rooms [{}]; spawn {} at ({x:.1}, {y:.1}, {z:.1}) heading {:.1} deg",
                area.name,
                area.rooms.len(),
                rooms,
                path.name,
                point.rotation[1].to_degrees()
            )
        }
        None => format!(
            "area {}: {} rooms [{}]; no arrival path",
            area.name,
            area.rooms.len(),
            rooms
        ),
    }
}

/// The area id an install path names, if it is one: an area is exactly
/// `/resources/world/areas/<id>/area.dat`, and nothing deeper is an area of
/// its own. Paths are matched folded to lower case, as the install hashes
/// them, so a dictionary's capitals do not hide an area.
pub fn area_id(path: &str) -> Option<String> {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let rest = lower.strip_prefix("/resources/world/areas/")?;
    let (id, tail) = rest.split_once('/')?;
    if id.is_empty() || tail != "area.dat" {
        return None;
    }
    Some(id.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn helper_materials_are_not_drawn() {
        assert!(hidden_material("util_collision_hidden"));
        assert!(hidden_material("util_red_hidden"));
        assert!(hidden_material(
            "/art/shaders/materials/util_red_hidden.mat"
        ));
        assert!(!hidden_material("spc_ps_jedi_int_floor_a01"));
        assert!(!hidden_material("hidden_room_wall"));
    }

    use super::*;

    /// An install made of the files a test writes.
    struct Map(HashMap<String, Vec<u8>>);

    impl Map {
        fn new() -> Self {
            Map(Default::default())
        }

        fn file(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
            self.0.insert(path.to_string(), bytes.into());
            self
        }
    }

    impl Files for Map {
        fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
            self.0.get(path).map(|bytes| Ok(bytes.clone()))
        }
    }

    /// A model of one quad, split into one part naming `material`.
    fn quad_model(material: &str) -> gr2::Model {
        use fmt_swtor::gr2::{Mesh as GMesh, Piece, Vertex};
        let v = |x: f32, y: f32| Vertex {
            position: [x, y, 0.0],
            normal: [0.0, 0.0, 1.0],
            ..Default::default()
        };
        gr2::Model {
            kind: gr2::Kind::Model,
            bounds: Default::default(),
            meshes: vec![GMesh {
                name: "prop".into(),
                vertex_size: 24,
                vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)],
                indices: vec![0, 1, 2, 0, 2, 3],
                pieces: vec![Piece {
                    first_face: 0,
                    faces: 2,
                    material: Some(0),
                    bounds: Default::default(),
                }],
                bones: vec![],
            }],
            materials: vec![material.to_string()],
            skeleton: vec![],
            attachments: vec![],
        }
    }

    /// A `.mat` drawn with `alpha`.
    fn mat(alpha: &str) -> String {
        format!("<Material><Derived>Uber</Derived><AlphaMode>{alpha}</AlphaMode></Material>")
    }

    fn placed_model(model: gr2::Model) -> Placed {
        Placed {
            room: "main".into(),
            path: r"\art\prop.gr2".into(),
            position: [0.0; 3],
            scale: [1.0; 3],
            rotation: [0.0; 3],
            model: Arc::new(model),
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
        }
    }

    #[test]
    fn a_placed_colour_rides_on_the_material_name() {
        let name = tinted_material("standard_light_fog_box_suv", Some([0.5, 0.25, 1.0, 1.0]));
        assert_eq!(
            split_tint(&name),
            ("standard_light_fog_box_suv", Some([0.5, 0.25, 1.0, 1.0]))
        );
        assert_eq!(split_tint("plain"), ("plain", None));
    }

    #[test]
    fn a_placements_casting_style_decides_its_shadow() {
        let casts = |props: Vec<(u32, area::Prop)>| {
            let inst = area::Instance {
                id: 1,
                asset: 2,
                props,
            };
            (
                casts_with_style(&inst, SUN_SHADOW_STYLE),
                casts_with_style(&inst, LAMP_SHADOW_STYLE),
            )
        };
        assert_eq!(casts(vec![]), (true, true), "no style is style 1");
        for (style, wanted) in [(0, true), (1, true), (2, true), (3, false), (4, false)] {
            let sun = casts(vec![(SUN_SHADOW_STYLE, area::Prop::Int(style))]);
            assert_eq!(sun, (wanted, true), "sun style {style}");
            let lamp = casts(vec![(LAMP_SHADOW_STYLE, area::Prop::Group(style as u32))]);
            assert_eq!(lamp, (true, wanted), "lamp style {style}");
        }
    }

    #[test]
    fn a_placements_parts_carry_their_boxes_and_solids() {
        let files = Map::new().file("resources/art/solid.mat", mat("None"));
        let placed = vec![placed_model(quad_model(r"\art\solid"))];
        let parts = placed_parts(&files, &placed);
        assert_eq!(parts.len(), 1);
        assert_eq!((parts[0].placement, parts[0].index), (0, 0));
        assert_eq!(parts[0].bounds.min, [0.0, 0.0, 0.0]);
        assert_eq!(parts[0].bounds.max, [10.0, 10.0, 0.0], "a unit is 10 m");
        assert!(parts[0].occluder.is_some(), "an opaque material hides");
        assert_eq!(parts[0].material.as_deref(), Some(r"\art\solid"));
    }

    #[test]
    fn a_glass_or_missing_material_hides_nothing() {
        let files = Map::new().file("resources/art/glass.mat", mat("Blend"));
        let placed = vec![
            placed_model(quad_model(r"\art\glass")),
            placed_model(quad_model(r"\art\gone")),
        ];
        let parts = placed_parts(&files, &placed);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].placement, 0);
        assert_eq!(parts[1].placement, 1);
        assert!(
            parts[0].occluder.is_none(),
            "a blended material shows through"
        );
        assert!(parts[1].occluder.is_none(), "a missing one hides nothing");
        assert!(
            parts.iter().all(|p| !p.bounds.is_empty()),
            "a part still has a box"
        );
    }

    #[test]
    fn a_missing_area_or_arrival_keeps_the_practice_arena() {
        let mut area = Area {
            rooms: vec!["cockpit".into()],
            assets: vec![],
            paths: vec![],
            name: "ship".into(),
            id: 5,
        };
        assert!(!area_in_play(None));
        assert!(!area_in_play(Some(&area)), "no arrival path");
        area.paths.push(fmt_swtor::area::Path {
            id: 1,
            name: "Arrival_Jedi_Knight".into(),
            fqn: String::new(),
            color: [1.0; 4],
            circular: false,
            smooth: false,
            points: vec![fmt_swtor::area::PathPoint {
                id: 2,
                position: [0.0; 3],
                rotation: [0.0; 3],
                properties: String::new(),
            }],
        });
        assert!(area_in_play(Some(&area)));
    }

    #[test]
    fn area_report_names_the_spawn_and_every_room() {
        use fmt_swtor::area::{Path, PathPoint};
        let area = Area {
            rooms: vec!["cockpit".into(), "commons".into()],
            assets: vec![],
            paths: vec![Path {
                id: 1,
                name: "Arrival_Jedi_Knight".into(),
                fqn: String::new(),
                color: [1.0; 4],
                circular: false,
                smooth: false,
                points: vec![PathPoint {
                    id: 2,
                    position: [12.0, 1.5, -3.0],
                    rotation: [0.0, std::f32::consts::FRAC_PI_2, 0.0],
                    properties: String::new(),
                }],
            }],
            name: "ship".into(),
            id: 5,
        };
        let report = area_play_report(&area);
        assert!(report.contains("Arrival_Jedi_Knight"), "{report}");
        assert!(report.contains("cockpit, commons"), "{report}");
        assert!(report.contains("12.0, 1.5, -3.0"), "{report}");
        assert!(report.contains("90.0 deg"), "{report}");
    }

    #[test]
    fn an_area_is_the_dat_one_level_below_its_folder() {
        assert_eq!(
            area_id("/resources/world/areas/a010/area.dat").as_deref(),
            Some("a010")
        );
        // A dictionary's backslashes and capitals name the same area.
        assert_eq!(
            area_id(r"\resources\world\areas\A010\area.dat").as_deref(),
            Some("a010")
        );
        // A room is not an area, and neither is anything deeper.
        assert_eq!(area_id("/resources/world/areas/a010/a010.dat"), None);
        assert_eq!(area_id("/resources/world/areas/a010/sub/area.dat"), None);
        assert_eq!(area_id("/resources/world/areas/area.dat"), None);
        assert_eq!(area_id("/resources/art/a010/area.dat"), None);
    }

    #[test]
    fn extracts_and_formats_taxi_points_from_map_notes() {
        use fmt_swtor::mapnotes::MapNote;
        let notes = vec![
            MapNote {
                id: 1,
                position: Some([-13.47, -7.97, -45.14]),
                rotation: Some([0.0, 90.0, 0.0]),
                template_fqn: Some(r"\server\mpn\location\tython\taxi\jeditemple.mpn".into()),
                ..Default::default()
            },
            MapNote {
                id: 2,
                position: Some([17.53, -0.79, -29.45]),
                template_fqn: Some(
                    r"\server\mpn\location\tython\taxi\poi05_kalikori_village.mpn".into(),
                ),
                ..Default::default()
            },
            MapNote {
                id: 3,
                position: Some([189.67, 44.78, -327.19]),
                template_fqn: Some(
                    r"\server\mpn\location\tatooine\taxi\hub1_rep_poi16_anchorhead.mpn".into(),
                ),
                ..Default::default()
            },
            MapNote {
                id: 4,
                position: Some([-53.55, -7.71, -125.90]),
                template_fqn: Some(
                    r"\server\mpn\location\tython\class\jedi_knight\taxi_breadcrumb.mpn".into(),
                ),
                ..Default::default()
            },
        ];
        let taxis = taxi_points_from_notes(&notes);
        assert_eq!(taxis.len(), 3);
        assert_eq!(taxis[0].name, "Anchorhead (Republic)");
        assert_eq!(taxis[1].name, "Jeditemple");
        assert_eq!(taxis[2].name, "Kalikori Village");

        let mut area = Area {
            rooms: vec!["academy_main".into()],
            assets: vec![],
            paths: vec![],
            name: "tython".into(),
            id: 1,
        };
        set_spawn_point(&mut area, &taxis[1]);
        let arrival = area.arrival().expect("arrival set");
        assert_eq!(arrival.points.len(), 1);
        assert!((arrival.points[0].position[1] - (-7.97 + TAXI_SPAWN_LIFT)).abs() < 1e-4);
    }

    fn test_path(name: &str, pos: [f32; 3]) -> area::Path {
        area::Path {
            id: 1,
            name: name.to_string(),
            fqn: String::new(),
            color: [1.0; 4],
            circular: false,
            smooth: false,
            points: vec![area::PathPoint {
                id: 1,
                position: pos,
                rotation: [0.0; 3],
                properties: String::new(),
            }],
        }
    }

    #[test]
    fn resolves_class_specific_arrival_across_all_eight_classes() {
        let classes = [
            ("jedi_knight", "Arrival_Jedi_Knight"),
            ("jedi_consular", "Arrival_Jedi_Wizard"),
            ("trooper", "Arrival_Trooper"),
            ("smuggler", "Arrival_Smuggler"),
            ("sith_warrior", "Arrival_Sith_Warrior"),
            ("sith_inquisitor", "Arrival_Sith_Sorcerer"),
            ("bounty_hunter", "Arrival_Bounty_Hunter"),
            ("imperial_agent", "Arrival_Spy"),
        ];
        let area = Area {
            rooms: vec!["hangar".into()],
            assets: vec![],
            paths: classes
                .iter()
                .enumerate()
                .map(|(i, (_, path_name))| test_path(path_name, [i as f32, 0.0, 0.0]))
                .collect(),
            name: "spaceport".into(),
            id: 100,
        };
        for (class, expected_path) in classes {
            let resolved = resolve_arrival_path(&area, Some(class)).expect("class arrival");
            assert_eq!(resolved.name, expected_path, "class {class}");
        }
        // Folder aliases also resolve to their class paths.
        assert_eq!(
            resolve_arrival_path(&area, Some("jedi_wizard"))
                .unwrap()
                .name,
            "Arrival_Jedi_Wizard"
        );
        assert_eq!(
            resolve_arrival_path(&area, Some("sith_sorcerer"))
                .unwrap()
                .name,
            "Arrival_Sith_Sorcerer"
        );
        assert_eq!(
            resolve_arrival_path(&area, Some("spy")).unwrap().name,
            "Arrival_Spy"
        );
    }

    #[test]
    fn resolves_faction_and_arrivals_table_and_spawn_feet_fallbacks() {
        let faction_area = Area {
            rooms: vec!["dock".into()],
            assets: vec![],
            paths: vec![
                test_path("Arrival_Empire", [10.0, 0.0, 0.0]),
                test_path("Arrival_Republic", [20.0, 0.0, 0.0]),
                test_path("arrival", [0.0, 0.0, 0.0]),
            ],
            name: "shared_station".into(),
            id: 200,
        };
        assert_eq!(
            resolve_arrival_path(&faction_area, Some("trooper"))
                .unwrap()
                .name,
            "Arrival_Republic"
        );
        assert_eq!(
            resolve_arrival_path(&faction_area, Some("bounty_hunter"))
                .unwrap()
                .name,
            "Arrival_Empire"
        );
        assert_eq!(
            resolve_arrival_path(&faction_area, None).unwrap().name,
            "arrival"
        );

        let table = parse_arrivals_table(
            "# comment\n4611686019047870293\trepublic\tSenate Plaza\t12.5\t3.0\t-4.5\t90.0\n",
        );
        let empty_area = Area {
            rooms: vec!["main".into()],
            assets: vec![],
            paths: vec![],
            name: "coruscant".into(),
            id: 300,
        };
        let from_table = resolve_arrival_point_with_table(
            &empty_area,
            "4611686019047870293",
            Some("smuggler"),
            &table,
            None,
            None,
        )
        .expect("table fallback");
        assert_eq!(from_table.name, "Senate Plaza");
        assert_eq!(from_table.position, [12.5, 3.0, -4.5]);
        assert_eq!(from_table.rotation, [0.0, 90.0, 0.0]);

        // Collision::spawn_feet lifts an underground arrival point onto the floor.
        let floor = crate::collision::Collision::from_triangles(vec![
            crate::collision::Triangle::new(
                fmt_swtor::math::V3::new(-5.0, 2.0, -5.0),
                fmt_swtor::math::V3::new(5.0, 2.0, -5.0),
                fmt_swtor::math::V3::new(5.0, 2.0, 5.0),
            ),
            crate::collision::Triangle::new(
                fmt_swtor::math::V3::new(-5.0, 2.0, -5.0),
                fmt_swtor::math::V3::new(5.0, 2.0, 5.0),
                fmt_swtor::math::V3::new(-5.0, 2.0, 5.0),
            ),
        ]);
        let under_floor_area = Area {
            rooms: vec!["main".into()],
            assets: vec![],
            paths: vec![test_path("arrival", [0.0, -2.0, 0.0])],
            name: "test_floor".into(),
            id: 400,
        };
        let settled = resolve_arrival_point_with_table(
            &under_floor_area,
            "400",
            Some("jedi_knight"),
            &[],
            Some(&floor),
            None,
        )
        .expect("settled arrival");
        assert!((settled.position[1] - 2.0).abs() < 0.25, "{settled:?}");
    }
}
