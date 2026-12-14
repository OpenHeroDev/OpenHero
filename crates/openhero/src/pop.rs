//! Viewer orchestration for the optional simulated population (`sim_pop`) system.
//!
//! Spawns wandering simulated civilian crowd NPCs on configured hub areas
//! (currently Imperial Fleet and Republic Fleet) using randomized SWTOR
//! character-creator heads/species and localized outfit pools, sharing
//! `OutfitMeshCache`, `look_library`, and `AnimationSet` caches with `PendingAreaNpcs`.
//! Has zero runtime cost when `sim_pop` is `Off`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use fmt_swtor::gom::known::PathTraversalStyle;
use swtor_world::creator::{BODY_TYPES, Catalog, Creator, Outfit, SPECIES};
use swtor_world::patrols::PatrolWaypoint;
use swtor_world::pop::{
    AreaPopDef, PoolDef, ZoneArchetype, ZoneDef, ZoneTraversal, budget_for_density,
    distribute_zone_budgets, find_area, find_pool, load_areas, load_pools,
};
use viewer::{Game, Walk, area_to_bevy, bevy_to_area};
use viewer_bodies::{
    AnimationSet, AreaLook, AreaNpc, NpcLocomotion, attach_outfit, cached_body_set,
    cached_clip_names, decode_look_materials, outfit_assets_cached, prepare_look_skins,
};
use viewer_lighting::{AreaLighting, resolve_npc_room_handle};

use crate::area_stream::{AreaChoice, NpcPatrol, PendingAreaNpcs};

/// Maximum number of concurrent worker tasks generating crowd NPC looks.
const MAX_IN_FLIGHT_LOOKS: usize = 2;
/// Number of distinct randomized character looks built per pool tag.
/// Reusing 8 templates across the crowd keeps extra VRAM bounded while
/// `OutfitMeshCache` and `look_library` deduplicate meshes and textures.
const LOOK_POOL_SIZE: usize = 8;
/// Zones with at least one anchor within this distance (metres) of the player are active.
const ACTIVE_ZONE_RADIUS_SQ: f32 = 95.0 * 95.0;
/// Crowd NPCs farther than this distance (metres) from the player are recycled.
const DESPAWN_RADIUS_SQ: f32 = 125.0 * 125.0;

/// Marker component for every simulated population NPC entity.
#[derive(Component)]
pub(crate) struct SimPopNpc {
    #[allow(dead_code)]
    pub(crate) archetype: sim::PopArchetype,
    pub(crate) zone_index: usize,
    pub(crate) slot: usize,
}

/// Resolved creator catalog, localized outfit pools, and pre-randomized look templates,
/// cached across area switches.
#[derive(Resource, Default)]
pub(crate) struct SimPopCatalogCache {
    task: Option<Task<Result<Arc<PopCatalogData>, String>>>,
    ready: Option<Arc<PopCatalogData>>,
    failed: bool,
}

struct PopCatalogData {
    pools: Vec<PoolDef>,
    areas: Vec<AreaPopDef>,
    templates_by_pool: HashMap<String, Vec<AreaLook>>,
}

/// Per-area simulated population state, reset on area switch in `area_switch::unload_area`.
#[derive(Resource, Default)]
pub(crate) struct SimPopArea {
    area_id: String,
    rng: u64,
    absorbed_templates: HashSet<(String, usize)>,
    pending_slots: HashSet<(usize, usize)>,
    pending: Vec<Task<Option<BuiltPopNpc>>>,
}

struct BuiltPopNpc {
    zone_index: usize,
    slot: usize,
    template_key: (String, usize),
    archetype: sim::PopArchetype,
    look: AreaLook,
    libraries: Vec<(swtor_world::materials::Library, usize)>,
    skins: Vec<viewer::materials::PreparedSkin>,
    images: Vec<((usize, bool), Image)>,
    body: Option<(String, Result<Arc<AnimationSet>, String>, Arc<String>)>,
    spawn_pos: [f32; 3],
    waypoints: Vec<PatrolWaypoint>,
    style: PathTraversalStyle,
    speed_mps: f32,
    start_index: usize,
    initial_dir: i8,
    rng_seed: u32,
}

#[derive(SystemParam)]
pub(crate) struct PopWorld<'w, 's> {
    commands: Commands<'w, 's>,
    game: ResMut<'w, Game>,
    area_choice: Option<Res<'w, AreaChoice>>,
    pending_npcs: Option<ResMut<'w, PendingAreaNpcs>>,
    walk: Option<Res<'w, Walk>>,
    area_lighting: Option<Res<'w, AreaLighting>>,
    room_ramps: Option<Res<'w, viewer::uber::SwtorRoomRamps>>,
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    images: ResMut<'w, Assets<Image>>,
}

