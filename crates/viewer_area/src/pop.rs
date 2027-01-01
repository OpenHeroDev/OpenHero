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
use swtor_story::patrols::PatrolWaypoint;
use swtor_story::pop::{
    AMBIENT_EMOTE_CLIPS, AMBIENT_SIT_ENTER, AMBIENT_SIT_EXIT, AMBIENT_SIT_LOOP, AMBIENT_TALK_CLIPS,
    AreaPopDef, PoolDef, SeatAnchor, ZoneArchetype, ZoneDef, ZoneTraversal, budget_for_density,
    distribute_zone_budgets, find_area, find_pool, load_areas, load_pools,
};
use swtor_world::creator::{BODY_TYPES, Catalog, Creator, Outfit, SPECIES};
use viewer::{Game, Walk, area_to_bevy, bevy_to_area};
use viewer_bodies::{
    ActiveGesture, AnimationSet, AreaLook, AreaNpc, GestureCache, NpcLocomotion, SkinnedBody,
    attach_outfit, cached_body_set, cached_clip_names, decode_look_materials_capped,
    load_gesture_clip, outfit_assets_cached, prepare_look_skins,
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
/// Distance (metres) within which a `Quester` NPC assists the player in combat.
const QUESTER_ASSIST_RADIUS_CM_SQ: i64 = 2_500 * 2_500;
/// Synthetic `EntityId` base for combat-capable simulated population units.
pub const SIM_POP_ENTITY_BASE: u32 = 0x2000_0000;

/// Marker component for every simulated population NPC entity.
#[derive(Component)]
pub struct SimPopNpc {
    pub archetype: sim::PopArchetype,
    pub zone_index: usize,
    pub slot: usize,
}

/// Combat and `PopBehavior` state for non-crowd simulated population NPCs
/// (`CombatSquad`, `Quester`, `PvpStandin`).
#[derive(Component)]
pub struct SimPopCombat {
    pub sim_id: play::EntityId,
    pub behavior: sim::PopBehavior,
    pub home_anchor: [i32; 3],
}

/// Computes a deterministic `EntityId` for a combat `SimPopNpc` slot.
pub fn sim_pop_entity_id(zone_index: usize, slot: usize) -> play::EntityId {
    play::EntityId(
        SIM_POP_ENTITY_BASE | ((zone_index as u32 & 0x0fff) << 12) | (slot as u32 & 0x0fff),
    )
}

/// Initial `PopBehavior` for a simulated population archetype (`None` for `Crowd`).
pub fn initial_pop_behavior(
    archetype: sim::PopArchetype,
    waypoint: usize,
    slot: usize,
    leader: Option<play::EntityId>,
) -> Option<sim::PopBehavior> {
    match archetype {
        sim::PopArchetype::Crowd => None,
        sim::PopArchetype::CombatSquad => Some(sim::PopBehavior::Patrol {
            waypoint,
            leader,
            formation_offset: [(slot as i32 % 2) * 200 - 100, (slot as i32 / 2) * 200],
        }),
        sim::PopArchetype::Quester => Some(sim::PopBehavior::TrekOut { waypoint }),
        sim::PopArchetype::PvpStandin => Some(sim::PopBehavior::RoamPvpZone { waypoint }),
    }
}

/// Registers a `sim::Unit` in `world` for `CombatSquad`, `Quester`, or
/// `PvpStandin` archetypes and returns its initial `PopBehavior`.
pub fn spawn_sim_pop_unit(
    world: &mut sim::World,
    id: play::EntityId,
    archetype: sim::PopArchetype,
    pos_cm: [i32; 3],
    level: u8,
    waypoint: usize,
    slot: usize,
) -> Option<sim::PopBehavior> {
    let behavior = initial_pop_behavior(archetype, waypoint, slot, None)?;
    let (alignment, hostile, max_hp, floor_pct, staggerable) = match archetype {
        sim::PopArchetype::Crowd => return None,
        sim::PopArchetype::CombatSquad => {
            (sim::Alignment::FriendlyPop, false, 150_000, Some(50), true)
        }
        sim::PopArchetype::Quester => (sim::Alignment::FriendlyPop, false, 150_000, Some(50), true),
        sim::PopArchetype::PvpStandin => (sim::Alignment::PvpStandin, true, 300_000, None, false),
    };
    let mut unit = sim::Unit::new(id, max_hp, pos_cm, hostile);
    unit.alignment = alignment;
    unit.level = level.max(1);
    unit.staggerable = staggerable;
    let mut brain = sim::ai::Brain::swtor(pos_cm, Vec::new(), 500, 1_500, None);
    brain.non_lethal_floor_pct = floor_pct;
    unit.brain = Some(brain);
    world.units.retain(|u| u.id != id);
    world.units.push(unit);
    Some(behavior)
}

/// Removes a despawned `SimPopNpc`'s `sim::Unit` from `world`.
pub fn despawn_sim_pop_unit(world: &mut sim::World, id: play::EntityId) {
    world.units.retain(|u| u.id != id);
    world.auras.retain(|a| a.target != id && a.source != id);
}

/// Advances `PopBehavior` and enforces `sim::pop::can_kill` / non-lethal
/// defeat floor clamping for `CombatSquad`, `Quester`, and `PvpStandin`.
#[allow(clippy::too_many_arguments)]
pub fn step_pop_combat_behavior(
    world: &mut sim::World,
    id: play::EntityId,
    archetype: sim::PopArchetype,
    behavior: &mut sim::PopBehavior,
    home_anchor: [i32; 3],
    player_pos_cm: [i32; 3],
    player_in_combat: bool,
    player_target: Option<play::EntityId>,
    dist_from_player_sq: f32,
    despawn_radius_sq: f32,
) {
    let unit_pos = world.unit(id).map(|u| u.position).unwrap_or(home_anchor);
    let dx = i64::from(unit_pos[0] - player_pos_cm[0]);
    let dy = i64::from(unit_pos[1] - player_pos_cm[1]);
    let near_player = dx * dx + dy * dy <= QUESTER_ASSIST_RADIUS_CM_SQ;

    match *behavior {
        sim::PopBehavior::TrekOut { .. } => {
            if player_in_combat && near_player {
                *behavior = sim::PopBehavior::AssistPlayer {
                    player: crate::PLAYER,
                };
                if let Some(u) = world.units.iter_mut().find(|u| u.id == id) {
                    u.target = player_target;
                }
            }
        }
        sim::PopBehavior::AssistPlayer { .. } => {
            if !player_in_combat {
                *behavior = sim::PopBehavior::ReturnToHub {
                    anchor: home_anchor,
                };
                if let Some(u) = world.units.iter_mut().find(|u| u.id == id) {
                    u.target = None;
                }
            } else if let Some(t) = player_target
                && let Some(u) = world.units.iter_mut().find(|u| u.id == id)
            {
                u.target = Some(t);
            }
        }
        sim::PopBehavior::ReturnToHub { .. } => {
            if dist_from_player_sq > despawn_radius_sq {
                *behavior = sim::PopBehavior::DespawnOffscreen;
            }
        }
        sim::PopBehavior::Patrol { .. }
        | sim::PopBehavior::RoamPvpZone { .. }
        | sim::PopBehavior::Wander { .. }
        | sim::PopBehavior::DespawnOffscreen => {}
    }

    let current_target = world.unit(id).and_then(|u| u.target);
    let (target_quest_protected, target_engaged) = current_target
        .and_then(|tid| world.unit(tid))
        .map_or((false, false), |t| (t.quest_protected, t.engaged_by_player));
    let lethal = sim::pop::can_kill(archetype, target_quest_protected, target_engaged);
    if let Some(u) = world.units.iter_mut().find(|u| u.id == id)
        && let Some(brain) = u.brain.as_mut()
    {
        brain.non_lethal_floor_pct = if lethal { None } else { Some(50) };
    }
}

/// Current ambient social/idle/seat activity for a crowd NPC.
#[derive(Debug, Clone, PartialEq)]
pub enum AmbientActivity {
    Wandering,
    IdleEmote {
        remaining: f32,
    },
    ChattingWithNpc {
        partner: Entity,
        remaining: f32,
        next_gesture_in: f32,
        speaking: bool,
    },
    WalkingToSeat {
        seat_idx: usize,
        seat_pos: Vec3,
        seat_yaw: f32,
        timeout: f32,
    },
    Seated {
        seat_idx: usize,
        seat_pos: Vec3,
        seat_yaw: f32,
        remaining: f32,
    },
    StandingUp {
        seat_idx: usize,
        seat_pos: Vec3,
        seat_yaw: f32,
        remaining: f32,
    },
    ChattingWithVendor {
        vendor: Entity,
        remaining: f32,
        next_gesture_in: f32,
        speaking: bool,
    },
}

/// Per-NPC ambient behavior state and cooldown timer.
#[derive(Component)]
pub struct CrowdAmbient {
    pub activity: AmbientActivity,
    pub cooldown: f32,
}

impl Default for CrowdAmbient {
    fn default() -> Self {
        Self {
            activity: AmbientActivity::Wandering,
            cooldown: 2.0,
        }
    }
}

/// Resolved creator catalog, localized outfit pools, and pre-randomized look templates,
/// cached across area switches.
#[derive(Resource, Default)]
pub struct SimPopCatalogCache {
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
pub struct SimPopArea {
    area_id: String,
    rng: u64,
    absorbed_templates: HashSet<(String, usize)>,
    /// The look library's release count when `absorbed_templates` was last
    /// valid. A release drops the absorbed materials, so the templates must
    /// be decoded again.
    absorbed_release: u64,
    pending_slots: HashSet<(usize, usize)>,
    pending: Vec<Task<Option<BuiltPopNpc>>>,
    seat_registry: sim::pop::SeatRegistry,
    vendor_registry: sim::pop::VendorChatRegistry,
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
    gpu_images: Vec<((usize, bool), Image)>,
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
pub struct PopWorld<'w, 's> {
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
            dyes: viewer::appearance::look_dyes_with_catalog(install, proto_catalog, &appearance),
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
            if let Ok(app) =
                viewer::appearance::appearance_for_record(&install, &proto_catalog, rec)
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
    built_skins: viewer::materials::BuiltSkins,
) -> Option<BuiltPopNpc> {
    let mut rng = seed | 1;
    let templates = data.templates_by_pool.get(&pool_tag)?;
    if templates.is_empty() || zone.anchors.is_empty() {
        return None;
    }

    let template_idx = (zone_index * 7 + slot) % templates.len();
    let look = templates[template_idx].clone();

    let (libraries, skins, images, gpu_images) = if need_decode {
        let jobs = look.material_jobs();
        // The same cap the dressing asks for (`Library::at_dressed`), so
        // the dressing finds these materials instead of decoding them again.
        let libs = decode_look_materials_capped(&install, &jobs, viewer::materials::HEAD_MAX_SIDE);
        let skins = prepare_look_skins(
            &install,
            &look,
            libs.iter().map(|(lib, _)| lib),
            &built_skins,
        );
        let maps: Vec<_> = libs.iter().flat_map(|(lib, _)| lib.maps()).collect();
        let images = viewer::materials::prebuild_images(&maps);
        let gpu_images = viewer::materials::prebuild_gpu_images(libs.iter().map(|(lib, _)| lib));
        (libs, skins, images, gpu_images)
    } else {
        (Vec::new(), Vec::new(), Vec::new(), Vec::new())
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
        gpu_images,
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
        gpu_images,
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
        pending.look_library.absorb_gpu_images(gpu_images);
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

    let assets = outfit_assets_cached(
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

    // Ground the spawn position on the area's collision geometry.
    let mut motion = viewer::collision::Motion {
        feet: bevy_to_area(Vec3::new(spawn_pos[0], spawn_pos[1] + 0.3, spawn_pos[2])),
        grounded: false,
        ..Default::default()
    };
    for _ in 0..20 {
        walk.collision.step(
            &walk.body,
            &mut motion,
            bevy_to_area(Vec3::ZERO),
            1.0 / 60.0,
        );
    }
    let grounded_pos = area_to_bevy(motion.feet);

    let next_idx = if initial_dir >= 0 {
        (start_index + 1) % waypoints.len().max(1)
    } else {
        start_index.saturating_sub(1)
    };
    let next_wp = Vec3::from(waypoints[next_idx].position);
    let forward = Vec3::new(next_wp.x - grounded_pos.x, 0.0, next_wp.z - grounded_pos.z);
    let yaw = if forward.length_squared() > 1e-4 {
        forward.x.atan2(forward.z)
    } else {
        0.0
    };

    let pos_cm = [
        (grounded_pos.x * 100.0) as i32,
        (-grounded_pos.z * 100.0) as i32,
        (grounded_pos.y * 100.0) as i32,
    ];
    let player_level = world.game.player_level.max(1);
    let sim_id = sim_pop_entity_id(zone_index, slot);
    let combat_behavior = spawn_sim_pop_unit(
        &mut world.game.world,
        sim_id,
        archetype,
        pos_cm,
        player_level,
        next_idx,
        slot,
    );

    let mut entity_cmds = world.commands.spawn((
        Transform::from_translation(grounded_pos).with_rotation(Quat::from_rotation_y(yaw)),
        Visibility::Inherited,
        AreaNpc,
        SimPopNpc {
            archetype,
            zone_index,
            slot,
        },
        CrowdAmbient::default(),
        NpcPatrol {
            spawner_fqn: String::new(),
            path_fqn: String::new(),
            waypoints,
            style,
            speed_mps,
            walking: true,
            index: next_idx,
            dir: initial_dir,
            pause_remaining: 0.0,
            paused: false,
            finished: false,
            motion,
            stuck_secs: 0.0,
            rng_state: rng_seed,
            waypoint_scripts: None,
            pending_depart_script: None,
            owner_wait_secs: 0.0,
            owner_arrived: false,
            owner_overdue_fired: false,
            face: None,
        },
        NpcLocomotion::default(),
    ));
    if let Some(behavior) = combat_behavior {
        entity_cmds.insert(SimPopCombat {
            sim_id,
            behavior,
            home_anchor: pos_cm,
        });
    }
    if let Some(ramps) = world.room_ramps.as_deref() {
        let handle =
            resolve_npc_room_handle(None, grounded_pos, world.area_lighting.as_deref(), ramps);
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
pub fn update_sim_pop(
    mut world: PopWorld,
    mut catalog_cache: ResMut<SimPopCatalogCache>,
    pop_area: Option<ResMut<SimPopArea>>,
    pop_npcs: Query<(Entity, &SimPopNpc, Option<&SimPopCombat>, &Transform)>,
) {
    let Some(mut pop_area) = pop_area else {
        return;
    };
    let density = world.game.menu.gameplay.sim_pop;
    if density == 0 {
        if !pop_npcs.is_empty() {
            for (entity, _, combat, _) in &pop_npcs {
                if let Some(c) = combat {
                    despawn_sim_pop_unit(&mut world.game.world, c.sim_id);
                }
                pop_area.seat_registry.release_by_occupant(entity.to_bits());
                pop_area
                    .vendor_registry
                    .release_by_visitor(entity.to_bits());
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
            pop_area.seat_registry.reset(0);
            pop_area.vendor_registry.clear();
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
        pop_area.seat_registry.reset(0);
        pop_area.vendor_registry.clear();
        for (entity, _, combat, _) in &pop_npcs {
            if let Some(c) = combat {
                despawn_sim_pop_unit(&mut world.game.world, c.sim_id);
            }
            world.commands.entity(entity).despawn();
        }
    }

    // The area streamer frees the look library's decoded textures once its
    // NPCs are dressed, so the templates absorbed before then are decoded
    // again on a worker instead of on the main thread.
    let releases = pending_npcs.look_library.releases();
    if pop_area.absorbed_release != releases {
        pop_area.absorbed_release = releases;
        pop_area.absorbed_templates.clear();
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
        if !spawned_this_frame && let Some(built_opt) = block_on(poll_once(&mut task)) {
            if let Some(built) = built_opt {
                pop_area
                    .pending_slots
                    .remove(&(built.zone_index, built.slot));
                spawn_built_npc(built, &mut world, &mut pop_area);
                spawned_this_frame = true;
            }
            continue;
        }
        still_pending.push(task);
    }
    pop_area.pending = still_pending;

    // Track active slots per zone, despawn out-of-range NPCs, and despawn excess if density dropped.
    let mut zone_active_slots: Vec<HashSet<usize>> = vec![HashSet::new(); area_def.zones.len()];
    for (entity, npc, combat, transform) in &pop_npcs {
        let too_far = transform.translation.distance_squared(player_pos) > DESPAWN_RADIUS_SQ;
        let target = zone_targets.get(npc.zone_index).copied().unwrap_or(0);
        if too_far || npc.slot >= target || !zone_active_slots[npc.zone_index].insert(npc.slot) {
            if let Some(c) = combat {
                despawn_sim_pop_unit(&mut world.game.world, c.sim_id);
            }
            pop_area.seat_registry.release_by_occupant(entity.to_bits());
            pop_area
                .vendor_registry
                .release_by_visitor(entity.to_bits());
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
        let zone_near = zone_def
            .anchors
            .iter()
            .any(|&a| Vec3::from(a).distance_squared(player_pos) <= ACTIVE_ZONE_RADIUS_SQ);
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
            let built_skins = pending_npcs.look_library.built_skins();
            let seed = next_rand(&mut pop_area.rng) ^ ((zone_idx as u64) << 16 | slot as u64);
            let data_arc = Arc::clone(&data);
            let zone_clone = zone_def.clone();
            let pool_tag = zone_def.pool.clone();
            pop_area.pending_slots.insert((zone_idx, slot));
            pop_area
                .pending
                .push(AsyncComputeTaskPool::get().spawn(async move {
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
                        built_skins,
                    )
                }));
            queued += 1;
        }
    }
}

/// `em_chair_sit_loop_01` places the hips (`Root`) 0.55 m behind the clip origin.
const SEAT_FORWARD_OFFSET: f32 = 0.55;

fn seated_transform_pos(seat_pos: Vec3, seat_yaw_deg: f32) -> Vec3 {
    let fwd = Quat::from_rotation_y(seat_yaw_deg.to_radians()) * Vec3::Z;
    seat_pos + fwd * SEAT_FORWARD_OFFSET
}

fn face_yaw(from: Vec3, to: Vec3) -> Quat {
    let d = Vec3::new(to.x - from.x, 0.0, to.z - from.z);
    if d.length_squared() > 1e-4 {
        Quat::from_rotation_y(d.x.atan2(d.z))
    } else {
        Quat::IDENTITY
    }
}

fn play_clip_on_body(
    body: &mut SkinnedBody,
    gestures: &mut GestureCache,
    install: &tor_vfs::Install,
    clip_names: &mut Option<String>,
    clip_name: &str,
) -> Option<f32> {
    let (clip, map) = load_gesture_clip(
        gestures,
        install,
        clip_names,
        &body.set.folder,
        &body.set.skeleton,
        clip_name,
    )?;
    let len = clip.length.max(0.5);
    body.cutscene_anim
        .play(ActiveGesture::new(clip, map, 0.0, false));
    Some(len)
}

fn is_shopping_vendor(body: &SkinnedBody) -> bool {
    let Some(name) = body.spawner.as_deref() else {
        return false;
    };
    let low = name.to_ascii_lowercase();
    low.contains("vendor")
        || low.contains("merchant")
        || low.contains("trainer")
        || low.contains("crew")
        || low.contains("gtn")
        || low.contains("cargo")
        || low.contains("guild")
        || low.contains("supply")
        || low.contains("commendation")
        || low.contains("gear")
}

/// Returns true when an NPC's spawner or display name identifies a class trainer.
pub fn is_class_trainer(spawner: Option<&str>, name: Option<&str>) -> bool {
    spawner.is_some_and(|s| s.to_ascii_lowercase().contains("trainer"))
        || name.is_some_and(|n| n.to_ascii_lowercase().contains("trainer"))
}

/// Trains any pending abilities when the player interacts with a picked class
/// trainer NPC, deducting the training fee from `credits`.
pub fn train_at_picked_trainer(game: &mut Game, credits: &mut i64) -> bool {
    let Some(npc) = game.picked_npc.and_then(|i| game.npcs.get(i)) else {
        return false;
    };
    if !is_class_trainer(Some(npc.record.as_str()), npc.screen_name.as_deref()) {
        return false;
    }
    let trained = (openhero_state::hooks().train_pending_abilities)(game, credits);
    if trained.is_empty() {
        return false;
    }
    viewer::ui_sound::request("play_gui_interface_vendor_purchaseitem");
    true
}

/// Drives ambient crowd behaviors (idle emotes, NPC-to-NPC talking, cantina
/// seat sitting, and shopping-area vendor chats) on active `SimPopNpc` entities.
#[allow(clippy::too_many_arguments)]
pub fn step_crowd_ambient(
    time: Res<Time>,
    game: Res<Game>,
    area_choice: Option<Res<AreaChoice>>,
    catalog_cache: Res<SimPopCatalogCache>,
    mut pending_npcs: Option<ResMut<PendingAreaNpcs>>,
    mut walk: Option<ResMut<Walk>>,
    mut gestures: ResMut<GestureCache>,
    pop_area: Option<ResMut<SimPopArea>>,
    mut crowd_q: Query<(
        Entity,
        &SimPopNpc,
        &mut CrowdAmbient,
        &mut NpcPatrol,
        &mut Transform,
        &mut NpcLocomotion,
        &mut SkinnedBody,
    )>,
    mut vendor_q: Query<
        (Entity, &Transform, &mut SkinnedBody),
        (
            With<AreaNpc>,
            Without<SimPopNpc>,
            Without<NpcPatrol>,
            Without<viewer_bodies::Body>,
        ),
    >,
) {
    if game.menu.gameplay.sim_pop == 0 || game.talk.is_some() {
        return;
    }
    let (Some(area_choice), Some(pending_npcs), Some(walk), Some(mut pop_area), Some(data)) = (
        area_choice.as_deref(),
        pending_npcs.as_deref_mut(),
        walk.as_deref_mut(),
        pop_area,
        catalog_cache.ready.as_deref(),
    ) else {
        return;
    };
    let Some(area_def) = find_area(&data.areas, &area_choice.id) else {
        return;
    };
    let dt = time.delta_secs().clamp(0.0, 0.1);
    if dt <= 0.0 {
        return;
    }

    let install = &pending_npcs.install;
    let clip_names = &mut pending_npcs.clip_names;

    // Collect cantina seats from the active area's zones.
    let cantina_seats: Vec<SeatAnchor> = area_def
        .zones
        .iter()
        .find(|z| z.name == "cantina")
        .map(|z| z.seats.clone())
        .unwrap_or_default();
    let seat_positions: Vec<[f32; 3]> = cantina_seats.iter().map(|s| s.position).collect();

    // Step 1: Update ongoing activities and collect paused wandering candidates.
    let mut chat_candidates: Vec<(u64, [f32; 3], bool)> = Vec::new();
    let mut entity_by_key: HashMap<u64, Entity> = HashMap::new();
    let mut new_chats: Vec<(Entity, Entity, f32)> = Vec::new();
    let mut clear_look_targets: Vec<Entity> = Vec::new();

    for (entity, npc, mut ambient, mut patrol, mut transform, mut loco, mut body) in &mut crowd_q {
        if npc.archetype == sim::PopArchetype::Crowd && !body.snap_cloth_only {
            body.snap_cloth_only = true;
        }
        ambient.cooldown = (ambient.cooldown - dt).max(0.0);
        entity_by_key.insert(entity.to_bits(), entity);

        let activity = std::mem::replace(&mut ambient.activity, AmbientActivity::Wandering);
        match activity {
            AmbientActivity::Wandering => {
                let eligible = ambient.cooldown <= 0.0 && patrol.pause_remaining > 0.35;
                let p = transform.translation;
                chat_candidates.push((entity.to_bits(), [p.x, p.y, p.z], eligible));
            }
            AmbientActivity::IdleEmote { mut remaining } => {
                remaining -= dt;
                if remaining <= 0.0 {
                    body.cutscene_anim.retire_current();
                    ambient.cooldown = 5.0;
                    ambient.activity = AmbientActivity::Wandering;
                } else {
                    ambient.activity = AmbientActivity::IdleEmote { remaining };
                }
            }
            AmbientActivity::ChattingWithNpc {
                partner,
                mut remaining,
                mut next_gesture_in,
                mut speaking,
            } => {
                remaining -= dt;
                next_gesture_in -= dt;
                if remaining <= 0.0 {
                    body.cutscene_anim.retire_current();
                    body.look_at_target = Some(None);
                    clear_look_targets.push(partner);
                    ambient.cooldown = 7.0;
                    ambient.activity = AmbientActivity::Wandering;
                } else {
                    patrol.pause_remaining = patrol.pause_remaining.max(0.4);
                    loco.moving = false;
                    if next_gesture_in <= 0.0 {
                        speaking = !speaking;
                        if speaking && !AMBIENT_TALK_CLIPS.is_empty() {
                            let idx =
                                (next_rand(&mut pop_area.rng) as usize) % AMBIENT_TALK_CLIPS.len();
                            let len = play_clip_on_body(
                                &mut body,
                                &mut gestures,
                                install,
                                clip_names,
                                AMBIENT_TALK_CLIPS[idx],
                            )
                            .unwrap_or(2.2);
                            next_gesture_in = len + 0.4;
                        } else {
                            next_gesture_in = 1.8;
                        }
                    }
                    ambient.activity = AmbientActivity::ChattingWithNpc {
                        partner,
                        remaining,
                        next_gesture_in,
                        speaking,
                    };
                }
            }
            AmbientActivity::WalkingToSeat {
                seat_idx,
                seat_pos,
                seat_yaw,
                mut timeout,
            } => {
                timeout -= dt;
                patrol.pause_remaining = 0.5;
                let current_pos = area_to_bevy(patrol.motion.feet);
                let to_seat =
                    Vec3::new(seat_pos.x - current_pos.x, 0.0, seat_pos.z - current_pos.z);
                let dist = to_seat.length();
                if dist <= 0.75 {
                    transform.translation = seated_transform_pos(seat_pos, seat_yaw);
                    transform.rotation = Quat::from_rotation_y(seat_yaw.to_radians());
                    loco.moving = false;
                    if let Some((idle_clip, idle_map)) = load_gesture_clip(
                        &mut gestures,
                        install,
                        clip_names,
                        &body.set.folder,
                        &body.set.skeleton,
                        AMBIENT_SIT_LOOP,
                    ) {
                        body.cutscene_anim.set_posture(
                            idle_clip,
                            idle_map,
                            true,
                            &Default::default(),
                        );
                        let _ = play_clip_on_body(
                            &mut body,
                            &mut gestures,
                            install,
                            clip_names,
                            AMBIENT_SIT_ENTER,
                        );
                        let stay = 10.0 + rand_f32(&mut pop_area.rng) * 8.0;
                        ambient.activity = AmbientActivity::Seated {
                            seat_idx,
                            seat_pos,
                            seat_yaw,
                            remaining: stay,
                        };
                    } else {
                        pop_area.seat_registry.release_by_occupant(entity.to_bits());
                        ambient.cooldown = 8.0;
                        ambient.activity = AmbientActivity::Wandering;
                    }
                } else if timeout <= 0.0 {
                    pop_area.seat_registry.release_by_occupant(entity.to_bits());
                    loco.moving = false;
                    ambient.cooldown = 6.0;
                    ambient.activity = AmbientActivity::Wandering;
                } else {
                    let dir = to_seat / dist;
                    let step_dist = (patrol.speed_mps * dt).min(dist);
                    let delta = Vec3::new(dir.x * step_dist, 0.0, dir.z * step_dist);
                    walk.collision
                        .step(&walk.body, &mut patrol.motion, bevy_to_area(delta), dt);
                    transform.translation = area_to_bevy(patrol.motion.feet);
                    let target_rot = Quat::from_rotation_y(dir.x.atan2(dir.z));
                    transform.rotation = transform
                        .rotation
                        .slerp(target_rot, 1.0 - (-dt * 10.0).exp());
                    loco.moving = true;
                    loco.walking = true;
                    ambient.activity = AmbientActivity::WalkingToSeat {
                        seat_idx,
                        seat_pos,
                        seat_yaw,
                        timeout,
                    };
                }
            }
            AmbientActivity::Seated {
                seat_idx,
                seat_pos,
                seat_yaw,
                mut remaining,
            } => {
                remaining -= dt;
                patrol.pause_remaining = 0.5;
                loco.moving = false;
                transform.translation = seated_transform_pos(seat_pos, seat_yaw);
                transform.rotation = Quat::from_rotation_y(seat_yaw.to_radians());
                if remaining <= 0.0 {
                    let exit_len = play_clip_on_body(
                        &mut body,
                        &mut gestures,
                        install,
                        clip_names,
                        AMBIENT_SIT_EXIT,
                    )
                    .unwrap_or(1.0);
                    ambient.activity = AmbientActivity::StandingUp {
                        seat_idx,
                        seat_pos,
                        seat_yaw,
                        remaining: exit_len.min(1.5),
                    };
                } else {
                    ambient.activity = AmbientActivity::Seated {
                        seat_idx,
                        seat_pos,
                        seat_yaw,
                        remaining,
                    };
                }
            }
            AmbientActivity::StandingUp {
                seat_idx,
                seat_pos,
                seat_yaw,
                mut remaining,
            } => {
                remaining -= dt;
                patrol.pause_remaining = 0.4;
                loco.moving = false;
                transform.translation = seated_transform_pos(seat_pos, seat_yaw);
                transform.rotation = Quat::from_rotation_y(seat_yaw.to_radians());
                if remaining <= 0.0 {
                    body.cutscene_anim.retire_current();
                    body.cutscene_anim.clear_posture();
                    let stand_pos =
                        seat_pos + Quat::from_rotation_y(seat_yaw.to_radians()) * Vec3::Z * 0.75;
                    patrol.motion.feet = bevy_to_area(stand_pos);
                    transform.translation = area_to_bevy(patrol.motion.feet);
                    pop_area.seat_registry.release_by_occupant(entity.to_bits());
                    ambient.cooldown = 10.0;
                    ambient.activity = AmbientActivity::Wandering;
                } else {
                    ambient.activity = AmbientActivity::StandingUp {
                        seat_idx,
                        seat_pos,
                        seat_yaw,
                        remaining,
                    };
                }
            }
            AmbientActivity::ChattingWithVendor {
                vendor,
                mut remaining,
                mut next_gesture_in,
                mut speaking,
            } => {
                remaining -= dt;
                next_gesture_in -= dt;
                if remaining <= 0.0 {
                    body.cutscene_anim.retire_current();
                    body.look_at_target = Some(None);
                    if let Ok((_, _, mut v_body)) = vendor_q.get_mut(vendor) {
                        v_body.cutscene_anim.retire_current();
                        v_body.look_at_target = Some(None);
                    }
                    pop_area
                        .vendor_registry
                        .release_by_visitor(entity.to_bits());
                    ambient.cooldown = 8.0;
                    ambient.activity = AmbientActivity::Wandering;
                } else {
                    patrol.pause_remaining = patrol.pause_remaining.max(0.4);
                    loco.moving = false;
                    if next_gesture_in <= 0.0 {
                        speaking = !speaking;
                        if !AMBIENT_TALK_CLIPS.is_empty() {
                            let idx =
                                (next_rand(&mut pop_area.rng) as usize) % AMBIENT_TALK_CLIPS.len();
                            if speaking {
                                let len = play_clip_on_body(
                                    &mut body,
                                    &mut gestures,
                                    install,
                                    clip_names,
                                    AMBIENT_TALK_CLIPS[idx],
                                )
                                .unwrap_or(2.2);
                                next_gesture_in = len + 0.3;
                            } else if let Ok((_, _, mut v_body)) = vendor_q.get_mut(vendor) {
                                let len = play_clip_on_body(
                                    &mut v_body,
                                    &mut gestures,
                                    install,
                                    clip_names,
                                    AMBIENT_TALK_CLIPS[idx],
                                )
                                .unwrap_or(2.2);
                                next_gesture_in = len + 0.3;
                            } else {
                                next_gesture_in = 2.0;
                            }
                        } else {
                            next_gesture_in = 2.0;
                        }
                    }
                    ambient.activity = AmbientActivity::ChattingWithVendor {
                        vendor,
                        remaining,
                        next_gesture_in,
                        speaking,
                    };
                }
            }
        }
    }

    // Step 2: Start new ambient activities for eligible paused Wandering NPCs.
    let mut newly_claimed_chat: HashSet<u64> = HashSet::new();
    for (entity, npc, mut ambient, mut patrol, mut transform, _loco, mut body) in &mut crowd_q {
        if ambient.activity != AmbientActivity::Wandering
            || ambient.cooldown > 0.0
            || patrol.pause_remaining <= 0.35
            || newly_claimed_chat.contains(&entity.to_bits())
        {
            continue;
        }
        let Some(zone_def) = area_def.zones.get(npc.zone_index) else {
            continue;
        };
        let pos = transform.translation;
        let roll = rand_f32(&mut pop_area.rng);

        if zone_def.name == "cantina" {
            if roll < 0.32
                && !seat_positions.is_empty()
                && let Some(seat_idx) = pop_area.seat_registry.claim_nearest_free(
                    entity.to_bits(),
                    [pos.x, pos.y, pos.z],
                    &seat_positions,
                    24.0 * 24.0,
                )
            {
                let seat = cantina_seats[seat_idx];
                body.cutscene_anim.retire_current();
                ambient.activity = AmbientActivity::WalkingToSeat {
                    seat_idx,
                    seat_pos: Vec3::from(seat.position),
                    seat_yaw: seat.yaw_deg,
                    timeout: 12.0,
                };
                continue;
            }
            if roll < 0.65
                && let Some(partner_key) = sim::pop::pick_chat_partner(
                    entity.to_bits(),
                    [pos.x, pos.y, pos.z],
                    &chat_candidates,
                    3.2 * 3.2,
                )
                && !newly_claimed_chat.contains(&partner_key)
                && let Some(&partner_entity) = entity_by_key.get(&partner_key)
            {
                newly_claimed_chat.insert(entity.to_bits());
                newly_claimed_chat.insert(partner_key);
                let duration = 6.0 + rand_f32(&mut pop_area.rng) * 4.0;
                patrol.pause_remaining = duration;
                body.look_at_target = Some(Some(partner_entity));
                ambient.activity = AmbientActivity::ChattingWithNpc {
                    partner: partner_entity,
                    remaining: duration,
                    next_gesture_in: 0.2,
                    speaking: false,
                };
                new_chats.push((entity, partner_entity, duration));
                continue;
            }
        } else if roll < 0.40 {
            // Shopping zone: try to chat with a nearby stationary vendor NPC.
            let mut best_vendor: Option<(Entity, Vec3, f32)> = None;
            for (v_entity, v_tf, v_body) in &vendor_q {
                if !is_shopping_vendor(v_body)
                    || pop_area.vendor_registry.is_busy(v_entity.to_bits())
                {
                    continue;
                }
                let vp = v_tf.translation;
                if (vp.y - pos.y).abs() > 1.5 {
                    continue;
                }
                let d2 = Vec3::new(vp.x - pos.x, 0.0, vp.z - pos.z).length_squared();
                if d2 <= 6.5 * 6.5 && best_vendor.is_none_or(|(_, _, bd)| d2 < bd) {
                    best_vendor = Some((v_entity, vp, d2));
                }
            }
            if let Some((v_entity, v_pos, _)) = best_vendor
                && pop_area
                    .vendor_registry
                    .claim_vendor(v_entity.to_bits(), entity.to_bits())
            {
                let duration = 6.0 + rand_f32(&mut pop_area.rng) * 4.0;
                patrol.pause_remaining = duration;
                transform.rotation = face_yaw(pos, v_pos);
                body.look_at_target = Some(Some(v_entity));
                if let Ok((_, _, mut v_body)) = vendor_q.get_mut(v_entity) {
                    v_body.look_at_target = Some(Some(entity));
                }
                ambient.activity = AmbientActivity::ChattingWithVendor {
                    vendor: v_entity,
                    remaining: duration,
                    next_gesture_in: 0.2,
                    speaking: false,
                };
                continue;
            }
        } else if roll < 0.68
            && let Some(partner_key) = sim::pop::pick_chat_partner(
                entity.to_bits(),
                [pos.x, pos.y, pos.z],
                &chat_candidates,
                3.2 * 3.2,
            )
            && !newly_claimed_chat.contains(&partner_key)
            && let Some(&partner_entity) = entity_by_key.get(&partner_key)
        {
            newly_claimed_chat.insert(entity.to_bits());
            newly_claimed_chat.insert(partner_key);
            let duration = 6.0 + rand_f32(&mut pop_area.rng) * 4.0;
            patrol.pause_remaining = duration;
            body.look_at_target = Some(Some(partner_entity));
            ambient.activity = AmbientActivity::ChattingWithNpc {
                partner: partner_entity,
                remaining: duration,
                next_gesture_in: 0.2,
                speaking: false,
            };
            new_chats.push((entity, partner_entity, duration));
            continue;
        }

        // Fallback: play a short standing idle/emote animation.
        if !AMBIENT_EMOTE_CLIPS.is_empty() {
            let idx = (next_rand(&mut pop_area.rng) as usize) % AMBIENT_EMOTE_CLIPS.len();
            if let Some(len) = play_clip_on_body(
                &mut body,
                &mut gestures,
                install,
                clip_names,
                AMBIENT_EMOTE_CLIPS[idx],
            ) {
                patrol.pause_remaining = patrol.pause_remaining.max(len.min(3.5));
                ambient.activity = AmbientActivity::IdleEmote {
                    remaining: len.min(3.5),
                };
            }
        }
    }

    // Step 3: Apply mutual partner state and cleanup for NPC-to-NPC chats.
    for target in clear_look_targets {
        if let Ok((_, _, _, _, _, _, mut body)) = crowd_q.get_mut(target) {
            body.look_at_target = Some(None);
        }
    }
    for (initiator, partner, duration) in new_chats {
        let init_pos = crowd_q
            .get(initiator)
            .ok()
            .map(|(_, _, _, _, tf, _, _)| tf.translation);
        let part_pos = crowd_q
            .get(partner)
            .ok()
            .map(|(_, _, _, _, tf, _, _)| tf.translation);
        if let (Some(ip), Some(pp)) = (init_pos, part_pos) {
            if let Ok((_, _, _, _, mut tf, _, _)) = crowd_q.get_mut(initiator) {
                tf.rotation = face_yaw(ip, pp);
            }
            if let Ok((_, _, mut amb, mut pat, mut tf, _, mut body)) = crowd_q.get_mut(partner) {
                pat.pause_remaining = duration;
                tf.rotation = face_yaw(pp, ip);
                body.look_at_target = Some(Some(initiator));
                amb.activity = AmbientActivity::ChattingWithNpc {
                    partner: initiator,
                    remaining: duration,
                    next_gesture_in: 1.4,
                    speaking: true,
                };
            }
        }
    }
}

/// Syncs `SimPopCombat` positions and `PopBehavior` state machines with `sim::World`.
pub fn step_pop_combat(
    mut game: ResMut<Game>,
    mut combat_q: Query<(&SimPopNpc, &mut SimPopCombat, &Transform)>,
) {
    if game.menu.gameplay.sim_pop == 0 {
        return;
    }
    let (player_pos_cm, player_in_combat, player_target) = game
        .world
        .unit(crate::PLAYER)
        .map_or(([0, 0, 0], false, None), |p| {
            (p.position, p.in_combat, p.target)
        });
    let player_bevy = viewer::to_bevy(player_pos_cm);
    for (npc, mut combat, tf) in &mut combat_q {
        let pos_cm = [
            (tf.translation.x * 100.0) as i32,
            (-tf.translation.z * 100.0) as i32,
            (tf.translation.y * 100.0) as i32,
        ];
        if let Some(u) = game.world.units.iter_mut().find(|u| u.id == combat.sim_id) {
            u.position = pos_cm;
        }
        let dist_sq = tf.translation.distance_squared(player_bevy);
        let sim_id = combat.sim_id;
        let home_anchor = combat.home_anchor;
        step_pop_combat_behavior(
            &mut game.world,
            sim_id,
            npc.archetype,
            &mut combat.behavior,
            home_anchor,
            player_pos_cm,
            player_in_combat,
            player_target,
            dist_sq,
            DESPAWN_RADIUS_SQ,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combat_squad_quester_and_pvp_standin_wire_pop_behavior_and_non_lethal_clamp() {
        let mut world = sim::World::default();
        let mob_id = play::EntityId(500);
        let mut mob = sim::Unit::new(mob_id, 10_000, [1_000, 0, 0], true);
        mob.quest_protected = true;
        world.units.push(mob);

        // CombatSquad spawns as FriendlyPop with non-lethal 50% floor.
        let squad_id = sim_pop_entity_id(1, 0);
        let mut squad_behavior = spawn_sim_pop_unit(
            &mut world,
            squad_id,
            sim::PopArchetype::CombatSquad,
            [900, 0, 0],
            10,
            0,
            0,
        )
        .expect("CombatSquad has PopBehavior");
        assert!(matches!(squad_behavior, sim::PopBehavior::Patrol { .. }));
        assert_eq!(
            world.unit(squad_id).unwrap().alignment,
            sim::Alignment::FriendlyPop
        );
        assert_eq!(
            world
                .unit(squad_id)
                .unwrap()
                .brain
                .as_ref()
                .unwrap()
                .non_lethal_floor_pct,
            Some(50)
        );

        // Quester spawns in TrekOut and transitions to AssistPlayer -> ReturnToHub -> DespawnOffscreen.
        let quester_id = sim_pop_entity_id(2, 0);
        let mut quester_behavior = spawn_sim_pop_unit(
            &mut world,
            quester_id,
            sim::PopArchetype::Quester,
            [200, 0, 0],
            10,
            0,
            0,
        )
        .expect("Quester has PopBehavior");
        assert!(matches!(quester_behavior, sim::PopBehavior::TrekOut { .. }));

        // Player enters combat within 25 m targeting the quest-protected mob.
        step_pop_combat_behavior(
            &mut world,
            quester_id,
            sim::PopArchetype::Quester,
            &mut quester_behavior,
            [0, 0, 0],
            [0, 0, 0],
            true,
            Some(mob_id),
            4.0,
            DESPAWN_RADIUS_SQ,
        );
        assert_eq!(
            quester_behavior,
            sim::PopBehavior::AssistPlayer {
                player: crate::PLAYER
            }
        );
        // Mob is not yet engaged_by_player, so non-lethal floor remains 50%.
        assert_eq!(
            world
                .unit(quester_id)
                .unwrap()
                .brain
                .as_ref()
                .unwrap()
                .non_lethal_floor_pct,
            Some(50)
        );

        // Once player engages the mob, can_kill allows lethal damage and floor lifts.
        world
            .units
            .iter_mut()
            .find(|u| u.id == mob_id)
            .unwrap()
            .engaged_by_player = true;
        step_pop_combat_behavior(
            &mut world,
            quester_id,
            sim::PopArchetype::Quester,
            &mut quester_behavior,
            [0, 0, 0],
            [0, 0, 0],
            true,
            Some(mob_id),
            4.0,
            DESPAWN_RADIUS_SQ,
        );
        assert_eq!(
            world
                .unit(quester_id)
                .unwrap()
                .brain
                .as_ref()
                .unwrap()
                .non_lethal_floor_pct,
            None
        );

        // Combat ends -> ReturnToHub -> DespawnOffscreen when beyond despawn radius.
        step_pop_combat_behavior(
            &mut world,
            quester_id,
            sim::PopArchetype::Quester,
            &mut quester_behavior,
            [0, 0, 0],
            [0, 0, 0],
            false,
            None,
            4.0,
            DESPAWN_RADIUS_SQ,
        );
        assert!(matches!(
            quester_behavior,
            sim::PopBehavior::ReturnToHub { .. }
        ));
        step_pop_combat_behavior(
            &mut world,
            quester_id,
            sim::PopArchetype::Quester,
            &mut quester_behavior,
            [0, 0, 0],
            [0, 0, 0],
            false,
            None,
            DESPAWN_RADIUS_SQ + 100.0,
            DESPAWN_RADIUS_SQ,
        );
        assert_eq!(quester_behavior, sim::PopBehavior::DespawnOffscreen);

        // PvpStandin spawns as Alignment::PvpStandin with lethal (None) floor and staggerable = false.
        let pvp_id = sim_pop_entity_id(3, 0);
        let pvp_behavior = spawn_sim_pop_unit(
            &mut world,
            pvp_id,
            sim::PopArchetype::PvpStandin,
            [0, 0, 0],
            10,
            0,
            0,
        )
        .expect("PvpStandin has PopBehavior");
        assert!(matches!(pvp_behavior, sim::PopBehavior::RoamPvpZone { .. }));
        let pvp_unit = world.unit(pvp_id).unwrap();
        assert_eq!(pvp_unit.alignment, sim::Alignment::PvpStandin);
        assert!(!pvp_unit.staggerable);
        assert_eq!(pvp_unit.brain.as_ref().unwrap().non_lethal_floor_pct, None);

        // Non-lethal clamp holds unengaged target at 50% and releases when engaged.
        assert_eq!(
            sim::pop::clamp_non_lethal_hp(0, 10_000, Some(50), false),
            5_000
        );
        assert_eq!(sim::pop::clamp_non_lethal_hp(0, 10_000, Some(50), true), 0);

        despawn_sim_pop_unit(&mut world, squad_id);
        assert!(world.unit(squad_id).is_none());
        let _ = &mut squad_behavior;
    }
}
