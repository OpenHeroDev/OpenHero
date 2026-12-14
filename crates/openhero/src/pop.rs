//! Viewer orchestration for the optional simulated population (`sim_pop`) system.
//!
//! Spawns wandering simulated civilian crowd NPCs on configured hub areas
//! (currently Imperial Fleet and Republic Fleet) using randomized SWTOR
//! character-creator heads/species and localized outfit pools, sharing
//! `OutfitMeshCache` and `AnimationSet` caches with `PendingAreaNpcs`.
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

/// Marker component for every simulated population NPC entity.
#[derive(Component)]
pub(crate) struct SimPopNpc {
    pub(crate) archetype: sim::PopArchetype,
    pub(crate) zone_index: usize,
}

/// Resolved creator catalog and localized outfit pools, cached across area switches.
#[derive(Resource, Default)]
pub(crate) struct SimPopCatalogCache {
    task: Option<Task<Result<Arc<PopCatalogData>, String>>>,
    ready: Option<Arc<PopCatalogData>>,
    failed: bool,
}

struct PopCatalogData {
    catalog: Catalog,
    pools: Vec<PoolDef>,
    areas: Vec<AreaPopDef>,
    outfits_by_pool: HashMap<String, Vec<Outfit>>,
}

/// Per-area simulated population state, dropped on area switch in `area_switch::unload_area`.
#[derive(Resource, Default)]
pub(crate) struct SimPopArea {
    area_id: String,
    rng: u64,
    next_serial: u64,
    pending: Vec<Task<Option<BuiltPopNpc>>>,
}