fn next_rand(state: &mut u64) -> u64 {
    let mut x = *state | 1;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_f491_4f6c_dd1d)
}

fn rand_f32(state: &mut u64) -> f32 {
    ((next_rand(state) >> 40) as f32) / ((1u32 << 24) as f32)
}

fn build_look_templates(
    install: &tor_vfs::Install,
    proto_catalog: &viewer::talk::PrototypeCatalog,
    catalog: &Catalog,
    pool: &PoolDef,
    outfits: &[Outfit],
) -> Vec<AreaLook> {
    if outfits.is_empty() {
        return Vec::new();
    }
    let mut rng = 0x9e37_79b9_7f4a_7c15u64 ^ (pool.tag.len() as u64);
    let mut templates = Vec::with_capacity(LOOK_POOL_SIZE);
    for i in 0..LOOK_POOL_SIZE {
        let mut creator = Creator::new(catalog.clone(), outfits.to_vec());
        if !pool.body_types.is_empty() {
            let code = &pool.body_types[i % pool.body_types.len()];
            if let Some(body_idx) = BODY_TYPES.iter().position(|b| b.code == code) {
                creator.set_body(body_idx);
            }
        }
        if !pool.species.is_empty() {
            let wanted = &pool.species[i % pool.species.len()];
            if let Some(spec_idx) = SPECIES
                .iter()
                .position(|s| s.label.eq_ignore_ascii_case(wanted))
            {
                creator.set_species(spec_idx);
            }
        }
        creator.reseed(next_rand(&mut rng));
        creator.randomise();
        creator.outfit = i % outfits.len();

        let record = creator.record();
        let Ok(appearance) = record.appearance() else {
            continue;
        };
        let outfit = viewer::appearance::outfit_for_appearance(install, &appearance);
        if outfit.parts.is_empty() {
            continue;
        }
        templates.push(AreaLook {
            skin: viewer::appearance::skin_colour(install, &appearance),
            skin_palette: viewer::appearance::skin_palette_with_catalog(
                install,
                proto_catalog,
                &appearance,
            ),
            dyes: viewer::appearance::look_dyes_with_catalog(
                install,
                proto_catalog,
                &appearance,
            ),
            face: viewer::appearance::face_layers(install, &appearance),
            weapon_materials: vec![],
            weapons: Default::default(),
            outfit,
            prefetched_models: Default::default(),
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        });
    }
    templates
}

fn load_catalog_data(
    install: Arc<tor_vfs::Install>,
    proto_catalog: Arc<viewer::talk::PrototypeCatalog>,
) -> Result<Arc<PopCatalogData>, String> {
    let (catalog, _problems) = Catalog::read(&install);
    let pools = load_pools()?;
    let areas = load_areas()?;
    let mut templates_by_pool: HashMap<String, Vec<AreaLook>> = HashMap::new();
    for pool in &pools {
        let mut outfits = Vec::new();
        for rec in &pool.outfits {
            if let Ok(app) = viewer::appearance::appearance_for_record(&install, &proto_catalog, rec)
            {
                let outfit = Outfit::from_appearance(rec, &app.slots);
                if !outfit.male.is_empty() {
                    outfits.push(outfit);
                }
            }
        }
        let templates = build_look_templates(&install, &proto_catalog, &catalog, pool, &outfits);
        templates_by_pool.insert(pool.tag.clone(), templates);
    }
    Ok(Arc::new(PopCatalogData {
        pools,
        areas,
        templates_by_pool,
    }))
}

#[allow(clippy::too_many_arguments)]
fn build_pop_npc_worker(
    install: Arc<tor_vfs::Install>,
    data: Arc<PopCatalogData>,
    pool_tag: String,
    zone: ZoneDef,
    zone_index: usize,
    slot: usize,
    zone_target: usize,
    seed: u64,
    need_decode: bool,
    known_bodies: HashSet<String>,
    shared_clip_names: Option<Arc<String>>,
) -> Option<BuiltPopNpc> {
    let mut rng = seed | 1;
    let templates = data.templates_by_pool.get(&pool_tag)?;
    if templates.is_empty() || zone.anchors.is_empty() {
        return None;
    }

    let template_idx = (zone_index * 7 + slot) % templates.len();
    let look = templates[template_idx].clone();

    let (libraries, skins, images) = if need_decode {
        let jobs = look.material_jobs();
        let libs = decode_look_materials(&install, &jobs);
        let skins = prepare_look_skins(&install, &look);
        let maps: Vec<_> = libs.iter().flat_map(|(lib, _)| lib.maps()).collect();
        let images = viewer::materials::prebuild_images(&maps);
        (libs, skins, images)
    } else {
        (Vec::new(), Vec::new(), Vec::new())
    };

    let body = (!known_bodies.contains(&look.outfit.body_type)).then(|| {
        let names =
            shared_clip_names.unwrap_or_else(|| Arc::new(cached_clip_names(&install).to_string()));
        let set = cached_body_set(&install, &look.outfit.body_type);
        (look.outfit.body_type.clone(), set, names)
    });

    let pause_span = (zone.pause_max_secs - zone.pause_min_secs).max(0.0);
    let mut anchors = zone.anchors.clone();
    if zone.traversal == ZoneTraversal::Circuit && slot % 2 == 1 {
        anchors.reverse();
    }
    let start_index = (slot * anchors.len()) / zone_target.max(1);
    let spawn_pos = anchors[start_index];

    let waypoints: Vec<PatrolWaypoint> = anchors
        .iter()
        .map(|&pos| {
            let pause_secs = zone.pause_min_secs + rand_f32(&mut rng) * pause_span;
            PatrolWaypoint {
                position: pos,
                rotation: [0.0, 0.0, 0.0],
                pause_secs,
            }
        })
        .collect();

    let style = match zone.traversal {
        ZoneTraversal::Random => PathTraversalStyle::Random,
        ZoneTraversal::Circuit => PathTraversalStyle::Circuit,
        ZoneTraversal::Patrol => PathTraversalStyle::Patrol,
    };
    let initial_dir = if zone.traversal == ZoneTraversal::Patrol && slot % 2 == 1 {
        -1
    } else {
        1
    };
    let speed_mps = (zone.speed_mps + (rand_f32(&mut rng) - 0.5) * 0.25).clamp(1.3, 2.2);
    let archetype = match zone.archetype {
        ZoneArchetype::Crowd => sim::PopArchetype::Crowd,
        ZoneArchetype::CombatSquad => sim::PopArchetype::CombatSquad,
        ZoneArchetype::Quester => sim::PopArchetype::Quester,
        ZoneArchetype::PvpStandin => sim::PopArchetype::PvpStandin,
    };

    Some(BuiltPopNpc {
        zone_index,
        slot,
        template_key: (pool_tag, template_idx),
        archetype,
        look,
        libraries,
        skins,
        images,
        body,
        spawn_pos,
        waypoints,
        style,
        speed_mps,
        start_index,
        initial_dir,
        rng_seed: (next_rand(&mut rng) as u32) | 1,
    })
}