struct BuiltPopNpc {
    zone_index: usize,
    archetype: sim::PopArchetype,
    look: AreaLook,
    libraries: Vec<(swtor_world::materials::Library, usize)>,
    skins: Vec<viewer::materials::PreparedSkin>,
    images: Vec<((usize, bool), Image)>,
    body: Option<(
        String,
        Result<Arc<AnimationSet>, String>,
        Arc<String>,
    )>,
    spawn_pos: [f32; 3],
    waypoints: Vec<PatrolWaypoint>,
    style: PathTraversalStyle,
    speed_mps: f32,
    start_index: usize,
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

fn load_catalog_data(
    install: Arc<tor_vfs::Install>,
    proto_catalog: Arc<viewer::talk::PrototypeCatalog>,
) -> Result<Arc<PopCatalogData>, String> {
    let (catalog, _problems) = Catalog::read(&install);
    let pools = load_pools()?;
    let areas = load_areas()?;
    let mut outfits_by_pool: HashMap<String, Vec<Outfit>> = HashMap::new();
    for pool in &pools {
        let mut outfits = Vec::new();
        for rec in &pool.outfits {
            if let Ok(app) = viewer::appearance::appearance_for_record(&install, &proto_catalog, rec) {
                let outfit = Outfit::from_appearance(rec, &app.slots);
                if !outfit.male.is_empty() {
                    outfits.push(outfit);
                }
            }
        }
        outfits_by_pool.insert(pool.tag.clone(), outfits);
    }
    Ok(Arc::new(PopCatalogData {
        catalog,
        pools,
        areas,
        outfits_by_pool,
    }))
}

#[allow(clippy::too_many_arguments)]
fn build_pop_npc_worker(
    install: Arc<tor_vfs::Install>,
    proto_catalog: Arc<viewer::talk::PrototypeCatalog>,
    data: Arc<PopCatalogData>,
    pool: PoolDef,
    zone: ZoneDef,
    zone_index: usize,
    seed: u64,
    known_bodies: HashSet<String>,
    shared_clip_names: Option<Arc<String>>,
) -> Option<BuiltPopNpc> {
    let mut rng = seed | 1;
    let outfits = data.outfits_by_pool.get(&pool.tag)?;
    if outfits.is_empty() || zone.anchors.is_empty() {
        return None;
    }

    let mut creator = Creator::new(data.catalog.clone(), outfits.clone());
    if !pool.body_types.is_empty() {
        let pick = (next_rand(&mut rng) as usize) % pool.body_types.len();
        let code = &pool.body_types[pick];
        if let Some(body_idx) = BODY_TYPES.iter().position(|b| b.code == code) {
            creator.set_body(body_idx);
        }
    }
    if !pool.species.is_empty() {
        let pick = (next_rand(&mut rng) as usize) % pool.species.len();
        let wanted = &pool.species[pick];
        if let Some(spec_idx) = SPECIES
            .iter()
            .position(|s| s.label.eq_ignore_ascii_case(wanted))
        {
            creator.set_species(spec_idx);
        }
    }
    creator.reseed(next_rand(&mut rng));
    creator.randomise();
    creator.outfit = (next_rand(&mut rng) as usize) % outfits.len();

    let record = creator.record();
    let appearance = record.appearance().ok()?;
    let outfit = viewer::appearance::outfit_for_appearance(&install, &appearance);
    if outfit.parts.is_empty() {
        return None;
    }

    let look = AreaLook {
        skin: viewer::appearance::skin_colour(&install, &appearance),
        skin_palette: viewer::appearance::skin_palette_with_catalog(
            &install,
            &proto_catalog,
            &appearance,
        ),
        dyes: viewer::appearance::look_dyes_with_catalog(&install, &proto_catalog, &appearance),
        face: viewer::appearance::face_layers(&install, &appearance),
        weapon_materials: vec![],
        weapons: Default::default(),
        outfit,
        scale: 1.0,
        placement: ([0.0; 3], [0.0; 3]),
    };

    let jobs = look.material_jobs();
    let libraries = decode_look_materials(&install, &jobs);
    let skins = prepare_look_skins(&install, &look);
    let maps: Vec<_> = libraries.iter().flat_map(|(lib, _)| lib.maps()).collect();
    let images = viewer::materials::prebuild_images(&maps);
    let body = (!known_bodies.contains(&look.outfit.body_type)).then(|| {
        let names = shared_clip_names
            .unwrap_or_else(|| Arc::new(cached_clip_names(&install).to_string()));
        let set = cached_body_set(&install, &look.outfit.body_type);
        (look.outfit.body_type.clone(), set, names)
    });

    let start_index = (next_rand(&mut rng) as usize) % zone.anchors.len();
    let base_pos = zone.anchors[start_index];
    // Slight jitter within 1.5 m so multiple NPCs starting near the same anchor don't stack.
    let angle = rand_f32(&mut rng) * std::f32::consts::TAU;
    let dist = rand_f32(&mut rng) * 1.4;
    let spawn_pos = [
        base_pos[0] + angle.cos() * dist,
        base_pos[1],
        base_pos[2] + angle.sin() * dist,
    ];

    let pause_span = (zone.pause_max_secs - zone.pause_min_secs).max(0.0);
    let waypoints: Vec<PatrolWaypoint> = zone
        .anchors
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
    let speed_mps = (zone.speed_mps + (rand_f32(&mut rng) - 0.5) * 0.25).clamp(1.2, 2.4);
    let archetype = match zone.archetype {
        ZoneArchetype::Crowd => sim::PopArchetype::Crowd,
        ZoneArchetype::CombatSquad => sim::PopArchetype::CombatSquad,
        ZoneArchetype::Quester => sim::PopArchetype::Quester,
        ZoneArchetype::PvpStandin => sim::PopArchetype::PvpStandin,
    };

    Some(BuiltPopNpc {
        zone_index,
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
        rng_seed: (next_rand(&mut rng) as u32) | 1,
    })
}

fn spawn_built_npc(
    built: BuiltPopNpc,
    world: &mut PopWorld,
) {
    let Some(pending) = world.pending_npcs.as_deref_mut() else {
        return;
    };
    let Some(walk) = world.walk.as_deref() else {
        return;
    };

    let BuiltPopNpc {
        zone_index,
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
        rng_seed,
    } = built;

    let libraries: Vec<_> = libraries.into_iter().map(|(lib, _)| lib).collect();
    pending.look_library.absorb_with_images(libraries, images);
    pending.look_library.add_prepared(skins);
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
    // OPT-33: skip cloth simulation on Type 1 crowd NPCs.
    if archetype == sim::PopArchetype::Crowd {
        assets.cloth.clear();
        assets.cloth_inverse_binds.clear();
    }

    // Ground the spawn position on the area's collision geometry.
    let mut motion = viewer::collision::Motion {
        feet: bevy_to_area(Vec3::new(spawn_pos[0], spawn_pos[1] + 0.5, spawn_pos[2])),
        grounded: false,
        ..Default::default()
    };
    for _ in 0..30 {
        walk.collision
            .step(&walk.body, &mut motion, bevy_to_area(Vec3::ZERO), 1.0 / 60.0);
    }
    let grounded_pos = area_to_bevy(motion.feet);

    let yaw = ((rng_seed % 360) as f32).to_radians();
    let mut entity_cmds = world.commands.spawn((
        Transform::from_translation(grounded_pos).with_rotation(Quat::from_rotation_y(yaw)),
        Visibility::Inherited,
        AreaNpc,
        SimPopNpc {
            archetype,
            zone_index,
        },
        NpcPatrol {
            waypoints,
            style,
            speed_mps,
            walking: true,
            index: start_index,
            dir: 1,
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
    pop_npcs: Query<(Entity, &SimPopNpc)>,
) {
    let Some(mut pop_area) = pop_area else {
        return;
    };
    let density = world.game.menu.gameplay.sim_pop;
    if density == 0 {
        if !pop_npcs.is_empty() {
            for (entity, _) in &pop_npcs {
                world.commands.entity(entity).despawn();
            }
        }
        if !pop_area.pending.is_empty() || !pop_area.area_id.is_empty() {
            pop_area.pending.clear();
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
        pop_area.next_serial = 0;
        pop_area.pending.clear();
        for (entity, _) in &pop_npcs {
            world.commands.entity(entity).despawn();
        }
    }

    // Load catalog + pool outfits once off-thread when first enabled.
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
    let total_budget = budget_for_density(density);
    let zone_targets = distribute_zone_budgets(&area_def.zones, total_budget);

    // Poll at most one completed worker look per frame so spawning stays hitch-free.
    let mut spawned_this_frame = false;
    let mut still_pending = Vec::with_capacity(pop_area.pending.len());
    for mut task in pop_area.pending.drain(..) {
        if !spawned_this_frame {
            if let Some(built_opt) = block_on(poll_once(&mut task)) {
                if let Some(built) = built_opt {
                    spawn_built_npc(built, &mut world);
                    spawned_this_frame = true;
                }
                continue;
            }
        }
        still_pending.push(task);
    }
    pop_area.pending = still_pending;

    // Count existing spawned NPCs per zone and despawn any excess if density dropped.
    let mut zone_counts = vec![0usize; area_def.zones.len()];
    let mut excess = Vec::new();
    for (entity, npc) in &pop_npcs {
        if let Some(target) = zone_targets.get(npc.zone_index).copied() {
            if zone_counts[npc.zone_index] < target {
                zone_counts[npc.zone_index] += 1;
            } else {
                excess.push(entity);
            }
        } else {
            excess.push(entity);
        }
    }
    for entity in excess {
        world.commands.entity(entity).despawn();
    }

    // Queue new worker tasks up to MAX_IN_FLIGHT_LOOKS if any zone is below target.
    let Some(pending_npcs) = world.pending_npcs.as_deref() else {
        return;
    };
    let in_flight = pop_area.pending.len();
    if in_flight >= MAX_IN_FLIGHT_LOOKS {
        return;
    }
    let total_alive: usize = zone_counts.iter().sum();
    if total_alive + in_flight >= total_budget {
        return;
    }

    let slots_to_queue = MAX_IN_FLIGHT_LOOKS - in_flight;
    let mut queued = 0;
    for (zone_idx, (&target, zone_def)) in zone_targets.iter().zip(&area_def.zones).enumerate() {
        if queued >= slots_to_queue {
            break;
        }
        if zone_counts[zone_idx] >= target {
            continue;
        }
        let Some(pool) = find_pool(&data.pools, &zone_def.pool).cloned() else {
            continue;
        };
        let install = Arc::clone(&pending_npcs.install);
        let proto = Arc::clone(&pending_npcs.catalog);
        let known_bodies: HashSet<String> = pending_npcs.sets.keys().cloned().collect();
        let shared_clip_names = pending_npcs.shared_clip_names.clone();
        pop_area.next_serial += 1;
        let seed = next_rand(&mut pop_area.rng) ^ pop_area.next_serial;
        let data_arc = Arc::clone(&data);
        let zone_clone = zone_def.clone();
        pop_area.pending.push(AsyncComputeTaskPool::get().spawn(async move {
            build_pop_npc_worker(
                install,
                proto,
                data_arc,
                pool,
                zone_clone,
                zone_idx,
                seed,
                known_bodies,
                shared_clip_names,
            )
        }));
        queued += 1;
    }
}