fn spawn_built_npc(built: BuiltPopNpc, world: &mut PopWorld, pop_area: &mut SimPopArea) {
    let Some(pending) = world.pending_npcs.as_deref_mut() else {
        return;
    };
    let Some(walk) = world.walk.as_deref() else {
        return;
    };

    let BuiltPopNpc {
        zone_index,
        slot,
        template_key,
        archetype,
        look,
        libraries,
        skins,
        images,
        body,
        spawn_pos,
        waypoints,
        style,
        speed_mps,
        start_index,
        initial_dir,
        rng_seed,
    } = built;

    if !libraries.is_empty() || !images.is_empty() || !skins.is_empty() {
        let libraries: Vec<_> = libraries.into_iter().map(|(lib, _)| lib).collect();
        pending.look_library.absorb_with_images(libraries, images);
        pending.look_library.add_prepared(skins);
        pop_area.absorbed_templates.insert(template_key);
    }
    if let Some((body_type, set_res, names)) = body {
        if pending.clip_names.is_none() {
            pending.clip_names = Some((*names).clone());
            pending.shared_clip_names = Some(names);
        }
        if let Ok(set) = set_res {
            pending.sets.entry(body_type).or_insert(Some(set));
        }
    }

    let Some(set) = viewer_bodies::body_set(
        &pending.install,
        &mut world.game,
        &mut pending.sets,
        &mut pending.clip_names,
        &look.outfit.body_type,
    ) else {
        return;
    };

    let mut assets = outfit_assets_cached(
        &pending.install,
        &look.outfit,
        &set,
        look.skin,
        look.skin_palette,
        &look.dyes,
        &look.face,
        &mut pending.look_library,
        &mut pending.mesh_cache,
        &mut world.meshes,
        &mut world.materials,
        &mut world.images,
    );
    if assets.parts.is_empty() {
        return;
    }
    // OPT-33: disable cloth simulation on Type 1 crowd NPCs while keeping
    // `cloth_inverse_binds` intact so skinned vertex joint indices stay valid.
    if archetype == sim::PopArchetype::Crowd {
        assets.cloth.clear();
    }

    // Ground the spawn position on the area's collision geometry.
    let mut motion = viewer::collision::Motion {
        feet: bevy_to_area(Vec3::new(spawn_pos[0], spawn_pos[1] + 0.3, spawn_pos[2])),
        grounded: false,
        ..Default::default()
    };
    for _ in 0..20 {
        walk.collision
            .step(&walk.body, &mut motion, bevy_to_area(Vec3::ZERO), 1.0 / 60.0);
    }
    let grounded_pos = area_to_bevy(motion.feet);

    let next_idx = if initial_dir >= 0 {
        (start_index + 1) % waypoints.len().max(1)
    } else {
        start_index.saturating_sub(1)
    };
    let next_wp = Vec3::from(waypoints[next_idx].position);
    let forward = Vec3::new(
        next_wp.x - grounded_pos.x,
        0.0,
        next_wp.z - grounded_pos.z,
    );
    let yaw = if forward.length_squared() > 1e-4 {
        forward.x.atan2(forward.z)
    } else {
        0.0
    };

    let mut entity_cmds = world.commands.spawn((
        Transform::from_translation(grounded_pos).with_rotation(Quat::from_rotation_y(yaw)),
        Visibility::Inherited,
        AreaNpc,
        SimPopNpc {
            archetype,
            zone_index,
            slot,
        },
        NpcPatrol {
            waypoints,
            style,
            speed_mps,
            walking: true,
            index: next_idx,
            dir: initial_dir,
            pause_remaining: 0.0,
            finished: false,
            motion,
            stuck_secs: 0.0,
            rng_state: rng_seed,
        },
        NpcLocomotion::default(),
    ));
    if let Some(ramps) = world.room_ramps.as_deref() {
        let handle = resolve_npc_room_handle(
            None,
            grounded_pos,
            world.area_lighting.as_deref(),
            ramps,
        );
        entity_cmds.insert(viewer::uber::RoomLighting(handle));
    }
    let root = entity_cmds.id();
    attach_outfit(
        &mut world.commands,
        &set,
        root,
        assets,
        false,
        (&look.outfit.body_type, None),
    );
}

/// Manages simulated population NPCs each frame. Returns immediately with
/// zero work when `sim_pop == 0` and no existing `SimPopNpc` entities exist.
pub(crate) fn update_sim_pop(
    mut world: PopWorld,
    mut catalog_cache: ResMut<SimPopCatalogCache>,
    pop_area: Option<ResMut<SimPopArea>>,
    pop_npcs: Query<(Entity, &SimPopNpc, &Transform)>,
) {
    let Some(mut pop_area) = pop_area else {
        return;
    };
    let density = world.game.menu.gameplay.sim_pop;
    if density == 0 {
        if !pop_npcs.is_empty() {
            for (entity, _, _) in &pop_npcs {
                world.commands.entity(entity).despawn();
            }
        }
        if !pop_area.pending.is_empty()
            || !pop_area.area_id.is_empty()
            || !pop_area.absorbed_templates.is_empty()
        {
            pop_area.pending.clear();
            pop_area.pending_slots.clear();
            pop_area.absorbed_templates.clear();
            pop_area.area_id.clear();
        }
        return;
    }

    let (Some(area_choice), Some(pending_npcs), Some(walk)) = (
        world.area_choice.as_deref(),
        world.pending_npcs.as_deref(),
        world.walk.as_deref(),
    ) else {
        return;
    };
    if walk.collision.is_empty() {
        return;
    }

    if pop_area.area_id != area_choice.id {
        pop_area.area_id = area_choice.id.clone();
        pop_area.rng = 0x517c_c1b7_2722_0a95 ^ (area_choice.id.len() as u64);
        pop_area.absorbed_templates.clear();
        pop_area.pending_slots.clear();
        pop_area.pending.clear();
        for (entity, _, _) in &pop_npcs {
            world.commands.entity(entity).despawn();
        }
    }

    // Load catalog + pool look templates once off-thread when first enabled.
    if catalog_cache.ready.is_none() && !catalog_cache.failed {
        if let Some(task) = catalog_cache.task.as_mut() {
            if let Some(res) = block_on(poll_once(task)) {
                catalog_cache.task = None;
                match res {
                    Ok(data) => catalog_cache.ready = Some(data),
                    Err(e) => {
                        catalog_cache.failed = true;
                        world.game.log.push(format!("sim_pop: {e}"));
                    }
                }
            }
        } else {
            let install = Arc::clone(&pending_npcs.install);
            let proto = Arc::clone(&pending_npcs.catalog);
            catalog_cache.task = Some(
                AsyncComputeTaskPool::get().spawn(async move { load_catalog_data(install, proto) }),
            );
        }
    }
    let Some(data) = catalog_cache.ready.clone() else {
        return;
    };

    let Some(area_def) = find_area(&data.areas, &area_choice.id) else {
        return;
    };
    let player_pos = area_to_bevy(walk.motion.feet);
    let total_budget = budget_for_density(density);
    let zone_targets = distribute_zone_budgets(&area_def.zones, total_budget);

    // Poll at most one completed worker look per frame so spawning stays hitch-free.
    let mut spawned_this_frame = false;
    let pending_tasks = std::mem::take(&mut pop_area.pending);
    let mut still_pending = Vec::with_capacity(pending_tasks.len());
    for mut task in pending_tasks {
        if !spawned_this_frame {
            if let Some(built_opt) = block_on(poll_once(&mut task)) {
                if let Some(built) = built_opt {
                    pop_area.pending_slots.remove(&(built.zone_index, built.slot));
                    spawn_built_npc(built, &mut world, &mut pop_area);
                    spawned_this_frame = true;
                }
                continue;
            }
        }
        still_pending.push(task);
    }
    pop_area.pending = still_pending;

    // Track active slots per zone, despawn out-of-range NPCs, and despawn excess if density dropped.
    let mut zone_active_slots: Vec<HashSet<usize>> = vec![HashSet::new(); area_def.zones.len()];
    for (entity, npc, transform) in &pop_npcs {
        let too_far = transform.translation.distance_squared(player_pos) > DESPAWN_RADIUS_SQ;
        let target = zone_targets.get(npc.zone_index).copied().unwrap_or(0);
        if too_far
            || npc.slot >= target
            || !zone_active_slots[npc.zone_index].insert(npc.slot)
        {
            world.commands.entity(entity).despawn();
        }
    }

    // Queue new worker tasks up to MAX_IN_FLIGHT_LOOKS for nearby zones below target.
    let Some(pending_npcs) = world.pending_npcs.as_deref() else {
        return;
    };
    let in_flight = pop_area.pending.len();
    if in_flight >= MAX_IN_FLIGHT_LOOKS {
        return;
    }

    let slots_to_queue = MAX_IN_FLIGHT_LOOKS - in_flight;
    let mut queued = 0;
    for (zone_idx, (&target, zone_def)) in zone_targets.iter().zip(&area_def.zones).enumerate() {
        if queued >= slots_to_queue {
            break;
        }
        let zone_near = zone_def.anchors.iter().any(|&a| {
            Vec3::from(a).distance_squared(player_pos) <= ACTIVE_ZONE_RADIUS_SQ
        });
        if !zone_near {
            continue;
        }
        if find_pool(&data.pools, &zone_def.pool).is_none() {
            continue;
        }
        for slot in 0..target {
            if queued >= slots_to_queue {
                break;
            }
            if zone_active_slots[zone_idx].contains(&slot)
                || pop_area.pending_slots.contains(&(zone_idx, slot))
            {
                continue;
            }
            let template_idx = (zone_idx * 7 + slot) % LOOK_POOL_SIZE;
            let need_decode = !pop_area
                .absorbed_templates
                .contains(&(zone_def.pool.clone(), template_idx));
            let install = Arc::clone(&pending_npcs.install);
            let known_bodies: HashSet<String> = pending_npcs.sets.keys().cloned().collect();
            let shared_clip_names = pending_npcs.shared_clip_names.clone();
            let seed = next_rand(&mut pop_area.rng) ^ ((zone_idx as u64) << 16 | slot as u64);
            let data_arc = Arc::clone(&data);
            let zone_clone = zone_def.clone();
            let pool_tag = zone_def.pool.clone();
            pop_area.pending_slots.insert((zone_idx, slot));
            pop_area.pending.push(AsyncComputeTaskPool::get().spawn(async move {
                build_pop_npc_worker(
                    install,
                    data_arc,
                    pool_tag,
                    zone_clone,
                    zone_idx,
                    slot,
                    target,
                    seed,
                    need_decode,
                    known_bodies,
                    shared_clip_names,
                )
            }));
            queued += 1;
        }
    }
}
