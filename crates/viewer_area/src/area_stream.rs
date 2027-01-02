//! Area loading, terrain/water/prop chunk streaming, occlusion, and NPC streaming.

pub mod dormant;
pub mod load_marks;
pub mod model_work;
pub mod move_points;
pub mod object_use;
pub mod open_rooms;
pub mod room_effects;
pub mod sky_light;
pub mod view_ahead;

use super::*;
use crate::prop_pace::Pace;
use fmt_swtor::lod_schema::{LEVELS, distance_scale};
use swtor_world::models::ModelLevels;
use viewer_lighting::shadow_casters::{NoLampShadow, NoSunShadow, ShadowCasterKind};

/// The bounty hunter's ship interior, which the options screen uses as its
/// test spawn.
pub const BOUNTY_HUNTER_SHIP: &str = "4611686051849071023";

#[derive(Component)]
pub struct TargetMarker;

/// Render layer for main-camera-occluded props that must continue casting
/// shadows. `MainCamera` renders `[0, 2]` (excluding `14`), while the sun and
/// the lamps that cast shadows render `[0, 14]`.
pub use viewer_lighting::SHADOW_ONLY_RENDER_LAYER;

/// Owning lowercase room name for a static area prop.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct PropRoom(pub String);

/// Where a placed model is drawn, by its size on screen: the ball around the
/// whole model's box in the world, and the surface distances the part is
/// drawn between. The distances are for a [`distance_scale`] of 1, so a new
/// window height or field of view needs no new component. [`occlude`] applies
/// it, with no crossfade, as the game does.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct PropDetail {
    pub centre: Vec3,
    pub radius: f32,
    /// Drawn past this distance (0 for the finest level).
    pub start: f32,
    /// Drawn up to and including this distance.
    pub end: f32,
    /// The model draws no coarser level past `end`, so the whole model is too
    /// small on screen there.
    pub last_level: bool,
}

impl PropDetail {
    /// A part drawn between two thresholds of its model's schema, for a model
    /// that fills `bounds` in the world. It counts as the model's last level.
    pub fn new(bounds: &Box3, (start, end): (f32, f32)) -> PropDetail {
        let radius = Vec3::from(bounds.half()).length();
        PropDetail {
            centre: Vec3::from(bounds.centre()),
            radius,
            start: start * radius,
            end: end * radius,
            last_level: true,
        }
    }

    /// The detail of props merged into one mesh. The batch is drawn while any
    /// of its props would be drawn on its own.
    pub fn batch(centre: Vec3, props: impl Iterator<Item = PropDetail>) -> PropDetail {
        let mut out = PropDetail {
            centre,
            radius: 0.0,
            start: 0.0,
            end: 0.0,
            last_level: true,
        };
        for prop in props {
            let reach = prop.centre.distance(centre) + prop.radius;
            out.radius = out.radius.max(reach);
            out.end = out.end.max(prop.end);
        }
        out
    }

    /// The distance from `eye` to the ball's surface.
    fn distance(&self, eye: Vec3) -> f32 {
        (self.centre.distance(eye) - self.radius).max(1e-4)
    }

    /// Whether the part is drawn for a camera at `eye`.
    pub fn drawn(&self, eye: Vec3, scale: f32) -> bool {
        let distance = self.distance(eye);
        distance > self.start * scale && distance <= self.end * scale
    }

    /// Whether the part is left out for a camera at `eye` only because its
    /// model is too small on screen. A part that gives way to another level
    /// of its model is not, because the other level stands in for it.
    fn too_small(&self, eye: Vec3, scale: f32) -> bool {
        self.last_level && self.distance(eye) > self.end * scale
    }
}

/// The meshes of every level of detail of one prop, on one entity.
/// [`occlude`] swaps them in place by the prop's [`PropDetail`], instead of
/// one entity per level.
#[derive(Component, Clone)]
pub struct PropLod {
    pub levels: [Option<Handle<Mesh>>; LEVELS],
    /// The surface distance each level is drawn up to, as in
    /// [`PropDetail::end`]. 0 for a level that is never drawn.
    pub ends: [f32; LEVELS],
    pub active: u8,
}

impl PropLod {
    /// The level to draw at a surface distance. Past the last level's end the
    /// prop is not drawn, and the level it has stays.
    fn level_at(&self, distance: f32, scale: f32) -> u8 {
        (0..LEVELS)
            .find(|&level| self.levels[level].is_some() && distance <= self.ends[level] * scale)
            .map_or(self.active, |level| level as u8)
    }
}

/// Per-room broad PVS list (`RoomMeta::visible_rooms`) read from `<room>.dat`
/// section 1, keyed by lowercase room name.
#[derive(Resource, Default, Clone)]
pub struct RoomPvs {
    pub visible_rooms: std::collections::HashMap<String, Vec<String>>,
}

/// A placed prop the frame may hide, with the box it fills: the grid rasters
/// it when it is solid enough to hide others, and tests it on itself.
#[derive(Component)]
pub struct AreaProp {
    pub bounds: Box3,
    pub occluder: Option<Occluder>,
}

/// A placeable that travels a looping path ([`swtor_story::placeables::placeable_loops`]).
#[derive(Component)]
pub struct PathMover {
    pub path: std::sync::Arc<swtor_story::placeables::PathLoop>,
    pub scale: Vec3,
}

/// A model of a lift or moving platform
/// ([`swtor_story::placeables::placeable_platforms`]).
#[derive(Component)]
pub struct PlatformMover {
    pub path: std::sync::Arc<swtor_world::platforms::PlatformPath>,
    /// Where the model sits on the platform.
    pub local: fmt_swtor::math::Transform,
    pub scale: Vec3,
}

impl PlatformMover {
    /// Where the model is drawn when the platforms have run for `secs`.
    pub fn transform(&self, secs: f64) -> Transform {
        let at: fmt_swtor::math::Transform = self.path.at(secs).then(self.local);
        let [x, y, z, w] = at.rotation.to_xyzw();
        Transform::from_translation(viewer::area_to_bevy(at.translation))
            .with_rotation(Quat::from_xyzw(x, y, z, w))
            .with_scale(self.scale)
    }
}

/// How long a path mover takes from one point to the next, in seconds.
/// [verify] The path holds no speed; this is close to the Jedi Temple
/// holocrons' slow drift in the game.
pub const PATH_SEGMENT_SECONDS: f32 = 8.0;

/// Where a looping path has its traveller `t` seconds in: a smooth curve
/// through the points (Catmull-Rom), turned between each point's turn.
pub fn path_pose(points: &[([f32; 3], [f32; 3])], t: f32) -> (Vec3, Quat) {
    let n = points.len();
    if n == 0 {
        return (Vec3::ZERO, Quat::IDENTITY);
    }
    if n == 1 {
        return (
            Vec3::from(points[0].0),
            viewer::model::placement_rotation(points[0].1),
        );
    }
    let u = (t / PATH_SEGMENT_SECONDS).rem_euclid(n as f32);
    let i = (u.floor() as usize) % n;
    let f = u - u.floor();
    let p = |k: usize| Vec3::from(points[(i + n + k - 1) % n].0);
    let (p0, p1, p2, p3) = (p(0), p(1), p(2), p(3));
    let (f2, f3) = (f * f, f * f * f);
    let at = 0.5
        * ((2.0 * p1)
            + (p2 - p0) * f
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * f2
            + (3.0 * p1 - p0 - 3.0 * p2 + p3) * f3);
    let a = viewer::model::placement_rotation(points[i].1);
    let b = viewer::model::placement_rotation(points[(i + 1) % n].1);
    (at, a.slerp(b, f))
}

/// How far a destroyable placeable's model parts may stand from its
/// spawner and still be its own (a `dyn.` record's visuals sit about it).
const DESTROYABLE_REACH_M: f32 = 2.5;

/// The interactable id of an area's first placeable; the others follow in
/// order.
const FIRST_PLACEABLE_ID: u64 = 1_000_000;

/// Moves every [`PathMover`] to where its loop has it now.
pub fn move_on_paths(time: Res<Time>, mut movers: Query<(&PathMover, &mut Transform)>) {
    let t = time.elapsed_secs();
    for (mover, mut transform) in &mut movers {
        let (at, turn) = path_pose(&mover.path.points, t);
        *transform = Transform::from_translation(at)
            .with_rotation(turn)
            .with_scale(mover.scale);
    }
}

/// Moves every [`PlatformMover`] to where the picture has its platform. Who
/// stands on it is drawn for the same moment ([`Walk::seen_feet`]).
pub fn move_platforms(
    walk: Option<Res<Walk>>,
    mut movers: Query<(&PlatformMover, &mut Transform)>,
) {
    let Some(walk) = walk else {
        return;
    };
    let secs: f64 = walk.seen_platform_secs();
    for (mover, mut transform) in &mut movers {
        *transform = mover.transform(secs);
    }
}

/// Resolved creature patrol and ambient wander routes for the current area.
#[derive(Resource, Default)]
pub struct AreaNpcPatrols(pub Vec<swtor_story::patrols::NpcPatrolRoute>);

/// Per-entity patrol state for friendly/neutral `AreaNpc` entities without a `sim::Unit`.
#[derive(Component)]
pub struct NpcPatrol {
    pub spawner_fqn: String,
    pub path_fqn: String,
    pub waypoints: Vec<swtor_story::patrols::PatrolWaypoint>,
    pub style: fmt_swtor::gom::known::PathTraversalStyle,
    pub speed_mps: f32,
    pub walking: bool,
    pub index: usize,
    pub dir: i8,
    pub pause_remaining: f32,
    pub paused: bool,
    pub finished: bool,
    pub motion: viewer::collision::Motion,
    pub stuck_secs: f32,
    pub rng_state: u32,
    /// Lazily resolved per-waypoint Hydra script FQNs (from `PatrolPathRecord`).
    pub waypoint_scripts: Option<Vec<Option<String>>>,
    /// Waypoint Hydra script waiting to fire `On Depart` once the pause finishes.
    pub pending_depart_script: Option<String>,
    /// Elapsed wait time at a paused waypoint for `On Owner Arrive` / `On Owner Overdue`.
    pub owner_wait_secs: f32,
    pub owner_arrived: bool,
    pub owner_overdue_fired: bool,
    /// The way the NPC turns once the route is done. One with such a way goes
    /// to the exact spot, as a group's places can be little more than a metre
    /// apart.
    pub face: Option<Quat>,
}

impl NpcPatrol {
    pub fn from_route(route: &swtor_story::patrols::NpcPatrolRoute, start_pos: [f32; 3]) -> Self {
        use fmt_swtor::gom::known::{PathSpeed, PathTraversalStyle};
        let (speed_mps, walking) = match route.speed {
            PathSpeed::Slow => (1.8, true),
            PathSpeed::Normal => (3.2, true),
            PathSpeed::Fast => (5.5, false),
        };
        let len = route.waypoints.len();
        let index = if len == 0 {
            0
        } else {
            route.start_index.min(len - 1)
        };
        let dir = if route.style == PathTraversalStyle::Backward {
            -1
        } else {
            1
        };
        let seed = (start_pos[0].to_bits() ^ start_pos[2].to_bits()) | 1;
        Self {
            spawner_fqn: route.spawner_fqn.clone(),
            path_fqn: route.path_fqn.clone(),
            waypoints: route.waypoints.clone(),
            style: route.style,
            speed_mps,
            walking,
            index,
            dir,
            pause_remaining: 0.0,
            paused: false,
            finished: len < 2,
            motion: viewer::collision::Motion {
                feet: bevy_to_area(Vec3::from(start_pos)),
                ..Default::default()
            },
            stuck_secs: 0.0,
            rng_state: seed,
            waypoint_scripts: None,
            pending_depart_script: None,
            owner_wait_secs: 0.0,
            owner_arrived: false,
            owner_overdue_fired: false,
            face: None,
        }
    }

    pub fn single_destination(
        spawner_fqn: String,
        start_pos: [f32; 3],
        dest: [f32; 3],
        walking: bool,
    ) -> Self {
        Self {
            spawner_fqn,
            path_fqn: String::new(),
            waypoints: vec![swtor_story::patrols::PatrolWaypoint {
                position: dest,
                rotation: [0.0, 0.0, 0.0],
                pause_secs: 0.0,
            }],
            style: fmt_swtor::gom::known::PathTraversalStyle::Forward,
            speed_mps: if walking { 2.0 } else { 5.5 },
            walking,
            index: 0,
            dir: 1,
            pause_remaining: 0.0,
            paused: false,
            finished: false,
            motion: viewer::collision::Motion {
                feet: bevy_to_area(Vec3::from(start_pos)),
                ..Default::default()
            },
            stuck_secs: 0.0,
            rng_state: 1,
            waypoint_scripts: Some(vec![None]),
            pending_depart_script: None,
            owner_wait_secs: 0.0,
            owner_arrived: false,
            owner_overdue_fired: false,
            face: None,
        }
    }

    fn advance(&mut self) {
        use fmt_swtor::gom::known::PathTraversalStyle;
        let len = self.waypoints.len();
        if len < 2 {
            self.finished = true;
            return;
        }
        match self.style {
            PathTraversalStyle::Forward => {
                if self.index + 1 < len {
                    self.index += 1;
                } else {
                    self.finished = true;
                }
            }
            PathTraversalStyle::Backward => {
                if self.index > 0 {
                    self.index -= 1;
                } else {
                    self.finished = true;
                }
            }
            PathTraversalStyle::Patrol => {
                if self.dir >= 0 {
                    if self.index + 1 < len {
                        self.index += 1;
                    } else {
                        self.dir = -1;
                        self.index = len.saturating_sub(2);
                    }
                } else if self.index > 0 {
                    self.index -= 1;
                } else {
                    self.dir = 1;
                    self.index = 1.min(len - 1);
                }
            }
            PathTraversalStyle::Circuit => {
                self.index = (self.index + 1) % len;
            }
            PathTraversalStyle::Random => {
                self.rng_state = self
                    .rng_state
                    .wrapping_mul(1_664_525)
                    .wrapping_add(1_013_904_223);
                let pick = (self.rng_state as usize) % (len - 1);
                self.index = if pick >= self.index { pick + 1 } else { pick };
            }
        }
    }
}

pub fn attach_npc_patrol(
    commands: &mut Commands,
    entity: Entity,
    spawner: &viewer::model::Spawner,
    patrols: &[swtor_story::patrols::NpcPatrolRoute],
    (install, catalog): (&tor_vfs::Install, &swtor_world::catalog::PrototypeCatalog),
) {
    if let Some(route) = swtor_story::patrols::match_spawner_patrol(patrols, spawner) {
        commands.entity(entity).insert((
            NpcPatrol::from_route(route, spawner.position),
            viewer_bodies::NpcLocomotion::default(),
        ));
        let hovers = catalog
            .spawned_records(install, spawner)
            .ok()
            .and_then(|records| records.into_iter().next())
            .and_then(|(record, _)| catalog.npc_extra(install, &record))
            .is_some_and(|npc| npc.ignores_grounding);
        if hovers {
            commands.entity(entity).insert(KeepsPlacedHeight);
        }
    }
}

/// Gives an NPC's body the idle its spawner, its room or its record names,
/// with the effect and the weapon that go with it. The looks its record makes
/// it always wear are read later, when the camera is near.
pub fn attach_placed_idle(
    commands: &mut Commands,
    entity: Entity,
    spawner: &viewer::model::Spawner,
    (install, catalog): (&tor_vfs::Install, &swtor_world::catalog::PrototypeCatalog),
) {
    if spawner.kind == viewer::model::SpawnerKind::Creature {
        commands
            .entity(entity)
            .insert(viewer_bodies::idle_effects::StandingLook(spawner.clone()));
    }
    let Some(idle) = catalog.idle_for_spawner(install, spawner) else {
        return;
    };
    if idle.anim.is_empty() && idle.effect.is_none() {
        return;
    }
    let mut npc = commands.entity(entity);
    npc.insert(viewer_bodies::placed_idle::PlacedIdle(idle.anim));
    if let Some(kind) = idle.weapon {
        npc.insert(viewer_bodies::placed_idle::IdleWeapon::new(kind));
    }
    if let Some(effect) = idle.effect {
        npc.insert(viewer_bodies::idle_effects::IdleEffect(effect));
    }
}

/// Marks a character whose record says it ignores the ground, such as one that
/// hovers. It keeps the height it was placed at while it walks its route.
#[derive(Component, Debug, Clone, Copy)]
pub struct KeepsPlacedHeight;

/// Resolves per-waypoint Hydra script FQNs for `path_fqn` from its `pth.*` record.
fn resolve_patrol_waypoint_scripts(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    path_fqn: &str,
    waypoint_count: usize,
) -> Vec<Option<String>> {
    if path_fqn.is_empty() || waypoint_count == 0 {
        return vec![None; waypoint_count];
    }
    let Ok(fields) = catalog.fields_by_name(install, path_fqn) else {
        return vec![None; waypoint_count];
    };
    let rec = fmt_swtor::gom::known::PatrolPathRecord::from_fields(&fields);
    let mut out = vec![None; waypoint_count];
    for (idx, pt) in rec.points.iter().enumerate() {
        if idx >= waypoint_count {
            break;
        }
        if let Some(hyd_id) = pt.hydra_id
            && hyd_id != 0
        {
            out[idx] = catalog.name_by_id(install, hyd_id).or_else(|| {
                catalog
                    .fields_and_name_by_id(install, hyd_id)
                    .ok()
                    .map(|(n, _)| n)
            });
        }
    }
    out
}

/// Steps friendly and neutral patrolling NPCs along their resolved routes,
/// firing Hydra patrol events (`On Arrive Instant`, `On Arrive`, `On Depart`,
/// `On Owner Arrive`, `On Owner Overdue`).
#[allow(clippy::too_many_arguments)]
pub fn step_npc_patrols(
    time: Res<Time>,
    game: Res<Game>,
    mut walk: Option<ResMut<Walk>>,
    area_play: Option<Res<AreaPlay>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    camera: Query<&Transform, (With<MainCamera>, Without<NpcPatrol>)>,
    mut npcs: Query<
        (
            Entity,
            &mut NpcPatrol,
            &mut Transform,
            &mut viewer_bodies::NpcLocomotion,
            &Visibility,
            Has<KeepsPlacedHeight>,
        ),
        Without<Body>,
    >,
    mut positions: Local<Vec<(Entity, Vec3)>>,
) {
    const ACTIVE_RADIUS_SQ: f32 = 120.0 * 120.0;
    const AVOID_RADIUS: f32 = 1.6;
    const OWNER_ARRIVE_RADIUS: f32 = 12.0;
    const OWNER_OVERDUE_SECS: f32 = 20.0;
    let dt = time.delta_secs().clamp(0.0, 0.1);
    if dt <= 0.0 {
        return;
    }
    if game.talk.is_some() {
        for (_, _, _, mut loco, _, _) in &mut npcs {
            loco.moving = false;
        }
        return;
    }
    let Some(walk) = walk.as_deref_mut() else {
        return;
    };
    let area_id = area_play.as_deref().map_or("", |a| a.id.as_str());
    let origin = if !walk.collision.is_empty() {
        area_to_bevy(walk.motion.feet)
    } else if let Ok(cam) = camera.single() {
        cam.translation
    } else {
        return;
    };

    positions.clear();
    for (entity, patrol, _, _, vis, _) in &npcs {
        if *vis == Visibility::Hidden {
            continue;
        }
        let pos = area_to_bevy(patrol.motion.feet);
        if pos.distance_squared(origin) <= ACTIVE_RADIUS_SQ {
            positions.push((entity, pos));
        }
    }

    let Walk {
        collision, body, ..
    } = walk;

    for (entity, mut patrol, mut transform, mut loco, vis, hovers) in &mut npcs {
        if *vis == Visibility::Hidden
            || patrol.finished
            || patrol.paused
            || patrol.waypoints.is_empty()
        {
            loco.moving = false;
            if patrol.finished
                && let Some(face) = patrol.face
            {
                let turn = 1.0 - (-dt * 10.0).exp();
                transform.rotation = transform.rotation.slerp(face, turn);
                if transform.rotation.angle_between(face) < 0.02 {
                    transform.rotation = face;
                    patrol.face = None;
                }
            }
            continue;
        }
        let current_pos = area_to_bevy(patrol.motion.feet);
        if current_pos.distance_squared(origin) > ACTIVE_RADIUS_SQ {
            loco.moving = false;
            continue;
        }
        // The record is read once the NPC is near enough to walk, because
        // nothing asks for the scripts before that.
        if patrol.waypoint_scripts.is_none()
            && let (Some(install), Some(catalog)) =
                (shared_install.as_deref(), shared_catalog.as_deref())
        {
            let scripts = resolve_patrol_waypoint_scripts(
                &install.0,
                &catalog.0,
                &patrol.path_fqn,
                patrol.waypoints.len(),
            );
            patrol.waypoint_scripts = Some(scripts);
        }
        if patrol.pause_remaining > 0.0 {
            patrol.pause_remaining = (patrol.pause_remaining - dt).max(0.0);
            patrol.owner_wait_secs += dt;
            if let Some(script) = patrol.pending_depart_script.clone() {
                let ctx = crate::hydra_runner::ActorContext {
                    self_actor: Some(patrol.path_fqn.clone()),
                    instigator: Some(patrol.spawner_fqn.clone()),
                    phase_owner: Some("player".to_string()),
                    source_entity: Some(entity),
                    self_pos: Some(current_pos.to_array()),
                    ..Default::default()
                };
                if !patrol.owner_arrived && current_pos.distance(origin) <= OWNER_ARRIVE_RADIUS {
                    patrol.owner_arrived = true;
                    crate::hydra_runner::enqueue_event(
                        &script,
                        "On Owner Arrive",
                        area_id,
                        false,
                        ctx.clone(),
                    );
                } else if !patrol.owner_arrived
                    && !patrol.owner_overdue_fired
                    && patrol.owner_wait_secs >= OWNER_OVERDUE_SECS
                {
                    patrol.owner_overdue_fired = true;
                    crate::hydra_runner::enqueue_event(
                        &script,
                        "On Owner Overdue",
                        area_id,
                        false,
                        ctx,
                    );
                }
            }
            if patrol.pause_remaining <= 0.0
                && let Some(script) = patrol.pending_depart_script.take()
            {
                let ctx = crate::hydra_runner::ActorContext {
                    self_actor: Some(patrol.path_fqn.clone()),
                    instigator: Some(patrol.spawner_fqn.clone()),
                    phase_owner: Some("player".to_string()),
                    source_entity: Some(entity),
                    self_pos: Some(current_pos.to_array()),
                    ..Default::default()
                };
                crate::hydra_runner::enqueue_event(&script, "On Depart", area_id, false, ctx);
            }
            loco.moving = false;
            continue;
        }

        let wp_idx = patrol.index;
        let wp = &patrol.waypoints[wp_idx];
        let goal = Vec3::from(wp.position);
        let to_goal = Vec3::new(goal.x - current_pos.x, 0.0, goal.z - current_pos.z);
        let dist = to_goal.length();
        let goal_occupied = positions.iter().any(|&(other, other_pos)| {
            other != entity
                && (other_pos.x - goal.x).powi(2) + (other_pos.z - goal.z).powi(2) < 1.2 * 1.2
        });
        let player_at_goal = (origin.x - goal.x).hypot(origin.z - goal.z) < 1.2;
        let arrive_dist = match (patrol.face.is_some(), goal_occupied) {
            (true, _) if !player_at_goal => 0.1,
            (true, _) | (false, true) => 1.4,
            (false, false) => 0.8,
        };
        if dist <= arrive_dist {
            let pause_secs = wp.pause_secs;
            let wp_script = patrol
                .waypoint_scripts
                .as_ref()
                .and_then(|s| s.get(wp_idx))
                .and_then(|s| s.clone());
            if let Some(ref script) = wp_script {
                let ctx = crate::hydra_runner::ActorContext {
                    self_actor: Some(patrol.path_fqn.clone()),
                    instigator: Some(patrol.spawner_fqn.clone()),
                    phase_owner: Some("player".to_string()),
                    source_entity: Some(entity),
                    self_pos: Some(current_pos.to_array()),
                    ..Default::default()
                };
                // Spec §4.2: `On Arrive Instant` fires first, then `On Arrive`.
                crate::hydra_runner::enqueue_event(
                    script,
                    "On Arrive Instant",
                    area_id,
                    false,
                    ctx.clone(),
                );
                crate::hydra_runner::enqueue_event(
                    script,
                    "On Arrive",
                    area_id,
                    false,
                    ctx.clone(),
                );
                if pause_secs <= 0.0 {
                    crate::hydra_runner::enqueue_event(script, "On Depart", area_id, false, ctx);
                } else {
                    patrol.pending_depart_script = Some(script.clone());
                }
            }
            patrol.pause_remaining = pause_secs;
            patrol.owner_wait_secs = 0.0;
            patrol.owner_arrived = false;
            patrol.owner_overdue_fired = false;
            patrol.stuck_secs = 0.0;
            patrol.advance();
            loco.moving = false;
            continue;
        }

        let dir = to_goal / dist;
        let right = Vec3::new(-dir.z, 0.0, dir.x);
        let mut avoid = Vec3::ZERO;
        let check_avoid = |avoid: &mut Vec3, other_pos: Vec3| {
            let diff = Vec3::new(
                current_pos.x - other_pos.x,
                0.0,
                current_pos.z - other_pos.z,
            );
            let d = diff.length();
            if d > 1e-4 && d < AVOID_RADIUS {
                let strength = (AVOID_RADIUS - d) / AVOID_RADIUS;
                *avoid += (diff / d) * strength;
                // Right-hand passing bias when the obstacle is ahead.
                let to_other = -diff;
                if to_other.dot(dir) > 0.0 {
                    *avoid += right * (0.5 * strength);
                }
            }
        };
        // The others of a group stand close to one's own spot, so nobody gives
        // way to them on the last steps to it.
        let at_own_spot = patrol.face.is_some() && dist < 2.5;
        for &(other, other_pos) in positions.iter() {
            if !at_own_spot && other != entity && (other_pos.y - current_pos.y).abs() < 2.0 {
                check_avoid(&mut avoid, other_pos);
            }
        }
        if (origin.y - current_pos.y).abs() < 2.0 {
            check_avoid(&mut avoid, origin);
        }
        let steer_dir = (dir + avoid * 1.4).normalize_or_zero();
        let steer_dir = if steer_dir.length_squared() > 1e-4 {
            steer_dir
        } else {
            dir
        };

        let step_dist = (patrol.speed_mps * dt).min(dist);
        let delta = Vec3::new(steer_dir.x * step_dist, 0.0, steer_dir.z * step_dist);
        let before = patrol.motion.feet;
        if hovers {
            patrol.motion.feet = before + bevy_to_area(delta);
        } else {
            collision.step(body, &mut patrol.motion, bevy_to_area(delta), dt);
        }
        let after = patrol.motion.feet;
        let moved_xz = ((after.x - before.x).powi(2) + (after.z - before.z).powi(2)).sqrt();

        if step_dist > 1e-4 && moved_xz < step_dist * 0.1 {
            patrol.stuck_secs += dt;
            if patrol.stuck_secs > 1.5 {
                patrol.stuck_secs = 0.0;
                patrol.advance();
                loco.moving = false;
                continue;
            }
        } else {
            patrol.stuck_secs = 0.0;
        }

        transform.translation = area_to_bevy(patrol.motion.feet);
        let target_rot = Quat::from_rotation_y(steer_dir.x.atan2(steer_dir.z));
        let turn_k = 1.0 - (-dt * 10.0).exp();
        transform.rotation = transform.rotation.slerp(target_rot, turn_k);
        loco.moving = moved_xz > 0.005;
        loco.walking = patrol.walking;
    }
}

fn actor_matches_name(candidate: &str, needle: &str) -> bool {
    if candidate.is_empty() || needle.is_empty() {
        return false;
    }
    candidate.eq_ignore_ascii_case(needle)
        || candidate
            .rsplit('.')
            .next()
            .is_some_and(|t| t.eq_ignore_ascii_case(needle))
        || needle
            .rsplit('.')
            .next()
            .is_some_and(|t| candidate.eq_ignore_ascii_case(t))
}

/// A body that a script can send somewhere, by its spawner and where that
/// stands. One who can fight is moved by the fight alone.
type ScriptedBody<'a> = (
    Option<&'a viewer_bodies::NpcSpawner>,
    Option<&'a move_points::NpcPlace>,
    Has<viewer_bodies::Body>,
);

/// Whether a script's command for `needle` is for the body `label` names. The
/// name of one placed character means its own body only.
fn is_body_of(
    label: &str,
    (spawner, place, fights): (
        Option<&viewer_bodies::NpcSpawner>,
        Option<&move_points::NpcPlace>,
        bool,
    ),
    needle: &str,
) -> bool {
    let (record, Some(wanted)) = crate::hydra_runner::owners::record_and_place(needle) else {
        return actor_matches_name(label, needle);
    };
    !fights
        && place.is_some_and(|place| place.0 == wanted)
        && spawner.is_some_and(|spawner| spawner.0.eq_ignore_ascii_case(record))
}

fn resolve_world_dest(game: &Game, dest: &str) -> Option<[f32; 3]> {
    let key = dest.trim().to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    if key == "player" || key == "instigator" || key == "phase owner" {
        return game
            .world
            .unit(viewer::PLAYER)
            .map(|u| to_bevy(u.position).to_array());
    }
    if let Ok(markers) = crate::hydra_runner::markers().lock()
        && let Some(m) = markers.get(&key)
    {
        return Some(m.at);
    }
    if let (record, Some(place)) = crate::hydra_runner::owners::record_and_place(dest)
        && let Some(npc) = game
            .npcs
            .iter()
            .find(|n| n.position == place && n.record.eq_ignore_ascii_case(record))
    {
        return Some(to_bevy(npc.stands_at()).to_array());
    }
    if let Some(npc) = game
        .npcs
        .iter()
        .find(|n| actor_matches_name(&n.record, dest) || actor_matches_name(&n.name, dest))
    {
        return Some(to_bevy(npc.stands_at()).to_array());
    }
    if let Some(item) = game
        .interactables
        .iter()
        .find(|i| actor_matches_name(&i.record, dest) || actor_matches_name(&i.name, dest))
    {
        return Some(item.position);
    }
    None
}

/// Drains Hydra [`crate::hydra_runner::MovementCommand`] and
/// [`crate::hydra_runner::VisibilityCommand`] queues into live NPC patrols,
/// actor transforms, and entity visibility.
#[allow(clippy::too_many_arguments)]
pub fn consume_hydra_movement_and_visibility(
    mut commands: Commands,
    mut game: ResMut<Game>,
    area_patrols: Option<Res<AreaNpcPatrols>>,
    area_points: Option<Res<move_points::AreaMovePoints>>,
    movable: Query<move_points::Movable>,
    mut phase_state: Option<ResMut<openhero_state::phases::PhaseState>>,
    mut patrols: Query<(&mut NpcPatrol, &mut Transform, ScriptedBody)>,
    mut skinned: Query<
        (
            Entity,
            &mut Transform,
            &mut Visibility,
            Option<&Name>,
            ScriptedBody,
        ),
        (With<viewer_bodies::SkinnedBody>, Without<NpcPatrol>),
    >,
    mut named_entities: Query<
        (&Name, &mut Visibility),
        (Without<viewer_bodies::SkinnedBody>, Without<NpcPatrol>),
    >,
) {
    use crate::hydra_runner::{MovementCommand, VisibilityCommand};

    for cmd in crate::hydra_runner::take_movement_commands() {
        let is_walk_to = matches!(&cmd, MovementCommand::WalkTo { .. });
        match cmd {
            MovementCommand::WalkTo { target, dest } | MovementCommand::RunTo { target, dest } => {
                let walking = is_walk_to;
                let Some(dest_pos) = resolve_world_dest(&game, &dest) else {
                    info!("hydra_move: unresolved destination '{dest}' for {target:?}");
                    continue;
                };
                let needle = target.as_deref().unwrap_or("");
                let mut applied = false;
                for (mut patrol, tf, body) in &mut patrols {
                    if needle.is_empty() || is_body_of(&patrol.spawner_fqn, body, needle) {
                        *patrol = NpcPatrol::single_destination(
                            patrol.spawner_fqn.clone(),
                            tf.translation.to_array(),
                            dest_pos,
                            walking,
                        );
                        applied = true;
                    }
                }
                if !applied {
                    for (entity, tf, _, name, body) in &skinned {
                        let label = name.map(|n| n.as_str()).unwrap_or("");
                        let matches = needle.is_empty() || is_body_of(label, body, needle);
                        if matches {
                            commands.entity(entity).insert((
                                NpcPatrol::single_destination(
                                    label.to_string(),
                                    tf.translation.to_array(),
                                    dest_pos,
                                    walking,
                                ),
                                viewer_bodies::NpcLocomotion::default(),
                            ));
                            applied = true;
                        }
                    }
                }
                if !applied {
                    info!("hydra_move: no entity matched target '{needle}' for move to '{dest}'");
                }
            }
            MovementCommand::SetFacing { target, facing } => {
                if facing.trim().eq_ignore_ascii_case("current") {
                    continue;
                }
                let Some(face_pos) = resolve_world_dest(&game, &facing) else {
                    continue;
                };
                let needle = target.as_deref().unwrap_or("");
                if needle.is_empty() || needle.eq_ignore_ascii_case("player") {
                    if let Some(me) = game.world.unit(viewer::PLAYER) {
                        let p = to_bevy(me.position);
                        let dx = face_pos[0] - p.x;
                        let dz = face_pos[2] - p.z;
                        if dx * dx + dz * dz > 1e-4 {
                            let yaw = dx.atan2(-dz).rem_euclid(std::f32::consts::TAU);
                            game.facing = yaw;
                            game.body_yaw = yaw;
                        }
                    }
                } else {
                    for (patrol, mut tf, body) in &mut patrols {
                        if is_body_of(&patrol.spawner_fqn, body, needle) {
                            let dx = face_pos[0] - tf.translation.x;
                            let dz = face_pos[2] - tf.translation.z;
                            if dx * dx + dz * dz > 1e-4 {
                                tf.rotation = Quat::from_rotation_y(dx.atan2(dz));
                            }
                        }
                    }
                    for (_, mut tf, _, name, body) in &mut skinned {
                        let label = name.map_or("", |n| n.as_str());
                        if is_body_of(label, body, needle) {
                            let dx = face_pos[0] - tf.translation.x;
                            let dz = face_pos[2] - tf.translation.z;
                            if dx * dx + dz * dz > 1e-4 {
                                tf.rotation = Quat::from_rotation_y(dx.atan2(dz));
                            }
                        }
                    }
                }
            }
            MovementCommand::UseWalkPath { target, path } => {
                let Some(route) = area_patrols.as_deref().and_then(|ap| {
                    ap.0.iter()
                        .find(|r| actor_matches_name(&r.path_fqn, &path))
                        .cloned()
                }) else {
                    info!("hydra_move: Use Walk Path '{path}' not found in current area");
                    continue;
                };
                let needle = target.as_deref().unwrap_or("");
                let mut applied = false;
                for (mut patrol, tf, body) in &mut patrols {
                    if needle.is_empty() || is_body_of(&patrol.spawner_fqn, body, needle) {
                        *patrol = NpcPatrol::from_route(&route, tf.translation.to_array());
                        applied = true;
                    }
                }
                if !applied {
                    for (entity, tf, _, name, body) in &skinned {
                        let label = name.map_or("", |n| n.as_str());
                        if needle.is_empty() || is_body_of(label, body, needle) {
                            commands.entity(entity).insert((
                                NpcPatrol::from_route(&route, tf.translation.to_array()),
                                viewer_bodies::NpcLocomotion::default(),
                            ));
                        }
                    }
                }
            }
            MovementCommand::PauseWalkPath { target } => {
                let needle = target.as_deref().unwrap_or("");
                for (mut patrol, _, body) in &mut patrols {
                    if needle.is_empty() || is_body_of(&patrol.spawner_fqn, body, needle) {
                        patrol.paused = true;
                    }
                }
            }
            MovementCommand::ResumeWalkPath { target } => {
                let needle = target.as_deref().unwrap_or("");
                for (mut patrol, _, body) in &mut patrols {
                    if needle.is_empty() || is_body_of(&patrol.spawner_fqn, body, needle) {
                        patrol.paused = false;
                    }
                }
            }
            MovementCommand::ClearWalkPath { target } => {
                let needle = target.as_deref().unwrap_or("");
                for (mut patrol, _, body) in &mut patrols {
                    if needle.is_empty() || is_body_of(&patrol.spawner_fqn, body, needle) {
                        patrol.waypoints.clear();
                        patrol.finished = true;
                        patrol.paused = false;
                        patrol.pending_depart_script = None;
                    }
                }
            }
            MovementCommand::UseMovePoint {
                target,
                near,
                point,
            } => {
                // One placed character goes to a point of its own.
                let (record, place) =
                    crate::hydra_runner::owners::record_and_place(target.as_deref().unwrap_or(""));
                let request = move_points::ToPoint {
                    target: record,
                    point: &point,
                    near: place.map(|at| to_bevy(at).to_array()).or(near),
                };
                move_points::send_to_points(
                    &mut commands,
                    &game,
                    area_points.as_deref(),
                    &request,
                    movable.iter(),
                );
            }
        }
    }

    for cmd in crate::hydra_runner::take_visibility_commands() {
        match cmd {
            VisibilityCommand::SetVisible { target, visible } => {
                if let Some(ps) = phase_state.as_deref_mut() {
                    ps.set_hydra_active(target, visible, None);
                } else {
                    let vis = if visible {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    };
                    for npc in &mut game.npcs {
                        if actor_matches_name(&npc.record, &target)
                            || actor_matches_name(&npc.name, &target)
                        {
                            npc.phased_out = !visible;
                        }
                    }
                    for (_, _, mut v, name, _) in &mut skinned {
                        if name.is_some_and(|n| actor_matches_name(n.as_str(), &target)) {
                            *v = vis;
                        }
                    }
                    for (name, mut v) in &mut named_entities {
                        if actor_matches_name(name.as_str(), &target) {
                            *v = vis;
                        }
                    }
                }
            }
            VisibilityCommand::SetDynPieceVisible {
                target,
                piece,
                visible,
            } => {
                if let Some(ps) = phase_state.as_deref_mut() {
                    ps.set_hydra_dyn_piece(target.clone(), piece.clone(), visible);
                }
                let vis = if visible {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
                let mut matched = 0usize;
                for (name, mut v) in &mut named_entities {
                    let s = name.as_str();
                    if actor_matches_name(s, &piece)
                        || (actor_matches_name(s, &target)
                            && s.to_ascii_lowercase().contains(&piece.to_ascii_lowercase()))
                    {
                        *v = vis;
                        matched += 1;
                    }
                }
                info!(
                    "hydra_vis: dyn piece {target}.{piece} visible={visible} ({matched} entity(ies))"
                );
            }
        }
    }
}

/// XZ cell size in metres for spatial chunk streaming of regular area props.
pub const PROP_CHUNK_SIZE: f32 = 80.0;

/// XZ cell size in metres for spatial chunk streaming of large structures
/// (buildings, cliffs, trees >= 12 m) which stay visible out to 500 m.
pub const LARGE_PROP_CHUNK_SIZE: f32 = 200.0;

/// Minimum prop bounding-box diagonal in metres to stream in the wider
/// large-structure tier instead of the regular 80 m tier.
pub const LARGE_PROP_DIAG: f32 = 12.0;

/// Props with a smaller bounding-box diagonal than this, in metres, cast no
/// shadow in the far cascades
/// ([`viewer_lighting::shadow_casters::ShadowCasterRadius`]).
const SMALL_CASTER_DIAG: f32 = 6.0;

/// Minimum prop bounding-box diagonal in metres to keep permanently spawned
/// across the whole planet (giant mountains, temples, distant skyline).
pub const LANDMARK_PROP_DIAG: f32 = 80.0;

/// Areas with more than this many managed props stream props in XZ chunks
/// around the camera instead of keeping tens of thousands of hidden entities
/// in the ECS world.
pub const PROP_STREAM_THRESHOLD: usize = 2000;

/// Blueprint for a deferred static area prop stored in [`PropChunks`].
pub struct PropBlueprint {
    pub mesh: Handle<Mesh>,
    pub aabb: Option<bevy::camera::primitives::Aabb>,
    pub transform: Transform,
    pub bounds: Box3,
    pub occluder: Option<Occluder>,
    pub material_name: Option<String>,
    /// The shadow maps it is drawn into.
    pub caster: ShadowCasterKind,
    /// The radius of the largest prop in a merged mesh.
    pub caster_radius: Option<f32>,
    /// At which distances it is drawn.
    pub detail: PropDetail,
    /// Every level of detail, when they share this one entity.
    pub lod: Option<PropLod>,
    /// Per-room 64x4 lighting ramp + floating-point lighting buffer handle for this prop's room.
    pub room_ramp: viewer::uber::SwtorRoomHandle,
    /// Owning lowercase room name for portal/PVS culling.
    pub room: String,
    /// The environment blend its placement names (`Placed::env_blend`).
    pub env_blend: Option<u32>,
}

/// The shadow maps a placed part is drawn into. The material and the casting
/// styles of the placement decide, as in the game. The sun's maps also leave
/// out small parts, which saves time and which the game does not do. Those are
/// parts whose box in the world has a diagonal under 2.5 m (`diagonal_sq` is
/// its square), and parts whose mesh is smaller than 0.3 m from its centre to
/// a corner. A lamp is near what it lights, so its maps have no such limit.
fn caster_kind(
    material_casts: bool,
    sun_style: bool,
    lamp_style: bool,
    diagonal_sq: f32,
    mesh_box: Option<&bevy::camera::primitives::Aabb>,
) -> ShadowCasterKind {
    let small =
        diagonal_sq < 2.5 * 2.5 || mesh_box.is_some_and(|mesh| mesh.half_extents.length() < 0.30);
    ShadowCasterKind::new(
        material_casts && sun_style && !small,
        material_casts && lamp_style,
    )
}

/// Whether a surface is blended with what stands behind it, so that the
/// order it is drawn in shows. A masked one is solid where it is drawn.
fn is_see_through(alpha: AlphaMode) -> bool {
    matches!(
        alpha,
        AlphaMode::Blend | AlphaMode::Add | AlphaMode::Multiply | AlphaMode::Premultiplied
    )
}

/// What each model's file says about its levels of detail, in the order of
/// `models`, read on `workers` threads. Only the start of nearly every file is
/// unpacked.
pub(crate) fn read_model_levels(
    install: &tor_vfs::Install,
    models: &[(&fmt_swtor::gr2::Model, &str)],
    workers: usize,
) -> Vec<ModelLevels> {
    let schemas = swtor_world::models::lod_schemas(install);
    if schemas.is_empty() {
        info!("no level of detail schemas: props keep their finest level at any distance");
    }
    let read = |&(model, path): &(&fmt_swtor::gr2::Model, &str)| {
        let detail = swtor_world::models::read_detail(install, path);
        ModelLevels::new(model, detail.as_ref(), &schemas)
    };
    if models.len() <= 32 || workers <= 1 {
        return models.iter().map(read).collect();
    }
    let share = models.len().div_ceil(workers);
    let prio = tor_vfs::priority::Inherit::here();
    std::thread::scope(|scope| {
        let handles: Vec<_> = models
            .chunks(share)
            .map(|chunk| {
                scope.spawn(move || {
                    tor_vfs::priority::inherit(prio);
                    chunk.iter().map(read).collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("levels of detail"))
            .collect()
    })
}

/// Which merged batch a prop joins, by the distance it is drawn to, so a
/// batch is not kept drawn by one far-reaching prop among small ones. With a
/// 1080 pixel window and a 60 degree view the limits are at 42, 84 and 168 m.
fn detail_bucket(end: f32) -> u8 {
    match end {
        e if e < 0.0225 => 0,
        e if e < 0.045 => 1,
        e if e < 0.09 => 2,
        _ => 3,
    }
}

/// One spatial XZ tier of static area props streamed around the camera.
pub struct PropChunkTier {
    pub cell_size: f32,
    pub load_radius: f32,
    pub unload_radius: f32,
    pub chunks: std::collections::HashMap<(i32, i32), Vec<PropBlueprint>>,
    pub loaded: std::collections::HashMap<(i32, i32), Vec<Entity>>,
}

/// Two-tier spatial XZ grid of static area props streamed into and out of the
/// ECS as the camera moves across large hubs and outdoor planets.
#[derive(Resource)]
pub struct PropChunks {
    pub regular: PropChunkTier,
    pub large: PropChunkTier,
    pub grey: Handle<StandardMaterial>,
    pub defer_materials: bool,
    pub last_eye: Option<Vec2>,
    pub total_streamed_props: usize,
}

impl PropChunks {
    /// Whether all props around the camera have been placed. Those around a
    /// camera that jumps to another place come a few chunks at a time.
    fn all_placed(&self) -> bool {
        self.last_eye.is_some_and(|eye| {
            [&self.regular, &self.large]
                .iter()
                .all(|tier| tier.missing_around(eye).next().is_none())
        })
    }
}

pub fn prop_chunk_key(bounds: &Box3, cell_size: f32) -> (i32, i32) {
    let cx = 0.5 * (bounds.min[0] + bounds.max[0]);
    let cz = 0.5 * (bounds.min[2] + bounds.max[2]);
    (
        (cx / cell_size).floor() as i32,
        (cz / cell_size).floor() as i32,
    )
}

/// One placed `.hms` terrain tile with its full mesh and the reduced ones
/// that replace it with distance.
#[derive(Component)]
pub struct TerrainTile {
    pub bounds: Box3,
    pub fine: Handle<Mesh>,
    /// The reduced meshes, nearest first, each with the distance in metres
    /// it starts at.
    pub reduced: Vec<(f32, Handle<Mesh>)>,
    /// Which mesh is drawn: 0 for `fine`, else one more than the place in
    /// `reduced`.
    pub lod: u8,
}

/// Default distance in metres from the player within which creature spawners
/// are dressed immediately; spawners further away in large areas stream in as
/// the player approaches. `OPENHERO_NPC_STREAM_RADIUS=0` or `off` disables
/// lazy NPC streaming.
pub const DEFAULT_NPC_STREAM_RADIUS: f32 = 65.0;

/// Areas with at most this many creature spawners dress all of them up front.
pub const NPC_STREAM_THRESHOLD: usize = 40;

pub fn npc_stream_radius() -> f32 {
    match std::env::var("OPENHERO_NPC_STREAM_RADIUS")
        .ok()
        .as_deref()
        .map(str::trim)
    {
        None | Some("") => DEFAULT_NPC_STREAM_RADIUS,
        Some(v) if v.eq_ignore_ascii_case("off") => 0.0,
        Some(v) => v
            .parse::<f32>()
            .ok()
            .filter(|d| d.is_finite())
            .map(|d| d.max(0.0))
            .unwrap_or(DEFAULT_NPC_STREAM_RADIUS),
    }
}

/// Default maximum draw distance in metres for outdoor `.hms` terrain tiles.
/// `OPENHERO_TERRAIN_DISTANCE=0` or `off` disables terrain distance culling.
pub const DEFAULT_TERRAIN_DISTANCE: f32 = 900.0;

pub fn terrain_draw_distance() -> f32 {
    match std::env::var("OPENHERO_TERRAIN_DISTANCE")
        .ok()
        .as_deref()
        .map(str::trim)
    {
        None | Some("") => DEFAULT_TERRAIN_DISTANCE,
        Some(v) if v.eq_ignore_ascii_case("off") => 0.0,
        Some(v) => v
            .parse::<f32>()
            .ok()
            .filter(|d| d.is_finite())
            .map(|d| d.max(0.0))
            .unwrap_or(DEFAULT_TERRAIN_DISTANCE),
    }
}

/// Deferred creature spawners waiting to be dressed once the player walks
/// within `stream_radius` metres, keeping initial load time low on large hubs
/// and planets.
#[derive(Resource)]
pub struct PendingAreaNpcs {
    pub install: std::sync::Arc<tor_vfs::Install>,
    pub catalog: std::sync::Arc<viewer::talk::PrototypeCatalog>,
    pub pending: Vec<viewer::model::Spawner>,
    pub stream_radius: f32,
    pub looks_enabled: bool,
    pub sets: std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>>,
    pub clip_names: Option<String>,
    /// `clip_names`, shared with the look workers once known.
    pub shared_clip_names: Option<std::sync::Arc<String>>,
    pub placed_looks: Vec<(String, Vec3, String)>,
    pub look_library: viewer::materials::Library,
    pub mesh_cache: viewer_bodies::OutfitMeshCache,
    /// Looks being read, and their materials decoded, on a worker for the
    /// NPCs the player is nearing, by spawner name; dressing one waits for
    /// its look instead of reading it in the frame (220-300 ms an NPC).
    pub reading: std::collections::HashMap<String, bevy::tasks::Task<NpcLookRead>>,
    /// Looks the workers have read, by spawner name.
    pub read: std::collections::HashMap<String, Result<viewer_bodies::AreaLook, String>>,
    /// Worker-built skinned meshes, cloth simulations, and weapon meshes ready
    /// for main-thread dressing, by spawner name (`None` records a failed
    /// preparation attempt so the spawner falls back once).
    pub prepared: std::collections::HashMap<String, Option<viewer_bodies::PreparedNpcGeometry>>,
    /// Spawners a cutscene is waiting for (its cast), read and dressed
    /// before any other: by distance alone they waited behind every nearer
    /// NPC of a freshly loaded area and missed the scene.
    pub first: std::collections::HashSet<String>,
    /// The arrival's NPCs the build left to the streamer: the loading
    /// screen stays until each is dressed.
    pub arrival: std::collections::HashSet<String>,
}

impl PendingAreaNpcs {
    /// A list with nobody on it yet.
    pub fn new(
        install: std::sync::Arc<tor_vfs::Install>,
        catalog: std::sync::Arc<viewer::talk::PrototypeCatalog>,
        stream_radius: f32,
    ) -> Self {
        Self {
            install,
            catalog,
            pending: Vec::new(),
            stream_radius,
            looks_enabled: true,
            sets: Default::default(),
            clip_names: None,
            shared_clip_names: None,
            placed_looks: Vec::new(),
            look_library: viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET),
            mesh_cache: Default::default(),
            reading: Default::default(),
            read: Default::default(),
            prepared: Default::default(),
            first: Default::default(),
            arrival: Default::default(),
        }
    }

    /// Whether a spawner is near enough to `feet` to be dressed. Any farther
    /// one waits until the player comes closer.
    pub fn is_in_reach(&self, spawner: &viewer::model::Spawner, feet: Vec3) -> bool {
        let reach = self.stream_radius * self.stream_radius;
        Vec3::from(spawner.position).distance_squared(feet) <= reach
    }
}

/// How long the arrival's build dresses NPCs in its own frame before
/// leaving the rest to the streamer (`OPENHERO_ARRIVAL_DRESS_MS`, 15 ms).
fn arrival_dress_budget() -> std::time::Duration {
    std::time::Duration::from_millis(
        viewer::run_env::var("OPENHERO_ARRIVAL_DRESS_MS")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(15),
    )
}

/// Unique key for a placed spawner's look and prepared geometry maps.
/// Multiple spawners in the same encounter can share `spawner.name` while
/// resolving to different body types and outfits.
pub fn spawner_look_key(spawner: &viewer::model::Spawner) -> String {
    match &spawner.encounter {
        Some(enc) => format!(
            "{}|{}|{}|{}|{:#010x},{:#010x},{:#010x}",
            spawner.name,
            enc.fqn,
            enc.slot,
            spawner.encounter_instance.unwrap_or(0),
            spawner.position[0].to_bits(),
            spawner.position[1].to_bits(),
            spawner.position[2].to_bits(),
        ),
        None => format!(
            "{}|{}|{:#010x},{:#010x},{:#010x}",
            spawner.name,
            spawner.fqn,
            spawner.position[0].to_bits(),
            spawner.position[1].to_bits(),
            spawner.position[2].to_bits(),
        ),
    }
}

/// One NPC's look, read on a worker, with its materials' decoded maps.
pub struct NpcLookRead {
    pub look: Result<viewer_bodies::AreaLook, String>,
    pub libraries: Vec<(swtor_world::materials::Library, usize)>,
    /// Its head and hands, painted on the worker too.
    pub skins: Vec<viewer::materials::PreparedSkin>,
    /// The images for its libraries' maps, mips and all.
    pub images: Vec<((usize, bool), Image)>,
    /// The images for the maps its libraries left compressed for the GPU.
    pub gpu_images: Vec<((usize, bool), Image)>,
    /// Its body type's skeleton and clips, when the area had not loaded that
    /// body type yet (~130 ms on the main thread), with the clip-name list
    /// it used.
    pub body: Option<(
        String,
        Result<std::sync::Arc<AnimationSet>, String>,
        std::sync::Arc<String>,
    )>,
    /// Worker-built skinned meshes, cloth simulations, and weapon meshes.
    pub prepared: Option<viewer_bodies::PreparedNpcGeometry>,
}

/// Builds a tiled ground material for outdoor `.hms` terrain tiles, preferring
/// the area's first non-blank `.emt` environment blend texture when present
/// and falling back to an earthy matte surface.
/// Spawns an area's water bodies. Each body draws with the game's water
/// shader (`viewer::water`), fed with the body's own numbers, its two normal
/// maps as the game packs them, its stored depth map, its surface map and the
/// light of its own room. Returns a log line when the area has water.
#[allow(clippy::too_many_arguments)]
pub fn spawn_area_water(
    commands: &mut Commands,
    install: &tor_vfs::Install,
    parsed: Option<&swtor_world::areas::ParsedArea>,
    area_id: &str,
    room_ramps: &viewer::uber::SwtorRoomRamps,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Option<String> {
    let started = std::time::Instant::now();
    let read;
    let parsed = match parsed {
        Some(p) => p,
        None => {
            read = swtor_world::areas::ParsedArea::read(install, area_id).ok()?;
            &read
        }
    };
    let (bodies, problems) = swtor_world::water::area_water(parsed);
    if bodies.is_empty() && problems.is_empty() {
        return None;
    }
    // The bodies' normal maps, kept packed as the game packs them (x in
    // alpha, y in green), because the water shader reads them that way.
    let mut normal_maps: std::collections::HashMap<String, Option<Handle<Image>>> =
        Default::default();
    let mut normal_map = |path: &Option<String>, images: &mut Assets<Image>| {
        path.as_ref().and_then(|path| {
            normal_maps
                .entry(path.clone())
                .or_insert_with(|| load_terrain_image(install, path, false, false, images))
                .clone()
        })
    };
    // Nearly every body names the game's blank surface map, which is not read.
    let mut surface_maps: std::collections::HashMap<&str, Option<Handle<Image>>> =
        Default::default();
    let mut tris = 0usize;
    for body in &bodies {
        let points = body.world_points();
        let indices = body.upward_indices();
        if points.is_empty() || indices.is_empty() {
            continue;
        }
        tris += indices.len() / 3;
        // The texture coordinates place the body's depth map over its
        // surface. The normal maps tile from the world position instead.
        let uvs = body.depth_uvs();
        let n = points.len();
        let mut mesh = Mesh::new(
            bevy::render::render_resource::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_POSITION,
            points.iter().map(|p| p.to_array()).collect::<Vec<_>>(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; n]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[1.0f32, 0.0, 0.0, 1.0]; n]);
        mesh.insert_indices(bevy::mesh::Indices::U32(indices));
        let rotation_maps = [
            normal_map(&body.normal_map, images),
            normal_map(&body.normal_map_2, images),
        ];
        let depth_map = body.depth.as_ref().and_then(|m| {
            viewer::water::depth_map_image(m.width as u32, m.depth as u32, &m.values)
                .map(|img| images.add(img))
        });
        let surface_map = body.drawn_surface_map().and_then(|path| {
            surface_maps
                .entry(path)
                .or_insert_with(|| water_surface_map(install, path).map(|img| images.add(img)))
                .clone()
        });
        let (min, max) = points.iter().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(lo, hi), p| {
                (
                    lo.min(Vec3::from(p.to_array())),
                    hi.max(Vec3::from(p.to_array())),
                )
            },
        );
        let [r, g, b, _] = body.deep;
        let material = StandardMaterial {
            base_color: Color::srgba(r, g, b, 0.8),
            perceptual_roughness: 0.06,
            reflectance: 0.6,
            metallic: 0.0,
            alpha_mode: AlphaMode::Blend,
            double_sided: true,
            cull_mode: None,
            ..default()
        };
        let material = materials.add(material);
        commands.spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(material),
            Transform::IDENTITY,
            bevy::camera::primitives::Aabb::from_min_max(min - Vec3::Y * 0.1, max + Vec3::Y * 0.1),
            bevy::camera::visibility::NoAutoAabb,
            bevy::light::NotShadowCaster,
            viewer::water::WaterMesh {
                shading: body.shading,
                rotation_maps,
                depth_map,
                surface_map,
            },
            viewer::uber::RoomLighting(room_ramps.for_room(&body.room)),
        ));
    }
    Some(format!(
        "water: {} bod(ies) placed ({tris} triangles, {} problem(s)) in {:.1} ms",
        bodies.len(),
        problems.len(),
        started.elapsed().as_secs_f64() * 1000.0
    ))
}

/// A water body's surface map from the archives, or `None` when it is blank.
fn water_surface_map(install: &tor_vfs::Install, path: &str) -> Option<Image> {
    let made = match install.read(path) {
        Some(Ok(bytes)) => viewer::water::surface_map_image(&bytes),
        Some(Err(error)) => Err(error.to_string()),
        None => Err("not in the install".into()),
    };
    made.unwrap_or_else(|error| {
        warn!("water surface map {path}: {error}");
        None
    })
}

pub fn load_terrain_image(
    install: &tor_vfs::Install,
    path: &str,
    srgb: bool,
    unpack_normal: bool,
    images: &mut Assets<Image>,
) -> Option<Handle<Image>> {
    terrain_image(install, path, srgb, unpack_normal).map(|img| images.add(img))
}

/// Loads an alpha-cutout terrain/grass sprite sheet using CPU coverage-preserving
/// mipmaps (`viewer::mips::chain(..., true)`) so grass cards do not thin out at
/// a distance.
pub fn load_terrain_cutout_image(
    install: &tor_vfs::Install,
    path: &str,
    images: &mut Assets<Image>,
) -> Option<Handle<Image>> {
    terrain_image_inner(install, path, true, false, true).map(|img| images.add(img))
}

/// A terrain texture read, decoded/compressed and mipmapped, ready for
/// `Assets`: the part of `load_terrain_image` a worker can do.
pub fn terrain_image(
    install: &tor_vfs::Install,
    path: &str,
    srgb: bool,
    unpack_normal: bool,
) -> Option<Image> {
    terrain_image_inner(install, path, srgb, unpack_normal, false)
}

fn terrain_image_inner(
    install: &tor_vfs::Install,
    path: &str,
    srgb: bool,
    unpack_normal: bool,
    cutout_mips: bool,
) -> Option<Image> {
    let bytes = install.read(path)?.ok()?;
    let sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
        address_mode_u: bevy::image::ImageAddressMode::Repeat,
        address_mode_v: bevy::image::ImageAddressMode::Repeat,
        mag_filter: bevy::image::ImageFilterMode::Linear,
        min_filter: bevy::image::ImageFilterMode::Linear,
        mipmap_filter: bevy::image::ImageFilterMode::Linear,
        anisotropy_clamp: viewer::capped_anisotropy(16),
        ..default()
    });
    // Upload non-cutout diffuse maps and raw DXT5nm normal maps directly as
    // GPU-compressed mip chains without CPU decompression.
    if !unpack_normal
        && !cutout_mips
        && let Ok(gpu) = fmt_swtor::dds::read_gpu(&bytes, Some(512))
    {
        let mut img = viewer::dds::compressed_image(&gpu, !srgb);
        img.sampler = sampler;
        return Some(img);
    }
    let mut decoded = fmt_swtor::dds::read_capped(&bytes, 512).ok()?;
    if unpack_normal {
        decoded = fmt_swtor::dds::unpacked_normal(&decoded);
        let (data, levels) =
            viewer::mips::chain_normal(decoded.width, decoded.height, &decoded.rgba);
        let (final_data, format) = if decoded.width >= 4
            && decoded.height >= 4
            && decoded.width.is_multiple_of(4)
            && decoded.height.is_multiple_of(4)
        {
            (
                viewer::materials::encode_rgba_mips_to_bc5(
                    decoded.width,
                    decoded.height,
                    levels,
                    &data,
                ),
                bevy::render::render_resource::TextureFormat::Bc5RgUnorm,
            )
        } else {
            (
                data,
                bevy::render::render_resource::TextureFormat::Rgba8Unorm,
            )
        };
        let mut img = viewer::mips::image(
            bevy::render::render_resource::Extent3d {
                width: decoded.width,
                height: decoded.height,
                depth_or_array_layers: 1,
            },
            bevy::render::render_resource::TextureDimension::D2,
            final_data,
            format,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
            levels,
        );
        img.sampler = sampler;
        return Some(img);
    }
    let format = if srgb {
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb
    } else {
        bevy::render::render_resource::TextureFormat::Rgba8Unorm
    };
    // Mipped (`viewer::mips`); grass and other cut-outs keep coverage.
    let keep = srgb && viewer::mips::is_cutout(&decoded.rgba);
    let (data, levels) = viewer::mips::chain(decoded.width, decoded.height, &decoded.rgba, keep);
    let mut img = viewer::mips::image(
        bevy::render::render_resource::Extent3d {
            width: decoded.width,
            height: decoded.height,
            depth_or_array_layers: 1,
        },
        bevy::render::render_resource::TextureDimension::D2,
        data,
        format,
        bevy::asset::RenderAssetUsages::RENDER_WORLD,
        levels,
    );
    img.sampler = sampler;
    Some(img)
}

/// The terrain's fallback material textures, decoded: base colour and its
/// normal map, the cliff layer and the accent layer.
#[derive(Default)]
pub struct TerrainMaterialPixels {
    base: Option<Image>,
    normal: Option<Image>,
    cliff: Option<Image>,
    accent: Option<Image>,
}

pub fn build_terrain_material(
    install: &tor_vfs::Install,
    area_id: &str,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> (
    Handle<StandardMaterial>,
    viewer::terrain_hms::HmsTerrainMesh,
) {
    finish_terrain_material(terrain_material_pixels(install, area_id), materials, images)
}

/// The images `build_terrain_material` uses, read and decoded: the part of
/// it a worker can do.
pub fn terrain_material_pixels(install: &tor_vfs::Install, area_id: &str) -> TerrainMaterialPixels {
    let (blends, _) = swtor_world::materials::area_environment_blends(install, area_id);
    let usable: Vec<_> = blends
        .into_iter()
        .filter(|b| !b.name.to_ascii_lowercase().contains("blank") && b.diffuse_dds.is_some())
        .collect();

    let mut base_color_texture = None;
    let mut normal_map_texture = None;
    let mut base_idx = None;
    for (idx, blend) in usable.iter().enumerate() {
        if let Some(diff_path) = blend.diffuse_dds.as_deref()
            && let Some(tex) = terrain_image(install, diff_path, true, false)
        {
            base_color_texture = Some(tex);
            if let Some(norm_path) = blend.normal_dds.as_deref() {
                normal_map_texture = terrain_image(install, norm_path, false, true);
            }
            base_idx = Some(idx);
            break;
        }
    }

    // Prefer a rock/cliff/stone layer for steep slopes, otherwise pick the next
    // distinct blend layer.
    let mut cliff_texture = None;
    let mut cliff_idx = None;
    let is_rock = |name: &str| {
        let lower = name.to_ascii_lowercase();
        lower.contains("rock") || lower.contains("cliff") || lower.contains("stone")
    };
    for prefer_rock in [true, false] {
        if cliff_texture.is_some() {
            break;
        }
        for (idx, blend) in usable.iter().enumerate() {
            if Some(idx) == base_idx || (prefer_rock && !is_rock(&blend.name)) {
                continue;
            }
            if let Some(diff_path) = blend.diffuse_dds.as_deref()
                && let Some(tex) = terrain_image(install, diff_path, true, false)
            {
                cliff_texture = Some(tex);
                cliff_idx = Some(idx);
                break;
            }
        }
    }

    // Pick a third distinct blend layer for low-frequency macro ground variation.
    let mut accent_texture = None;
    for (idx, blend) in usable.iter().enumerate() {
        if Some(idx) == base_idx || Some(idx) == cliff_idx {
            continue;
        }
        if let Some(diff_path) = blend.diffuse_dds.as_deref()
            && let Some(tex) = terrain_image(install, diff_path, true, false)
        {
            accent_texture = Some(tex);
            break;
        }
    }

    TerrainMaterialPixels {
        base: base_color_texture,
        normal: normal_map_texture,
        cliff: cliff_texture,
        accent: accent_texture,
    }
}

/// `build_terrain_material`'s main-thread part: the decoded images added,
/// and the material made from them.
pub fn finish_terrain_material(
    pixels: TerrainMaterialPixels,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> (
    Handle<StandardMaterial>,
    viewer::terrain_hms::HmsTerrainMesh,
) {
    let base_color_texture = pixels.base.map(|i| images.add(i));
    let normal_map_texture = pixels.normal.map(|i| images.add(i));
    let cliff_texture = pixels.cliff.map(|i| images.add(i));
    let accent_texture = pixels.accent.map(|i| images.add(i));
    let mat = if base_color_texture.is_some() {
        materials.add(StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture,
            normal_map_texture,
            perceptual_roughness: 0.92,
            reflectance: 0.15,
            uv_transform: bevy::math::Affine2::from_scale(Vec2::splat(16.0)),
            ..default()
        })
    } else {
        materials.add(StandardMaterial {
            base_color: Color::srgb(0.38, 0.42, 0.30),
            perceptual_roughness: 0.92,
            reflectance: 0.15,
            ..default()
        })
    };
    (
        mat,
        viewer::terrain_hms::HmsTerrainMesh {
            cliff_texture,
            accent_texture,
        },
    )
}

/// An area's terrain layers on the GPU: every palette material's diffuse,
/// gloss, and normal map in GPU-compressed texture arrays, and what each
/// palette id draws from them. The distant colour textures of anti-tiling
/// materials follow the layers in the diffuse array.
pub struct TerrainLayers {
    pub array: Handle<Image>,
    /// Each layer's gloss map, in the same order as `array`.
    pub gloss_array: Handle<Image>,
    /// Each layer's normal map (`RotationMap1`), in the same order as `array`.
    pub normal_array: Handle<Image>,
    /// Bitmask packed into `TerrainSplatUniform.weights_size.w`:
    /// bit 0 = has gloss, bit 1 = has normal, bit 2 = normal is raw DXT5nm BC3.
    pub flags: u32,
    /// What each palette id draws.
    pub slot: std::collections::HashMap<u8, TerrainSlot>,
    /// The colour map of a tile without one.
    pub no_colours: Handle<Image>,
}

/// What a tile's weight slot draws when it names one palette id.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerrainSlot {
    /// The array layer and its flags, as `viewer::terrain_splat::pack_slot`
    /// writes them.
    pub packed: i32,
    /// Repeats per metre of ground.
    pub scale: f32,
}

/// Which textures an area's terrain arrays hold, and what each palette id
/// draws from them.
#[derive(Debug, Default)]
struct TerrainSlices {
    /// For each layer, the palette entry whose diffuse, gloss and normal map
    /// it holds.
    layers: Vec<usize>,
    /// The distant colour textures that follow the layers in the diffuse
    /// array, by path.
    distant: Vec<String>,
    slot: std::collections::HashMap<u8, TerrainSlot>,
}

/// Gives every palette material that can draw its place in the arrays.
/// Materials share a layer only when their diffuse, gloss and normal map are
/// all the same. The distant colour, the flags and the tiling belong to the
/// slot, so sharing a layer never mixes them up.
///
/// `usable` says whether a diffuse texture can be read. `swapped` says whether
/// a distant colour texture's pattern chooses the swapped texture axes
/// everywhere.
fn plan_terrain_slices(
    palette: &[swtor_world::terrain::TerrainLayerMaterial],
    usable: impl Fn(&str) -> bool,
    swapped: impl Fn(&str) -> bool,
) -> TerrainSlices {
    use viewer::terrain_splat::{MAX_SLICES, SLOT_ANTI_TILE, SLOT_SWAPPED, pack_slot};
    let mut out = TerrainSlices::default();
    let mut placed = Vec::new();
    for (entry, m) in palette.iter().enumerate() {
        if !m.diffuse.as_deref().is_some_and(&usable) {
            continue;
        }
        let same = out.layers.iter().position(|&i| {
            let other = &palette[i];
            other.diffuse == m.diffuse && other.gloss == m.gloss && other.normal == m.normal
        });
        let layer = same.unwrap_or_else(|| {
            out.layers.push(entry);
            out.layers.len() - 1
        });
        placed.push((m, layer));
    }
    for (m, layer) in placed {
        let mut flags = 0;
        let mut distant_layer = None;
        if m.anti_tile {
            flags |= SLOT_ANTI_TILE;
        }
        if m.distant_anti_tile
            && let Some(path) = m.distant.as_deref().filter(|p| usable(p))
        {
            if swapped(path) {
                flags |= SLOT_SWAPPED;
            }
            // A texture the area already draws near by is not stored twice.
            let near = out
                .layers
                .iter()
                .position(|&i| palette[i].diffuse.as_deref() == Some(path));
            distant_layer = Some(near.unwrap_or_else(|| {
                let at = out.distant.iter().position(|p| p == path);
                out.layers.len()
                    + at.unwrap_or_else(|| {
                        out.distant.push(path.to_string());
                        out.distant.len() - 1
                    })
            }));
        }
        if layer >= MAX_SLICES || distant_layer.is_some_and(|d| d >= MAX_SLICES) {
            continue;
        }
        if let Ok(id) = u8::try_from(m.id) {
            out.slot.insert(
                id,
                TerrainSlot {
                    packed: pack_slot(layer, distant_layer, flags),
                    // `UvScaling` repeats per game unit of ground, and a game
                    // unit is 10 m ([verify] against the game's ground).
                    scale: m.uv_scale[0].max(0.01) / viewer::model::GR2_TO_METRES,
                },
            );
        }
    }
    out
}

/// Whether a distant colour texture's alpha chooses the swapped texture axes
/// on every texel. The game rounds the alpha to 0 or 1 for each pixel. All the
/// textures it ships are opaque, so the choice is made here once and the
/// shader reads each map only once. A texture that is not opaque everywhere
/// draws with the plain axes, and the log names it.
fn pattern_always_swaps(path: &str, bytes: &[u8]) -> bool {
    let always = fmt_swtor::dds::read_capped(bytes, TERRAIN_LAYER_SIDE)
        .is_ok_and(|d| d.rgba.as_chunks::<4>().0.iter().all(|p| p[3] >= 128));
    if !always {
        warn!("terrain: the anti-tiling pattern of {path} varies, so it is not drawn");
    }
    always
}

/// The side every terrain layer texture is drawn at.
pub const TERRAIN_LAYER_SIDE: u32 = 512;

/// Reads an area's terrain palette (`area.dat` section 4) and packs each
/// material's diffuse, gloss, and normal maps into mipmapped texture arrays.
/// `None` when the area has no palette or none of its textures decode.
pub fn build_terrain_layers(
    install: &tor_vfs::Install,
    area_id: &str,
    images: &mut Assets<Image>,
) -> Option<TerrainLayers> {
    terrain_layer_pixels(install, area_id).map(|p| finish_terrain_layers(p, images))
}

/// An area's terrain layers decoded/compressed into their texture arrays, ready
/// for `Assets`: the part of `build_terrain_layers` a worker can do.
pub struct TerrainLayerPixels {
    array: Image,
    gloss_array: Image,
    normal_array: Image,
    flags: u32,
    slot: std::collections::HashMap<u8, TerrainSlot>,
}

/// `build_terrain_layers`'s main-thread part: the arrays added.
pub fn finish_terrain_layers(
    pixels: TerrainLayerPixels,
    images: &mut Assets<Image>,
) -> TerrainLayers {
    TerrainLayers {
        array: images.add(pixels.array),
        gloss_array: images.add(pixels.gloss_array),
        normal_array: images.add(pixels.normal_array),
        flags: pixels.flags,
        slot: pixels.slot,
        no_colours: images.add(viewer::terrain_splat::white_colour_map()),
    }
}

/// Total byte size of `mip_count` compressed mip levels starting at `side x side`.
fn bc_chain_bytes(format: fmt_swtor::dds::GpuFormat, side: u32, mip_count: u32) -> usize {
    let mut total = 0usize;
    let mut s = side.max(1);
    for _ in 0..mip_count {
        total += format.level_bytes(s, s);
        s = (s / 2).max(1);
    }
    total
}

/// Builds a uniform flat DXT5nm BC3 mip chain (alpha = 128, green = 128 ->
/// tangent normal (0, 0, 1)) for terrain layers that lack a normal map.
fn flat_dxt5nm_bc3_chain(side: u32, mip_count: u32) -> Vec<u8> {
    // Alpha block: endpoints 128, 128, all 3-bit indices 0.
    // Color block: RGB565 0x0400 (r=0, g=32/63 ≈ 128, b=0), all 2-bit indices 0.
    const FLAT_BLOCK: [u8; 16] = [
        128, 128, 0, 0, 0, 0, 0, 0, 0x00, 0x04, 0x00, 0x04, 0, 0, 0, 0,
    ];
    let total = bc_chain_bytes(fmt_swtor::dds::GpuFormat::Bc3, side, mip_count);
    let mut out = Vec::with_capacity(total);
    for _ in 0..(total / 16) {
        out.extend_from_slice(&FLAT_BLOCK);
    }
    out
}

/// Tries to pack a list of optional `GpuTexture` layers into a single
/// GPU-compressed `D2Array` when every present layer shares one `Bc1`/`Bc3`
/// format and exact `side x side` dimensions.
fn try_pack_compressed_array(
    side: u32,
    srgb: bool,
    layers: &[Option<fmt_swtor::dds::GpuTexture>],
    allow_bc1: bool,
    missing_fill: impl Fn(fmt_swtor::dds::GpuFormat, u32, u32) -> Vec<u8>,
) -> Option<(Image, fmt_swtor::dds::GpuFormat)> {
    use bevy::render::render_resource::TextureFormat;
    use fmt_swtor::dds::GpuFormat;
    let mut common_fmt: Option<GpuFormat> = None;
    let mut min_mips = u32::MAX;
    for layer in layers.iter().flatten() {
        if layer.width != side || layer.height != side {
            return None;
        }
        let ok_fmt = match layer.format {
            GpuFormat::Bc1 => allow_bc1,
            GpuFormat::Bc3 => true,
            _ => false,
        };
        if !ok_fmt {
            return None;
        }
        if let Some(prev) = common_fmt {
            if prev != layer.format {
                return None;
            }
        } else {
            common_fmt = Some(layer.format);
        }
        min_mips = min_mips.min(layer.mip_count);
    }
    let fmt = common_fmt?;
    if min_mips == 0 || min_mips == u32::MAX {
        return None;
    }
    let slice_bytes = bc_chain_bytes(fmt, side, min_mips);
    let mut slices = Vec::with_capacity(layers.len());
    let mut fill_cache: Option<Vec<u8>> = None;
    for layer in layers {
        if let Some(tex) = layer {
            if tex.data.len() < slice_bytes {
                return None;
            }
            slices.push(tex.data[..slice_bytes].to_vec());
        } else {
            let fill = fill_cache.get_or_insert_with(|| missing_fill(fmt, side, min_mips));
            slices.push(fill.clone());
        }
    }
    let tex_format = match (fmt, srgb) {
        (GpuFormat::Bc1, true) => TextureFormat::Bc1RgbaUnormSrgb,
        (GpuFormat::Bc1, false) => TextureFormat::Bc1RgbaUnorm,
        (GpuFormat::Bc3, true) => TextureFormat::Bc3RgbaUnormSrgb,
        (GpuFormat::Bc3, false) => TextureFormat::Bc3RgbaUnorm,
        _ => return None,
    };
    Some((
        viewer::terrain_splat::compressed_layer_array(side, min_mips, tex_format, &slices),
        fmt,
    ))
}

pub fn terrain_layer_pixels(
    install: &tor_vfs::Install,
    area_id: &str,
) -> Option<TerrainLayerPixels> {
    let palette = swtor_world::terrain::area_terrain_materials(install, area_id);
    let side = TERRAIN_LAYER_SIDE;
    // Every texture that can be a slice of the diffuse array, by path.
    let mut files: std::collections::HashMap<&str, std::borrow::Cow<'_, [u8]>> =
        std::collections::HashMap::new();
    for path in palette
        .iter()
        .flat_map(|m| [m.diffuse.as_deref(), m.distant.as_deref()])
        .flatten()
    {
        if !files.contains_key(path)
            && let Some(Ok(bytes)) = install.read(path)
            && fmt_swtor::dds::size(&bytes).is_ok()
        {
            files.insert(path, bytes);
        }
    }
    let plan = plan_terrain_slices(
        &palette,
        |path| files.contains_key(path),
        |path| {
            files
                .get(path)
                .is_some_and(|bytes| pattern_always_swaps(path, bytes))
        },
    );
    let gpu = |bytes: &[u8]| fmt_swtor::dds::read_gpu(bytes, Some(side)).ok();
    let read = |path: &Option<String>| install.read(path.as_deref()?).and_then(Result::ok);
    // The layers' own diffuse textures, then the distant colours.
    let diffuse_bytes: Vec<&[u8]> = plan
        .layers
        .iter()
        .filter_map(|&i| palette[i].diffuse.as_deref())
        .chain(plan.distant.iter().map(String::as_str))
        .map(|path| files[path].as_ref())
        .collect();
    let diffuse_gpu: Vec<_> = diffuse_bytes.iter().map(|b| gpu(b)).collect();
    let gloss_bytes: Vec<_> = plan
        .layers
        .iter()
        .map(|&i| read(&palette[i].gloss))
        .collect();
    let gloss_gpu: Vec<_> = gloss_bytes
        .iter()
        .map(|b| b.as_deref().and_then(gpu))
        .collect();
    let normal_bytes: Vec<_> = plan
        .layers
        .iter()
        .map(|&i| read(&palette[i].normal))
        .collect();
    let normal_gpu: Vec<_> = normal_bytes
        .iter()
        .map(|b| b.as_deref().and_then(gpu))
        .collect();
    let any_gloss = gloss_bytes.iter().any(Option::is_some);
    let any_normal = normal_bytes.iter().any(Option::is_some);
    if diffuse_bytes.is_empty() {
        return None;
    }
    let layer_count = plan.layers.len();
    info!(
        "terrain: {} palette entries, {} layer textures, {} distant colours (gloss={}, normal={})",
        palette.len(),
        layer_count,
        plan.distant.len(),
        any_gloss,
        any_normal,
    );

    // Pack diffuse directly as GPU-compressed BC1/BC3 D2Array when all layers
    // match; fall back to CPU bilinear/box resampling + BC3 encoding on mismatch.
    // The game mixes and lights the stored display colours, so the arrays are
    // not marked as sRGB and the shader gets them undecoded.
    let array = if let Some((img, _)) =
        try_pack_compressed_array(side, false, &diffuse_gpu, true, |fmt, s, mips| {
            vec![0u8; bc_chain_bytes(fmt, s, mips)]
        })
        && diffuse_gpu.iter().all(Option::is_some)
    {
        img
    } else {
        let mut rgba_layers = Vec::with_capacity(diffuse_bytes.len());
        for bytes in &diffuse_bytes {
            let rgba = fmt_swtor::dds::read_capped(bytes, side)
                .map(|d| resample_layer(&d, side))
                .unwrap_or_else(|_| vec![128u8; (side * side * 4) as usize]);
            rgba_layers.push(rgba);
        }
        viewer::terrain_splat::bc3_layer_array(side, &rgba_layers, false)
    };

    let mut flags = 0u32;
    // Gloss maps hold linear data (not sRGB). Pack as BC1/BC3 D2Array when
    // possible; encode mismatched layers to linear Bc3RgbaUnorm.
    let gloss_array = if any_gloss {
        flags |= 1;
        if let Some((img, _)) =
            try_pack_compressed_array(side, false, &gloss_gpu, true, |fmt, s, mips| {
                vec![0u8; bc_chain_bytes(fmt, s, mips)]
            })
        {
            img
        } else {
            let gloss_layers: Vec<Vec<u8>> = gloss_bytes
                .iter()
                .map(|raw| {
                    raw.as_deref()
                        .and_then(|b| fmt_swtor::dds::read_capped(b, side).ok())
                        .map(|g| resample_layer(&g, side))
                        .unwrap_or_else(|| vec![0u8; (side * side * 4) as usize])
                })
                .collect();
            viewer::terrain_splat::bc3_layer_array(side, &gloss_layers, false)
        }
    } else {
        viewer::terrain_splat::empty_layer_array(layer_count as u32, false)
    };

    // Normal maps (`RotationMap1`): pack natively as BC3 (DXT5nm) D2Array when
    // every present layer is 512x512 BC3, otherwise unpack + bilinear/box
    // resample + renormalized normal mipmaps into BC5RgUnorm D2Array.
    let normal_array = if any_normal {
        flags |= 2;
        if let Some((img, _)) =
            try_pack_compressed_array(side, false, &normal_gpu, false, |_, s, mips| {
                flat_dxt5nm_bc3_chain(s, mips)
            })
        {
            flags |= 4; // normal_is_dxt5nm
            img
        } else {
            let flat = [128u8, 128, 255, 255].repeat((side * side) as usize);
            let normal_layers: Vec<Vec<u8>> = normal_bytes
                .iter()
                .map(|raw| {
                    raw.as_deref()
                        .and_then(|b| fmt_swtor::dds::read_capped(b, side).ok())
                        .map(|n| {
                            let unpacked = fmt_swtor::dds::unpacked_normal(&n);
                            resample_layer(&unpacked, side)
                        })
                        .unwrap_or_else(|| flat.clone())
                })
                .collect();
            viewer::terrain_splat::bc5_normal_layer_array(side, &normal_layers)
        }
    } else {
        viewer::terrain_splat::empty_layer_array(layer_count as u32, false)
    };

    Some(TerrainLayerPixels {
        array,
        gloss_array,
        normal_array,
        flags,
        slot: plan.slot,
    })
}

/// Resamples a decoded texture to `side` by `side` texels using box filtering
/// when downsampling and wrapping bilinear interpolation otherwise, so every
/// layer of a terrain array is the same size without nearest-neighbor aliasing.
fn resample_layer(d: &fmt_swtor::dds::Decoded, side: u32) -> Vec<u8> {
    if d.width == side && d.height == side {
        return d.rgba.clone();
    }
    let sw = d.width.max(1) as usize;
    let sh = d.height.max(1) as usize;
    let dw = side.max(1) as usize;
    let mut rgba = vec![0u8; dw * dw * 4];
    if sw > dw && sh > dw {
        // Box filter over each destination texel's source footprint.
        for y in 0..dw {
            let y0 = y * sh / dw;
            let y1 = ((y + 1) * sh / dw).max(y0 + 1).min(sh);
            for x in 0..dw {
                let x0 = x * sw / dw;
                let x1 = ((x + 1) * sw / dw).max(x0 + 1).min(sw);
                let mut sum = [0u32; 4];
                let mut count = 0u32;
                for sy in y0..y1 {
                    for sx in x0..x1 {
                        let s = (sy * sw + sx) * 4;
                        for c in 0..4 {
                            sum[c] += u32::from(d.rgba[s + c]);
                        }
                        count += 1;
                    }
                }
                let o = (y * dw + x) * 4;
                let half = count / 2;
                for c in 0..4 {
                    rgba[o + c] = ((sum[c] + half) / count) as u8;
                }
            }
        }
        return rgba;
    }
    // Wrapping bilinear interpolation (terrain layers tile seamlessly).
    let scale_x = sw as f32 / dw as f32;
    let scale_y = sh as f32 / dw as f32;
    for y in 0..dw {
        let fy = (y as f32 + 0.5) * scale_y - 0.5;
        let y0 = fy.floor();
        let ty = fy - y0;
        let sy0 = (y0 as isize).rem_euclid(sh as isize) as usize;
        let sy1 = (sy0 + 1) % sh;
        for x in 0..dw {
            let fx = (x as f32 + 0.5) * scale_x - 0.5;
            let x0 = fx.floor();
            let tx = fx - x0;
            let sx0 = (x0 as isize).rem_euclid(sw as isize) as usize;
            let sx1 = (sx0 + 1) % sw;
            let p00 = (sy0 * sw + sx0) * 4;
            let p10 = (sy0 * sw + sx1) * 4;
            let p01 = (sy1 * sw + sx0) * 4;
            let p11 = (sy1 * sw + sx1) * 4;
            let w00 = (1.0 - tx) * (1.0 - ty);
            let w10 = tx * (1.0 - ty);
            let w01 = (1.0 - tx) * ty;
            let w11 = tx * ty;
            let o = (y * dw + x) * 4;
            for c in 0..4 {
                let v = f32::from(d.rgba[p00 + c]) * w00
                    + f32::from(d.rgba[p10 + c]) * w10
                    + f32::from(d.rgba[p01 + c]) * w01
                    + f32::from(d.rgba[p11 + c]) * w11;
                rgba[o + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    rgba
}

/// A terrain tile's splat weights as the material samples them.
fn tile_weights(f: &fmt_swtor::hms::Field) -> Image {
    viewer::terrain_splat::weight_array(
        f.weight_width() as u32,
        f.weight_depth() as u32,
        f.layers.len(),
        &f.weights,
    )
}

/// The paint of one terrain tile as its material samples it.
pub struct TilePaint {
    /// The share of each layer.
    pub weights: Image,
    /// The colour map, when the tile has one.
    pub colours: Option<Image>,
}

fn tile_paint(f: &fmt_swtor::hms::Field) -> TilePaint {
    TilePaint {
        weights: tile_weights(f),
        colours: f
            .colours
            .as_ref()
            .map(|rgb| viewer::terrain_splat::colour_map(f.width as u32, f.depth as u32, rgb)),
    }
}

/// One terrain tile made ready to place: its index among the area's tiles,
/// bounds, fine mesh and its triangle count, reduced meshes and paint.
pub struct BuiltTile {
    pub index: usize,
    pub bounds: Box3,
    pub fine: Mesh,
    pub triangles: usize,
    /// The reduced meshes and the distances they start at, nearest first.
    pub reduced: Vec<(f32, Mesh)>,
    pub paint: Option<TilePaint>,
}

/// Where the game changes to each of a terrain tile's own reduced levels, in
/// metres from the camera to the tile's box.
const OWN_LEVELS_FROM_M: [f32; 3] = [64.0, 128.0, 256.0];

/// The same for the even grids that stand in for a tile whose own levels do
/// not fit its heights. They follow the ground less closely, so they start
/// farther out.
const GRID_LEVELS_FROM_M: [f32; 2] = [80.0, 200.0];

/// Every tile's meshes and paint, on `workers` threads. The loading
/// screen's worker does this ahead of `show_area` (~0.15-0.2 s of the
/// arrival's frame).
pub fn build_terrain_tiles(
    tiles: &[swtor_world::terrain::PlacedTile],
    workers: usize,
) -> Vec<BuiltTile> {
    let build = |i: usize| -> Option<BuiltTile> {
        let t = &tiles[i];
        let (low, high) = t.bounds()?;
        let own: Option<Vec<_>> = (1..=OWN_LEVELS_FROM_M.len())
            .map(|level| t.own_level_mesh(level))
            .collect();
        // The game's nearest two levels have no border walls. They meet
        // closely enough, and a wall beside a cliff would hang down into the
        // rooms below it. Only the even grids need walls at every level.
        let fine = if own.is_some() {
            t.to_mesh_lod(0)
        } else {
            t.to_draw_mesh(0)
        };
        let reduced: Vec<(f32, swtor_world::terrain::TerrainMesh)> = match own {
            Some(own) => OWN_LEVELS_FROM_M.into_iter().zip(own).collect(),
            // Even grids of 4 m and 8 m cells, or a tile without a
            // heightfield, whose nearest and last levels are used.
            None => {
                let last = if t.tile.field.is_some() {
                    2
                } else {
                    t.tile.lod_triangles.len()
                };
                let levels = [1, last];
                GRID_LEVELS_FROM_M
                    .into_iter()
                    .zip(levels)
                    .take(last.min(2))
                    .map(|(from, level)| (from, t.to_draw_mesh(level)))
                    .collect()
            }
        };
        Some(BuiltTile {
            index: i,
            bounds: Box3::new(low.to_array(), high.to_array()),
            triangles: fine.indices.len() / 3,
            fine: viewer::terrain::terrain_bevy_mesh(&fine),
            reduced: reduced
                .iter()
                .map(|(from, mesh)| (*from, viewer::terrain::terrain_bevy_mesh(mesh)))
                .collect(),
            paint: t.tile.field.as_ref().map(tile_paint),
        })
    };
    let workers = workers.clamp(1, tiles.len().max(1));
    if workers <= 1 || tiles.len() <= 4 {
        return (0..tiles.len()).filter_map(build).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let prio = tor_vfs::priority::Inherit::here();
    let mut built: Vec<BuiltTile> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    tor_vfs::priority::inherit(prio);
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= tiles.len() {
                            break;
                        }
                        out.extend(build(i));
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    built.sort_by_key(|t| t.index);
    built
}

/// A tile's own terrain material: its layer slots mapped into the area's
/// arrays, and its weights and colour map as textures. `None` when the tile
/// has no field.
pub fn terrain_splat_material(
    tile: &swtor_world::terrain::PlacedTile,
    layers: &TerrainLayers,
    paint: Option<TilePaint>,
    images: &mut Assets<Image>,
    base: &StandardMaterial,
    room_handle: viewer::uber::SwtorRoomHandle,
    global_ramp: &viewer::uber::SwtorRampTexture,
) -> Option<viewer::terrain_splat::TerrainSplatMaterial> {
    use viewer::terrain_splat::{MAX_SLOTS, TerrainSplatExt, TerrainSplatUniform};
    let f = tile.tile.field.as_ref()?;
    let slots = f.layers.len().min(MAX_SLOTS);
    let TilePaint { weights, colours } = paint.unwrap_or_else(|| tile_paint(f));
    let colour_size = colours.as_ref().map_or(Vec2::ONE, Image::size_f32);
    let mut uniform = TerrainSplatUniform {
        layer: [IVec4::splat(-1); 4],
        scale: [Vec4::ONE; 4],
        weights_size: Vec4::new(
            f.weight_width() as f32,
            f.weight_depth() as f32,
            slots as f32,
            layers.flags as f32,
        ),
        colour_size: colour_size.extend(0.0).extend(0.0),
    };
    for k in 0..slots {
        // Unused slots (255) and ids the palette lacks (id 0 on Tython)
        // draw nothing; the other layers' weights are renormalised.
        if let Some(slot) = layers.slot.get(&f.layers[k]) {
            uniform.layer[k / 4][k % 4] = slot.packed;
            uniform.scale[k / 4][k % 4] = slot.scale;
        }
    }
    let weights = images.add(weights);
    let colours = colours.map_or_else(|| layers.no_colours.clone(), |c| images.add(c));
    Some(viewer::terrain_splat::TerrainSplatMaterial {
        base: base.clone(),
        extension: viewer::bindless::Bindless(TerrainSplatExt {
            uniform,
            layers: layers.array.clone(),
            weights,
            ramp_texture: room_handle.ramp,
            lighting: room_handle.lighting,
            cloud_texture: room_handle.cloud_texture,
            cloud_mask_texture: room_handle.cloud_mask_texture,
            gloss_layers: layers.gloss_array.clone(),
            normal_layers: layers.normal_array.clone(),
            colours,
            local_lights: global_ramp.local_lights.clone(),
            gobo_atlas_texture: global_ramp.gobo_atlas.clone(),
            falloff_ramp_texture: global_ramp.falloff_ramp_atlas.clone(),
        }),
    })
}

/// The material a placed prop names, read and decoded the first time the
/// prop comes into view. An area's props are not all decoded up front, so a
/// room the player never enters costs no texels.
#[derive(Component)]
pub struct Reveal(pub String);

/// Reads the chosen area and its arrival path before `setup`. Only a valid
/// area becomes area play; otherwise `setup` builds the practice arena.
/// One lighting texture decoded ahead, as the `swtor_world::lighting`
/// reader answered.
enum LightDecode {
    /// An environment map's faces, with their mean radiance worked out on
    /// the worker (~5-10 ms a 512-texel map).
    Env(Result<(u32, Vec<u8>, f32), String>),
    Lut(Result<(u32, Vec<u8>), String>),
    Ramp(Result<[Vec<[f32; 3]>; 2], String>),
    Cloud(Result<(u32, u32, Vec<u8>), String>),
    Falloff(Result<Vec<[f32; 3]>, String>),
}

/// What [`start_lighting_prefetch`]'s worker read for an area: the area
/// parsed, and its lighting textures decoded, by kind and lower-case name.
#[derive(Default)]
struct LightingPrefetch {
    area_id: String,
    parsed: Option<std::sync::Arc<swtor_world::areas::ParsedArea>>,
    decoded: std::collections::HashMap<(u8, String), LightDecode>,
    /// The area's effect lights, read.
    fx_lights: Option<Vec<swtor_world::lighting::FxAreaLight>>,
    /// Its rooms' lighting zones, read.
    zones: Option<Result<Vec<swtor_world::lighting::RoomZone>, String>>,
    /// Its natural cover spots, in the order the simulation indexes them.
    cover: Option<Vec<sim::CoverPoint>>,
}

static LIGHTING_PREFETCH: std::sync::Mutex<Option<LightingPrefetch>> = std::sync::Mutex::new(None);

/// The area's effect lights, when the worker read them for `id`, taken.
fn prefetched_fx_lights(id: &str) -> Option<Vec<swtor_world::lighting::FxAreaLight>> {
    let mut held = LIGHTING_PREFETCH.lock().ok()?;
    let held = held.as_mut().filter(|p| p.area_id == id)?;
    held.fx_lights.take()
}

/// The area's room lighting zones, when the worker read them for `id`, taken.
fn prefetched_zones(id: &str) -> Option<Result<Vec<swtor_world::lighting::RoomZone>, String>> {
    let mut held = LIGHTING_PREFETCH.lock().ok()?;
    let held = held.as_mut().filter(|p| p.area_id == id)?;
    held.zones.take()
}

/// The area's parse, when the worker made it for `id`.
fn prefetched_parse(id: &str) -> Option<std::sync::Arc<swtor_world::areas::ParsedArea>> {
    let held = LIGHTING_PREFETCH.lock().ok()?;
    let held = held.as_ref().filter(|p| p.area_id == id)?;
    held.parsed.clone()
}

/// The area's cover spots, when the worker found them for `id`. They are
/// copied and not taken, because entering the same area again reuses this
/// parse.
fn prefetched_cover(id: &str) -> Option<Vec<sim::CoverPoint>> {
    let held = LIGHTING_PREFETCH.lock().ok()?;
    let held = held.as_ref().filter(|p| p.area_id == id)?;
    held.cover.clone()
}

/// How many areas [`start_lighting_prefetch`]'s workers are reading.
static AREAS_BEING_READ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Counts one read of an area for as long as it lives, so a read that stops
/// half-way is no longer waited for.
struct AreaRead;

impl AreaRead {
    fn begin() -> Self {
        AREAS_BEING_READ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self
    }
}

impl Drop for AreaRead {
    fn drop(&mut self) {
        AREAS_BEING_READ.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Whether a worker still reads an area. The start-up work of an area waits
/// for it, because it would otherwise read the area and decode the lighting
/// textures a second time, in one frame.
fn area_being_read() -> bool {
    AREAS_BEING_READ.load(std::sync::atomic::Ordering::SeqCst) > 0
}

/// The natural cover spots `parsed` places, as the simulation holds them.
fn cover_points_from(parsed: &swtor_world::areas::ParsedArea) -> Vec<sim::CoverPoint> {
    swtor_world::cover::cover_spots(parsed)
        .into_iter()
        .map(|spot| sim::CoverPoint {
            position: spot.position,
            facing_deg: spot.facing_deg,
            half_length_cm: spot.half_length_cm,
            height_cm: spot.height_cm,
        })
        .collect()
}

/// A lighting texture the worker decoded for `id`, taken.
fn prefetched_light(id: &str, kind: u8, name: &str) -> Option<LightDecode> {
    let mut held = LIGHTING_PREFETCH.lock().ok()?;
    let held = held.as_mut().filter(|p| p.area_id == id)?;
    held.decoded.remove(&(kind, name.to_ascii_lowercase()))
}

/// Parses the area being loaded and decodes its lighting textures (every
/// room's environment map, colour cube, ramps and cloud maps) on a worker
/// while the loading screen waits for the catalog and the abilities, so
/// `load_area_play` finds them ready: its frame was ~0.45 s.
///
/// This runs once for every loading. Loading the same area again keeps the
/// parse, and only decodes the textures, which the loading before took.
///
/// Once the area is parsed, the workers that make its models begin too, unless
/// the catalog is still being read.
pub fn start_lighting_prefetch(
    mut commands: Commands,
    load: Option<Res<AreaLoad>>,
    choice: Option<Res<AreaChoice>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    mut started: Local<Option<(String, std::time::Instant)>>,
) {
    let (Some(load), Some(choice), Some(install)) = (load, choice, shared_install) else {
        return;
    };
    let id = choice.id.trim().to_string();
    let this = (id.clone(), load.since);
    if started.as_ref() == Some(&this) {
        return;
    }
    *started = Some(this);
    let known = LIGHTING_PREFETCH
        .lock()
        .ok()
        .and_then(|mut held| held.take())
        .filter(|held| held.area_id == id)
        .and_then(|held| Some((held.parsed?, held.cover)));
    let install = install.0.clone();
    let catalog = catalog.map(|catalog| catalog.0.clone());
    let ahead = crate::area_prefetch::WorkersAhead::default();
    commands.insert_resource(ahead.clone());
    let reading = AreaRead::begin();
    viewer::loaders::pool()
        .spawn(async move {
            let _reading = reading;
            let started = std::time::Instant::now();
            let (parsed, cover) = match known {
                Some(known) => known,
                None => {
                    let Ok(parsed) = swtor_world::areas::ParsedArea::read(&install, &id) else {
                        return;
                    };
                    let cover = Some(cover_points_from(&parsed));
                    (std::sync::Arc::new(parsed), cover)
                }
            };
            if let Some(catalog) = catalog {
                ahead.start(parsed.clone(), catalog, install.clone());
            }
            let profile = std::env::var("OPENHERO_LIGHT_PROFILE").ok();
            let mut wanted: Vec<swtor_world::lighting::Lighting> =
                swtor_world::lighting::of_area_from(&parsed, profile.as_deref(), None)
                    .into_iter()
                    .collect();
            let zones = profile
                .is_none()
                .then(|| swtor_world::lighting::room_zones_from(&parsed));
            if let Some(Ok(read)) = &zones {
                wanted.extend(read.iter().map(|zone| zone.lighting.clone()));
            }
            let mut named_by = std::collections::HashMap::new();
            for l in &wanted {
                let named: [(u8, Option<&str>); 5] = [
                    (0, l.environment_map.as_deref()),
                    (1, l.color_lookup_table.as_deref()),
                    (2, l.illumination_map.as_deref()),
                    (
                        3,
                        l.scrolling
                            .enabled
                            .then_some(l.scrolling.texture_map.as_deref())
                            .flatten(),
                    ),
                    (
                        3,
                        l.scrolling
                            .enabled
                            .then_some(l.scrolling.mask_map.as_deref())
                            .flatten(),
                    ),
                ];
                for (kind, name) in named {
                    let Some(name) = name else { continue };
                    named_by
                        .entry((kind, name.to_ascii_lowercase()))
                        .or_insert_with(|| name.to_string());
                }
            }
            // The lamps' lens (gobo) maps, falloff curves and profile
            // ramps, and the area's effect lights (~0.1 s of the start-up
            // frame otherwise).
            for lamp in swtor_world::lighting::lamps_from(&parsed) {
                let named: [(u8, Option<&str>); 3] = [
                    (4, lamp.lens.as_deref()),
                    (5, lamp.falloff.as_deref()),
                    (2, lamp.profile.as_deref()),
                ];
                for (kind, name) in named {
                    let Some(name) = name else { continue };
                    named_by
                        .entry((kind, name.to_ascii_lowercase()))
                        .or_insert_with(|| name.to_string());
                }
            }
            let decode = |kind: u8, name: &str| {
                let files: &dyn swtor_world::materials::Files = &*install;
                match kind {
                    0 => {
                        LightDecode::Env(swtor_world::lighting::environment_faces(files, name).map(
                            |(size, faces)| {
                                let mean = mean_radiance(size, &faces);
                                (size, faces, mean)
                            },
                        ))
                    }
                    1 => LightDecode::Lut(swtor_world::lighting::color_cube(files, name)),
                    2 => LightDecode::Ramp(swtor_world::lighting::ramp_2d(files, name)),
                    5 => LightDecode::Falloff(swtor_world::lighting::falloff_1d(files, name)),
                    _ => LightDecode::Cloud(swtor_world::lighting::light_texture_rgba(files, name)),
                }
            };
            let (fx_lights, decoded) = crate::area_prefetch::beside(
                || swtor_combat_data::fx::area_fx_lights_from(&install, &parsed),
                || {
                    crate::area_prefetch::each_on_a_core(
                        named_by.into_iter().collect(),
                        |((kind, key), name)| ((kind, key), decode(kind, &name)),
                    )
                    .into_iter()
                    .collect::<std::collections::HashMap<_, _>>()
                },
            );
            let fx_lights = Some(fx_lights);
            info!(
                "perf: area {id} parsed and {} lighting textures decoded in {:.0} ms on a worker",
                decoded.len(),
                started.elapsed().as_secs_f64() * 1000.0
            );
            if let Ok(mut held) = LIGHTING_PREFETCH.lock() {
                *held = Some(LightingPrefetch {
                    area_id: id,
                    parsed: Some(parsed),
                    decoded,
                    fx_lights,
                    zones,
                    cover,
                });
            }
        })
        .detach();
}

pub fn load_area_play(
    mut commands: Commands,
    shared_install: Option<Res<viewer::SharedInstall>>,
    mut game: ResMut<Game>,
    mut images: ResMut<Assets<Image>>,
    mut local_lights_res: Option<ResMut<viewer::swtor_lights::SwtorLocalLightsResource>>,
    choice: Res<AreaChoice>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
) {
    let started = std::time::Instant::now();
    // A load that fails below ends in the practice arena, which has no
    // cover spots of its own.
    game.world.set_cover_points(Vec::new());
    let AreaChoice { id, spawn } = &*choice;
    let id = id.trim().to_string();
    let spawn = spawn.clone();
    let Some(install) = open_or_shared_install(&mut commands, shared_install.as_deref()) else {
        game.log.push(format!(
            "area {id}: no game install found; using the practice arena"
        ));
        return;
    };
    let parse_started = std::time::Instant::now();
    let parsed = match prefetched_parse(&id).map(Ok).unwrap_or_else(|| {
        swtor_world::areas::ParsedArea::read(&install, &id).map(std::sync::Arc::new)
    }) {
        Ok(p) => p,
        Err(e) => {
            game.log
                .push(format!("area {id}: {e}; using the practice arena"));
            return;
        }
    };
    info!(
        "perf: ParsedArea::read({id}, {} rooms) took {:.1} ms",
        parsed.area.rooms.len(),
        parse_started.elapsed().as_secs_f64() * 1000.0
    );
    let mut area = parsed.area.clone();
    if let Some(taxi) = &spawn {
        swtor_world::areas::set_spawn_point(&mut area, taxi);
        let line = format!(
            "area {}: spawning at taxi point {} ({:.1}, {:.1}, {:.1})",
            area.name, taxi.name, taxi.position[0], taxi.position[1], taxi.position[2]
        );
        println!("{line}");
        game.log.push(line);
    }
    // Warzones and arenas have no arrival path: the player starts at the
    // Republic team's respawn instead.
    if area.arrival().is_none() {
        let (_, spawners, _) = swtor_world::spawners::area_spawners_from(&parsed);
        if let Some(start) = swtor_world::areas::add_team_start(&mut area, &spawners) {
            let line = format!(
                "area {}: no arrival path; the player starts at {start}",
                area.name
            );
            println!("{line}");
            game.log.push(line);
        }
    }
    if !viewer::area_in_play(Some(&area)) {
        game.log.push(format!(
            "area {} ({id}): no arrival path; using the practice arena",
            area.name
        ));
        return;
    }
    game.log.push(viewer::area_play_report(&area));
    let cover = prefetched_cover(&id).unwrap_or_else(|| cover_points_from(&parsed));
    info!("area {id}: {} cover spots", cover.len());
    game.world.set_cover_points(cover);
    // The room's own light rig, from the settings text beside its rooms. A
    // room can be tried on its own with `OPENHERO_LIGHT_PROFILE`.
    let mut marks = Marks::new();
    let profile = std::env::var("OPENHERO_LIGHT_PROFILE").ok();
    let override_arrival = area
        .arrival()
        .and_then(|path| path.points.first())
        .map(|path| path.position);
    let lighting =
        match swtor_world::lighting::of_area_from(&parsed, profile.as_deref(), override_arrival) {
            Ok(lighting) => {
                let line = lighting_line(&lighting);
                // The log is drawn on screen, and a still run has no one to read
                // it, so the same line goes to the terminal.
                println!("{line}");
                game.log.push(line);
                Some(lighting)
            }
            Err(error) => {
                game.log.push(format!(
                    "lighting: {id}: {error}; the practice arena's sun stands in"
                ));
                None
            }
        };
    // The lights the rooms place, the ramp the room is shaded by, and the
    // cubemap it reflects. Each one is named by the profile the room reads.
    marks.mark("lighting");
    let mut lamps = swtor_world::lighting::lamps_from(&parsed);
    // The lamps placeable records carry (floodlights, lit consoles) join the
    // rooms' own, in the room whose spawner places them.
    if let Some(catalog) = shared_catalog.as_deref() {
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog.0,
            install: &install,
        };
        let (placed, _) = swtor_story::placeables::placeable_lamps_from(&parsed, &source);
        if !placed.is_empty() {
            game.log
                .push(format!("lamps: {} more from placeables", placed.len()));
        }
        lamps.extend(placed);
    }
    marks.mark("lamps");
    // Preload room zones, colour cubes, cubemaps, ramps and sky anchors so
    // walking between rooms transitions lighting smoothly without hitching.
    let mut env_cache: std::collections::HashMap<String, Option<(Handle<Image>, f32)>> =
        Default::default();
    let mut lut_cache: std::collections::HashMap<String, Option<Handle<Image>>> =
        Default::default();
    let mut ramp_cache: std::collections::HashMap<String, Option<[Vec<[f32; 3]>; 2]>> =
        Default::default();
    let mut load_env = |name: &str,
                        images: &mut Assets<Image>,
                        game: &mut Game,
                        announce: bool|
     -> Option<(Handle<Image>, f32)> {
        let key = name.to_ascii_lowercase();
        if let Some(cached) = env_cache.get(&key) {
            return cached.clone();
        }
        let ahead = match prefetched_light(&id, 0, name) {
            Some(LightDecode::Env(faces)) => Some(faces),
            _ => None,
        };
        let loaded = match ahead.unwrap_or_else(|| {
            swtor_world::lighting::environment_faces(&*install, name).map(|(size, faces)| {
                let mean = mean_radiance(size, &faces);
                (size, faces, mean)
            })
        }) {
            Ok((size, faces, mean)) => {
                if announce {
                    let line =
                        format!("environment map: {size} texels a side, mean radiance {mean:.4}");
                    println!("{line}");
                    game.log.push(line);
                }
                Some((images.add(cube_image(size, faces)), mean))
            }
            Err(error) => {
                if announce {
                    game.log.push(format!("environment map: {error}"));
                }
                None
            }
        };
        env_cache.insert(key, loaded.clone());
        loaded
    };
    let mut load_lut = |name: &str,
                        images: &mut Assets<Image>,
                        game: &mut Game,
                        announce: bool|
     -> Option<Handle<Image>> {
        let key = name.to_ascii_lowercase();
        if let Some(cached) = lut_cache.get(&key) {
            return cached.clone();
        }
        let ahead = match prefetched_light(&id, 1, name) {
            Some(LightDecode::Lut(cube)) => Some(cube),
            _ => None,
        };
        let loaded =
            match ahead.unwrap_or_else(|| swtor_world::lighting::color_cube(&*install, name)) {
                Ok((size, rgba)) => {
                    if announce {
                        let line = format!("color cube: {name} ({size}x{size}x{size})");
                        println!("{line}");
                        game.log.push(line);
                    }
                    Some(images.add(viewer::colorcube::cube_image(size, rgba)))
                }
                Err(error) => {
                    if announce {
                        game.log.push(format!("color cube: {error}"));
                    }
                    None
                }
            };
        lut_cache.insert(key, loaded.clone());
        loaded
    };
    let mut load_ramp =
        |name: &str, game: &mut Game, announce: bool| -> Option<[Vec<[f32; 3]>; 2]> {
            let key = name.to_ascii_lowercase();
            if let Some(cached) = ramp_cache.get(&key) {
                return cached.clone();
            }
            let ahead = match prefetched_light(&id, 2, name) {
                Some(LightDecode::Ramp(ramp)) => Some(ramp),
                _ => None,
            };
            let loaded =
                match ahead.unwrap_or_else(|| swtor_world::lighting::ramp_2d(&*install, name)) {
                    Ok(ramp) => Some(ramp),
                    Err(error) => {
                        if announce {
                            game.log.push(format!("ramp: {error}"));
                        }
                        None
                    }
                };
            ramp_cache.insert(key, loaded.clone());
            loaded
        };
    let mut cloud_cache: std::collections::HashMap<String, Option<Handle<Image>>> =
        std::collections::HashMap::new();
    let mut load_cloud = |name: &str, images: &mut Assets<Image>| -> Option<Handle<Image>> {
        let key = name.to_ascii_lowercase();
        if let Some(cached) = cloud_cache.get(&key) {
            return cached.clone();
        }
        let ahead = match prefetched_light(&id, 3, name) {
            Some(LightDecode::Cloud(rgba)) => Some(rgba),
            _ => None,
        };
        let loaded = ahead
            .unwrap_or_else(|| swtor_world::lighting::light_texture_rgba(&*install, name))
            .ok()
            .map(|(w, h, rgba)| {
                let mut img = Image::new(
                    bevy::render::render_resource::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    bevy::render::render_resource::TextureDimension::D2,
                    rgba,
                    bevy::render::render_resource::TextureFormat::Rgba8Unorm,
                    bevy::asset::RenderAssetUsages::RENDER_WORLD,
                );
                img.sampler =
                    bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
                        address_mode_u: bevy::image::ImageAddressMode::Repeat,
                        address_mode_v: bevy::image::ImageAddressMode::Repeat,
                        mag_filter: bevy::image::ImageFilterMode::Linear,
                        min_filter: bevy::image::ImageFilterMode::Linear,
                        ..default()
                    });
                images.add(img)
            });
        cloud_cache.insert(key, loaded.clone());
        loaded
    };

    let ramp_pair = lighting
        .as_ref()
        .and_then(|l| l.illumination_map.as_deref())
        .and_then(|name| load_ramp(name, &mut game, true));
    let (ramp_shadow, ramp) = match ramp_pair {
        Some([shadow, lit]) => (Some(shadow), Some(lit)),
        None => (None, None),
    };
    let environment = lighting
        .as_ref()
        .and_then(|l| l.environment_map.as_deref())
        .and_then(|name| load_env(name, &mut images, &mut game, true));
    let color_cube = lighting
        .as_ref()
        .and_then(|l| l.color_lookup_table.as_deref())
        .and_then(|name| load_lut(name, &mut images, &mut game, true));
    let identity_lut = images.add(viewer::colorcube::identity_cube());
    let cloud_texture = lighting
        .as_ref()
        .filter(|l| l.scrolling.enabled)
        .and_then(|l| l.scrolling.texture_map.as_deref())
        .and_then(|n| load_cloud(n, &mut images));
    let cloud_mask_texture = lighting
        .as_ref()
        .filter(|l| l.scrolling.enabled)
        .and_then(|l| l.scrolling.mask_map.as_deref())
        .and_then(|n| load_cloud(n, &mut images));

    marks.mark("area textures");
    // Build per-room lighting zones when no single profile was forced by env.
    let raw_zones = if profile.is_some() {
        vec![]
    } else {
        prefetched_zones(&id)
            .unwrap_or_else(|| swtor_world::lighting::room_zones_from(&parsed))
            .unwrap_or_default()
    };
    marks.mark("zones read");
    let mut sky_anchors: std::collections::HashMap<String, Vec3> = Default::default();
    let mut register_sky = |name: &str| {
        let lower = name.to_ascii_lowercase();
        if sky_anchors.contains_key(&lower) {
            return;
        }
        if let Some(anchor) = swtor_world::lighting::sky_anchor_from(&parsed, name) {
            sky_anchors.insert(lower, Vec3::from(anchor));
        }
    };
    if let Some(sky) = lighting.as_ref().and_then(|l| l.skyscene_room.as_deref()) {
        register_sky(sky);
    }
    for room in &area.rooms {
        if room.to_ascii_lowercase().contains("sky") {
            register_sky(room);
        }
    }
    for zone in &raw_zones {
        if let Some(sky) = zone.lighting.skyscene_room.as_deref()
            && !swtor_world::lighting::place_not_sky(&parsed, &raw_zones, sky)
        {
            register_sky(sky);
        }
    }
    let mut zones = Vec::with_capacity(raw_zones.len());
    for zone in raw_zones {
        let z_ramp_pair = zone
            .lighting
            .illumination_map
            .as_deref()
            .and_then(|n| load_ramp(n, &mut game, false));
        let (z_ramp_shadow, z_ramp) = match z_ramp_pair {
            Some([shadow, lit]) => (Some(shadow), Some(lit)),
            None => (None, None),
        };
        let z_env = zone
            .lighting
            .environment_map
            .as_deref()
            .and_then(|n| load_env(n, &mut images, &mut game, false));
        let z_lut = zone
            .lighting
            .color_lookup_table
            .as_deref()
            .and_then(|n| load_lut(n, &mut images, &mut game, false));
        let z_cloud = if zone.lighting.scrolling.enabled {
            zone.lighting
                .scrolling
                .texture_map
                .as_deref()
                .and_then(|n| load_cloud(n, &mut images))
        } else {
            None
        };
        let z_cloud_mask = if zone.lighting.scrolling.enabled {
            zone.lighting
                .scrolling
                .mask_map
                .as_deref()
                .and_then(|n| load_cloud(n, &mut images))
        } else {
            None
        };
        let here: Vec<swtor_world::lighting::Lamp> = lamps
            .iter()
            .filter(|lamp| lamp.room.eq_ignore_ascii_case(&zone.room))
            .cloned()
            .collect();
        let built = room_light(&zone.lighting, z_ramp.as_deref(), &here);
        if std::env::var_os("OPENHERO_LAMP_LOG").is_some() {
            eprintln!(
                "zone {} takes {} of {} lamps",
                zone.room,
                here.len(),
                lamps.len()
            );
        }
        zones.push(LoadedZone {
            zone,
            room: built,
            ramp: z_ramp.clone(),
            ramp_shadow: z_ramp_shadow,
            lamps: here,
            environment: z_env,
            color_cube: z_lut,
            cloud_texture: z_cloud,
            cloud_mask_texture: z_cloud_mask,
        });
    }
    if !lamps.is_empty() {
        let rooms: std::collections::BTreeSet<&str> =
            lamps.iter().map(|lamp| lamp.room.as_str()).collect();
        // The warmest lamp is the one whose red most exceeds its blue. Each
        // channel's own highest value, which this line printed before, came
        // from different lamps and always read as white.
        let warmest = lamps
            .iter()
            .map(|lamp| lamp.colour)
            .max_by(|a, b| (a[0] - a[2]).total_cmp(&(b[0] - b[2])))
            .unwrap_or([1.0; 3]);
        let line = format!(
            "lamps: {} placed in {} rooms; the warmest is {:.2},{:.2},{:.2} and the strongest {:.2}",
            lamps.len(),
            rooms.len(),
            warmest[0],
            warmest[1],
            warmest[2],
            lamps
                .iter()
                .map(|lamp| lamp.intensity)
                .fold(0.0f32, f32::max)
        );
        println!("{line}");
        game.log.push(line);
    }
    marks.mark("zones built");
    info!("{}", marks.line(&format!("load_area_play({id}) lighting")));
    info!(
        "perf: load_area_play({id}) took {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    // Pack unique `.lit` gobo (`lightIlluminationMap`), falloff
    // (`lightFalloffMap`), and per-light ramp (`rampLightMap`) DDS textures
    // into the shared GPU atlases in `SwtorLocalLightsResource`.
    if let Some(ref mut local_res) = local_lights_res {
        let mut seen_gobo = std::collections::HashSet::new();
        let mut seen_falloff = std::collections::HashSet::new();
        let mut seen_ramp = std::collections::HashSet::new();
        let mut gobo_list = Vec::new();
        let mut falloff_list = Vec::new();
        let mut ramp_list = Vec::new();
        for lamp in &lamps {
            if let Some(name) = lamp.lens.as_deref() {
                let key = name.to_ascii_lowercase();
                if seen_gobo.insert(key)
                    && let Ok((w, h, rgba)) = match prefetched_light(&id, 4, name) {
                        Some(LightDecode::Cloud(read)) => read,
                        _ => swtor_world::lighting::light_texture_rgba(&*install, name),
                    }
                {
                    gobo_list.push((name.to_string(), w, h, rgba));
                }
            }
            if let Some(name) = lamp.falloff.as_deref() {
                let key = name.to_ascii_lowercase();
                if seen_falloff.insert(key)
                    && let Ok(curve) = match prefetched_light(&id, 5, name) {
                        Some(LightDecode::Falloff(read)) => read,
                        _ => swtor_world::lighting::falloff_1d(&*install, name),
                    }
                {
                    falloff_list.push((name.to_string(), curve));
                }
            }
            if let Some(name) = lamp.profile.as_deref() {
                let key = name.to_ascii_lowercase();
                if seen_ramp.insert(key)
                    && let Some([shadow, lit]) = load_ramp(name, &mut game, false)
                {
                    ramp_list.push((name.to_string(), shadow, lit));
                }
            }
        }
        let (gobo_img, gobo_rects) = viewer::swtor_lights::pack_gobo_atlas(&gobo_list);
        if let Some(mut dst) = images.get_mut(&local_res.gobo_atlas) {
            *dst = gobo_img;
        }
        let (fr_img, falloff_rows, ramp_rows, fr_height) =
            viewer::swtor_lights::pack_falloff_ramp_atlas(&falloff_list, &ramp_list);
        if let Some(mut dst) = images.get_mut(&local_res.falloff_ramp_atlas) {
            *dst = fr_img;
        }
        local_res.gobo_rects = gobo_rects;
        local_res.falloff_rows = falloff_rows;
        local_res.ramp_rows = ramp_rows;
        local_res.falloff_ramp_height = fr_height;
    }
    // Only pre-multiply `lamp.colour` by its profile ramp's peak lit texel as a
    // fallback for lamps that do not have a loaded per-light `rampLightMap` row.
    // Lamps with `HAS_RAMP` sample `rampLightMap` directly in `swtor_uber_local_light`.
    {
        let loaded_ramps = local_lights_res.as_ref().map(|r| &r.ramp_rows);
        let mut lamp_ramp_peak: std::collections::HashMap<String, [f32; 3]> = Default::default();
        for lamp in &mut lamps {
            if let Some(profile_name) = lamp.profile.as_deref() {
                let key = profile_name.to_ascii_lowercase();
                if loaded_ramps.is_some_and(|rows| rows.contains_key(&key)) {
                    continue;
                }
                let peak = *lamp_ramp_peak.entry(key).or_insert_with(|| {
                    swtor_world::lighting::ramp(&*install, profile_name)
                        .ok()
                        .and_then(|r| r.last().copied())
                        .unwrap_or([1.0, 1.0, 1.0])
                });
                lamp.colour[0] *= peak[0];
                lamp.colour[1] *= peak[1];
                lamp.colour[2] *= peak[2];
            }
        }
    }

    let portals = swtor_world::lighting::room_portals_from(&parsed);
    let portal_quads = swtor_world::lighting::room_portal_quads_from(&parsed);
    let mut room_pvs = RoomPvs::default();
    let area_dir = swtor_world::areas::area_folder(&id);
    for room in &parsed.area.rooms {
        if let Some(Ok(bytes)) = install.read(&format!("{area_dir}/{room}.dat"))
            && let Ok(meta) = fmt_swtor::area::read_room_meta(&bytes)
            && !meta.visible_rooms.is_empty()
        {
            room_pvs.visible_rooms.insert(
                room.to_ascii_lowercase(),
                meta.visible_rooms
                    .into_iter()
                    .map(|r| r.to_ascii_lowercase())
                    .collect(),
            );
        }
    }
    commands.insert_resource(room_pvs);
    let fx_lights = prefetched_fx_lights(&id)
        .unwrap_or_else(|| swtor_combat_data::fx::area_fx_lights_from(&install, &parsed));
    commands.insert_resource(viewer_lighting::AreaRegions(
        swtor_world::regions::EnviroRegions::read(&parsed),
    ));
    commands.insert_resource(ParsedAreaCache(parsed));
    commands.insert_resource(AreaPlay { id, area });
    if let Some(lighting) = lighting {
        let area_lighting = AreaLighting {
            lighting,
            lamps,
            fx_lights,
            ramp,
            ramp_shadow,
            environment,
            color_cube,
            identity_lut,
            cloud_texture,
            cloud_mask_texture,
            zones,
            portals,
            portal_quads,
            sky_anchors,
        };
        let room_ramps = viewer_lighting::build_room_ramps(&area_lighting, &mut images);
        commands.insert_resource(room_ramps);
        commands.insert_resource(area_lighting);
    }
}

pub use openhero_state::{AreaChoice, LoadingScreen, OpenPickerRequest, Picking, start_choice};

/// The area list, when the run named no area: the program opens on a picker
/// over a plain background, so any map the install holds can be tried without
/// knowing its folder id. The list is `data/areas.txt`, each id checked
/// against the install.
pub fn open_picker(
    commands: &mut Commands,
    shared_install: Option<&viewer::SharedInstall>,
    g: &mut Game,
) {
    let Some(install) = open_or_shared_install(commands, shared_install) else {
        g.log.push("picker: no game install found".into());
        return;
    };
    let path = swtor_world::arealist::path();
    let listed = match swtor_world::arealist::listed(&path) {
        Ok(listed) => listed,
        Err(error) => {
            g.log.push(format!("picker: {error}"));
            return;
        }
    };
    let areas = swtor_world::arealist::catalog(&install, &listed);
    if areas.is_empty() {
        g.log.push(format!(
            "picker: none of the {} listed areas is in the install",
            listed.len()
        ));
        return;
    }
    g.log.push(format!(
        "picker: {} areas in the install, of {} listed",
        areas.len(),
        listed.len()
    ));
    commands.insert_resource(viewer::chooser::Picker::new(&areas));
}

/// Defers `show_area` and `show_conversation` until the loading screen shows
/// the area's name, before decoding meshes, textures and characters.
#[derive(Resource)]
pub struct PendingAreaBuild {
    pub wait_frames: u8,
}

pub fn area_build_ready(
    pending: Option<Res<PendingAreaBuild>>,
    walk: Option<Res<SpawnerWalkBuild>>,
    looks: Option<Res<LookPrefetchBuild>>,
    geometry: Option<Res<crate::area_prefetch::AreaGeometryBuild>>,
    people: Option<Res<AreaPeople>>,
) -> bool {
    // The workers (spawner walk, NPC looks, the arrival's animation sets)
    // are done first; the loading screen draws meanwhile.
    pending.is_some_and(|p| p.wait_frames == 0)
        && walk.is_none()
        && looks.is_none()
        && geometry.is_none()
        && people.is_none()
        && !viewer_bodies::body_sets_building()
}

pub fn tick_loading_screen(pending: Option<ResMut<PendingAreaBuild>>) {
    if let Some(mut pending) = pending
        && pending.wait_frames > 0
    {
        pending.wait_frames -= 1;
    }
}

/// Maximum Euclidean distance from `anchor` to the 8 corners of `bounds`.
pub(crate) fn sky_box_corner_extent(anchor: Vec3, min: [f32; 3], max: [f32; 3]) -> f32 {
    let dx = (min[0] - anchor.x).abs().max((max[0] - anchor.x).abs());
    let dy = (min[1] - anchor.y).abs().max((max[1] - anchor.y).abs());
    let dz = (min[2] - anchor.z).abs().max((max[2] - anchor.z).abs());
    Vec3::new(dx, dy, dz).length()
}

/// Uniform scale factor that places a skyscene of radius `extent` at
/// [`SKY_DEPTH`], scaling down when `extent > SKY_DEPTH` so outer shells do not
/// clip past the 10,000 m far plane.
pub(crate) fn compute_sky_scale(extent: f32) -> f32 {
    if extent > 1.0 {
        (SKY_DEPTH / extent).clamp(1e-3, SKY_DEPTH)
    } else {
        1.0
    }
}

/// How far out a skyscene part is drawn, in metres: behind every area's
/// geometry, and inside the 10,000 m far plane with room for a dome's own
/// size.
pub const SKY_DEPTH: f32 = 7000.0;

/// A spot written as `x,y,z[,yaw]` (metres, degrees), as a saved
/// character's place and `OPENHERO_SPAWN_AT` are, to arrive at.
pub fn saved_spot(at: &str) -> Option<swtor_world::areas::TaxiPoint> {
    let v: Vec<f32> = at
        .split(',')
        .filter_map(|x| x.trim().parse().ok())
        .collect();
    (v.len() >= 3).then(|| swtor_world::areas::TaxiPoint {
        name: "saved spot".into(),
        position: [v[0] / 10.0, v[1] / 10.0, v[2] / 10.0],
        rotation: [0.0, v.get(3).copied().unwrap_or(0.0), 0.0],
    })
}

/// Puts up the loading screen and asks for `choice` to be loaded once the
/// screen has been drawn. The title names the area when its name is known,
/// and its id otherwise.
pub fn begin_load(
    commands: &mut Commands,
    drawn: &viewer::drawn::DrawnFrames,
    choice: AreaChoice,
    name: Option<&str>,
) {
    begin_load_at(commands, drawn.count(), choice, name);
}

/// [`begin_load`] given the renderer's count of complete frames.
pub fn begin_load_at(commands: &mut Commands, drawn: u32, choice: AreaChoice, name: Option<&str>) {
    let title = match (&choice.spawn, name) {
        (Some(taxi), Some(name)) => format!("Loading {name} ({})...", taxi.name),
        (None, Some(name)) => format!("Loading {name}..."),
        (_, None) => format!("Loading area {}...", choice.id),
    };
    info!(
        "loading screen: begin_load id={} title={title:?}",
        choice.id
    );
    let camera = commands
        .spawn((
            Camera2d,
            Camera {
                // After the area's camera, and over what it drew.
                order: 1,
                clear_color: ClearColorConfig::None,
                ..default()
            },
            LoadingCamera,
        ))
        .id();
    commands.insert_resource(choice);
    commands.insert_resource(AreaLoad {
        drawn,
        since: std::time::Instant::now(),
    });
    spawn_loading_screen(commands, camera, title);
}

/// The start-up work of an area or the practice arena: reading the clips and
/// the area, building the lights and the scene, and the model view. It runs
/// once the loading screen has been drawn, instead of before the first frame.
#[derive(bevy::ecs::schedule::ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct AreaStartup;

/// Present while the loading screen waits to be drawn before the area's
/// start-up work. The sim does not run while it is present. `drawn` is the
/// renderer's count of complete frames when the loading screen was spawned.
#[derive(Resource)]
pub struct AreaLoad {
    pub drawn: u32,
    pub since: std::time::Instant,
}

/// How many complete frames the loading screen is drawn in before the
/// area's start-up work begins. Bevy compiles its shaders in the background,
/// so the first frames of a run can come out empty; only a frame drawn with
/// every shader ready shows the loading screen.
pub const LOADING_SCREEN_FRAMES: u32 = 2;

/// How long the loading screen waits for those frames at most. A run whose
/// renderer never reports a complete frame still loads after this.
pub const LOADING_SCREEN_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The camera that draws the loading screen, on top of the area's own
/// camera. The area's camera draws nothing at all until Bevy has compiled the
/// shaders of its tone mapping, bloom, ambient occlusion and anti-aliasing,
/// so the loading screen keeps a plain camera of its own until the area's
/// camera is drawing.
#[derive(Component)]
pub struct LoadingCamera;

/// Present once the area has been built. The loading screen stays until the
/// renderer has drawn this many more complete frames, so the area's camera
/// is drawing when the screen goes.
#[derive(Resource)]
pub struct RevealArea {
    pub drawn: u32,
    pub since: std::time::Instant,
}

/// The loading screen's heading, which names the area once it has been read.
#[derive(Component)]
pub struct LoadingTitle;

/// Runs the area's start-up work once the loading screen has been drawn.
/// The program does not answer the window while this runs, but the loading
/// screen stays on it.
pub fn run_area_startup(world: &mut bevy::ecs::world::World) {
    // The catalog's worker is still going: the loading screen keeps
    // drawing until it is done.
    // The abilities are read on a worker too (`ArmBuild`), started once
    // the catalog is ready: with an install, wait for its answer.
    let (waiting_catalog, waiting_clips, waiting_arm, waiting_arm_ready) =
        (openhero_state::hooks().armory_wait_state)(world);
    let waiting_area = area_being_read();
    if waiting_catalog || waiting_clips || waiting_arm || waiting_arm_ready || waiting_area {
        if let Some(load) = world.get_resource::<AreaLoad>()
            && load.since.elapsed() >= std::time::Duration::from_secs(3)
        {
            static LAST_WARN: std::sync::Mutex<Option<std::time::Instant>> =
                std::sync::Mutex::new(None);
            if let Ok(mut last) = LAST_WARN.lock()
                && last.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(3))
            {
                *last = Some(std::time::Instant::now());
                warn!(
                    "loading screen waiting after {:.1}s: catalog={} clips={} arm={} arm_ready_missing={} area={}",
                    load.since.elapsed().as_secs_f32(),
                    waiting_catalog,
                    waiting_clips,
                    waiting_arm,
                    waiting_arm_ready,
                    waiting_area,
                );
            }
        }
        return;
    }
    let drawn = world.resource::<viewer::drawn::DrawnFrames>().count();
    let Some(load) = world.get_resource::<AreaLoad>() else {
        return;
    };
    let shown = drawn.saturating_sub(load.drawn) >= LOADING_SCREEN_FRAMES;
    if !shown && load.since.elapsed() < LOADING_SCREEN_LIMIT {
        return;
    }
    let frame = world.resource::<bevy::diagnostic::FrameCount>().0;
    info!(
        "loading screen: {} after {:.2} s, at frame {frame}",
        if shown {
            "drawn"
        } else {
            "not reported as drawn, going ahead"
        },
        load.since.elapsed().as_secs_f32()
    );
    world.remove_resource::<AreaLoad>();
    crate::area_switch::remember_baseline(world);
    world.run_schedule(AreaStartup);
    if let Some(name) = world
        .get_resource::<AreaPlay>()
        .map(|play| play.area.name.clone())
    {
        let mut titles = world.query_filtered::<&mut Text, With<LoadingTitle>>();
        for mut title in titles.iter_mut(world) {
            title.0 = format!("Loading {name}...");
        }
    }
    // Two more frames let the area's name be drawn before the build.
    world.insert_resource(PendingAreaBuild { wait_frames: 2 });
}

/// The full-window loading screen, drawn over everything else until
/// [`reveal_area`] removes it.
pub fn spawn_loading_screen(commands: &mut Commands, camera: Entity, title: String) -> Entity {
    // The run's first load shows the game's key art instead.
    if crate::loading_screen::booting() {
        return crate::loading_screen::spawn_boot(commands, camera, title);
    }
    spawn_usual_screen(commands, camera, title)
}

/// The loading screen every load after the run's first shows.
pub fn spawn_usual_screen(commands: &mut Commands, camera: Entity, title: String) -> Entity {
    commands
        .spawn((
            LoadingScreen,
            UiTargetCamera(camera),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(14.0),
                ..default()
            },
            BackgroundColor(Color::srgb(0.03, 0.05, 0.09)),
            GlobalZIndex(900),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new(title),
                LoadingTitle,
                TextFont {
                    font_size: FontSize::Px(34.0),
                    ..default()
                },
                TextColor(Color::srgb(0.95, 0.80, 0.36)),
            ));
            parent.spawn((
                Text::new("Reading archives, room geometry, textures, and characters..."),
                TextFont {
                    font_size: FontSize::Px(16.0),
                    ..default()
                },
                TextColor(Color::srgb(0.72, 0.78, 0.86)),
            ));
        })
        .id()
}

/// How long the loading screen waits at most for a class story's intro to
/// open (its cast is usually dressed in a few seconds) and to be read.
pub const STORY_REVEAL_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long the loading screen waits at most for the props that the camera
/// sees, for their textures, for the effects that were started behind it, and
/// for what an intro will play first.
pub const TEXTURES_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Takes the loading screen and its camera away once every staged mesh and
/// image is back, a class story's intro has opened and its first shot stands,
/// the HUD has been filled (or [`crate::loading_screen::HUD_LIMIT`] is over),
/// every prop in view has been placed and has its textures, no effect waits for
/// its files and the files of an intro are read (or [`TEXTURES_LIMIT`] is over),
/// and the renderer has drawn two complete frames since, or after ten seconds if
/// it never reports one.
///
/// A scene that opens behind the loading screen stands still meanwhile
/// ([`viewer::state::Talk::held`]), and begins when the screen goes.
#[allow(clippy::too_many_arguments)]
pub fn reveal_area(
    mut commands: Commands,
    reveal: Option<ResMut<RevealArea>>,
    mut game: ResMut<Game>,
    cutscene: Res<CutsceneState>,
    drawn: Res<viewer::drawn::DrawnFrames>,
    screens: Query<Entity, Or<(With<LoadingScreen>, With<LoadingCamera>)>>,
    staged: Res<crate::uploads::StagedUploads>,
    npcs: Option<Res<PendingAreaNpcs>>,
    story: Option<Res<openhero_state::StoryRun>>,
    (props, mips, materials, chunks, effects): (
        Option<Res<PendingPropMaterials>>,
        Option<Res<crate::uploads::MipStreamState>>,
        Option<Res<AreaMaterials>>,
        Option<Res<PropChunks>>,
        Option<Res<viewer_bodies::fx::EffectsOnTheirWay>>,
    ),
    mut story_wait: Local<Option<std::time::Instant>>,
) {
    let _slow = SlowSystem::new("reveal_area");
    hold_scene(&mut game, reveal.is_some());
    let Some(mut reveal) = reveal else {
        *story_wait = None;
        return;
    };
    // The area's meshes and images are still being handed over, or the
    // arrival's NPCs are still being dressed.
    let npcs_left = npcs.as_deref().is_some_and(|n| !n.arrival.is_empty())
        && reveal.since.elapsed() < LOADING_SCREEN_LIMIT;
    if !staged.is_empty() || npcs_left {
        if npcs_left {
            reveal.drawn = drawn.count();
        }
        return;
    }
    // A class story's intro opens straight from the loading screen, as the
    // game's does: its cast is dressed and its scene opened and read behind
    // it. The screen counts its drawn frames from when its first shot stands.
    if story.is_some() || (cutscene.active && cutscene.loading) {
        let since = *story_wait.get_or_insert_with(std::time::Instant::now);
        if since.elapsed() < STORY_REVEAL_LIMIT {
            reveal.drawn = drawn.count();
            reveal.since = std::time::Instant::now();
            return;
        }
    }
    if crate::loading_screen::hud_waiting()
        && reveal.since.elapsed() < crate::loading_screen::HUD_LIMIT
    {
        return;
    }
    let untextured = match props.as_deref() {
        Some(props) if materials.is_some() => props.untextured.as_ref().map(|props| props.len()),
        _ => Some(0),
    };
    let textures_left = untextured != Some(0) || mips.as_deref().is_some_and(|m| m.on_its_way());
    let props_left = chunks.as_deref().is_some_and(|chunks| !chunks.all_placed());
    let effects_left = effects.is_some_and(|effects| effects.0 > 0);
    let scene_left = cutscene.active && cutscene.reading;
    if (textures_left || props_left || effects_left || scene_left)
        && reveal.since.elapsed() < TEXTURES_LIMIT
    {
        reveal.drawn = drawn.count();
        return;
    }
    let shown = drawn.count().saturating_sub(reveal.drawn) >= LOADING_SCREEN_FRAMES;
    if !shown && reveal.since.elapsed() < LOADING_SCREEN_LIMIT {
        return;
    }
    info!(
        "loading screen: area {} after {:.2} s, props in view without textures: {}",
        if shown {
            "drawn"
        } else {
            "not reported as drawn, revealed anyway"
        },
        reveal.since.elapsed().as_secs_f32(),
        untextured.map_or("unknown".to_string(), |count| count.to_string())
    );
    commands.remove_resource::<RevealArea>();
    hold_scene(&mut game, false);
    commands.queue(crate::area_prefetch::keep_records_for_next_start);
    crate::loading_screen::boot_over();
    for entity in &screens {
        commands.entity(entity).despawn();
    }
    if crate::area_switch::debug() {
        commands.queue(|world: &mut bevy::ecs::world::World| {
            crate::area_switch::report(world, "area shown")
        });
    }
}

/// Makes the scene of the open conversation stand still, or go on.
fn hold_scene(game: &mut ResMut<Game>, held: bool) {
    if game.talk.as_ref().is_some_and(|talk| talk.held != held)
        && let Some(talk) = &mut game.talk
    {
        talk.held = held;
    }
}

/// Whether a room name is one of those the placeables' models carry
/// ([`swtor_story::placeables::PLACEABLE_ROOM`] and the names that start with
/// it) instead of a room of the area.
fn is_placeable_room(room: &str) -> bool {
    room.starts_with(swtor_story::placeables::PLACEABLE_ROOM)
}

/// Whether something of `room` is in sight when `seen` are the rooms in sight.
/// `None` stands for all of them. An object of every room, or of no known
/// room, is always in sight.
fn in_seen_room(room: &str, seen: Option<&std::collections::HashSet<String>>) -> bool {
    seen.is_none_or(|seen| {
        seen.contains(room)
            || swtor_world::lighting::is_global_room(room)
            || is_placeable_room(room)
    })
}

/// A placeable's record and where its spawner stands, in centimetres. Every
/// piece of one placed object shares it.
fn placeable_spot(record: &str, at: [f32; 3]) -> (String, [i32; 3]) {
    (record.to_string(), at.map(|x| (x * 100.0).round() as i32))
}

/// The state the player's missions put a placeable in, by its own record or by
/// a spawner that places it.
pub fn mission_state_of<'a>(
    missions: &'a swtor_story::quests::Missions,
    record: &str,
    spawners: &[Vec<String>],
    log: &sim::quests::Log,
) -> Option<&'a str> {
    missions.phase_state_object(record, log).or_else(|| {
        spawners
            .iter()
            .flatten()
            .find_map(|name| missions.phase_state_object(name, log))
    })
}

/// Keeps a door or barrier that phasing took away out of sight. [`sync`] shows
/// a door's leaves by whether it is open or closed, and knows nothing of
/// phasing, so this runs after it.
pub fn hide_phased_out_doors(
    game: Res<Game>,
    mut leaves: Query<(&DynamicPlaceableVisual, &mut Visibility)>,
) {
    if !game.interactables.iter().any(|item| item.phased_out) {
        return;
    }
    let away: std::collections::HashSet<u64> = game
        .interactables
        .iter()
        .filter(|item| item.phased_out)
        .map(|item| item.id)
        .collect();
    for (leaf, mut shown) in &mut leaves {
        if away.contains(&leaf.interactable_id) && *shown != Visibility::Hidden {
            *shown = Visibility::Hidden;
        }
    }
}

/// Mesh entity of a toggleable dynamic door or barrier part (`ClosedOnly` or `OpenOnly`).
/// [`sync`] updates its `Visibility` from `Interactable::closed`.
#[derive(Component, Clone, Copy, Debug)]
pub struct DynamicPlaceableVisual {
    pub interactable_id: u64,
    pub show_when_closed: bool,
}

/// All `Collision::instance_map` collider indices belonging to each toggleable door
/// or barrier (`interactable.id -> Vec<usize>`), covering multi-leaf doors.
#[derive(Resource, Default)]
pub struct DynamicDoorColliders(pub std::collections::HashMap<u64, Vec<usize>>);

/// Normalized door/barrier targets that have an unlock/open Hydra script action
/// (`Set Dynamic Placeable State` / `Transition to State` -> Open/FusionCut/etc.)
/// anywhere in the loaded area.
#[derive(Resource, Default)]
pub struct AreaDoorUnlockScripts(pub std::collections::HashSet<String>);

/// The records of the area's switches: objects whose script changes another
/// object's state each time they are used, whatever the player's missions (the
/// panel that opens the Tech Cache's door).
#[derive(Resource, Debug, Clone, Default)]
pub struct AreaSwitches(pub std::collections::HashSet<String>);

/// Whether using an object with this script always changes another object's
/// state.
pub fn works_another_object(record: &str, script: &swtor_story::hydra::Script) -> bool {
    script
        .event_named("On Use")
        .or_else(|| script.event_named("On Party Gathered"))
        .is_some_and(|on_use| {
            on_use.groups.iter().any(|group| {
                group.conditions.iter().all(|c| c.ignored)
                    && group.actions.iter().any(|a| {
                        let name = a.name.trim();
                        (name.eq_ignore_ascii_case("Transition to State")
                            || name.eq_ignore_ascii_case("Set Dynamic Placeable State"))
                            && a.subject.as_ref().is_some_and(|s| {
                                let other = s.name.trim();
                                !other.is_empty() && !other.eq_ignore_ascii_case(record)
                            })
                    })
            })
        })
}

pub fn door_has_unlock_script(
    unlock_targets: &std::collections::HashSet<String>,
    record: &str,
    name: &str,
) -> bool {
    let rec = record.trim().to_ascii_lowercase();
    let tail = rec.rsplit('.').next().unwrap_or(&rec);
    let nm = name.trim().to_ascii_lowercase();
    unlock_targets.contains(&rec)
        || unlock_targets.contains(tail)
        || (!nm.is_empty() && unlock_targets.contains(&nm))
}

fn expand_interact_bounds(
    current: Option<play::interact::InteractBounds>,
    placed: &swtor_world::areas::Placed,
) -> Option<play::interact::InteractBounds> {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    let mut any = false;
    for mesh in &placed.model.meshes {
        for v in &mesh.vertices {
            any = true;
            for k in 0..3 {
                let c = v.position[k] * swtor_world::spawners::GR2_TO_METRES * placed.scale[k];
                lo[k] = lo[k].min(c);
                hi[k] = hi[k].max(c);
            }
        }
    }
    if !any {
        return current;
    }
    let turn = swtor_world::spawners::placement_turn(placed.rotation);
    let Some(mut bounds) = current else {
        return Some(play::interact::InteractBounds {
            origin: placed.position,
            rotation: [turn.x, turn.y, turn.z, turn.w],
            local_min: lo,
            local_max: hi,
        });
    };
    let base_turn = fmt_swtor::math::Quat {
        x: bounds.rotation[0],
        y: bounds.rotation[1],
        z: bounds.rotation[2],
        w: bounds.rotation[3],
    };
    let inv_base = base_turn.inverse();
    let base_origin = fmt_swtor::math::V3::from_array(bounds.origin);
    let part_origin = fmt_swtor::math::V3::from_array(placed.position);
    for &x in &[lo[0], hi[0]] {
        for &y in &[lo[1], hi[1]] {
            for &z in &[lo[2], hi[2]] {
                let world = part_origin + turn.rotate(fmt_swtor::math::V3::new(x, y, z));
                let local = inv_base.rotate(world - base_origin);
                let arr = [local.x, local.y, local.z];
                for k in 0..3 {
                    bounds.local_min[k] = bounds.local_min[k].min(arr[k]);
                    bounds.local_max[k] = bounds.local_max[k].max(arr[k]);
                }
            }
        }
    }
    Some(bounds)
}

fn pad_interact_bounds(
    mut bounds: play::interact::InteractBounds,
) -> play::interact::InteractBounds {
    const MIN_HALF_M: f32 = 0.35;
    for k in 0..3 {
        let mid = 0.5 * (bounds.local_min[k] + bounds.local_max[k]);
        let half = (0.5 * (bounds.local_max[k] - bounds.local_min[k])).max(MIN_HALF_M);
        bounds.local_min[k] = mid - half;
        bounds.local_max[k] = mid + half;
    }
    bounds
}

fn collect_unlock_targets_from_script(
    script: &swtor_story::hydra::Script,
    out: &mut std::collections::HashSet<String>,
) {
    for ev in &script.events {
        for a in &ev.actions {
            let name = a.name.trim().to_ascii_lowercase();
            if matches!(
                name.as_str(),
                "set dynamic placeable state" | "transition to state"
            ) {
                let state = a.arg.trim().to_ascii_lowercase();
                let is_unlock = matches!(
                    state.as_str(),
                    "open"
                        | "opened"
                        | "disturbed"
                        | "destroyed"
                        | "inactive"
                        | "hidden"
                        | "fusioncut"
                        | "usable"
                        | "off"
                );
                if is_unlock
                    && let Some(subj) = a.subject.as_ref().map(|t| t.name.trim())
                    && !subj.is_empty()
                {
                    let lower = subj.to_ascii_lowercase();
                    if let Some(tail) = lower.rsplit('.').next() {
                        out.insert(tail.to_string());
                    }
                    out.insert(lower);
                }
            }
        }
    }
}

pub fn classify_placeable_kind(
    record: &str,
    is_door: bool,
    destroys: bool,
    has_on_loot: bool,
    has_loot_data: bool,
    has_on_use_script: bool,
) -> play::interact::InteractableKind {
    let lower = record.to_ascii_lowercase();
    if is_door {
        play::interact::InteractableKind::Door
    } else if swtor_story::placeables::is_switch_record(record) {
        play::interact::InteractableKind::Terminal
    } else if swtor_story::placeables::gathering_skill_of(record, None).is_some() {
        play::interact::InteractableKind::MissionObject
    } else if lower.contains("mail") {
        play::interact::InteractableKind::Mailbox
    } else if lower.contains("bank") || lower.contains("cargo") || lower.contains("vault") {
        play::interact::InteractableKind::CargoHold
    } else if lower.contains("taxi") || lower.contains("speeder") {
        play::interact::InteractableKind::Taxi
    } else if lower.contains("vendor") || lower.contains("merchant") {
        play::interact::InteractableKind::Vendor
    } else if lower.contains("terminal") || lower.contains("console") || lower.contains("holo") {
        play::interact::InteractableKind::Terminal
    } else if !destroys
        && (has_on_loot
            || has_loot_data
            || ((lower.contains("chest")
                || lower.contains("treasure")
                || lower.contains("strongbox")
                || lower.contains("lockbox")
                || lower.contains("footlocker")
                || lower.contains("crate"))
                && !has_on_use_script))
    {
        play::interact::InteractableKind::LootChest
    } else {
        play::interact::InteractableKind::MissionObject
    }
}

/// Builds walking collision for an area's placements.
///
/// The builder keeps every placement except skybox rooms (`is_sky` takes a
/// lower-case room name), non-blocking placeables, design helpers, fade
/// portals, and surfaces whose material `PolyType` is `Ignore` (except
/// toggleable door and barrier leaves in `TOGGLEABLE_PLACEABLE_ROOM`). It
/// returns both the `Collision` and the
/// `placed_index -> Option<walkable_collider_index>` map.
pub fn walk_collision(
    files: &dyn swtor_world::materials::Files,
    placed: &[viewer::model::Placed],
    _parts: &[swtor_world::areas::PlacedPart],
    is_sky: &dyn Fn(&str) -> bool,
) -> (viewer::collision::Collision, Vec<Option<usize>>) {
    let mut walkable: Vec<&viewer::model::Placed> = Vec::new();
    let mut walkable_placed_indices: Vec<usize> = Vec::new();
    for (idx, p) in placed.iter().enumerate() {
        if is_sky(&p.room.to_ascii_lowercase()) {
            continue;
        }
        if !swtor_story::placeables::blocks_walking(p) {
            continue;
        }
        if swtor_world::areas::design_helper(&p.path) || swtor_world::areas::fade_portal(&p.path) {
            continue;
        }
        if p.scale.iter().any(|s| s.abs() < 1e-6) {
            continue;
        }
        walkable.push(p);
        walkable_placed_indices.push(idx);
    }
    // Surfaces whose material is `PolyType` Ignore (door portal cards,
    // leaves, no-collision prop shells) are walked through, as the game does.
    let mut passable: std::collections::HashSet<String> = Default::default();
    let mut seen: std::collections::HashSet<*const fmt_swtor::gr2::Model> = Default::default();
    let mut known: std::collections::HashMap<&str, bool> = Default::default();
    for p in &walkable {
        if p.room == swtor_story::placeables::TOGGLEABLE_PLACEABLE_ROOM {
            continue;
        }
        if !seen.insert(std::sync::Arc::as_ptr(&p.model)) {
            continue;
        }
        for name in &p.model.materials {
            let collides = *known.entry(name.as_str()).or_insert_with(|| {
                swtor_world::materials::flags(files, name).is_none_or(|f| f.collides)
            });
            if !collides {
                passable.insert(name.clone());
            }
        }
    }
    let mut model_has_tris: std::collections::HashMap<*const fmt_swtor::gr2::Model, bool> =
        Default::default();
    let mut collider_map = vec![None; placed.len()];
    let mut source_idx = 0usize;
    for (&placed_idx, &p) in walkable_placed_indices.iter().zip(walkable.iter()) {
        let ptr = std::sync::Arc::as_ptr(&p.model);
        let has_tris = *model_has_tris.entry(ptr).or_insert_with(|| {
            !swtor_world::collision::from_model_skipping(&p.model, &passable).is_empty()
        });
        if has_tris {
            collider_map[placed_idx] = Some(source_idx);
            source_idx += 1;
        }
    }
    let collision = viewer::collision::Collision::from_placed_refs_skipping(&walkable, &passable);
    (collision, collider_map)
}

/// Adds the lifts and moving platforms that can be stood on to `collision`.
/// `models` are the placeables' models, which each platform model's index is
/// among. Returns each one's index there with its collider's.
fn add_platforms(
    files: &dyn swtor_world::materials::Files,
    collision: &mut viewer::collision::Collision,
    models: &[viewer::model::Placed],
    platforms: &[swtor_story::placeables::PlatformModel],
) -> Vec<(usize, usize)> {
    let mut added: Vec<(usize, usize)> = Vec::new();
    for platform in platforms.iter().filter(|p| p.solid) {
        let Some(placed) = models.get(platform.index) else {
            continue;
        };
        if swtor_world::areas::design_helper(&placed.path)
            || swtor_world::areas::fade_portal(&placed.path)
        {
            continue;
        }
        let passable: std::collections::HashSet<String> = placed
            .model
            .materials
            .iter()
            .filter(|name| swtor_world::materials::flags(files, name).is_some_and(|f| !f.collides))
            .cloned()
            .collect();
        let collider: Option<usize> = collision.add_platform(
            swtor_world::collision::faces_of_model(&placed.model, &passable),
            platform.path.clone(),
            platform.local,
            fmt_swtor::math::V3::from_array(placed.scale),
        );
        if let Some(collider) = collider {
            added.push((platform.index, collider));
        }
    }
    added
}

/// and placed as the game places them, with each placement's rotation.
// Bevy system parameters are resources, not one argument list.
#[allow(clippy::too_many_arguments)]
pub fn cached_phase_rules() -> &'static swtor_story::phases::PhaseRuleTable {
    static RULES: std::sync::OnceLock<swtor_story::phases::PhaseRuleTable> =
        std::sync::OnceLock::new();
    RULES.get_or_init(|| {
        swtor_story::phases::PhaseRuleTable::load(std::path::Path::new("data/quests/phases.txt"))
    })
}

fn spawner_allows_look_dedup(
    spawner: &viewer::model::Spawner,
    game: &Game,
    missions: Option<&swtor_story::quests::Missions>,
) -> bool {
    if spawner.encounter.is_some() {
        return false;
    }
    if game
        .npc_attitudes
        .get(&spawner.fqn)
        .is_some_and(|(hostile, _)| *hostile)
    {
        return false;
    }
    if let Some(m) = missions
        && (!m.kills(&spawner.fqn).is_empty()
            || m.current_kill_target(&game.world.quests, &spawner.fqn))
    {
        return false;
    }
    true
}

pub use swtor_combat_data::conditions::take_asked_about_effects;

pub struct PlayerPhaseContext {
    pub player_class: Option<String>,
    pub unlocked_contacts: Vec<String>,
    pub quest_steps: Vec<(String, i64)>,
    pub cond_ctx: swtor_combat_data::conditions::PlayerContext,
}

impl PlayerPhaseContext {
    pub fn quest_step_refs(&self) -> Vec<(&str, i64)> {
        self.quest_steps
            .iter()
            .map(|(q, s)| (q.as_str(), *s))
            .collect()
    }
}

/// A number that changes when the player's level or the effects on them do.
/// Whoever keeps answers from [`build_player_phase_context`] asks again when it
/// changes. The order of the effects, their stacks and the time they have left
/// make no difference. Without `with_effects` only the level counts, for a
/// caller whose conditions do not look at effects.
pub fn level_and_effects_fingerprint(game: &Game, with_effects: bool) -> u64 {
    let (mut effects, mut tags) = if with_effects {
        crate::hydra_runner::conditions::player_effects(game)
    } else {
        Default::default()
    };
    effects.sort_unstable();
    effects.dedup();
    tags.sort_unstable();
    tags.dedup();
    let levels = [
        u64::from(game.player_level),
        u64::from(game.stats_level > 0),
        u64::from(game.stats_level < game.player_level),
        effects.len() as u64,
    ];
    levels
        .into_iter()
        .chain(effects)
        .chain(tags.into_iter().map(|tag| tag as u64))
        .fold(0xcbf2_9ce4_8422_2325, |hash, n| {
            (hash ^ n).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

/// What decides which of area `area_id`'s characters and objects the player
/// sees.
pub fn build_player_phase_context(
    game: &Game,
    area_id: &str,
    missions: Option<&swtor_story::quests::Missions>,
    install: Option<&tor_vfs::Install>,
    catalog: Option<&viewer::talk::PrototypeCatalog>,
    phase_state: Option<&openhero_state::phases::PhaseState>,
) -> PlayerPhaseContext {
    use swtor_combat_data::conditions::{Fact, PlayerContext, class_record, faction_id};
    let player_class = viewer::run_env::var("OPENHERO_CLASS").ok();
    let mut unlocked_contacts = Vec::new();
    for c in game.world.companions().iter().filter(|c| c.unlocked) {
        unlocked_contacts.push(format!("{:016x}", c.spec_id));
        if let (Some(i), Some(cat)) = (install, catalog)
            && let Some(name) = cat.name_by_id(i, c.spec_id)
        {
            unlocked_contacts.push(name);
        }
    }
    let mut quest_steps = Vec::new();
    if let Some(m) = missions {
        for (qid, progress) in game.world.quests.iter() {
            if let Some(mission) = m.get(qid) {
                match progress {
                    sim::quests::Progress::At(step) => {
                        quest_steps.push((mission.name.clone(), step));
                    }
                    sim::quests::Progress::Done => {
                        quest_steps.push((mission.name.clone(), i64::MAX));
                    }
                }
            }
        }
    }
    let active_world_events = phase_state
        .map(|ps| ps.0.active_world_events.iter().cloned().collect())
        .unwrap_or_default();
    let (effects, effect_tags) = crate::hydra_runner::conditions::player_effects(game);
    let mut cond_ctx = PlayerContext {
        area_id: area_id.parse::<u64>().ok(),
        effects,
        effect_tags,
        class_id: player_class.as_deref().zip(install.zip(catalog)).and_then(
            |(class, (install, catalog))| catalog.id_by_name(install, &class_record(class)),
        ),
        faction: crate::elevators::player_is_republic().map(faction_id),
        level: game.player_level.max(1),
        // The combat level is 0 until the kit is first set.
        level_lowered: (game.stats_level > 0).then_some(game.stats_level < game.player_level),
        active_world_events,
        ..crate::hydra_runner::conditions::log_context(&game.world.quests)
    };
    cond_ctx.filled.push(Fact::Effects);
    if phase_state.is_some() {
        cond_ctx.filled.push(Fact::Events);
    }
    PlayerPhaseContext {
        player_class,
        unlocked_contacts,
        quest_steps,
        cond_ctx,
    }
}

/// What `cache` holds for `name`, or what `read` answers, which is then kept.
/// The name is copied only when it is new to the cache.
fn remembered(
    cache: &mut std::collections::HashMap<String, Option<u64>>,
    name: &str,
    read: impl FnOnce() -> Option<u64>,
) -> Option<u64> {
    if let Some(known) = cache.get(name) {
        return *known;
    }
    let made = read();
    cache.insert(name.to_string(), made);
    made
}

pub fn eval_spawner_client_visibility(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    spawner_fqn: &str,
    cond_ctx: &swtor_combat_data::conditions::PlayerContext,
    cnd_id_cache: &mut std::collections::HashMap<String, Option<u64>>,
) -> Option<bool> {
    let cid = spawner_condition(install, catalog, spawner_fqn, cnd_id_cache)?;
    swtor_combat_data::conditions::evaluate_by_id(install, catalog, cid, cond_ctx)
}

/// The condition that says who can see what a spawner places, if it has one.
pub fn spawner_condition(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    spawner_fqn: &str,
    cnd_id_cache: &mut std::collections::HashMap<String, Option<u64>>,
) -> Option<u64> {
    remembered(cnd_id_cache, spawner_fqn, || {
        let fields = catalog.fields_by_name(install, spawner_fqn).ok()?;
        fields.fields.iter().find_map(|f| {
            (f.id == 0x4000_0042_9b5d_2c09)
                .then_some(match f.value {
                    fmt_swtor::gom::fields::Value::Ref(id) => Some(id),
                    _ => None,
                })
                .flatten()
        })
    })
}

/// What the condition on the spawners of an object says of the player:
/// `Some(false)` when every spawner that places the object is kept from them.
/// The shuttles of both factions stand in one place this way. The speed boosts of
/// the challenge characters are on most planets, and other characters never see
/// them.
pub fn object_client_visibility(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    spawners: &[Vec<String>],
    cond_ctx: &swtor_combat_data::conditions::PlayerContext,
    cnd_id_cache: &mut std::collections::HashMap<String, Option<u64>>,
) -> Option<bool> {
    if spawners.is_empty() {
        return None;
    }
    let kept_away = spawners.iter().all(|names| {
        names.first().is_some_and(|spawner| {
            eval_spawner_client_visibility(install, catalog, spawner, cond_ctx, cnd_id_cache)
                == Some(false)
        })
    });
    kept_away.then_some(false)
}

/// Marks a body that the area made while its spawner was out of sight. The
/// phasing sync takes the mark away when it shows the body.
#[derive(Component, Debug, Clone, Copy)]
pub struct HiddenAtSpawn;

/// Hides the body of a `spawner` that is out of sight. A character that is
/// never to be seen gets no [`HiddenAtSpawn`], so nothing shows it later.
fn hide_at_spawn(
    commands: &mut Commands,
    entity: Entity,
    spawner: &viewer::model::Spawner,
    (install, catalog): (&tor_vfs::Install, &swtor_world::catalog::PrototypeCatalog),
) {
    let mut body = commands.entity(entity);
    body.try_insert(Visibility::Hidden);
    let never_seen = catalog
        .spawner_visibility_meta(install, spawner)
        .is_ok_and(|meta| meta.invisible_appearance);
    if !never_seen {
        body.try_insert(HiddenAtSpawn);
    }
}

/// Whether a scene asked for the body of `spawner` and the area does not place
/// it. Such a body waits under the floor until the scene puts it on its mark.
fn waits_for_scene(spawner: &viewer::model::Spawner) -> bool {
    spawner.path.is_empty() && spawner.fqn.starts_with("plc.")
}

/// Notes that the characters of a hidden `spawner` are out of sight. When a
/// script hid only this one copy, the other copies of its record stay.
fn phase_out_npcs(
    game: &mut Game,
    spawner: &viewer::model::Spawner,
    phase_state: Option<&openhero_state::phases::PhaseState>,
) {
    let place = move_points::NpcPlace::of(spawner).0;
    let key = swtor_story::phases::copy_key(&spawner.fqn, place);
    let alone = phase_state.is_some_and(|ps| ps.0.hydra_active.contains_key(&key));
    for npc in &mut game.npcs {
        if npc.record == spawner.fqn && (!alone || npc.position == place) {
            npc.phased_out = true;
        }
    }
}

fn eval_spawner_visibility_at_spawn(
    install: &tor_vfs::Install,
    catalog: &viewer::talk::PrototypeCatalog,
    spawner: &viewer::model::Spawner,
    area_id: &str,
    game: &Game,
    phase_state: Option<&openhero_state::phases::PhaseState>,
    missions: Option<&swtor_story::quests::Missions>,
    pctx: &PlayerPhaseContext,
    quest_step_refs: &[(&str, i64)],
) -> bool {
    let meta = catalog
        .spawner_visibility_meta(install, spawner)
        .unwrap_or_default();
    if meta.invisible_appearance {
        return false;
    }
    let Some(ps) = phase_state else {
        return true;
    };
    let client_condition_result = meta.client_visibility_conditional_id.and_then(|cid| {
        swtor_combat_data::conditions::evaluate_by_id(install, catalog, cid, &pctx.cond_ctx)
    });
    let is_event = swtor_world::spawners::is_event_content(&spawner.fqn)
        || spawner
            .encounter
            .as_ref()
            .is_some_and(|e| swtor_world::spawners::is_event_content(&e.fqn));
    let missions_phase = missions.and_then(|m| {
        let spn = m.phase(&spawner.fqn, &game.world.quests);
        let enc = spawner
            .encounter
            .as_ref()
            .and_then(|e| m.phase(&e.fqn, &game.world.quests));
        match (spn, enc) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), _) | (_, Some(true)) => Some(true),
            _ => None,
        }
    });
    let is_companion = spawner.fqn.contains(".companion.") || spawner.name.contains("companion");
    let input = swtor_story::phases::VisibilityInput {
        area_id,
        record: &spawner.fqn,
        is_companion_spawner: is_companion,
        is_invisible_appearance: meta.invisible_appearance,
        is_event_content: is_event,
        client_condition_result,
        player_class: pctx.player_class.as_deref(),
        unlocked_contacts: &pctx.unlocked_contacts,
        quest_steps: quest_step_refs,
        missions_phase,
        default_visible: true,
        place: Some(move_points::NpcPlace::of(spawner).0),
        ..Default::default()
    };
    swtor_story::phases::resolve_visibility(&input, &ps.0, cached_phase_rules()).visible
}

fn partition_merge_candidates<T, F: Fn(&T) -> AssetId<Mesh>>(
    group: Vec<T>,
    max_repeats: usize,
    mesh_id: F,
) -> (Vec<T>, Vec<T>) {
    let mut counts: std::collections::HashMap<AssetId<Mesh>, usize> =
        std::collections::HashMap::new();
    for item in &group {
        *counts.entry(mesh_id(item)).or_default() += 1;
    }
    let mut to_merge = Vec::new();
    let mut to_keep_instanced = Vec::new();
    for item in group {
        if counts.get(&mesh_id(&item)).copied().unwrap_or(0) > max_repeats {
            to_keep_instanced.push(item);
        } else {
            to_merge.push(item);
        }
    }
    (to_merge, to_keep_instanced)
}

pub fn show_area(
    mut commands: Commands,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    parsed_area: Option<Res<ParsedAreaCache>>,
    mut game: ResMut<Game>,
    area_play: Option<Res<AreaPlay>>,
    mut area_lighting: Option<ResMut<AreaLighting>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut geometry: Option<ResMut<crate::area_prefetch::AreaGeometry>>,
    (room_ramps, mut staged): (
        Res<viewer::uber::SwtorRoomRamps>,
        ResMut<crate::uploads::StagedUploads>,
    ),
    (mut phase_state, mut phased_placeables, mut quest_index): (
        Option<ResMut<openhero_state::phases::PhaseState>>,
        Option<ResMut<openhero_state::phases::PhasedPlaceables>>,
        Option<ResMut<openhero_state::QuestIndex>>,
    ),
) {
    let show_started = std::time::Instant::now();
    // [`show_area_people`] ends the build next frame, also when this one
    // finds nothing to place.
    commands.insert_resource(AreaPeople(None));
    // What this build adds to `Assets` reaches the renderer a slice a frame.
    let before = crate::uploads::Snapshot::take(&meshes, &images);
    let mut marks = Marks::new();
    // The same frame in smaller steps, each with the memory in use.
    let mut steps = load_marks::LoadMarks::new();
    let Some(area_play) = area_play else {
        return;
    };
    let id = area_play.id.clone();
    let Some(install) = open_or_shared_install(&mut commands, shared_install.as_deref()) else {
        game.log
            .push("area: no game install found; set OPENHERO_GAME_DIR".into());
        return;
    };
    let models_started = std::time::Instant::now();
    // The models and meshes the loading screen's worker read and built.
    let mut prepared = geometry
        .as_deref_mut()
        .filter(|g| g.area_id == id)
        .map(std::mem::take);
    if prepared.is_some() {
        commands.remove_resource::<crate::area_prefetch::AreaGeometry>();
    }
    let area_models_result = if let Some(models) = prepared.as_mut().and_then(|g| g.models.take()) {
        models
    } else if let Some(parsed) = parsed_area.as_deref()
        && parsed.0.area_id == id
    {
        swtor_world::areas::area_models_from(&install, &parsed.0)
    } else {
        viewer::model::area_models(&install, &id)
    };
    let models_ms = models_started.elapsed().as_secs_f64() * 1000.0;
    match area_models_result {
        Err(e) => game.log.push(format!("area {id}: {e}")),
        Ok((area, mut placed, problems)) => {
            // The record catalog and the spawner list, read once: the
            // placeables' models join the room models below, and the
            // spawner pass further down uses both again.
            let catalog =
                build_or_shared_catalog(&mut commands, shared_catalog.as_deref(), &install);
            let spawner_list =
                if let Some(spawners) = prepared.as_mut().and_then(|g| g.spawners.take()) {
                    Ok(spawners)
                } else if let Some(parsed) = parsed_area.as_deref()
                    && parsed.0.area_id == id
                {
                    Ok(swtor_world::spawners::area_spawners_from(&parsed.0).1)
                } else {
                    viewer::model::area_spawners(&install, &id)
                };
            // Placeables that travel a looping path, by their index in
            // `placed`; drawn on their own and moved by `move_on_paths`.
            let mut movers: std::collections::HashMap<
                usize,
                std::sync::Arc<swtor_story::placeables::PathLoop>,
            > = std::collections::HashMap::new();
            // The models of lifts and moving platforms, by their index among
            // the placeables' models; moved by `move_platforms`.
            let mut platform_models: Vec<swtor_story::placeables::PlatformModel> = Vec::new();
            // Placeables using destroys (a mission's remote control
            // stations), by their place: drawn on their own, so the use can
            // take them out of the scene.
            let mut destroyable_spots: Vec<Vec3> = vec![];
            // The interactables that call an elevator.
            let mut elevator_panels: std::collections::HashSet<u64> = Default::default();
            let mut gathering_records: std::collections::HashSet<String> = Default::default();
            // The spawners that place each placeable, by the names missions
            // know them by.
            let mut spawners_at: std::collections::HashMap<(String, [i32; 3]), Vec<Vec<String>>> =
                Default::default();
            // Objects whose own script sets their state when they are used.
            let mut self_moving_records: std::collections::HashSet<String> = Default::default();
            let mut first_placeable = usize::MAX;
            let mut placeable_placements: Vec<swtor_story::placeables::PlaceablePlacement> =
                Vec::new();
            let mut unlock_targets: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            let mut switches: std::collections::HashSet<String> = std::collections::HashSet::new();
            // The medical centers and flashpoint respawn markers a defeated
            // player can return to: each planet's `spn.location.<planet>.medcenter.*`
            // spawners (excluding `_medic_droid` vendor NPCs), flashpoint
            // respawn spawners, and area respawn path markers.
            game.med_centers = collect_med_centers(spawner_list.as_deref().ok(), &area.paths);
            if let Ok(spawners) = &spawner_list {
                commands.insert_resource(viewer::AreaPropSpawners(
                    spawners
                        .iter()
                        // `Set MedCenter Enable` finds the medical centers
                        // here too, and some are of another kind.
                        .filter(|s| {
                            s.kind == viewer::model::SpawnerKind::Placeable
                                || is_med_center(s)
                        })
                        .map(|s| swtor_story::cutscene::PlacedStage {
                            // The spawner's whole record path: two classes'
                            // intros on Hutta each place an `intro_transport`.
                            fqn: s.fqn.clone(),
                            room: String::new(),
                            position: s.position,
                            rotation: s.rotation,
                        })
                        .collect(),
                ));
                let source = swtor_world::catalog::InstallSource {
                    catalog: &catalog,
                    install: &install,
                };
                let (mut models, placements_made, missing) = match (
                    prepared.as_mut().and_then(|g| g.placeables.take()),
                    prepared
                        .as_mut()
                        .and_then(|g| g.placeable_placements.take()),
                ) {
                    (Some((m, miss)), Some(p)) => (m, p, miss),
                    _ => swtor_story::placeables::placeable_models_with_placements(
                        &install, &source, spawners,
                    ),
                };
                placeable_placements = placements_made;
                steps.mark("area models and spawners");
                let infos = match prepared.as_mut().and_then(|g| g.infos.take()) {
                    Some(infos) => infos,
                    None => swtor_story::placeables::placeable_infos(&source, spawners),
                };
                for info in &infos {
                    if let Some(script) = info.script.as_deref() {
                        collect_unlock_targets_from_script(script, &mut unlock_targets);
                        if works_another_object(&info.record, script) {
                            switches.insert(info.record.clone());
                        }
                    }
                }
                if id == "4611686033507370314" {
                    for script_name in catalog
                        .names_starting_with("hyd.location.flashpoint.republic.act_one.capital.")
                    {
                        if let Some(script) =
                            crate::hydra_runner::script_named(&install, &catalog, &script_name)
                        {
                            collect_unlock_targets_from_script(&script, &mut unlock_targets);
                        }
                    }
                }
                if let Some(parsed) = parsed_area.as_deref()
                    && parsed.0.area_id == id
                {
                    for (_, insts) in &parsed.0.rooms {
                        if let Some(Ok(insts)) = insts {
                            for inst in insts {
                                if let Some(fmt_swtor::area::Prop::Str(script_name)) =
                                    inst.props.iter().find_map(|(k, v)| {
                                        (*k == swtor_story::hydra::TRIGGER_SCRIPT).then_some(v)
                                    })
                                    && let Some(script) = crate::hydra_runner::script_named(
                                        &install,
                                        &catalog,
                                        script_name.trim(),
                                    )
                                {
                                    collect_unlock_targets_from_script(
                                        &script,
                                        &mut unlock_targets,
                                    );
                                }
                            }
                        }
                    }
                }
                steps.mark("unlock scripts");
                // An object that shows its own end is not taken out of the
                // scene: its record says what is left of it.
                let changes: std::collections::HashSet<&str> = placeable_placements
                    .iter()
                    .filter(|p| p.changes)
                    .map(|p| p.record.as_str())
                    .collect();
                destroyable_spots = infos
                    .iter()
                    .filter(|i| {
                        i.gathering_skill().is_some()
                            || (i.destroys && !changes.contains(i.record.as_str()))
                    })
                    .filter(|i| !i.is_door)
                    .map(|i| Vec3::from(i.position))
                    .collect();
                gathering_records = infos
                    .iter()
                    .filter(|i| i.gathering_skill().is_some())
                    .map(|i| i.record.clone())
                    .collect();
                self_moving_records = infos
                    .iter()
                    .filter(|i| {
                        i.script.as_deref().is_some_and(|script| {
                            swtor_story::placeables::rules::script_sets_own_state(&i.record, script)
                        })
                    })
                    .map(|i| i.record.clone())
                    .collect();
                steps.mark("placeable lists");
                let class = viewer::run_env::var("OPENHERO_CLASS").ok();
                let uses = prepared
                    .as_mut()
                    .and_then(|g| g.uses.take())
                    .filter(|uses| uses.fit(class.as_deref(), infos.len()))
                    .unwrap_or_else(|| {
                        crate::area_prefetch::PlaceableUses::read(
                            &install,
                            &catalog,
                            &id,
                            parsed_area.as_deref().map(|p| &*p.0),
                            class,
                            &infos,
                        )
                    });
                // Elevator panels, whose floors open the HUD's elevator
                // window. A shuttle with an elevator package is an
                // elevator first: its floors are its stops.
                let crate::area_prefetch::PlaceableUses {
                    exits,
                    panels,
                    markers,
                    loot,
                    ..
                } = uses;
                crate::elevators::set_markers(markers);
                steps.mark("exits and elevators");
                let panel_indexes: std::collections::HashSet<usize> =
                    panels.iter().map(|(i, _)| *i).collect();
                let exits: Vec<_> = exits
                    .into_iter()
                    .filter(|(i, _)| !panel_indexes.contains(i))
                    .collect();
                elevator_panels = panel_indexes
                    .iter()
                    .map(|i| FIRST_PLACEABLE_ID + *i as u64)
                    .collect();
                for info in &infos {
                    spawners_at
                        .entry(placeable_spot(&info.record, info.position))
                        .or_default()
                        .push(info.spawned_by.clone());
                }
                let use_ms: Vec<Option<u64>> = infos.iter().map(|i| i.use_ms).collect();
                info!("area exits: {}", exits.len());
                game.object_scripts = infos
                    .iter()
                    .enumerate()
                    .filter_map(|(i, info)| {
                        Some((FIRST_PLACEABLE_ID + i as u64, info.script.clone()?))
                    })
                    .collect();
                game.interactables = infos
                    .into_iter()
                    .enumerate()
                    .map(|(idx, info)| {
                        let has_on_loot = info
                            .script
                            .as_ref()
                            .is_some_and(|s| s.event_named("On Loot").is_some());
                        let has_on_use_script = info.script.as_ref().is_some_and(|s| {
                            s.event_named("On Use").is_some()
                                || s.event_named("On Party Gathered").is_some()
                        });
                        let has_loot = loot[idx];
                        let is_gathering = info.gathering_skill().is_some();
                        let kind = if info.is_decoration() && !has_loot {
                            play::interact::InteractableKind::Decoration
                        } else {
                            classify_placeable_kind(
                                &info.record,
                                info.is_door,
                                info.destroys,
                                has_on_loot,
                                has_loot,
                                has_on_use_script,
                            )
                        };
                        let short = info
                            .record
                            .rsplit('.')
                            .next()
                            .unwrap_or(&info.record)
                            .replace('_', " ");
                        let placement_match = placeable_placements.iter().find(|p| {
                            p.record == info.record
                                && Vec3::from(p.spawner_position)
                                    .distance_squared(Vec3::from(info.position))
                                    < 1e-4
                        });
                        let closed = if kind == play::interact::InteractableKind::Door {
                            placement_match.map_or(info.is_door, |p| p.initial_closed)
                        } else {
                            false
                        };
                        let restricted = if kind == play::interact::InteractableKind::Door {
                            let initial_locked = placement_match.is_some_and(|p| p.initial_locked);
                            initial_locked
                                && door_has_unlock_script(&unlock_targets, &info.record, &short)
                        } else {
                            false
                        };
                        play::interact::Interactable {
                            id: FIRST_PLACEABLE_ID + idx as u64,
                            name: short,
                            record: info.record,
                            kind,
                            position: info.position,
                            bounds: None,
                            reach_m: play::interact::DEFAULT_INTERACT_REACH_M,
                            // The interact ability's own casting time, the
                            // bar the player fills; a terminal with none
                            // takes 1.5 s.
                            channel_ms: info.use_ms.unwrap_or(
                                if kind == play::interact::InteractableKind::Terminal {
                                    1_500
                                } else if is_gathering {
                                    swtor_story::placeables::DEFAULT_GATHER_CHANNEL_MS
                                } else {
                                    0
                                },
                            ),
                            destroys: info.destroys,
                            use_ability: info.use_ability_id.zip(info.use_ability),
                            restricted,
                            closed,
                            phased_out: false,
                            collider_index: None,
                        }
                    })
                    .collect();
                // The placeables that lead into another area: shuttles,
                // hangar doors and the ship's own door.
                crate::area_exits::install_exits(
                    &mut game.interactables,
                    FIRST_PLACEABLE_ID,
                    exits,
                );
                crate::elevators::install_panels(
                    &mut game.interactables,
                    FIRST_PLACEABLE_ID,
                    panels,
                    &use_ms,
                );
                steps.mark("interactables and loot data");
                let area_paths = if let Some(parsed) = parsed_area.as_deref()
                    && parsed.0.area_id == id
                {
                    parsed.0.area.paths.clone()
                } else {
                    install
                        .read(&format!(
                            "{}/area.dat",
                            swtor_world::areas::area_folder(&id)
                        ))
                        .and_then(Result::ok)
                        .and_then(|bytes| fmt_swtor::area::read_area(&bytes).ok())
                        .map(|area| area.paths)
                        .unwrap_or_default()
                };
                let loops = match prepared.as_mut().and_then(|g| g.loops.take()) {
                    Some(loops) => loops,
                    None => {
                        swtor_story::placeables::placeable_loops(&source, spawners, &area_paths)
                    }
                };
                let platforms: Vec<swtor_story::placeables::Platform> = match prepared
                    .as_mut()
                    .and_then(|g| g.platforms.take())
                {
                    Some(platforms) => platforms,
                    None => {
                        swtor_story::placeables::placeable_platforms(&source, spawners, &area_paths)
                    }
                };
                platform_models = swtor_story::placeables::mark_moving_models(
                    &mut models,
                    &placeable_placements,
                    &loops,
                    &platforms,
                );
                if !platform_models.is_empty() {
                    println!(
                        "area {id}: {} lift(s) or moving platform(s), {} of {} model(s) to stand on",
                        platforms.len(),
                        platform_models.iter().filter(|p| p.solid).count(),
                        platform_models.len()
                    );
                }
                let area_patrols = match prepared.as_mut().and_then(|g| g.patrols.take()) {
                    Some(patrols) => patrols,
                    None => swtor_story::patrols::area_npc_patrols(&source, spawners, &area_paths),
                };
                if !area_patrols.is_empty() {
                    println!(
                        "area {id}: {} creature spawner(s) have patrol or wander routes",
                        area_patrols.len()
                    );
                }
                commands.insert_resource(AreaNpcPatrols(area_patrols));
                steps.mark("platforms and patrols");
                let npcs_of = |spawner: &swtor_world::spawners::Spawner| {
                    catalog
                        .spawned_records(&install, spawner)
                        .map(|records| records.into_iter().map(|(npc, _)| npc).collect())
                        .unwrap_or_default()
                };
                let points = match parsed_area.as_deref().filter(|p| p.0.area_id == id) {
                    Some(parsed) => move_points::area_move_points(&parsed.0, spawners, npcs_of),
                    None => swtor_world::areas::ParsedArea::read(&install, &id)
                        .map(|parsed| move_points::area_move_points(&parsed, spawners, npcs_of))
                        .unwrap_or_default(),
                };
                if !points.is_empty() {
                    println!("area {id}: {} spawner(s) have move points", points.len());
                }
                commands.insert_resource(move_points::AreaMovePoints(points));
                steps.mark("move points");

                for (i, model) in models.iter_mut().enumerate() {
                    let at = Vec3::from(model.position);
                    if let Some((_, path_loop)) = loops
                        .iter()
                        .find(|(spawner, _)| Vec3::from(*spawner).distance_squared(at) < 1e-4)
                    {
                        model.room = swtor_story::placeables::MOVING_PLACEABLE_ROOM.to_string();
                        movers.insert(placed.len() + i, std::sync::Arc::new(path_loop.clone()));
                    }
                }
                if !movers.is_empty() {
                    println!(
                        "area {id}: {} placeable(s) move along looping paths",
                        movers.len()
                    );
                }
                let line = format!(
                    "area {id}: {} placeable model(s) placed; {} placeable(s) without a model",
                    models.len(),
                    missing.len()
                );
                println!("{line}");
                game.log.push(line);
                for problem in missing {
                    game.log.push(format!("placeable {problem}"));
                }
                first_placeable = placed.len();
                placed.extend(models);
            }
            let sky_anchors = area_lighting
                .as_ref()
                .map(|l| l.sky_anchors.clone())
                .unwrap_or_default();
            let active_sky = area_lighting
                .as_ref()
                .and_then(|l| l.lighting.skyscene_room.as_deref())
                .map(str::to_ascii_lowercase);
            // Reuse the drawable parts and walking collision that the loading
            // screen's worker built when the placement count and skybox rooms
            // still match.
            let parts_started = std::time::Instant::now();
            let worker_walk = prepared.as_mut().and_then(|g| g.walk.take()).filter(|w| {
                w.placed == placed.len()
                    && w.sky.len() == sky_anchors.len()
                    && w.sky.iter().all(|room| sky_anchors.contains_key(room))
            });
            let (parts, made_collision, worker_walls) = match worker_walk {
                Some(made) => (
                    made.parts,
                    Some((made.collision, made.collider_map, made.with_terrain)),
                    made.walls,
                ),
                None => {
                    model_work::note_fallback("the parts and the collision");
                    (viewer::model::placed_parts(&*install, &placed), None, None)
                }
            };
            marks.mark("area models and parts");
            steps.mark("parts");
            let parts_ms = parts_started.elapsed().as_secs_f64() * 1000.0;
            let coll_started = std::time::Instant::now();
            let (mut collision, mut collider_map, terrain_collided) = match made_collision {
                Some(made) => made,
                None => {
                    let (c, map) = walk_collision(&*install, &placed, &parts, &|room| {
                        sky_anchors.contains_key(room)
                    });
                    (c, map, false)
                }
            };
            if !platform_models.is_empty() {
                // With a collider like any other placeable's, a platform's
                // doors open and a mission can hide it.
                for (index, collider) in add_platforms(
                    &*install,
                    &mut collision,
                    &placed[first_placeable..],
                    &platform_models,
                ) {
                    collider_map[first_placeable + index] = Some(collider);
                }
            }
            let mut floor_rooms = viewer_lighting::FloorRooms::default();
            for (placed_idx, opt_col) in collider_map.iter().enumerate() {
                let Some(col_idx) = *opt_col else {
                    continue;
                };
                if let Some(p) = placed.get(placed_idx) {
                    let is_placeable_sentinel = p.room
                        == swtor_story::placeables::TOGGLEABLE_PLACEABLE_ROOM
                        || p.room == swtor_story::placeables::FIXED_PLACEABLE_ROOM
                        || p.room == swtor_story::placeables::SOLID_PLACEABLE_ROOM;
                    if !is_placeable_sentinel && !p.room.is_empty() {
                        if floor_rooms.by_collider.len() <= col_idx {
                            floor_rooms.by_collider.resize(col_idx + 1, String::new());
                        }
                        floor_rooms.by_collider[col_idx] = p.room.to_ascii_lowercase();
                    }
                }
            }
            commands.insert_resource(floor_rooms);
            if let Some(al) = area_lighting.as_deref_mut() {
                let mesh_bounds =
                    swtor_world::lighting::room_mesh_bounds_from_parts(&placed, &parts);
                let mut raw_zones: Vec<swtor_world::lighting::RoomZone> =
                    al.zones.iter().map(|z| z.zone.clone()).collect();
                swtor_world::lighting::refine_room_zones_with_mesh_bounds(
                    &mut raw_zones,
                    &mesh_bounds,
                );
                for (loaded, refined) in al.zones.iter_mut().zip(raw_zones) {
                    loaded.zone.min = refined.min;
                    loaded.zone.max = refined.max;
                }
            }
            let mut walk = Walk {
                collision: std::sync::Arc::new(collision),
                ..Default::default()
            };
            if let Some(ps) = phase_state.as_deref_mut()
                && ps.0.area_id != id
            {
                ps.clear_area(&id);
            }
            let mut door_colliders_map: std::collections::HashMap<u64, Vec<usize>> =
                Default::default();
            let mut placement_visuals: std::collections::HashMap<usize, (u64, bool, bool)> =
                Default::default();
            let mut tracked_placeable_visuals: std::collections::HashMap<
                usize,
                (usize, String, bool),
            > = Default::default();
            // The placeables' models that can appear or go away while the area
            // is open, by their index in `placed`, and whether each shows now.
            let mut changing_visuals: std::collections::HashMap<usize, bool> = Default::default();
            let mut undrawn: std::collections::HashSet<usize> = Default::default();
            if let Some(pp) = phased_placeables.as_deref_mut() {
                pp.clear();
            }
            if first_placeable != usize::MAX {
                let source = swtor_world::catalog::InstallSource {
                    catalog: &catalog,
                    install: &install,
                };
                // Which models are drawn on their own depends on the missions,
                // so this waits for them, still behind the loading screen.
                let missions_ref = quest_index.as_deref_mut().and_then(|q| q.for_area(&id));
                let quests_log = game.world.quests.clone();
                let rules = cached_phase_rules();
                for p in &placeable_placements {
                    let lists = spawners_at
                        .entry(placeable_spot(&p.record, p.spawner_position))
                        .or_default();
                    if !lists.contains(&p.spawned_by) {
                        lists.push(p.spawned_by.clone());
                    }
                }
                let spawners_of = |record: &str, at: [f32; 3]| -> &[Vec<String>] {
                    spawners_at
                        .get(&placeable_spot(record, at))
                        .map_or(&[], Vec::as_slice)
                };
                // What the missions say of a placeable, by its own record and
                // by the spawners that place it.
                let phase_of = |record: &str, spawners: &[Vec<String>]| {
                    let missions = missions_ref?;
                    swtor_story::phases::placeable_phase(
                        missions.phase(record, &quests_log),
                        spawners,
                        |name| missions.phase(name, &quests_log),
                    )
                };
                let pctx = build_player_phase_context(
                    &game,
                    &id,
                    missions_ref,
                    Some(&install),
                    Some(&catalog),
                    phase_state.as_deref(),
                );
                let quest_step_refs = pctx.quest_step_refs();
                let condition_ids = std::cell::RefCell::new(std::collections::HashMap::new());
                let decide = |record: &str,
                              meta: &swtor_story::placeables::PlaceableMeta,
                              interactable_id: Option<u64>,
                              spawners: &[Vec<String>],
                              solid: bool| {
                    let Some(ps) = phase_state.as_deref() else {
                        return swtor_story::phases::VisibilityDecision {
                            visible: true,
                            usable: true,
                            blocks_collision: solid,
                            dyn_state: meta.start_state.clone(),
                        };
                    };
                    let input = swtor_story::phases::VisibilityInput {
                        area_id: &id,
                        record,
                        is_event_content: swtor_world::spawners::is_event_content(record),
                        client_condition_result: object_client_visibility(
                            &install,
                            &catalog,
                            spawners,
                            &pctx.cond_ctx,
                            &mut condition_ids.borrow_mut(),
                        ),
                        player_class: pctx.player_class.as_deref(),
                        unlocked_contacts: &pctx.unlocked_contacts,
                        quest_steps: &quest_step_refs,
                        missions_phase: phase_of(record, spawners),
                        mission_dyn_state: missions_ref
                            .and_then(|m| mission_state_of(m, record, spawners, &quests_log)),
                        default_visible: true,
                        interactable_id,
                        always_visible: meta.always_visible,
                        default_dyn_state: meta.start_state.as_deref(),
                        blocks_collision: solid,
                        ..Default::default()
                    };
                    swtor_story::phases::resolve_visibility(&input, &ps.0, rules)
                };
                let mut meta_cache: std::collections::HashMap<
                    String,
                    swtor_story::placeables::PlaceableMeta,
                > = Default::default();
                let read_meta = |record: &str| {
                    use swtor_world::catalog::PrototypeSource;
                    let mut meta = source
                        .fields_by_name(record)
                        .map(|f| swtor_story::placeables::placeable_meta(&source, &f))
                        .unwrap_or_default();
                    meta.name_records(&mut |record_id| catalog.name_by_id(&install, record_id));
                    if let Some(script) = meta.transitions.script.as_deref().and_then(|name| {
                        crate::hydra_runner::script_named(&install, &catalog, name)
                    }) {
                        meta.transitions.read_events(&script);
                    }
                    meta.script_sets_state = self_moving_records.contains(record);
                    meta
                };
                let mut entry_by_interactable: std::collections::HashMap<u64, usize> =
                    Default::default();
                let mut entry_by_spot: std::collections::HashMap<(String, [i32; 3]), usize> =
                    Default::default();
                for (i, p) in placeable_placements.iter().enumerate() {
                    let placed_idx = first_placeable + i;
                    let Some(item) = game.interactables.iter_mut().find(|item| {
                        item.record == p.record
                            && Vec3::from(item.position)
                                .distance_squared(Vec3::from(p.spawner_position))
                                < 1e-4
                    }) else {
                        // Nothing changes an object that cannot be used, so
                        // the models of its other states are not needed. A
                        // rig is the exception. Scripts and missions bring
                        // ships in and send them away, and a scene plays them
                        // itself, so a rig is always drawn on its own.
                        let rig = p.rig && phased_placeables.is_some();
                        if !p.shown && !rig {
                            undrawn.insert(placed_idx);
                            if let Some(col_idx) = collider_map.get(placed_idx).copied().flatten() {
                                std::sync::Arc::make_mut(&mut walk.collision)
                                    .set_instance_active(col_idx, false);
                            }
                            continue;
                        }
                        // A mission or the condition of its spawner can still
                        // take it away and bring it back. Any other stays as
                        // it is.
                        let spawners = spawners_of(&p.record, p.spawner_position);
                        let conditional = spawners.iter().filter_map(|s| s.first()).any(|name| {
                            let ids = &mut condition_ids.borrow_mut();
                            spawner_condition(&install, &catalog, name, ids).is_some()
                        });
                        if !rig && !conditional && phase_of(&p.record, spawners).is_none() {
                            continue;
                        }
                        let Some(pp) = phased_placeables.as_deref_mut() else {
                            continue;
                        };
                        let meta = meta_cache
                            .entry(p.record.clone())
                            .or_insert_with(|| read_meta(&p.record))
                            .clone();
                        let decision = decide(&p.record, &meta, None, spawners, true);
                        let shows = decision.visible
                            && meta.shows_piece(&p.piece, decision.dyn_state.as_deref());
                        let entry_idx = *entry_by_spot
                            .entry(placeable_spot(&p.record, p.spawner_position))
                            .or_insert_with(|| {
                                let idx = pp.push(openhero_state::phases::PhasedPlaceableEntry {
                                    record: p.record.clone(),
                                    interactable_id: None,
                                    root_entity: Entity::PLACEHOLDER,
                                    child_pieces: Default::default(),
                                    marker_entity: None,
                                    meta,
                                    collision_instances: Vec::new(),
                                    blocks_walking: true,
                                    door_lock: openhero_state::phases::DoorLock::Unlocked,
                                });
                                for names in spawners {
                                    pp.note_spawner(idx, names);
                                }
                                idx
                            });
                        if let Some(col_idx) = collider_map.get(placed_idx).copied().flatten() {
                            if rig {
                                // The collider comes and goes with the pose.
                                let stand_in = commands.spawn((
                                    Transform::default(),
                                    if shows {
                                        Visibility::Inherited
                                    } else {
                                        Visibility::Hidden
                                    },
                                    object_use::SolidPiece(col_idx),
                                ));
                                let stand_in = stand_in.id();
                                if let Some(entry) = pp.entries.get_mut(entry_idx) {
                                    entry
                                        .child_pieces
                                        .entry(p.piece.clone())
                                        .or_default()
                                        .push(stand_in);
                                }
                            } else if let Some(entry) = pp.entries.get_mut(entry_idx) {
                                entry.collision_instances.push(col_idx);
                            }
                            if !decision.visible || (rig && !shows) {
                                std::sync::Arc::make_mut(&mut walk.collision)
                                    .set_instance_active(col_idx, false);
                            }
                        }
                        changing_visuals.insert(placed_idx, shows);
                        tracked_placeable_visuals
                            .insert(placed_idx, (entry_idx, p.piece.clone(), decision.visible));
                        continue;
                    };
                    let spawners = spawners_of(&p.record, p.spawner_position);
                    let meta = meta_cache
                        .entry(item.record.clone())
                        .or_insert_with(|| read_meta(&item.record))
                        .clone();
                    if let Some(reach_m) = meta.rules.reach_m {
                        item.reach_m = reach_m;
                    }
                    let decision =
                        decide(&item.record, &meta, Some(item.id), spawners, item.closed);
                    if !decision.visible {
                        item.phased_out = true;
                    }
                    // Being out of sight is no lock of the object's own. A
                    // mission can bring it back.
                    let locked = item.restricted || (decision.visible && !decision.usable);
                    if !decision.usable {
                        item.restricted = true;
                    }
                    let col_idx_opt = collider_map.get(placed_idx).copied().flatten();
                    let is_platform: bool = platform_models.iter().any(|m| m.index == i);
                    if let Some(pp) = phased_placeables.as_deref_mut() {
                        let entry_idx = if let Some(&idx) = entry_by_interactable.get(&item.id) {
                            idx
                        } else {
                            let idx = pp.push(openhero_state::phases::PhasedPlaceableEntry {
                                record: item.record.clone(),
                                interactable_id: Some(item.id),
                                root_entity: Entity::PLACEHOLDER,
                                child_pieces: Default::default(),
                                marker_entity: None,
                                meta: meta.clone(),
                                collision_instances: Vec::new(),
                                // Only a door is walked through once it is
                                // open. Of the other objects, only the models
                                // that stay solid are listed here.
                                blocks_walking: is_platform
                                    || item.kind != play::interact::InteractableKind::Door
                                    || item.closed,
                                door_lock: if item.kind == play::interact::InteractableKind::Door
                                    && locked
                                {
                                    openhero_state::phases::DoorLock::LockedHydra
                                } else {
                                    openhero_state::phases::DoorLock::Unlocked
                                },
                            });
                            entry_by_interactable.insert(item.id, idx);
                            for names in spawners {
                                pp.note_spawner(idx, names);
                            }
                            idx
                        };
                        let shows = decision.visible
                            && meta.shows_piece(&p.piece, decision.dyn_state.as_deref());
                        // A door's leaves follow the door.
                        let door = item.kind == play::interact::InteractableKind::Door;
                        let spot = destroyable_spots.iter().find(|s| {
                            placed.get(placed_idx).is_some_and(|m| {
                                s.distance(Vec3::from(m.position)) < DESTROYABLE_REACH_M
                            })
                        });
                        let gathered = gathering_records.contains(&item.record);
                        if p.changes && !door && !gathered {
                            changing_visuals.insert(placed_idx, shows);
                        } else if !p.shown && !door {
                            // A gathering node goes away as a whole, so what
                            // its record would show afterwards is not drawn.
                            undrawn.insert(placed_idx);
                        }
                        if let Some(col_idx) = col_idx_opt {
                            let own_door = is_platform
                                && p.role == swtor_story::placeables::VisualRole::ClosedOnly;
                            let changes = changing_visuals.contains_key(&placed_idx);
                            let mut solid_now = decision.visible;
                            let chest = item.kind == play::interact::InteractableKind::LootChest;
                            // Anything that could be the way on, or that goes
                            // away, never blocks the player.
                            let stays_solid = door
                                || is_platform
                                || !(elevator_panels.contains(&item.id)
                                    || spot.is_some()
                                    || gathered
                                    || (changes && !chest))
                                    && object_use::never_a_way(item, &meta, &p.piece);
                            if own_door {
                                // A platform's door leaf opens on its own,
                                // while the rest stays solid.
                            } else if undrawn.contains(&placed_idx) || !stays_solid {
                                solid_now = false;
                            } else if !door && !is_platform && changes {
                                solid_now = shows;
                                // The collider follows this entity, which is
                                // shown and hidden like the model.
                                let stand_in = commands.spawn((
                                    Transform::default(),
                                    if shows {
                                        Visibility::Inherited
                                    } else {
                                        Visibility::Hidden
                                    },
                                    object_use::SolidPiece(col_idx),
                                ));
                                let stand_in = stand_in.id();
                                if let Some(entry) = pp.entries.get_mut(entry_idx) {
                                    entry
                                        .child_pieces
                                        .entry(p.piece.clone())
                                        .or_default()
                                        .push(stand_in);
                                }
                            } else if let Some(entry) = pp.entries.get_mut(entry_idx) {
                                entry.collision_instances.push(col_idx);
                            }
                            if !solid_now {
                                std::sync::Arc::make_mut(&mut walk.collision)
                                    .set_instance_active(col_idx, false);
                            }
                        }
                        // What a mission can take away is drawn on its own. The
                        // leaves of a door and an object that is used up are
                        // already. So is every rig, because a scene can take
                        // its place. An object the player can use glows, and a
                        // model merged with others cannot.
                        let leaf = door
                            && matches!(
                                p.role,
                                swtor_story::placeables::VisualRole::ClosedOnly
                                    | swtor_story::placeables::VisualRole::OpenOnly
                            );
                        if !leaf
                            && !gathered
                            && spot.is_none()
                            && !undrawn.contains(&placed_idx)
                            && (p.rig
                                || phase_of(&item.record, spawners).is_some()
                                || (meta.glow.piece_can_glow(&p.piece)
                                    && (item.kind != play::interact::InteractableKind::Decoration
                                        || missions_ref
                                            .is_some_and(|m| !m.talks(&item.record).is_empty()))))
                        {
                            changing_visuals.entry(placed_idx).or_insert(shows);
                        }
                        tracked_placeable_visuals
                            .insert(placed_idx, (entry_idx, p.piece.clone(), decision.visible));
                    }
                    if let Some(placed_model) = placed.get(placed_idx).filter(|_| p.shown) {
                        item.bounds = expand_interact_bounds(item.bounds, placed_model);
                    }
                    if item.kind != play::interact::InteractableKind::Door {
                        continue;
                    }
                    match p.role {
                        swtor_story::placeables::VisualRole::ClosedOnly => {
                            if let Some(col_idx) = col_idx_opt {
                                item.collider_index.get_or_insert(col_idx);
                                door_colliders_map.entry(item.id).or_default().push(col_idx);
                                std::sync::Arc::make_mut(&mut walk.collision)
                                    .set_instance_active(col_idx, item.closed && decision.visible);
                            }
                            placement_visuals.insert(
                                placed_idx,
                                (item.id, true, item.closed && decision.visible),
                            );
                        }
                        swtor_story::placeables::VisualRole::OpenOnly => {
                            placement_visuals.insert(
                                placed_idx,
                                (item.id, false, !item.closed && decision.visible),
                            );
                        }
                        _ => {}
                    }
                }
                for item in &mut game.interactables {
                    item.bounds = item.bounds.map(pad_interact_bounds);
                    // An object without a model has rules and states too.
                    if !entry_by_interactable.contains_key(&item.id)
                        && let Some(pp) = phased_placeables.as_deref_mut()
                    {
                        let meta = meta_cache
                            .entry(item.record.clone())
                            .or_insert_with(|| read_meta(&item.record))
                            .clone();
                        if let Some(reach_m) = meta.rules.reach_m {
                            item.reach_m = reach_m;
                        }
                        let spawners = spawners_of(&item.record, item.position);
                        let decision = decide(&item.record, &meta, Some(item.id), spawners, false);
                        item.phased_out |= !decision.visible;
                        let idx = pp.push(openhero_state::phases::PhasedPlaceableEntry {
                            record: item.record.clone(),
                            interactable_id: Some(item.id),
                            root_entity: Entity::PLACEHOLDER,
                            child_pieces: Default::default(),
                            marker_entity: None,
                            meta,
                            collision_instances: Vec::new(),
                            blocks_walking: false,
                            door_lock: if item.restricted {
                                openhero_state::phases::DoorLock::LockedHydra
                            } else {
                                openhero_state::phases::DoorLock::Unlocked
                            },
                        });
                        for names in spawners {
                            pp.note_spawner(idx, names);
                        }
                    }
                }
            }
            commands.insert_resource(DynamicDoorColliders(door_colliders_map));
            commands.insert_resource(AreaDoorUnlockScripts(unlock_targets));
            commands.insert_resource(AreaSwitches(switches));
            marks.mark("collision");
            steps.mark("collision");
            // Decode and spawn `.hms` terrain tiles (for outdoor planets such
            // as Tython) and add them as O(1) heightfield colliders.
            let terrain_result =
                if let Some(tiles) = prepared.as_mut().and_then(|g| g.terrain.take()) {
                    tiles
                } else if let Some(parsed) = parsed_area.as_deref()
                    && parsed.0.area_id == id
                {
                    swtor_world::terrain::area_tiles_from(&parsed.0)
                } else {
                    swtor_world::terrain::area_tiles(&install, &id)
                };
            if let Ok((_, terrain_tiles, _)) = &terrain_result
                && !terrain_tiles.is_empty()
                && !terrain_collided
            {
                std::sync::Arc::make_mut(&mut walk.collision).add_terrain_tiles(terrain_tiles);
            }
            marks.mark("terrain colliders");
            // The terrain's tiles, grass and water are made in the next
            // frame ([`spawn_area_ground`]).
            commands.insert_resource(AreaGround(Some(Box::new(GroundWork {
                id: id.clone(),
                install: install.clone(),
                terrain: terrain_result,
                pixels: prepared.as_mut().and_then(|g| g.terrain_pixels.take()),
                built: prepared.as_mut().and_then(|g| g.terrain_built.take()),
            }))));
            let coll_ms = coll_started.elapsed().as_secs_f64() * 1000.0;
            marks.mark("terrain meshes and splats");
            let mut arrival_at = None;
            if let Some(point) = area_play.area.arrival().and_then(|p| p.points.first()) {
                let placed = Vec3::from(point.position) * viewer::model::GR2_TO_METRES;
                // An arrival point under the ground (some areas place theirs
                // below the terrain) stands on the nearest floor above it.
                let at = area_to_bevy(walk.collision.spawn_feet(&walk.body, bevy_to_area(placed)));
                if at != placed {
                    info!(
                        "spawn: arrival point {placed:?} is under the ground; standing at {at:?}"
                    );
                }
                let sim = viewer::from_bevy(at).map(|x| x.round() as i32);
                if let Some(player) = game.world.units.iter_mut().find(|u| u.id == PLAYER) {
                    player.position = sim;
                }
                // The way back after a defeat is the way in.
                game.return_to = sim;
                walk.motion.feet = bevy_to_area(at);
                walk.motion.last_ground = None;
                arrival_at = Some(at);
            }
            let grey = materials.add(StandardMaterial {
                base_color: Color::srgb(0.7, 0.7, 0.72),
                perceptual_roughness: 0.8,
                ..default()
            });
            // One library for the whole area, so a texture shared by many
            // placements is decoded once and a missing one is named once.
            let mut library = viewer::materials::Library::default();
            // `parts` was already computed above for collision filtering.
            let (total, mut solids) = (parts.len(), 0);
            let occlusion = viewer::occlusion_enabled();
            let draw_distance = viewer::draw_distance();
            let prop_budget = viewer::prop_budget();
            let decode_budget = viewer::decode_budget();
            let manage_props = occlusion || draw_distance > 0.0 || prop_budget > 0;
            let defer_materials = occlusion || (manage_props && total > 2000);
            // The area's environment blends (moss, sand, snow, grime), which
            // `UberEnvBlend` materials lay over themselves. Only the blends
            // some placed model names are loaded.
            let mut area_blends = viewer::uber::AreaEnvBlends::default();
            {
                let wanted: std::collections::HashSet<u32> =
                    placed.iter().filter_map(|p| p.env_blend).collect();
                let mut layers = std::collections::HashMap::new();
                if !wanted.is_empty() {
                    let (blends, _) =
                        swtor_world::materials::area_environment_blends(&install, &id);
                    for blend in blends.into_iter().filter(|b| wanted.contains(&b.id)) {
                        let (Some(diffuse), Some(normal)) = (
                            blend.diffuse_dds.as_deref().and_then(|p| {
                                load_terrain_image(&install, p, true, false, &mut images)
                            }),
                            blend.normal_dds.as_deref().and_then(|p| {
                                load_terrain_image(&install, p, false, false, &mut images)
                            }),
                        ) else {
                            continue;
                        };
                        layers.insert(
                            blend.id,
                            viewer::uber::EnvBlendAssets {
                                diffuse,
                                normal,
                                params1: Vec4::from_array(blend.params1),
                                params2: Vec4::from_array(blend.params2),
                                crevice_map: blend.crevice_map,
                            },
                        );
                    }
                    game.log.push(format!(
                        "environment blends: {} of {} named are drawn",
                        layers.len(),
                        wanted.len()
                    ));
                }
                area_blends.0 = layers;
                commands.insert_resource(area_blends.clone());
            }
            // Build Bevy submeshes (including MikkTSpace tangents) in parallel
            // across unique `.gr2` models before inserting into `Assets<Mesh>`.
            marks.mark("arrival and texture library");
            steps.mark("terrain, arrival and texture library");
            let mesh_started = std::time::Instant::now();
            let mut unique_models: Vec<&fmt_swtor::gr2::Model> = Vec::new();
            let mut unique_paths: Vec<(&fmt_swtor::gr2::Model, &str)> = Vec::new();
            let mut model_index: std::collections::HashMap<*const fmt_swtor::gr2::Model, usize> =
                Default::default();
            for part in &parts {
                let model = &placed[part.placement].model;
                let ptr = std::sync::Arc::as_ptr(model);
                model_index.entry(ptr).or_insert_with(|| {
                    let idx = unique_models.len();
                    unique_models.push(&**model);
                    unique_paths.push((&**model, placed[part.placement].path.as_str()));
                    idx
                });
            }
            // The loading screen's worker read the levels of every model.
            let model_levels = prepared
                .as_ref()
                .and_then(|g| model_work::levels_of(&g.levels, &unique_paths))
                .unwrap_or_else(|| {
                    model_work::note_fallback("the levels of detail");
                    read_model_levels(&install, &unique_paths, tor_vfs::priority::workers())
                });
            steps.mark("levels of detail");
            // The designers' occluder shapes. Placeables are left out, since
            // a use or a mission can move or hide them. So is the sky, which
            // is drawn at another scale.
            let walls = if viewer::occlusion_mode() != viewer::OcclusionMode::Walls {
                Default::default()
            } else if let Some(walls) = worker_walls {
                walls
            } else {
                model_work::note_fallback("the occluder walls");
                // Models that draw nothing, such as the plain occluder slabs,
                // are not among the ones above.
                let mut others: Vec<(&fmt_swtor::gr2::Model, &str)> = Vec::new();
                let mut other_index: std::collections::HashMap<
                    *const fmt_swtor::gr2::Model,
                    usize,
                > = Default::default();
                let world = &placed[..first_placeable.min(placed.len())];
                for p in world {
                    let ptr = std::sync::Arc::as_ptr(&p.model);
                    if !model_index.contains_key(&ptr) {
                        other_index.entry(ptr).or_insert_with(|| {
                            others.push((&*p.model, p.path.as_str()));
                            others.len() - 1
                        });
                    }
                }
                let other_levels =
                    read_model_levels(&install, &others, tor_vfs::priority::workers());
                model_work::area_walls(
                    world,
                    |room| sky_anchors.contains_key(room),
                    |model| match model_index.get(&model) {
                        Some(&at) => Some(&model_levels[at]),
                        None => other_index.get(&model).map(|&at| &other_levels[at]),
                    },
                )
            };
            if walls.is_empty() {
                commands.remove_resource::<crate::occluder_walls::OccluderWalls>();
            } else {
                game.log.push(format!(
                    "occluder walls: {} placed in {} rooms",
                    walls.len(),
                    walls.rooms.len()
                ));
                commands.insert_resource(crate::occluder_walls::OccluderWalls::new(walls));
            }
            steps.mark("occluder walls");
            let n_models = unique_models.len();
            let workers = std::thread::available_parallelism()
                .map(|p| p.get())
                .unwrap_or(4)
                .min(n_models.max(1));
            // The meshes the loading screen's worker built, when it built
            // every one this area draws; none are built again here then.
            let key = |m: &&fmt_swtor::gr2::Model| *m as *const fmt_swtor::gr2::Model as usize;
            let prebuilt: Option<Vec<Vec<model_work::PreparedMesh>>> = prepared
                .as_mut()
                .map(|g| &mut g.submeshes)
                .filter(|made| unique_models.iter().all(|m| made.contains_key(&key(m))))
                .map(|made| {
                    unique_models
                        .iter()
                        .map(|m| made.remove(&key(m)).unwrap_or_default())
                        .collect()
                });
            if prebuilt.is_none() {
                model_work::note_fallback("the model meshes");
            }
            let n_models = if prebuilt.is_some() { 0 } else { n_models };
            let built_submeshes: Vec<Vec<model_work::PreparedMesh>> =
                if let Some(prebuilt) = prebuilt {
                    prebuilt
                } else if workers <= 1 || n_models <= 4 {
                    unique_models
                        .iter()
                        .map(|m| model_work::prepared_meshes(m))
                        .collect()
                } else {
                    let next = std::sync::atomic::AtomicUsize::new(0);
                    let mut slots: Vec<Option<Vec<model_work::PreparedMesh>>> =
                        (0..n_models).map(|_| None).collect();
                    let per_worker = std::thread::scope(|scope| {
                        let mut handles = Vec::with_capacity(workers);
                        for _ in 0..workers {
                            handles.push(scope.spawn(|| {
                                let mut out = Vec::new();
                                loop {
                                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                    if i >= n_models {
                                        break;
                                    }
                                    out.push((i, model_work::prepared_meshes(unique_models[i])));
                                }
                                out
                            }));
                        }
                        handles
                            .into_iter()
                            .flat_map(|h| h.join().unwrap_or_default())
                            .collect::<Vec<_>>()
                    });
                    for (i, sub) in per_worker {
                        slots[i] = Some(sub);
                    }
                    slots.into_iter().map(|s| s.expect("submeshes")).collect()
                };
            steps.mark("meshes taken from the worker");
            struct BuiltPartMesh {
                handle: Handle<Mesh>,
                aabb: Option<bevy::camera::primitives::Aabb>,
                /// Its level of detail, and the thresholds it is drawn
                /// between. `None` when it is never drawn.
                span: Option<(usize, (f32, f32))>,
                /// Whether its model draws more than one level.
                several: bool,
                /// Whether no coarser level of its model is drawn.
                last_level: bool,
                attr_mask: u8,
            }
            let handles_by_model: Vec<Vec<BuiltPartMesh>> = built_submeshes
                .into_iter()
                .zip(&model_levels)
                .map(|(sub, levels)| {
                    let reached = levels.reached();
                    let several = reached.iter().filter(|r| **r).count() > 1;
                    let last = reached.iter().rposition(|r| *r);
                    sub.into_iter()
                        .map(|made| {
                            let model_work::PreparedMesh {
                                drawn,
                                aabb,
                                attr_mask,
                            } = made;
                            let span = levels.span(drawn.source);
                            BuiltPartMesh {
                                handle: meshes.add(drawn.mesh),
                                aabb,
                                span,
                                several,
                                last_level: span.is_none_or(|(level, _)| last == Some(level)),
                                attr_mask,
                            }
                        })
                        .collect()
                })
                .collect();
            let mesh_ms = mesh_started.elapsed().as_secs_f64() * 1000.0;
            marks.mark("model meshes");
            steps.mark("mesh handles");
            let use_prop_chunks = manage_props && total > PROP_STREAM_THRESHOLD;
            let mut prop_chunks: std::collections::HashMap<(i32, i32), Vec<PropBlueprint>> =
                Default::default();
            let mut large_prop_chunks: std::collections::HashMap<(i32, i32), Vec<PropBlueprint>> =
                Default::default();
            let mut total_streamed_props = 0usize;

            #[derive(Hash, PartialEq, Eq)]
            struct MergeBatchKey {
                chunk: (i32, i32),
                room: String,
                material: Option<String>,
                env_blend: Option<u32>,
                // A merged mesh is one caster, so it holds one kind only.
                caster: ShadowCasterKind,
                // The far shadow cascades leave these out, so they are not
                // merged with larger props.
                small_caster: bool,
                detail_bucket: u8,
                attr_mask: u8,
                // Placeables share a room name but not the room they are lit
                // by.
                light: AssetId<Image>,
            }
            struct MergeCandidate {
                handle: Handle<Mesh>,
                aabb: Option<bevy::camera::primitives::Aabb>,
                transform: Transform,
                bounds: Box3,
                detail: PropDetail,
                room_ramp: viewer::uber::SwtorRoomHandle,
            }
            let mut merge_batches: std::collections::HashMap<MergeBatchKey, Vec<MergeCandidate>> =
                Default::default();
            let mut parts_by_placement: std::collections::HashMap<usize, Vec<usize>> =
                Default::default();
            for (part_idx, part) in parts.iter().enumerate() {
                let placement = &placed[part.placement];
                let hs = &handles_by_model[model_index[&std::sync::Arc::as_ptr(&placement.model)]];
                if hs[part.index].several {
                    parts_by_placement
                        .entry(part.placement)
                        .or_default()
                        .push(part_idx);
                }
            }
            let mut consumed_lod_parts = vec![false; parts.len()];
            // The box in the world of the last placement met: its parts
            // follow each other.
            let mut model_box: Option<(usize, Box3)> = None;
            // Each room's lower-case name, skybox anchor and lighting, found
            // once a room rather than once a part (36,486 at Tython).
            let mut rooms: std::collections::HashMap<
                &str,
                (String, Option<Vec3>, viewer::uber::SwtorRoomHandle),
            > = Default::default();
            let mut sky_mat_cache: std::collections::HashMap<
                AssetId<StandardMaterial>,
                Handle<StandardMaterial>,
            > = Default::default();
            // Compute one uniform `sky_scale` per skyscene room from its
            // largest part or FX offset so moons, clouds, and mountain rings
            // stay inside their outer sky dome at their authored relative depth.
            let mut sky_extents: std::collections::HashMap<String, f32> = Default::default();
            for part in &parts {
                let placement = &placed[part.placement];
                let lower = placement.room.to_ascii_lowercase();
                if let Some(&anchor) = sky_anchors.get(&lower) {
                    let part_extent =
                        sky_box_corner_extent(anchor, part.bounds.min, part.bounds.max);
                    let entry = sky_extents.entry(lower).or_insert(0.0);
                    *entry = entry.max(part_extent);
                }
            }
            const SKY_FX_RADIUS_MARGIN_M: f32 = 5.0;
            let sky_fx_by_room: Vec<(String, Vec3, Vec<swtor_world::lighting::PlacedEffect>)> =
                if let Some(parsed) = parsed_area.as_deref()
                    && parsed.0.area_id == id
                {
                    sky_anchors
                        .iter()
                        .filter_map(|(room_lower, &anchor)| {
                            let mut fxs =
                                swtor_world::lighting::placed_effects_from(&parsed.0, room_lower);
                            // A sky can also be a placeable that shows an
                            // effect, as the one over Ossus is.
                            fxs.extend(swtor_story::placeables::placeable_effects_from(
                                &parsed.0,
                                &swtor_world::catalog::InstallSource {
                                    catalog: &catalog,
                                    install: &install,
                                },
                                room_lower,
                            ));
                            if fxs.is_empty() {
                                return None;
                            }
                            let entry = sky_extents.entry(room_lower.clone()).or_insert(0.0);
                            for fx in &fxs {
                                let raw_offset = Vec3::from(fx.position) - anchor;
                                let fx_margin = Vec3::from(fx.scale).abs().max_element().max(1.0)
                                    * SKY_FX_RADIUS_MARGIN_M;
                                *entry = entry.max(raw_offset.length() + fx_margin);
                            }
                            Some((room_lower.clone(), anchor, fxs))
                        })
                        .collect()
                } else {
                    Vec::new()
                };
            let sky_scales: std::collections::HashMap<String, f32> = sky_extents
                .into_iter()
                .map(|(room, extent)| (room, compute_sky_scale(extent)))
                .collect();
            for (room_lower, anchor, fxs) in sky_fx_by_room {
                let sky_scale = sky_scales.get(&room_lower).copied().unwrap_or(1.0);
                let visible = active_sky.as_deref() == Some(room_lower.as_str());
                for fx in fxs {
                    let Some(resolved) = swtor_combat_data::fx::resolve(&install, &fx.spec, false)
                    else {
                        continue;
                    };
                    let raw_offset = Vec3::from(fx.position) - anchor;
                    let local_offset = raw_offset * sky_scale;
                    let marker = commands
                        .spawn((
                            Transform::from_translation(local_offset)
                                .with_rotation(viewer::model::placement_rotation(fx.rotation))
                                .with_scale(Vec3::from(fx.scale) * sky_scale),
                            if visible {
                                Visibility::Inherited
                            } else {
                                Visibility::Hidden
                            },
                            SkyPart {
                                room: room_lower.clone(),
                                local_offset,
                            },
                            viewer::skydome::SkysceneFxRoot { scale: sky_scale },
                        ))
                        .id();
                    let fx_id = viewer_bodies::fx::actor_fx_id(&mut commands, marker, None);
                    viewer_bodies::fx::spawn_room_fx(&mut commands, resolved, fx_id);
                }
            }
            steps.mark("sky effects");
            // Of the time the loop below takes, what goes to reading and
            // decoding materials in this frame.
            let mut sky_materials = std::time::Duration::ZERO;
            let mut own_materials = std::time::Duration::ZERO;
            // Whether each material casts shadows, read once a name.
            let mut casting_materials: std::collections::HashMap<&str, bool> = Default::default();
            let mut sky_lights = sky_light::SkyLights::default();
            // The environment blends of the lit sky models, by the area's id
            // for the blend and the sky room.
            let mut sky_blend_ids: std::collections::HashMap<(u32, String), u32> =
                Default::default();
            let mut sky_blends = false;
            // The light of the room each placeable stands in, by its place.
            let mut placeable_lights: std::collections::HashMap<
                [i32; 3],
                viewer::uber::SwtorRoomHandle,
            > = Default::default();
            // The loop below makes the materials of the placeables that are
            // drawn on their own. Reading them one after another took 1.1
            // seconds on Tython, so every core reads a part of them first.
            let on_its_own = |at: usize| {
                let Some(index) = at.checked_sub(first_placeable) else {
                    return false;
                };
                let place = Vec3::from(placed[at].position);
                !undrawn.contains(&at)
                    && (changing_visuals.contains_key(&at)
                        || placement_visuals.contains_key(&at)
                        || movers.contains_key(&at)
                        || platform_models.iter().any(|p| p.index == index)
                        || destroyable_spots
                            .iter()
                            .any(|s| s.distance(place) < DESTROYABLE_REACH_M))
            };
            let names: Vec<&str> = parts
                .iter()
                .filter(|part| on_its_own(part.placement))
                .filter_map(|part| part.material.as_deref())
                .collect();
            for made in viewer::materials::decode_named_materials(&install, &names) {
                library.absorb_decoded(made);
            }
            steps.mark("materials of single placeables read on every core");
            // The room whose file places each placeable, which hides it with
            // the room's own models.
            let placeable_rooms = parsed_area
                .as_deref()
                .filter(|parsed| parsed.0.area_id == id)
                .map(|parsed| swtor_story::placeables::placeable_rooms(&parsed.0))
                .unwrap_or_default();
            for (part_idx, part) in parts.iter().enumerate() {
                if consumed_lod_parts[part_idx] {
                    continue;
                }
                let placement = &placed[part.placement];
                let hs = &handles_by_model[model_index[&std::sync::Arc::as_ptr(&placement.model)]];
                let (room_lower, sky_anchor, room_ramp) =
                    rooms.entry(placement.room.as_str()).or_insert_with(|| {
                        let lower = placement.room.to_ascii_lowercase();
                        let anchor = sky_anchors.get(&lower).copied();
                        (lower, anchor, room_ramps.for_room(&placement.room))
                    });
                // A placeable belongs to no room file, so its light goes by
                // where its spawner stands. All its pieces share it.
                let room_ramp = match part.placement.checked_sub(first_placeable) {
                    Some(i) => {
                        let at = placeable_placements
                            .get(i)
                            .map_or(placement.position, |p| p.spawner_position);
                        &*placeable_lights
                            .entry(at.map(|x| (x * 100.0).round() as i32))
                            .or_insert_with(|| {
                                viewer_lighting::resolve_placeable_room_handle(
                                    None,
                                    Vec3::from(at),
                                    area_lighting.as_deref(),
                                    &room_ramps,
                                )
                            })
                    }
                    None => &*room_ramp,
                };
                if let Some(anchor) = *sky_anchor {
                    // The sky always shows its finest level.
                    if !hs[part.index]
                        .span
                        .is_some_and(|(_, (start, _))| start == 0.0)
                    {
                        continue;
                    }
                    let room_lower = room_lower.clone();
                    // Skip skybox parts whose material could not be loaded:
                    // falling back to an opaque grey material draws a giant
                    // grey wall right in front of the camera.
                    let Some(base_mat) = part.material.as_deref().and_then(|name| {
                        load_marks::timed(&mut sky_materials, || {
                            library.named_sky(&install, name, &mut materials, &mut images)
                        })
                    }) else {
                        continue;
                    };
                    let painted = library.is_skydome(&base_mat);
                    let raw_offset = Vec3::from(placement.position) - anchor;
                    let sky_scale = sky_scales.get(&room_lower).copied().unwrap_or(1.0);
                    // The sky room's own scheme lights its mountains and
                    // planets. A room without a scheme keeps them flat.
                    let light = parsed_area
                        .as_deref()
                        .filter(|parsed| parsed.0.area_id == id)
                        .filter(|_| {
                            materials.get(&base_mat).is_some_and(|mat| {
                                sky_light::takes_sky_light(&library, &base_mat, mat)
                            })
                        })
                        .and_then(|parsed| {
                            sky_lights.light(
                                &parsed.0,
                                &*install,
                                &room_lower,
                                sky_light::model_distance(anchor, part.bounds.min, part.bounds.max),
                                &room_ramps.outdoor,
                                &mut images,
                            )
                        });
                    // A painted dome, cloud or moon must not be washed out by
                    // directional sunlight or fog. A `Skydome` material is
                    // unlit and free of fog already, so only a see-through one
                    // needs a copy, for the bias that draws it behind the
                    // world.
                    let needs_copy = !painted
                        || materials
                            .get(&base_mat)
                            .is_some_and(|mat| is_see_through(mat.alpha_mode));
                    let material = if light.is_some() || !needs_copy {
                        base_mat
                    } else {
                        let base_id = base_mat.id();
                        if let Some(cached) = sky_mat_cache.get(&base_id) {
                            cached.clone()
                        } else if let Some(mat) = materials.get(&base_mat).cloned() {
                            let mut sky_mat = mat;
                            sky_mat.fog_enabled = false;
                            sky_mat.unlit = true;
                            sky_mat.depth_bias = viewer::skydome::SKY_SORT_BIAS;
                            let h = materials.add(sky_mat);
                            sky_mat_cache.insert(base_id, h.clone());
                            h
                        } else {
                            base_mat
                        }
                    };
                    // A blend is tiled by the size its model has in the world.
                    // The sky is drawn enlarged, so it gets the blend with that
                    // taken out.
                    let blend = placement.env_blend.filter(|_| light.is_some()).map(|own| {
                        let next = sky_light::SKY_BLEND_IDS + sky_blend_ids.len() as u32;
                        *sky_blend_ids
                            .entry((own, room_lower.clone()))
                            .or_insert_with(|| {
                                if let Some(mut layer) = area_blends.0.get(&own).cloned() {
                                    layer.params2.y /= sky_scale;
                                    area_blends.0.insert(next, layer);
                                    sky_blends = true;
                                }
                                next
                            })
                    });
                    let local_offset = raw_offset * sky_scale;
                    let visible = active_sky.as_deref() == Some(room_lower.as_str());
                    let BuiltPartMesh {
                        handle: mesh_handle,
                        aabb: mesh_aabb,
                        ..
                    } = &hs[part.index];
                    let mut sky_ent = commands.spawn((
                        Mesh3d(mesh_handle.clone()),
                        MeshMaterial3d(material),
                        Transform::from_translation(local_offset)
                            .with_rotation(viewer::model::placement_rotation(placement.rotation))
                            .with_scale(Vec3::from(placement.scale) * sky_scale),
                        if visible {
                            Visibility::Inherited
                        } else {
                            Visibility::Hidden
                        },
                        SkyPart {
                            room: room_lower,
                            local_offset,
                        },
                        bevy::light::NotShadowCaster,
                        bevy::light::NotShadowReceiver,
                    ));
                    if let Some(light) = light {
                        sky_ent.insert(viewer::uber::RoomLighting(light));
                        if let Some(blend) = blend {
                            sky_ent.insert(viewer::uber::EnvBlendLayer(blend));
                        }
                    } else {
                        sky_ent.insert(viewer::skydome::SkydomeMesh);
                        // Only a painted sky blooms by its brightness.
                        if !painted {
                            sky_ent.insert(viewer::skydome::NoSkyBloom);
                        }
                    }
                    if let Some(aabb) = *mesh_aabb {
                        sky_ent.insert((aabb, bevy::camera::visibility::NoAutoAabb));
                    }
                    continue;
                }
                // A placeable in a sky room is not part of the drawn sky, so it
                // keeps its made-up room, which is never hidden.
                let room_lower: &String = part
                    .placement
                    .checked_sub(first_placeable)
                    .and_then(|i| placeable_placements.get(i))
                    .and_then(|p| {
                        placeable_rooms.get(&swtor_story::placeables::room_key(p.spawner_position))
                    })
                    .filter(|room| !sky_anchors.contains_key(*room))
                    .unwrap_or(room_lower);
                let built_part = &hs[part.index];
                // A portal, an occluder, or a level its schema never reaches.
                let Some((_, span)) = built_part.span else {
                    continue;
                };
                solids += usize::from(part.occluder.is_some());
                let mesh_handle = &built_part.handle;
                let mesh_aabb = &built_part.aabb;
                let world_box = match model_box {
                    Some((of, world_box)) if of == part.placement => world_box,
                    _ => {
                        let stored = &placement.model.bounds;
                        let in_metres =
                            |corner: [f32; 3]| corner.map(|x| x * viewer::model::GR2_TO_METRES);
                        let world_box = Box3::placed(
                            &Box3::new(in_metres(stored.min), in_metres(stored.max)),
                            placement.position,
                            swtor_world::spawners::placement_turn(placement.rotation),
                            placement.scale,
                        );
                        model_box = Some((part.placement, world_box));
                        world_box
                    }
                };
                // A model whose file gives it no box goes by its part's.
                let mut detail = if Vec3::from(world_box.half()).length() > 1e-3 {
                    PropDetail::new(&world_box, span)
                } else {
                    PropDetail::new(&part.bounds, span)
                };
                detail.last_level = built_part.last_level;
                let transform = Transform::from_translation(Vec3::from(placement.position))
                    .with_rotation(viewer::model::placement_rotation(placement.rotation))
                    .with_scale(Vec3::from(placement.scale));
                let b = &part.bounds;
                let dx = (b.max[0] - b.min[0]).max(0.0);
                let dy = (b.max[1] - b.min[1]).max(0.0);
                let dz = (b.max[2] - b.min[2]).max(0.0);
                let diag_sq = dx * dx + dy * dy + dz * dz;
                // A material whose file cannot be read casts.
                let material_casts = part.material.as_deref().is_none_or(|name| {
                    *casting_materials.entry(name).or_insert_with(|| {
                        let (name, _) = swtor_world::areas::split_tint(name);
                        swtor_world::materials::flags(&*install, name)
                            .is_none_or(|f| f.casts_shadows)
                    })
                });
                let caster = caster_kind(
                    material_casts,
                    placement.casts_sun_shadow,
                    placement.casts_lamp_shadow,
                    diag_sq,
                    mesh_aabb.as_ref(),
                );
                let platform_mover: Option<PlatformMover> = part
                    .placement
                    .checked_sub(first_placeable)
                    .and_then(|index| platform_models.iter().find(|p| p.index == index))
                    .map(|platform| PlatformMover {
                        path: platform.path.clone(),
                        local: platform.local,
                        scale: Vec3::from(placement.scale),
                    });
                // `PropDetail` measures from a fixed place, so a placeable that
                // moves always shows its finest level.
                let path_loop = movers.get(&part.placement);
                let moves = path_loop.is_some() || platform_mover.is_some();
                if moves && detail.start > 0.0 {
                    continue;
                }
                if undrawn.contains(&part.placement) {
                    continue;
                }
                let changing = changing_visuals.get(&part.placement).copied();
                // A placeable the player can destroy is drawn on its own, so
                // its use takes it out of the scene.
                if part.placement >= first_placeable
                    && changing.is_none()
                    && let Some(spot) = destroyable_spots
                        .iter()
                        .find(|s| s.distance(Vec3::from(placement.position)) < DESTROYABLE_REACH_M)
                {
                    let material = part
                        .material
                        .as_deref()
                        .and_then(|name| {
                            load_marks::timed(&mut own_materials, || {
                                library.named(&install, name, &mut materials, &mut images)
                            })
                        })
                        .unwrap_or_else(|| grey.clone());
                    let mut ent = commands.spawn((
                        Mesh3d(mesh_handle.clone()),
                        MeshMaterial3d(material),
                        transform,
                        openhero_state::DestroyablePart(*spot),
                    ));
                    if let Some(mover) = platform_mover {
                        ent.insert(mover);
                    }
                    if !moves {
                        ent.insert((
                            detail,
                            PropRoom(room_lower.clone()),
                            bevy::camera::visibility::RenderLayers::layer(0),
                            viewer::uber::RoomLighting(room_ramp.clone()),
                        ));
                    }
                    if let Some(aabb) = *mesh_aabb {
                        ent.insert((aabb, bevy::camera::visibility::NoAutoAabb));
                    }
                    caster.mark(&mut ent);
                    if let Some((entry_idx, piece_name, _)) =
                        tracked_placeable_visuals.get(&part.placement)
                        && let Some(pp) = phased_placeables.as_deref_mut()
                        && let Some(entry) = pp.entries.get_mut(*entry_idx)
                    {
                        entry
                            .child_pieces
                            .entry(piece_name.clone())
                            .or_default()
                            .push(ent.id());
                    }
                    continue;
                }
                // A placeable that moves is drawn on its own, outside
                // the prop budget and streaming, which assume a fixed place.
                if moves {
                    let material = part
                        .material
                        .as_deref()
                        .and_then(|name| {
                            load_marks::timed(&mut own_materials, || {
                                library.named(&install, name, &mut materials, &mut images)
                            })
                        })
                        .unwrap_or_else(|| grey.clone());
                    let mut ent = commands.spawn((
                        Mesh3d(mesh_handle.clone()),
                        MeshMaterial3d(material),
                        transform,
                    ));
                    if let Some(path_loop) = path_loop {
                        ent.insert(PathMover {
                            path: path_loop.clone(),
                            scale: Vec3::from(placement.scale),
                        });
                    } else if let Some(mover) = platform_mover {
                        ent.insert(mover);
                    }
                    if let Some(&(interactable_id, show_when_closed, visible)) =
                        placement_visuals.get(&part.placement)
                    {
                        ent.insert((
                            if visible {
                                Visibility::Inherited
                            } else {
                                Visibility::Hidden
                            },
                            DynamicPlaceableVisual {
                                interactable_id,
                                show_when_closed,
                            },
                        ));
                    } else if changing == Some(false) {
                        ent.insert(Visibility::Hidden);
                    }
                    if let Some(aabb) = *mesh_aabb {
                        ent.insert((aabb, bevy::camera::visibility::NoAutoAabb));
                    }
                    caster.mark(&mut ent);
                    if let Some((entry_idx, piece_name, _)) =
                        tracked_placeable_visuals.get(&part.placement)
                        && let Some(pp) = phased_placeables.as_deref_mut()
                        && let Some(entry) = pp.entries.get_mut(*entry_idx)
                    {
                        entry
                            .child_pieces
                            .entry(piece_name.clone())
                            .or_default()
                            .push(ent.id());
                    }
                    continue;
                }
                if let Some(&(interactable_id, show_when_closed, visible)) =
                    placement_visuals.get(&part.placement)
                {
                    let material = part
                        .material
                        .as_deref()
                        .and_then(|name| {
                            load_marks::timed(&mut own_materials, || {
                                library.named(&install, name, &mut materials, &mut images)
                            })
                        })
                        .unwrap_or_else(|| grey.clone());
                    let mut ent = commands.spawn((
                        Mesh3d(mesh_handle.clone()),
                        MeshMaterial3d(material),
                        transform,
                        if visible {
                            Visibility::Inherited
                        } else {
                            Visibility::Hidden
                        },
                        DynamicPlaceableVisual {
                            interactable_id,
                            show_when_closed,
                        },
                        viewer::uber::RoomLighting(room_ramp.clone()),
                    ));
                    if let Some(aabb) = *mesh_aabb {
                        ent.insert((aabb, bevy::camera::visibility::NoAutoAabb));
                    }
                    // Not one of the managed props: `occlude` moves it off
                    // the camera's layer while it is not drawn.
                    ent.insert((
                        detail,
                        PropRoom(room_lower.clone()),
                        bevy::camera::visibility::RenderLayers::layer(0),
                    ));
                    caster.mark(&mut ent);
                    if let Some((entry_idx, piece_name, _)) =
                        tracked_placeable_visuals.get(&part.placement)
                        && let Some(pp) = phased_placeables.as_deref_mut()
                        && let Some(entry) = pp.entries.get_mut(*entry_idx)
                    {
                        entry
                            .child_pieces
                            .entry(piece_name.clone())
                            .or_default()
                            .push(ent.id());
                    }
                    continue;
                }
                // A model that comes and goes with its placeable's state is
                // drawn on its own too, because a merged prop cannot be
                // hidden.
                if !manage_props || changing.is_some() {
                    let material = part
                        .material
                        .as_deref()
                        .and_then(|name| {
                            load_marks::timed(&mut own_materials, || {
                                library.named(&install, name, &mut materials, &mut images)
                            })
                        })
                        .unwrap_or_else(|| grey.clone());
                    let mut ent = commands.spawn((
                        Mesh3d(mesh_handle.clone()),
                        MeshMaterial3d(material),
                        transform,
                        viewer::uber::RoomLighting(room_ramp.clone()),
                    ));
                    if let Some(shows) = changing {
                        ent.insert(if shows {
                            Visibility::Inherited
                        } else {
                            Visibility::Hidden
                        });
                    }
                    if let Some(aabb) = *mesh_aabb {
                        ent.insert((aabb, bevy::camera::visibility::NoAutoAabb));
                    }
                    // Not one of the managed props: `occlude` moves it off
                    // the camera's layer while it is not drawn.
                    ent.insert((
                        detail,
                        PropRoom(room_lower.clone()),
                        bevy::camera::visibility::RenderLayers::layer(0),
                    ));
                    caster.mark(&mut ent);
                    if let Some((entry_idx, piece_name, _)) =
                        tracked_placeable_visuals.get(&part.placement)
                        && let Some(pp) = phased_placeables.as_deref_mut()
                        && let Some(entry) = pp.entries.get_mut(*entry_idx)
                    {
                        entry
                            .child_pieces
                            .entry(piece_name.clone())
                            .or_default()
                            .push(ent.id());
                    }
                    continue;
                }
                let prop_ramp = room_ramp.clone();
                // All levels of one placement and material go on one entity
                // when each has one mesh, with a box around all of them.
                let mut collapsed: Option<PropLod> = None;
                let mut effective_mesh_aabb = *mesh_aabb;
                let mut shown = part_idx;
                if built_part.several
                    && let Some(sibling_indices) = parts_by_placement.get(&part.placement)
                    && let Some((levels, union_aabb, finest)) = try_collapse_prop_lod(
                        part_idx,
                        part.material.as_deref(),
                        sibling_indices,
                        &mut consumed_lod_parts,
                        model_levels[model_index[&std::sync::Arc::as_ptr(&placement.model)]]
                            .reached(),
                        |sib_idx| {
                            let sib = &parts[sib_idx];
                            let sib_built = &hs[sib.index];
                            (
                                sib.material.as_deref(),
                                sib_built.span.map(|(level, _)| level),
                                sib_built.handle.clone(),
                                sib_built.aabb,
                            )
                        },
                    )
                {
                    let mut ends = [0.0; LEVELS];
                    for &sib_idx in sibling_indices {
                        if let Some((level, (_, end))) = hs[parts[sib_idx].index].span {
                            ends[level] = end * detail.radius;
                        }
                    }
                    detail.start = 0.0;
                    detail.last_level = true;
                    detail.end = ends.iter().copied().fold(0.0, f32::max);
                    collapsed = Some(PropLod {
                        levels,
                        ends,
                        active: hs[parts[finest].index].span.map_or(0, |(l, _)| l as u8),
                    });
                    effective_mesh_aabb = union_aabb;
                    shown = finest;
                }
                // The finest level's box and occluder stand for all of them.
                let part = &parts[shown];
                let mesh_handle = &hs[part.index].handle;

                // Merge non-occluder, single-LOD static props per 80m chunk + material.
                if part.occluder.is_none()
                    && !built_part.several
                    && diag_sq < LARGE_PROP_DIAG * LARGE_PROP_DIAG
                {
                    let key = MergeBatchKey {
                        chunk: prop_chunk_key(&part.bounds, PROP_CHUNK_SIZE),
                        room: room_lower.clone(),
                        material: part.material.clone(),
                        env_blend: placement.env_blend,
                        caster,
                        small_caster: diag_sq < SMALL_CASTER_DIAG * SMALL_CASTER_DIAG,
                        detail_bucket: detail_bucket(detail.end),
                        attr_mask: built_part.attr_mask,
                        light: prop_ramp.lighting.id(),
                    };
                    merge_batches.entry(key).or_default().push(MergeCandidate {
                        handle: mesh_handle.clone(),
                        aabb: *mesh_aabb,
                        transform,
                        bounds: part.bounds,
                        detail,
                        room_ramp: prop_ramp,
                    });
                    continue;
                }

                if use_prop_chunks && diag_sq < LANDMARK_PROP_DIAG * LANDMARK_PROP_DIAG {
                    let bp = PropBlueprint {
                        mesh: mesh_handle.clone(),
                        aabb: effective_mesh_aabb,
                        transform,
                        bounds: part.bounds,
                        occluder: part.occluder,
                        material_name: part.material.clone(),
                        caster,
                        caster_radius: None,
                        detail,
                        lod: collapsed,
                        room_ramp: prop_ramp,
                        room: room_lower.clone(),
                        env_blend: placement.env_blend,
                    };
                    if diag_sq < LARGE_PROP_DIAG * LARGE_PROP_DIAG {
                        let key = prop_chunk_key(&part.bounds, PROP_CHUNK_SIZE);
                        prop_chunks.entry(key).or_default().push(bp);
                    } else {
                        let key = prop_chunk_key(&part.bounds, LARGE_PROP_CHUNK_SIZE);
                        large_prop_chunks.entry(key).or_default().push(bp);
                    }
                    total_streamed_props += 1;
                    continue;
                }
                let material = if defer_materials {
                    grey.clone()
                } else {
                    part.material
                        .as_deref()
                        .and_then(|name| library.named(&install, name, &mut materials, &mut images))
                        .unwrap_or_else(|| grey.clone())
                };
                let mut spawned = commands.spawn((
                    Mesh3d(mesh_handle.clone()),
                    MeshMaterial3d(material),
                    transform,
                    Visibility::Hidden,
                    AreaProp {
                        bounds: part.bounds,
                        occluder: part.occluder,
                    },
                    PropRoom(room_lower.clone()),
                    bevy::camera::visibility::RenderLayers::layer(0),
                    viewer::uber::RoomLighting(prop_ramp),
                    detail,
                ));
                if let Some(lod) = collapsed {
                    spawned.insert(lod);
                }
                if let Some(aabb) = effective_mesh_aabb {
                    spawned.insert((aabb, bevy::camera::visibility::NoAutoAabb));
                }
                if let Some(layer) = placement.env_blend {
                    spawned.insert(viewer::uber::EnvBlendLayer(layer));
                }
                caster.mark(&mut spawned);
                if defer_materials && let Some(name) = &part.material {
                    spawned.insert((Reveal(name.clone()), viewer::uber::PendingReveal));
                }
            }
            if sky_blends {
                commands.insert_resource(area_blends);
            }
            commands.insert_resource(sky_lights.ramps);
            steps.mark("props sorted and spawned");
            steps.note("sky materials", sky_materials);
            steps.note("materials of single placeables made", own_materials);
            for (key, group) in merge_batches {
                const MAX_MERGED_MESH_REPEATS: usize = 3;
                let (to_merge, mut unmerged) =
                    partition_merge_candidates(group, MAX_MERGED_MESH_REPEATS, |c| c.handle.id());
                // A mesh made above stays readable in `Assets` until this
                // system ends, so the merge needs no copy of its own.
                if to_merge.len() >= 2 && to_merge.iter().all(|c| meshes.contains(&c.handle)) {
                    let mut min_b = [f32::INFINITY; 3];
                    let mut max_b = [f32::NEG_INFINITY; 3];
                    for c in &to_merge {
                        for k in 0..3 {
                            min_b[k] = min_b[k].min(c.bounds.min[k]);
                            max_b[k] = max_b[k].max(c.bounds.max[k]);
                        }
                    }
                    let batch_center = Vec3::new(
                        (min_b[0] + max_b[0]) * 0.5,
                        (min_b[1] + max_b[1]) * 0.5,
                        (min_b[2] + max_b[2]) * 0.5,
                    );
                    let inv_center = Mat4::from_translation(-batch_center);
                    let parts_ref: Vec<(&Mesh, Mat4)> = to_merge
                        .iter()
                        .filter_map(|c| {
                            meshes
                                .get(&c.handle)
                                .map(|m| (m, inv_center * c.transform.to_matrix()))
                        })
                        .collect();
                    let merged_meshes = viewer::model::merge_static_meshes(&parts_ref);
                    let room_ramp = to_merge[0].room_ramp.clone();
                    let detail = PropDetail::batch(batch_center, to_merge.iter().map(|c| c.detail));
                    let caster_radius = to_merge
                        .iter()
                        .map(|c| Vec3::from(c.bounds.half()).length())
                        .fold(0.0, f32::max);
                    let batch_transform = Transform::from_translation(batch_center);
                    for merged in merged_meshes {
                        let aabb = bevy::camera::primitives::MeshAabb::compute_aabb(&merged);
                        let bounds = aabb.map_or(to_merge[0].bounds, |a| {
                            let min = Vec3::from(a.min()) + batch_center;
                            let max = Vec3::from(a.max()) + batch_center;
                            Box3::new([min.x, min.y, min.z], [max.x, max.y, max.z])
                        });
                        let handle = meshes.add(merged);
                        if use_prop_chunks {
                            prop_chunks
                                .entry(key.chunk)
                                .or_default()
                                .push(PropBlueprint {
                                    mesh: handle,
                                    aabb,
                                    transform: batch_transform,
                                    bounds,
                                    occluder: None,
                                    material_name: key.material.clone(),
                                    caster: key.caster,
                                    caster_radius: Some(caster_radius),
                                    detail,
                                    lod: None,
                                    room_ramp: room_ramp.clone(),
                                    room: key.room.clone(),
                                    env_blend: key.env_blend,
                                });
                            total_streamed_props += 1;
                        } else {
                            let material = if defer_materials {
                                grey.clone()
                            } else {
                                key.material
                                    .as_deref()
                                    .and_then(|name| {
                                        library.named(&install, name, &mut materials, &mut images)
                                    })
                                    .unwrap_or_else(|| grey.clone())
                            };
                            let mut spawned = commands.spawn((
                                Mesh3d(handle),
                                MeshMaterial3d(material),
                                batch_transform,
                                Visibility::Hidden,
                                AreaProp {
                                    bounds,
                                    occluder: None,
                                },
                                PropRoom(key.room.clone()),
                                bevy::camera::visibility::RenderLayers::layer(0),
                                viewer::uber::RoomLighting(room_ramp.clone()),
                                detail,
                                viewer_lighting::shadow_casters::ShadowCasterRadius(caster_radius),
                            ));
                            if let Some(aabb) = aabb {
                                spawned.insert((aabb, bevy::camera::visibility::NoAutoAabb));
                            }
                            if let Some(layer) = key.env_blend {
                                spawned.insert(viewer::uber::EnvBlendLayer(layer));
                            }
                            key.caster.mark(&mut spawned);
                            if defer_materials && let Some(name) = &key.material {
                                spawned.insert((Reveal(name.clone()), viewer::uber::PendingReveal));
                            }
                        }
                    }
                } else {
                    unmerged.extend(to_merge);
                }
                for c in unmerged {
                    if use_prop_chunks {
                        prop_chunks
                            .entry(key.chunk)
                            .or_default()
                            .push(PropBlueprint {
                                mesh: c.handle,
                                aabb: c.aabb,
                                transform: c.transform,
                                bounds: c.bounds,
                                occluder: None,
                                material_name: key.material.clone(),
                                caster: key.caster,
                                caster_radius: None,
                                detail: c.detail,
                                lod: None,
                                room_ramp: c.room_ramp,
                                room: key.room.clone(),
                                env_blend: key.env_blend,
                            });
                        total_streamed_props += 1;
                    } else {
                        let material = if defer_materials {
                            grey.clone()
                        } else {
                            key.material
                                .as_deref()
                                .and_then(|name| {
                                    library.named(&install, name, &mut materials, &mut images)
                                })
                                .unwrap_or_else(|| grey.clone())
                        };
                        let mut spawned = commands.spawn((
                            Mesh3d(c.handle),
                            MeshMaterial3d(material),
                            c.transform,
                            Visibility::Hidden,
                            AreaProp {
                                bounds: c.bounds,
                                occluder: None,
                            },
                            PropRoom(key.room.clone()),
                            bevy::camera::visibility::RenderLayers::layer(0),
                            viewer::uber::RoomLighting(c.room_ramp),
                            c.detail,
                        ));
                        if let Some(aabb) = c.aabb {
                            spawned.insert((aabb, bevy::camera::visibility::NoAutoAabb));
                        }
                        if let Some(layer) = key.env_blend {
                            spawned.insert(viewer::uber::EnvBlendLayer(layer));
                        }
                        key.caster.mark(&mut spawned);
                        if defer_materials && let Some(name) = &key.material {
                            spawned.insert((Reveal(name.clone()), viewer::uber::PendingReveal));
                        }
                    }
                }
            }
            if use_prop_chunks && total_streamed_props > 0 {
                let (load_radius, large_load_radius) = prop_load_radii(draw_distance);
                commands.insert_resource(PropChunks {
                    regular: PropChunkTier {
                        cell_size: PROP_CHUNK_SIZE,
                        load_radius,
                        unload_radius: load_radius + 60.0,
                        chunks: prop_chunks,
                        loaded: Default::default(),
                    },
                    large: PropChunkTier {
                        cell_size: LARGE_PROP_CHUNK_SIZE,
                        load_radius: large_load_radius,
                        unload_radius: large_load_radius + 100.0,
                        chunks: large_prop_chunks,
                        loaded: Default::default(),
                    },
                    grey: grey.clone(),
                    defer_materials,
                    last_eye: None,
                    total_streamed_props,
                });
            } else {
                commands.remove_resource::<PropChunks>();
            }
            marks.mark("props placed");
            steps.mark("props merged and chunked");
            // The NPCs, the player's look, music and stages are made in the
            // next frame ([`show_area_people`]), so neither frame is as long
            // as the two together.
            let stages = prepared.as_mut().and_then(|g| g.stages.take());
            info!("{}", marks.line(&format!("show_area({id}) frame 1")));
            if let Some(line) = steps.slow_line(&format!("show_area({id}) frame 1")) {
                info!("{line}");
            }
            commands.insert_resource(AreaPeople(Some(Box::new(PeopleWork {
                id: id.clone(),
                install: install.clone(),
                catalog,
                spawner_list,
                arrival_at,
                walk,
                library,
                area_name: area.name.clone(),
                rooms: area.rooms.len(),
                placed_count: placed.len(),
                problems_count: problems.len(),
                total,
                solids,
                occlusion,
                draw_distance,
                prop_budget,
                decode_budget,
                stages,
                frame1_ms: show_started.elapsed().as_secs_f64() * 1000.0,
                perf: (models_ms, coll_ms, parts_ms, mesh_ms, n_models),
            }))));
        }
    }
    crate::uploads::stage_new(before, &mut meshes, &mut images, &mut staged);
}

/// The terrain, grass and water [`show_area`] leaves for the next frame.
#[derive(Resource)]
pub struct AreaGround(Option<Box<GroundWork>>);

pub struct GroundWork {
    id: String,
    install: std::sync::Arc<tor_vfs::Install>,
    terrain: crate::area_prefetch::TerrainTiles,
    pixels: Option<(TerrainMaterialPixels, Option<TerrainLayerPixels>)>,
    built: Option<Vec<BuiltTile>>,
}

/// The second frame of an area build: the terrain's tiles with their
/// materials, its grass, and the area's water.
#[allow(clippy::too_many_arguments)]
fn spawn_area_ground(
    ground: GroundWork,
    commands: &mut Commands,
    game: &mut Game,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    splats: &mut Assets<viewer::terrain_splat::TerrainSplatMaterial>,
    room_ramps: &viewer::uber::SwtorRoomRamps,
    global_ramp: &viewer::uber::SwtorRampTexture,
    parsed_area: Option<&ParsedAreaCache>,
) {
    let GroundWork {
        id,
        install,
        terrain,
        pixels,
        built,
    } = ground;
    let id = id.as_str();
    if let Ok((_, terrain_tiles, terrain_problems)) = terrain
        && !terrain_tiles.is_empty()
    {
        let terrain_started = std::time::Instant::now();
        // Decoded on the loading screen's worker when it got there.
        let (terrain_mat, terrain_hms, terrain_layers) = match pixels {
            Some((material, layers)) => {
                let (mat, hms) = finish_terrain_material(material, materials, images);
                (mat, hms, layers.map(|l| finish_terrain_layers(l, images)))
            }
            None => {
                let (mat, hms) = build_terrain_material(&install, id, materials, images);
                // The game's own painting: the area's palette, and
                // each tile's layers and weights (`terrain_splat`).
                (mat, hms, build_terrain_layers(&install, id, images))
            }
        };
        let splat_base = materials
            .get(&terrain_mat)
            .cloned()
            .map(|mut m| {
                m.base_color = Color::WHITE;
                m.base_color_texture = None;
                m.normal_map_texture = None;
                m.uv_transform = bevy::math::Affine2::IDENTITY;
                m
            })
            .unwrap_or_default();
        // Made on the loading screen's worker when it got there.
        let built_tiles = match built {
            Some(built) => built,
            None => {
                let workers = std::thread::available_parallelism()
                    .map(|p| p.get())
                    .unwrap_or(4);
                build_terrain_tiles(&terrain_tiles, workers)
            }
        };
        let mut terrain_tris = 0usize;
        let spawned_tiles = built_tiles.len();
        let mut painted = 0usize;
        for tile in built_tiles {
            let BuiltTile {
                index: ti,
                bounds,
                fine,
                triangles,
                reduced,
                paint,
            } = tile;
            terrain_tris += triangles;
            // Its box is set below, so the main world keeps no copy of
            // any LOD mesh once the renderer has them.
            let mut fine = fine;
            fine.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
            let fine = meshes.add(fine);
            let reduced = reduced
                .into_iter()
                .map(|(from, mut mesh)| {
                    mesh.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
                    (from, meshes.add(mesh))
                })
                .collect();
            let aabb = bevy::camera::primitives::Aabb::from_min_max(
                Vec3::from(bounds.min),
                Vec3::from(bounds.max),
            );
            let tile_ramp = room_ramps.for_room(&terrain_tiles[ti].room);
            let splat = terrain_layers.as_ref().and_then(|layers| {
                terrain_splat_material(
                    &terrain_tiles[ti],
                    layers,
                    paint,
                    images,
                    &splat_base,
                    tile_ramp.clone(),
                    global_ramp,
                )
            });
            let mut entity = commands.spawn(Mesh3d(fine.clone()));
            match splat {
                Some(m) => {
                    painted += 1;
                    entity.insert(MeshMaterial3d(splats.add(m)));
                }
                None => {
                    entity.insert((
                        MeshMaterial3d(terrain_mat.clone()),
                        terrain_hms.clone(),
                        viewer::uber::RoomLighting(tile_ramp),
                    ));
                }
            }
            entity.insert((
                Transform::IDENTITY,
                aabb,
                bevy::camera::visibility::NoAutoAabb,
                TerrainTile {
                    bounds,
                    fine,
                    reduced,
                    lod: 0,
                },
                // Terrain receives shadows from buildings and
                // characters but does not cast 2.4M triangles into
                // every directional shadow cascade.
                bevy::light::NotShadowCaster,
            ));
        }
        let grass_graphics = game.menu.gameplay.graphics;
        if let Some(parsed) = parsed_area.filter(|p| p.0.area_id == id)
            && let Some(line) = grass::setup(
                commands,
                &install,
                &parsed.0.area_bytes,
                &terrain_tiles,
                room_ramps.outdoor.clone(),
                images,
                |path, images| load_terrain_cutout_image(&install, path, images),
                &grass_graphics,
            )
        {
            println!("{line}");
            game.log.push(line);
        }
        let line = format!(
            "terrain: {spawned_tiles} tile(s) placed ({terrain_tris} triangles, {painted} painted with their own layers, {} problem(s)) in {:.1} ms",
            terrain_problems.len(),
            terrain_started.elapsed().as_secs_f64() * 1000.0
        );
        println!("{line}");
        game.log.push(line);
    }
    {
        let line = spawn_area_water(
            commands,
            &install,
            parsed_area.map(|p| &*p.0).filter(|p| p.area_id == id),
            id,
            room_ramps,
            meshes,
            materials,
            images,
        );
        if let Some(line) = line {
            println!("{line}");
            game.log.push(line);
        }
    }
}

/// What [`show_area`] hands to [`show_area_people`] for the next frame;
/// `None` when it placed nothing and only the loading screen is to end.
#[derive(Resource)]
pub struct AreaPeople(pub Option<Box<PeopleWork>>);

/// The area build's state between its two frames.
pub struct PeopleWork {
    id: String,
    install: std::sync::Arc<tor_vfs::Install>,
    catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    spawner_list: Result<Vec<viewer::model::Spawner>, String>,
    arrival_at: Option<Vec3>,
    walk: Walk,
    library: viewer::materials::Library,
    area_name: String,
    rooms: usize,
    placed_count: usize,
    problems_count: usize,
    total: usize,
    solids: usize,
    occlusion: bool,
    draw_distance: f32,
    prop_budget: usize,
    decode_budget: usize,
    stages: Option<Result<Vec<swtor_story::cutscene::PlacedStage>, String>>,
    /// How long the first frame took.
    frame1_ms: f64,
    perf: (f64, f64, f64, f64, usize),
}

/// The second frame of an area build: the spawners and NPCs, the player's
/// look, music and stages. Then the build is done, and the loading screen
/// lifts once the renderer has drawn the area ([`reveal_area`]).
#[allow(clippy::too_many_arguments)]
pub fn show_area_people(
    mut commands: Commands,
    mut people: ResMut<AreaPeople>,
    mut game: ResMut<Game>,
    animation: Option<Res<AnimationSet>>,
    mut music: ResMut<MusicPlayer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    (spawner_walk, mut look_prefetch, area_patrols): (
        Option<Res<SpawnerWalk>>,
        Option<ResMut<LookPrefetch>>,
        Option<Res<AreaNpcPatrols>>,
    ),
    mut staged: ResMut<crate::uploads::StagedUploads>,
    drawn: Res<viewer::drawn::DrawnFrames>,
    (ground, mut splats, parsed_area, room_ramps, global_ramp): (
        Option<ResMut<AreaGround>>,
        ResMut<Assets<viewer::terrain_splat::TerrainSplatMaterial>>,
        Option<Res<ParsedAreaCache>>,
        Res<viewer::uber::SwtorRoomRamps>,
        Res<viewer::uber::SwtorRampTexture>,
    ),
    (mut phase_state, mut quest_index, area_play): (
        Option<ResMut<openhero_state::phases::PhaseState>>,
        Option<ResMut<openhero_state::QuestIndex>>,
        Option<Res<AreaPlay>>,
    ),
) {
    // The terrain first, in a frame of its own; the people next frame.
    if let Some(mut ground) = ground {
        commands.remove_resource::<AreaGround>();
        let Some(work) = ground.0.take() else {
            return;
        };
        let started = std::time::Instant::now();
        let before = crate::uploads::Snapshot::take(&meshes, &images);
        let id = work.id.clone();
        spawn_area_ground(
            *work,
            &mut commands,
            &mut game,
            &mut meshes,
            &mut materials,
            &mut images,
            &mut splats,
            &room_ramps,
            &global_ramp,
            parsed_area.as_deref(),
        );
        crate::uploads::stage_new(before, &mut meshes, &mut images, &mut staged);
        info!(
            "perf: show_area({id}) frame 2 (terrain, grass, water) took {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        return;
    }
    let work = people.0.take();
    commands.remove_resource::<AreaPeople>();
    commands.remove_resource::<PendingAreaBuild>();
    commands.insert_resource(RevealArea {
        drawn: drawn.count(),
        since: std::time::Instant::now(),
    });
    let Some(work) = work else {
        return;
    };
    let before = crate::uploads::Snapshot::take(&meshes, &images);
    let PeopleWork {
        id,
        install,
        catalog,
        spawner_list,
        arrival_at,
        mut walk,
        mut library,
        area_name,
        rooms,
        placed_count,
        problems_count,
        total,
        solids,
        occlusion,
        draw_distance,
        prop_budget,
        decode_budget,
        stages,
        frame1_ms,
        perf: (models_ms, coll_ms, parts_ms, mesh_ms, n_models),
    } = *work;
    let show_started = std::time::Instant::now();
    let mut marks = Marks::new();
    // The practice foes wait away from the arrival point, so the
    // player walks to the fight: around the spawner
    // `OPENHERO_FOE_ANCHOR` names (part of its name), by default the
    // Jedi ship's cargo hold, where Treek stands. Without one they
    // stand near the arrival point.
    if let Some(arrival) = arrival_at {
        let wanted = std::env::var("OPENHERO_FOE_ANCHOR").unwrap_or_else(|_| "treek".into());
        let anchor = spawner_list.as_ref().ok().and_then(|list| {
            list.iter()
                .find(|s| {
                    s.name
                        .to_ascii_lowercase()
                        .contains(&wanted.to_ascii_lowercase())
                })
                .map(|s| (s.name.clone(), Vec3::from(s.position)))
        });
        let middle = spawner_list
            .as_ref()
            .ok()
            .and_then(|list| swtor_world::areas::warzone_middle(list));
        // `OPENHERO_FOES_AT_START=1` puts them by the player instead,
        // for a quick test.
        let middle = middle.filter(|_| std::env::var("OPENHERO_FOES_AT_START").is_err());
        let (label, centre) = match (&anchor, middle) {
            (Some((name, at)), _) => (format!("around spawner {name}"), *at),
            (None, Some(at)) => ("in the middle of the warzone".to_string(), Vec3::from(at)),
            (None, None) => ("near the arrival point".to_string(), arrival),
        };
        // The area starts free of enemies; the options screen's
        // spawner places them. `OPENHERO_PRACTICE_FOES=1` (or
        // `OPENHERO_FOES_AT_START=1`) brings back the old practice
        // foes for a quick test.
        let practice = openhero_state::practice_foes_in_areas();
        let placed = if !practice || std::env::var("OPENHERO_FOES").is_ok_and(|v| v == "0") {
            game.world.units.retain(|u| !u.hostile);
            vec![]
        } else {
            place_foes(&mut game, &mut walk, centre)
        };
        let line = format!(
            "area {}: {} practice foe(s) placed {label}",
            area_name,
            placed.len()
        );
        println!("{line}");
        game.log.push(line);
    }
    match spawner_list {
        Ok(spawners) => {
            let mut linked = 0;
            let mut creatures = 0;
            let mut placeables = 0;
            let mut npcs = vec![];
            // The worker's walk, when it was of this area and list.
            let walked = spawner_walk
                .as_deref()
                .filter(|w| w.area_id == id && w.conversations.len() == spawners.len());
            // Read here when the worker's walk is not of this area.
            let screen_names = match walked {
                Some(w) if w.screen_names.len() == spawners.len() => w.screen_names.clone(),
                _ => crate::area_prefetch::screen_names(&catalog, &install, &spawners),
            };
            // Before any body stands: the groups that do not start by themselves.
            if let Some(states) = phase_state.as_deref_mut() {
                let mut waiting: Vec<dormant::WaitingGroup> = match (walked, parsed_area.as_deref())
                {
                    (Some(walk), _) => walk.dormant.clone(),
                    (None, Some(parsed)) if parsed.0.area_id == id => {
                        dormant::dormant_spawners(&parsed.0, &catalog, &install, &spawners)
                    }
                    _ => Default::default(),
                };
                // What scripts did is not saved. A group that the player is
                // on a mission to defeat or to meet may have been brought
                // before the game was saved, so it does not wait again. One that
                // a mission needs and no script here brings never waits.
                if !waiting.is_empty()
                    && let Some(missions) = quest_index.as_deref_mut().and_then(|q| q.for_area(&id))
                {
                    let log = &game.world.quests;
                    waiting.retain(|group| {
                        !missions.current_kill_target(log, &group.record)
                            && !missions.current_use_target(log, &group.record)
                            && !group.is_needed(|name| missions.asks_for(name))
                    });
                }
                let waiting: std::collections::HashSet<String> =
                    waiting.into_iter().map(|group| group.record).collect();
                if !waiting.is_empty() {
                    let mut named: Vec<&str> = waiting.iter().map(String::as_str).collect();
                    named.sort_unstable();
                    info!("phasing: not there from the start: {}", named.join(", "));
                }
                states.set_dormant(waiting);
            }
            for (at, spawner) in spawners.iter().enumerate() {
                let conversation = match walked {
                    Some(w) => w.conversations[at].clone(),
                    None => catalog
                        .conversation_spec_for_spawner(&install, spawner)
                        .ok(),
                };
                let (vendor_packages, vendor_repair) = match walked {
                    Some(w)
                        if w.vendor_packages.len() == spawners.len()
                            && w.vendor_repair.len() == spawners.len() =>
                    {
                        (w.vendor_packages[at].clone(), w.vendor_repair[at])
                    }
                    _ => crate::area_prefetch::spawner_vendor_info(&catalog, &install, spawner),
                };
                linked += usize::from(conversation.is_some());
                if spawner.kind == viewer::model::SpawnerKind::Creature {
                    creatures += 1;
                } else if conversation.is_some() || !vendor_packages.is_empty() {
                    placeables += 1;
                }
                if spawner.kind == viewer::model::SpawnerKind::Creature
                    || conversation.is_some()
                    || !vendor_packages.is_empty()
                {
                    let placeable = spawner.kind == viewer::model::SpawnerKind::Placeable;
                    if placeable && conversation.is_some() {
                        spawn_placeable_marker(&mut commands, &mut meshes, &mut materials, spawner);
                    }
                    npcs.push(Npc {
                        name: spawner.name.clone(),
                        record: spawner.fqn.clone(),
                        position: viewer::from_bevy(Vec3::from(spawner.position))
                            .map(|x| x.round() as i32),
                        conversation,
                        screen_name: screen_names[at].clone(),
                        phased_out: false,
                        vendor_packages,
                        vendor_repair,
                        encounter: spawner.encounter_instance,
                        stands: None,
                    });
                }
            }
            game.npcs = npcs;
            game.picked_npc = None;
            marks.mark("spawner list");
            let animation = animation
                .as_ref()
                .map(|set| std::sync::Arc::new((**set).clone()));
            let mut heads = 0;
            let head_index = viewer::appearance::head_index(&install);
            if let Err(e) = &head_index {
                game.log.push(format!("appearance: head index: {e}"));
            }
            // The same walk `tor coverage` reports: every creature
            // spawner tried once, and the ones that reach no head
            // named rather than quietly left as a stand-in.
            marks.mark("spawner walk");
            // Resolved on the worker during the loading screen when
            // its walk was of this area; read here otherwise.
            let read_here;
            let resolved: &viewer::appearance::Heads = match walked {
                Some(w) => &w.heads,
                None => {
                    read_here = viewer::appearance::creature_heads(
                        &install,
                        &catalog,
                        head_index.as_ref().ok(),
                        &spawners,
                    );
                    &read_here
                }
            };
            marks.mark("creature heads");
            for problem in &resolved.unresolved {
                game.log.push(format!("appearance {problem}"));
            }
            if !resolved.unresolved.is_empty() {
                game.log.push(format!(
                    "spawners with no head: {}",
                    viewer::appearance::listed(&resolved.unresolved)
                ));
            }
            let by_name: std::collections::HashMap<&str, &viewer::appearance::Head> = resolved
                .resolved
                .iter()
                .map(|(name, head)| (name.as_str(), head))
                .collect();
            let mut sets: std::collections::HashMap<String, Option<std::sync::Arc<AnimationSet>>> =
                std::collections::HashMap::new();
            let mut dressed = 0;
            let mut clip_names: Option<String> = None;
            let mut placed_looks: Vec<(String, Vec3, String)> = Vec::new();
            let mut aliases: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            // The NPCs' looks decode into a budget of their own, the
            // same size as the props' one. Sharing the props' left
            // the looks shrunk to a texel or two, drawn flat.
            let mut look_library =
                viewer::materials::Library::with_budget(viewer::materials::TEXEL_BUDGET);
            let player_prefetch = look_prefetch
                .as_deref_mut()
                .filter(|p| p.area_id == id)
                .and_then(|p| p.player.take());
            let test_library = dress_env_player(
                &mut commands,
                &mut game,
                &install,
                &catalog,
                &mut sets,
                &mut clip_names,
                &mut meshes,
                &mut materials,
                &mut images,
                player_prefetch,
            );
            marks.mark("player look");
            // The practice foes the area placed wear hostile looks:
            // melee foes a melee record, ranged foes a ranged one.
            let foe_ids: Vec<EntityId> = walk.foes.keys().copied().collect();
            let (mut melee_at, mut ranged_at) = (0, 0);
            for id in foe_ids {
                let ranged = game
                    .world
                    .unit(id)
                    .and_then(|u| u.brain.as_ref())
                    .is_some_and(|b| b.reach > 1_000);
                // The record the armory gave the foe, so it wears
                // the look of the character whose abilities it uses.
                let armed = game.foe_records.get(&id).cloned();
                let record: &str = match &armed {
                    Some(record) => record,
                    None if ranged => {
                        ranged_at += 1;
                        FOE_LOOKS_RANGED[(ranged_at - 1) % FOE_LOOKS_RANGED.len()]
                    }
                    None => {
                        melee_at += 1;
                        FOE_LOOKS_MELEE[(melee_at - 1) % FOE_LOOKS_MELEE.len()]
                    }
                };
                let dressed = match viewer::appearance::appearance_for_record_seeded(
                    &install,
                    &catalog,
                    record,
                    u64::from(id.0),
                ) {
                    Ok(appearance) => dress_unit(
                        &mut commands,
                        &mut game,
                        &install,
                        &catalog,
                        &mut sets,
                        &mut clip_names,
                        &mut look_library,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        record,
                        &appearance,
                        id,
                    ),
                    Err(e) => {
                        let line = format!("foe #{}: {record}: {e}", id.0);
                        println!("{line}");
                        game.log.push(line);
                        None
                    }
                };
                if dressed.is_some() {
                    game.foe_names.insert(id, foe_label(record));
                } else {
                    let line = format!("foe #{}: {record} could not be dressed", id.0);
                    println!("{line}");
                    game.log.push(line);
                }
            }
            marks.mark("foe looks");
            // On large hubs and planets with many creature spawners,
            // dress only the NPCs near the arrival point up front and
            // stream the rest as the player walks toward them.
            let stream_radius = npc_stream_radius();
            let creature_spawners: Vec<&viewer::model::Spawner> = spawners
                .iter()
                .filter(|s| s.kind == viewer::model::SpawnerKind::Creature)
                .collect();
            let use_streaming =
                stream_radius > 0.0 && arrival_at.is_some() && !creature_spawners.is_empty();
            // The NPCs by the arrival point are dressed here, behind
            // the loading screen, with their materials decoded in
            // parallel first. `OPENHERO_NPC_STREAM_ALL=1` leaves them
            // all to the streamer instead: the loading frame is
            // shorter, but the streamer decodes one NPC's materials
            // at a time on the main thread, and the first seconds of
            // play stall for it (2.3 s, 4.3 s, 1.3 s frames on
            // Tython), so it is off by default.
            let upfront = !std::env::var("OPENHERO_NPC_STREAM_ALL").is_ok_and(|v| v == "1")
                || creature_spawners.len() <= NPC_STREAM_THRESHOLD;
            let stream_r2 = if upfront {
                stream_radius * stream_radius
            } else {
                -1.0
            };
            let mut immediate_spawners: Vec<&viewer::model::Spawner> = Vec::new();
            let mut deferred_spawners: Vec<viewer::model::Spawner> = Vec::new();
            for spawner in creature_spawners {
                let near = !use_streaming
                    || upfront
                        && arrival_at.is_none_or(|origin| {
                            Vec3::from(spawner.position).distance_squared(origin) <= stream_r2
                        });
                if near {
                    immediate_spawners.push(spawner);
                } else {
                    deferred_spawners.push(spawner.clone());
                }
            }
            let mut area_looks: std::collections::HashMap<String, viewer_bodies::AreaLook> =
                std::collections::HashMap::new();
            // The worker's looks and decoded materials, when it read
            // this area: only the looks it did not read are read here.
            let mut ahead = look_prefetch
                .as_deref_mut()
                .filter(|p| p.area_id == id)
                .map(|p| {
                    (
                        std::mem::take(&mut p.looks),
                        std::mem::take(&mut p.libraries),
                        p.jobs,
                        std::mem::take(&mut p.skins),
                        std::mem::take(&mut p.images),
                        std::mem::take(&mut p.prepared),
                    )
                });
            if let Some(p) = look_prefetch.as_deref_mut().filter(|p| p.area_id == id) {
                look_library.absorb_gpu_images(std::mem::take(&mut p.gpu_images));
            }
            let mut prefetched = 0;
            let mut read_here = Vec::new();
            let mut area_prepared: std::collections::HashMap<
                String,
                viewer_bodies::PreparedNpcGeometry,
            > = ahead
                .as_mut()
                .map(|(_, _, _, _, _, prepared)| std::mem::take(prepared))
                .unwrap_or_default();
            if let Some((_, libraries, _, skins, images, _)) = ahead.as_mut() {
                let made: Vec<_> = libraries
                    .drain(..)
                    .map(|(made, count)| {
                        prefetched += count;
                        made
                    })
                    .collect();
                look_library.absorb_with_images(made, std::mem::take(images));
                look_library.add_prepared(std::mem::take(skins));
            }
            for spawner in &immediate_spawners {
                let key = spawner_look_key(spawner);
                let early = ahead.as_mut().and_then(|(looks, ..)| looks.remove(&key));
                let answer = match early {
                    Some(answer) => answer,
                    None => {
                        read_here.push(key.clone());
                        viewer_bodies::read_area_look(&install, &catalog, spawner)
                    }
                };
                match answer {
                    Ok(look) => {
                        area_looks.insert(key, look);
                    }
                    Err(e) => game.log.push(format!("look {}: {e}", spawner.name)),
                }
            }
            let unread: Vec<_> = area_looks
                .iter()
                .filter(|(name, _)| ahead.is_none() || read_here.contains(name))
                .map(|(_, look)| look)
                .collect();
            let jobs: usize = unread.iter().map(|look| look.material_jobs().len()).sum();
            prefetched +=
                viewer_bodies::prefetch_look_materials(&install, &unread, &mut look_library);
            marks.mark("look materials");
            let line = format!(
                "looks: {} read ({} deferred for streaming), {prefetched} materials of {} decoded ahead of the dressing",
                area_looks.len(),
                deferred_spawners.len(),
                jobs
            );
            println!("{line}");
            game.log.push(line);
            let looks = !std::env::var("OPENHERO_NPC_LOOKS").is_ok_and(|v| v == "0");
            let mut mesh_cache = viewer_bodies::OutfitMeshCache::default();
            let mut empty_spawners = 0;
            let mut pending_area_enemies: Vec<(Entity, viewer::model::Spawner)> = Vec::new();
            let empty_patrols: [swtor_story::patrols::NpcPatrolRoute; 0] = [];
            let area_patrols_now: &[swtor_story::patrols::NpcPatrolRoute] =
                area_patrols.as_deref().map_or(&empty_patrols, |ap| &ap.0);
            // Past the arrival's dressing budget, the NPCs whose looks are
            // read go to the streamer, which dresses one a frame before any
            // other; the loading screen waits for them ([`reveal_area`]).
            let dress_started = std::time::Instant::now();
            let dress_budget = arrival_dress_budget();
            let mut leftover: Vec<viewer::model::Spawner> = Vec::new();
            let missions_ref = quest_index.as_deref_mut().and_then(|q| q.loaded());
            let pctx = build_player_phase_context(
                &game,
                area_play.as_deref().map_or("", |a| a.id.as_str()),
                missions_ref,
                Some(&install),
                Some(&catalog),
                phase_state.as_deref(),
            );
            let quest_step_refs = pctx.quest_step_refs();
            for spawner in &immediate_spawners {
                let key = spawner_look_key(spawner);
                if looks
                    && use_streaming
                    && dress_started.elapsed() >= dress_budget
                    && area_looks.contains_key(&key)
                {
                    leftover.push((*spawner).clone());
                    continue;
                }
                // A humanoid whose head resolves wears its whole
                // look, skinned to its own body type and playing its
                // idle. Anything that cannot be dressed falls back to
                // the stand-in below.
                if looks {
                    let look = area_looks.get(&key);
                    let prep = area_prepared
                        .remove(&key)
                        .filter(|p| look.is_some_and(|l| p.body_type == l.outfit.body_type));
                    let allow_dedup = spawner_allows_look_dedup(spawner, &game, missions_ref);
                    let outcome = if let (Some(look), Some(prep)) = (look, prep) {
                        viewer_bodies::dress_area_npc_prepared(
                            &mut commands,
                            &mut game,
                            &install,
                            spawner,
                            look,
                            prep,
                            &mut sets,
                            &mut placed_looks,
                            &mut aliases,
                            &mut look_library,
                            &mut mesh_cache,
                            &mut meshes,
                            &mut materials,
                            &mut images,
                            allow_dedup,
                        )
                    } else {
                        viewer_bodies::dress_area_npc_cached(
                            &mut commands,
                            &mut game,
                            &install,
                            &catalog,
                            spawner,
                            look,
                            &mut sets,
                            &mut clip_names,
                            &mut placed_looks,
                            &mut aliases,
                            &mut look_library,
                            &mut mesh_cache,
                            &mut meshes,
                            &mut materials,
                            &mut images,
                            allow_dedup,
                        )
                    };
                    match outcome {
                        viewer_bodies::DressAreaOutcome::Spawned(entity) => {
                            dressed += 1;
                            heads += 1;
                            commands
                                .entity(entity)
                                .insert(move_points::NpcPlace::of(spawner));
                            let area_id = area_play.as_deref().map_or("", |a| a.id.as_str());
                            if !eval_spawner_visibility_at_spawn(
                                &install,
                                &catalog,
                                spawner,
                                area_id,
                                &game,
                                phase_state.as_deref(),
                                missions_ref,
                                &pctx,
                                &quest_step_refs,
                            ) {
                                hide_at_spawn(&mut commands, entity, spawner, (&install, &catalog));
                                phase_out_npcs(&mut game, spawner, phase_state.as_deref());
                            }
                            attach_npc_patrol(
                                &mut commands,
                                entity,
                                spawner,
                                area_patrols_now,
                                (&install, &catalog),
                            );
                            attach_placed_idle(
                                &mut commands,
                                entity,
                                spawner,
                                (&install, &catalog),
                            );
                            pending_area_enemies.push((entity, (*spawner).clone()));
                            continue;
                        }
                        viewer_bodies::DressAreaOutcome::Deduplicated => {
                            dressed += 1;
                            heads += 1;
                            continue;
                        }
                        viewer_bodies::DressAreaOutcome::Failed => {}
                    }
                }
                // A marker spawner that spawns nothing has no body
                // in the game, so it gets no stand-in either.
                if catalog.spawns_nothing(&install, spawner) {
                    empty_spawners += 1;
                    continue;
                }
                game.log.push(format!(
                    "stand-in body: {} ({}) could not be dressed",
                    spawner.name, spawner.fqn
                ));
                let head = by_name
                    .get(spawner.name.as_str())
                    .copied()
                    .and_then(|head| {
                        match head_assets(
                            &install,
                            head,
                            &mut library,
                            &mut meshes,
                            &mut materials,
                            &mut images,
                        ) {
                            Ok(assets) => {
                                let material = head
                                    .material
                                    .as_deref()
                                    .map(file_name)
                                    .unwrap_or("no material");
                                game.log.push(format!(
                                    "appearance {}: {} head {} ({material})",
                                    spawner.name,
                                    head.body_type,
                                    file_name(&head.mesh)
                                ));
                                heads += 1;
                                Some(assets)
                            }
                            Err(e) => {
                                game.log.push(format!("appearance {}: {e}", spawner.name));
                                None
                            }
                        }
                    });
                let head_body_type = by_name
                    .get(spawner.name.as_str())
                    .map(|h| h.body_type.as_str());
                let npc_anim = match head_body_type {
                    Some(bt)
                        if bt.starts_with("bm")
                            && animation
                                .as_deref()
                                .is_some_and(|a| !a.folder.starts_with("bm")) =>
                    {
                        None
                    }
                    Some(bt)
                        if bt.starts_with("bf")
                            && animation
                                .as_deref()
                                .is_some_and(|a| !a.folder.starts_with("bf")) =>
                    {
                        None
                    }
                    _ => animation.clone(),
                };
                let entity = spawn_area_npc(
                    &mut commands,
                    &mut meshes,
                    &mut materials,
                    npc_anim,
                    spawner,
                    head,
                );
                attach_npc_patrol(
                    &mut commands,
                    entity,
                    spawner,
                    area_patrols_now,
                    (&install, &catalog),
                );
                pending_area_enemies.push((entity, (*spawner).clone()));
            }
            commands.insert_resource(openhero_state::PendingAreaEnemies {
                queue: pending_area_enemies,
                ..Default::default()
            });
            marks.mark("npc looks");
            game.log.push(format!(
                "appearance: {heads} creature heads from the install, {dressed} of them wearing their whole look"
            ));
            println!(
                "appearance: {} NPCs wear their whole look, skinned and playing their idle; {} more spawners placed one of them again",
                dressed - aliases.len(),
                aliases.len()
            );
            println!(
                "appearance: {empty_spawners} marker spawner(s) spawn nothing and are not drawn"
            );
            commands.insert_resource(SpeakerAliases(aliases));
            let mut upscale_pairs = look_library.upscale_pairs.clone();
            upscale_pairs.extend(test_library.upscale_pairs.iter().cloned());
            commands.insert_resource(CharacterUpscalePairs(upscale_pairs));
            if !leftover.is_empty() {
                info!(
                    "arrival: {} NPC(s) dressed in the build, {} left to the streamer behind the loading screen",
                    dressed,
                    leftover.len()
                );
            }
            if !deferred_spawners.is_empty() || !leftover.is_empty() {
                let arrival: std::collections::HashSet<String> =
                    leftover.iter().map(|s| s.name.clone()).collect();
                let read = leftover
                    .iter()
                    .filter_map(|s| {
                        let key = spawner_look_key(s);
                        area_looks.remove(&key).map(|look| (key, Ok(look)))
                    })
                    .collect();
                let prepared = leftover
                    .iter()
                    .filter_map(|s| {
                        let key = spawner_look_key(s);
                        area_prepared.remove(&key).map(|geo| (key, Some(geo)))
                    })
                    .collect();
                let mut pending = leftover;
                pending.extend(deferred_spawners);
                commands.insert_resource(PendingAreaNpcs {
                    install: install.clone(),
                    catalog: catalog.clone(),
                    pending,
                    stream_radius,
                    looks_enabled: looks,
                    sets: sets.clone(),
                    shared_clip_names: clip_names.clone().map(std::sync::Arc::new),
                    clip_names: clip_names.clone(),
                    placed_looks,
                    look_library,
                    mesh_cache,
                    reading: Default::default(),
                    read,
                    prepared,
                    first: arrival.clone(),
                    arrival,
                });
            }
            if music_enabled() {
                // Read on the spawner walk's worker when it read this area.
                let prefetched = spawner_walk
                    .as_deref()
                    .filter(|w| w.area_id == id)
                    .and_then(|w| w.music.lock().ok()?.take())
                    .filter(|m| m.area_name == area_name);
                let (bank, zone) = match prefetched {
                    Some(m) => (m.bank, m.zone),
                    None => {
                        let bank = swtor_world::music::MusicBank::load(&install);
                        let zone = bank.as_ref().ok().and_then(|bank| {
                            swtor_world::music::zone_music_for_area(
                                &install, &catalog, &area_name, bank,
                            )
                        });
                        (bank, zone)
                    }
                };
                match bank {
                    Ok(bank) => {
                        if let Some(zone) = zone {
                            let msg = format!(
                                "music: {} ({}, {} track(s))",
                                zone.label,
                                zone.event,
                                zone.tracks.len()
                            );
                            println!("{msg}");
                            game.log.push(msg);
                            music.zone_label = Some(zone.label);
                            music.zone_return_ms = zone.return_delay_ms;
                            music.zone_tracks = zone.tracks;
                            music.zone_index = 0;
                            music.resume_zone = true;
                        }
                        music.bank = Some(bank);
                    }
                    Err(e) => {
                        game.log.push(format!("music: {e}"));
                    }
                }
            }
            commands.insert_resource(TestBodyBuilder {
                catalog,
                sets,
                clip_names,
                library: test_library,
            });
            game.log.push(format!(
                "area {}: {creatures} creature spawners placed, {placeables} conversational placeables, {linked} linked to conversations",
                area_name
            ));
        }
        Err(e) => game.log.push(format!("area {id}: spawners: {e}")),
    }
    if occlusion {
        game.log.push(format!(
            "materials: props decode as they come into view (props at {} px, heads at {} px); tor materials {id} prices the whole area",
            viewer::materials::PROP_MAX_SIDE,
            viewer::materials::HEAD_MAX_SIDE
        ));
        game.log.push(format!(
            "occlusion: on; {solids} of {total} placed parts are solid enough to hide what stands behind them"
        ));
    } else {
        game.log.push(library.report());
        game.log.push(
            "occlusion by boxes: off (OPENHERO_OCCLUSION=boxes turns it on); every placed prop is decoded up front"
                .into(),
        );
    }
    game.log.push(format!(
        "area {}: {} rooms, {} models placed ({total} parts); {} not drawn",
        area_name, rooms, placed_count, problems_count
    ));
    game.log.push(format!(
        "area {}: walking on {} triangles, with a capsule",
        area_name,
        walk.collision.len()
    ));
    marks.mark("props and music");
    let stages = stages.unwrap_or_else(|| swtor_story::cutscene::area_stages(&install, &id));
    match stages {
        Ok(stages) => {
            let msg = format!(
                "area {}: {} placed cutscene stage(s)",
                area_name,
                stages.len()
            );
            println!("{msg}");
            game.log.push(msg);
            commands.insert_resource(AreaStages(stages));
        }
        Err(e) => game.log.push(format!("area {id}: stages: {e}")),
    }
    marks.mark("stages");
    info!("{}", marks.line(&format!("show_area({id}) frame 3")));
    info!(
        "perf: show_area({id}) total {:.1} ms over frames 1 and 3 (models {:.1} ms, collision {:.1} ms, parts {:.1} ms, meshes+tangents {:.1} ms, {} unique models, {} parts)",
        frame1_ms + show_started.elapsed().as_secs_f64() * 1000.0,
        models_ms,
        coll_ms,
        parts_ms,
        mesh_ms,
        n_models,
        total
    );
    commands.insert_resource(walk);
    let mut vram_tracker = crate::uploads::TextureVramTracker::from_env();
    vram_tracker.record_base(library.resident_image_bytes(&images));
    commands.insert_resource(vram_tracker);
    commands.insert_resource(crate::uploads::MipStreamState::default());
    commands.insert_resource(AreaMaterials {
        install,
        library,
        reported: 0,
        enabled: occlusion,
        draw_distance,
        prop_budget,
        decode_budget,
        counts: (0, 0, 0),
        cost: viewer::PassCost::default(),
        last_report: std::time::Instant::now(),
        decoding: Default::default(),
        decoded: Default::default(),
    });
    crate::uploads::stage_new(before, &mut meshes, &mut images, &mut staged);
}

/// `OPENHERO_SYNC_MATERIALS=1`: decode a prop's materials in the frame
/// that first sees it, as before the workers did it.
pub fn sync_materials() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("OPENHERO_SYNC_MATERIALS").is_ok_and(|v| v == "1"))
}

/// Hides the props the frame cannot see, and decodes the ones it can.
///
/// Bevy culls what is off screen and draws everything else, so without this
/// the far side of every bulkhead and every room not yet walked into draws
/// its props and decoded their textures. Here the frame's solid props are
/// rastered into a small depth grid, and a prop the grid covers whole is set
/// `Hidden`; a prop that comes into view for the first time has its material
/// read and decoded then, never earlier.
///
/// The grid is rebuilt every frame because it pictures one view: testing
/// next frame's props against last frame's grid would hide what that view
/// could not have covered. The first sight of a prop reads and decodes its
/// maps then, which is a hitch the other way round pays for every room in
/// the area whether the player walks into it or not.
/// Streams one spatial chunk tier into and out of the ECS around `eye`.
/// Returns `true` if more chunks remain to be streamed on subsequent frames.
/// Queued prop material upgrades, deferred reveals, and status log lines
/// produced by [`stream_prop_chunks`] and [`occlude`], drained by
/// [`drain_pending_prop_materials`] only when non-empty so steady-state
/// `Stage::World` frames never acquire `ResMut<Assets<StandardMaterial>>`,
/// `ResMut<Assets<Image>>`, or `ResMut<Game>`.
pub struct DecodedPropWithTail {
    pub made: viewer::materials::DecodedPropMaterial,
    pub tail: Option<crate::uploads::StreamedTail>,
    /// The tails of the maps the world shaders sample past the diffuse.
    pub surface_tails: Vec<(SurfaceMap, crate::uploads::StreamedTail)>,
}

/// A map past the diffuse that streams by the size of its prop on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceMap {
    Gloss,
    Detail,
}

impl SurfaceMap {
    /// The name the tail of this map waits under in
    /// [`crate::uploads::MipStreamState::tails`] for the first prop that
    /// wears `material`.
    fn tail_name(self, material: &str) -> String {
        format!("{material}#{self:?}")
    }
}

/// Puts a low-mip tail in place of one of the worker's images, and answers
/// with what is needed to load the full one later.
fn cut_tail(
    gpu_images: &mut [((usize, bool), Image)],
    path: &str,
    gpu: &std::sync::Arc<fmt_swtor::dds::GpuTexture>,
    wanted_linear: Option<bool>,
) -> Option<crate::uploads::StreamedTail> {
    let gpu_key = viewer::materials::gpu_tex_key(gpu);
    for ((key, linear), img) in gpu_images {
        if *key == gpu_key
            && wanted_linear.is_none_or(|wanted| wanted == *linear)
            && let Some(tail) =
                crate::uploads::slice_in_memory_mip_tail(img, fmt_swtor::dds::BASE_MIP_MAX_SIDE)
        {
            let size = img.texture_descriptor.size;
            let full_bytes = crate::uploads::image_bytes(img);
            *img = tail.clone();
            return Some(crate::uploads::StreamedTail {
                path: path.to_string(),
                linear: *linear,
                full_max_side: Some(viewer::materials::PROP_MAX_SIDE),
                full_bytes,
                full_side: size.width.min(size.height),
                image: tail,
            });
        }
    }
    None
}

/// [`take_streamed_tail`] for the raw gloss map and the detail map of the
/// world shaders, which are always sent to the GPU as their files store them.
fn take_surface_tails(
    made: &mut viewer::materials::DecodedPropMaterial,
) -> Vec<(SurfaceMap, crate::uploads::StreamedTail)> {
    use swtor_world::materials::{DetailUse, WorldMap};
    let mut tails = Vec::new();
    for resolved in made.library.resolved_materials() {
        let world = &resolved.world;
        if let (Some(path), Some(gpu)) = (&world.gloss_path, &resolved.gloss_gpu)
            && let Some(tail) = cut_tail(&mut made.gpu_images, path, gpu, Some(true))
        {
            tails.push((SurfaceMap::Gloss, tail));
        }
        if let (Some(path), Some(WorldMap::Gpu(gpu))) = (&world.detail_path, &world.detail)
            && let Some(tail) = cut_tail(
                &mut made.gpu_images,
                path,
                gpu,
                Some(world.detail_use == DetailUse::Crevice),
            )
        {
            tails.push((SurfaceMap::Detail, tail));
        }
    }
    tails
}

/// Puts a low-mip tail in place of the material's diffuse and answers with
/// what is needed to load the full one later.
///
/// Only a diffuse sent to the GPU as the file stores it can be loaded again
/// from that file. A diffuse built from several maps, such as a cut-out whose
/// opacity comes from the rotation map, stays at full size.
fn take_streamed_tail(
    made: &mut viewer::materials::DecodedPropMaterial,
) -> Option<crate::uploads::StreamedTail> {
    for resolved in made.library.resolved_materials() {
        let (Some(path), Some(gpu)) = (&resolved.diffuse_path, &resolved.diffuse_gpu) else {
            continue;
        };
        if let Some(tail) = cut_tail(&mut made.gpu_images, path, gpu, None) {
            return Some(tail);
        }
    }
    None
}

fn spawn_prop_material_decode(
    pace: Pace,
    install: std::sync::Arc<tor_vfs::Install>,
    wanted: String,
) -> bevy::tasks::Task<DecodedPropWithTail> {
    pace.spawn(async move {
        let mut made = viewer::materials::decode_named_maps_with_images(&install, &wanted);
        let tail = take_streamed_tail(&mut made);
        let surface_tails = take_surface_tails(&mut made);
        DecodedPropWithTail {
            made,
            tail,
            surface_tails,
        }
    })
}

#[derive(Resource, Default)]
pub struct PendingPropMaterials {
    pub chunk_materials: Vec<(Entity, String)>,
    pub reveals: Vec<(Entity, String)>,
    pub logs: Vec<(&'static str, String)>,
    pub mat_decode_tasks: std::collections::HashMap<String, bevy::tasks::Task<DecodedPropWithTail>>,
    pub hide_outdoor: bool,
    /// The props that the camera sees without their textures. `None` until
    /// [`occlude`] has looked at the area for the first time.
    pub untextured: Option<std::collections::HashSet<Entity>>,
    /// How many props without their textures the camera will see soon.
    pub untextured_ahead: usize,
}

impl PendingPropMaterials {
    /// How fast the props get their textures now.
    fn pace(&self) -> Pace {
        let in_view = self.untextured.as_ref().map_or(0, |props| props.len());
        Pace::now(in_view + self.untextured_ahead)
    }
}

/// Run condition for [`drain_pending_prop_materials`].
pub fn has_pending_prop_materials(
    pending: Option<Res<PendingPropMaterials>>,
    area: Option<Res<AreaMaterials>>,
    mip_stream: Option<Res<crate::uploads::MipStreamState>>,
    vram_tracker: Option<Res<crate::uploads::TextureVramTracker>>,
) -> bool {
    let has_queued = pending.as_deref().is_some_and(|p| {
        !p.chunk_materials.is_empty()
            || !p.reveals.is_empty()
            || !p.logs.is_empty()
            || !p.mat_decode_tasks.is_empty()
    });
    let has_tasks = area.as_deref().is_some_and(|a| !a.decoding.is_empty());
    let has_mip_work = mip_stream
        .as_deref()
        .is_some_and(|m| m.has_pending_work(vram_tracker.as_deref()));
    has_queued || has_tasks || has_mip_work
}

impl PropChunkTier {
    /// The square of the distance from `eye` to the nearest edge of a chunk.
    fn distance_sq(&self, eye: Vec2, key: (i32, i32)) -> f32 {
        let half_chunk = self.cell_size * 0.5;
        let cx = key.0 as f32 * self.cell_size + half_chunk;
        let cz = key.1 as f32 * self.cell_size + half_chunk;
        let dx = (eye.x - cx).abs().saturating_sub_f32(half_chunk);
        let dz = (eye.y - cz).abs().saturating_sub_f32(half_chunk);
        dx * dx + dz * dz
    }

    /// The chunks around `eye` that are still to be loaded, each with the
    /// square of its distance.
    fn missing_around(&self, eye: Vec2) -> impl Iterator<Item = ((i32, i32), f32)> + '_ {
        let (cell, reach) = (self.cell_size, self.load_radius);
        let cells =
            |at: f32| ((at - reach) / cell).floor() as i32..=((at + reach) / cell).floor() as i32;
        let (across, along) = (cells(eye.x), cells(eye.y));
        across
            .flat_map(move |cx| along.clone().map(move |cz| (cx, cz)))
            .filter(|key| !self.loaded.contains_key(key) && self.chunks.contains_key(key))
            .map(move |key| (key, self.distance_sq(eye, key)))
            .filter(move |(_, d2)| *d2 <= reach * reach)
    }
}

/// Loads the chunks of a tier around each of the `eyes`, and unloads those that
/// are far from all of them. The first one is the camera, and its surroundings
/// come first. Answers whether some are left for later frames.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn stream_prop_tier(
    tier: &mut PropChunkTier,
    eyes: &[Vec2],
    initial: bool,
    grey: &Handle<StandardMaterial>,
    defer_materials: bool,
    commands: &mut Commands,
    pending: Option<&mut PendingPropMaterials>,
) -> bool {
    let unload_r2 = tier.unload_radius * tier.unload_radius;
    let to_unload: Vec<(i32, i32)> = tier
        .loaded
        .keys()
        .copied()
        .filter(|&k| eyes.iter().all(|&eye| tier.distance_sq(eye, k) > unload_r2))
        .collect();
    for key in to_unload {
        if let Some(entities) = tier.loaded.remove(&key) {
            for entity in entities {
                commands.entity(entity).despawn();
            }
        }
    }

    // Each chunk once, under the first of the eyes that it is near.
    let mut to_load: Vec<((i32, i32), usize, f32)> = Vec::new();
    let mut listed = std::collections::HashSet::new();
    for (place, &eye) in eyes.iter().enumerate() {
        for (key, d2) in tier.missing_around(eye) {
            if listed.insert(key) {
                to_load.push((key, place, d2));
            }
        }
    }
    if to_load.is_empty() {
        return false;
    }
    to_load.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.total_cmp(&b.2)));
    let cap = if initial { to_load.len() } else { 4 };
    let more_pending = to_load.len() > cap;
    let mut pending = pending;
    for (key, _, _) in to_load.into_iter().take(cap) {
        let Some(blueprints) = tier.chunks.get(&key) else {
            continue;
        };
        let mut entities = Vec::with_capacity(blueprints.len());
        for bp in blueprints {
            let mut spawned = commands.spawn((
                Mesh3d(bp.mesh.clone()),
                MeshMaterial3d(grey.clone()),
                bp.transform,
                Visibility::Hidden,
                AreaProp {
                    bounds: bp.bounds,
                    occluder: bp.occluder,
                },
                PropRoom(bp.room.clone()),
                bevy::camera::visibility::RenderLayers::layer(0),
                viewer::uber::RoomLighting(bp.room_ramp.clone()),
                bp.detail,
            ));
            if let Some(aabb) = bp.aabb {
                spawned.insert((aabb, bevy::camera::visibility::NoAutoAabb));
            }
            if let Some(layer) = bp.env_blend {
                spawned.insert(viewer::uber::EnvBlendLayer(layer));
            }
            if let Some(lod) = &bp.lod {
                spawned.insert(lod.clone());
            }
            if let Some(radius) = bp.caster_radius {
                spawned.insert(viewer_lighting::shadow_casters::ShadowCasterRadius(radius));
            }
            bp.caster.mark(&mut spawned);
            if let Some(name) = &bp.material_name {
                if defer_materials {
                    spawned.insert((Reveal(name.clone()), viewer::uber::PendingReveal));
                } else if let Some(pending) = pending.as_deref_mut() {
                    pending.chunk_materials.push((spawned.id(), name.clone()));
                }
            }
            entities.push(spawned.id());
        }
        tier.loaded.insert(key, entities);
    }
    more_pending
}

/// Streams XZ chunks of static area props into and out of the ECS around the
/// camera so large hubs and outdoor planets keep only nearby props alive.
/// How far around the camera regular and landmark prop chunks load, for a
/// prop draw distance in metres (0: distance culling off).
pub fn prop_load_radii(draw_distance: f32) -> (f32, f32) {
    if draw_distance > 0.0 {
        (
            draw_distance.max(120.0) + 40.0,
            (draw_distance * 2.5).max(450.0),
        )
    } else {
        (240.0, 500.0)
    }
}

/// Scores a chunk for directional `ConePreload` / radial `PointPreload` material
/// pre-warming. Smaller scores have higher priority; `None` means outside the
/// lookahead cone and near-camera radius.
pub fn cone_preload_score(
    eye: Vec2,
    forward_xz: Vec2,
    chunk_center: Vec2,
    max_dist: f32,
) -> Option<f32> {
    let delta = chunk_center - eye;
    let dist = delta.length();
    if dist > max_dist {
        return None;
    }
    if dist <= 24.0 {
        return Some(dist * 0.25);
    }
    if forward_xz.length_squared() < 0.01 {
        return None;
    }
    let cos_angle = (delta / dist).dot(forward_xz);
    if cos_angle >= 0.45 {
        Some(dist * (1.2 - cos_angle))
    } else {
        None
    }
}

fn prewarm_cone_materials(
    regular: &PropChunkTier,
    large: &PropChunkTier,
    eye: Vec2,
    forward_xz: Vec2,
    area: &mut AreaMaterials,
    pending: &mut PendingPropMaterials,
) {
    const MAX_CONCURRENT_DECODES: usize = 32;
    const MAX_NEW_PER_CALL: usize = 16;
    if area.decoding.len() + pending.mat_decode_tasks.len() >= MAX_CONCURRENT_DECODES {
        return;
    }
    let mut scored_chunks: Vec<(f32, bool, (i32, i32))> = Vec::new();
    for (is_large, tier) in [(false, regular), (true, large)] {
        let cell = tier.cell_size;
        let half = cell * 0.5;
        let max_dist = tier.load_radius + 40.0;
        for &key in tier.chunks.keys() {
            let center = Vec2::new(key.0 as f32 * cell + half, key.1 as f32 * cell + half);
            if let Some(score) = cone_preload_score(eye, forward_xz, center, max_dist) {
                scored_chunks.push((score, is_large, key));
            }
        }
    }
    scored_chunks.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut spawned = 0usize;
    for (_, is_large, key) in scored_chunks {
        let tier = if is_large { large } else { regular };
        let Some(blueprints) = tier.chunks.get(&key) else {
            continue;
        };
        for bp in blueprints {
            if area.decoding.len() + pending.mat_decode_tasks.len() >= MAX_CONCURRENT_DECODES
                || spawned >= MAX_NEW_PER_CALL
            {
                return;
            }
            let Some(name) = bp.material_name.as_ref() else {
                continue;
            };
            if area.decoded.contains(name)
                || area.decoding.contains_key(name)
                || pending.mat_decode_tasks.contains_key(name)
            {
                continue;
            }
            let wanted = name.clone();
            pending.mat_decode_tasks.insert(
                wanted.clone(),
                spawn_prop_material_decode(Pace::now(0), area.install.clone(), wanted),
            );
            spawned += 1;
        }
    }
}

fn prewarm_small_area_cone(
    small_props: &Query<(&AreaProp, &Reveal)>,
    eye: Vec2,
    forward_xz: Vec2,
    draw_distance: f32,
    area: &mut AreaMaterials,
    pending: &mut PendingPropMaterials,
) {
    const MAX_CONCURRENT_DECODES: usize = 32;
    const MAX_NEW_PER_CALL: usize = 16;
    if area.decoding.len() + pending.mat_decode_tasks.len() >= MAX_CONCURRENT_DECODES {
        return;
    }
    let max_dist = if draw_distance > 0.0 {
        draw_distance
    } else {
        200.0
    };
    let mut scored: Vec<(f32, &str)> = Vec::new();
    for (prop, Reveal(name)) in small_props.iter() {
        if area.decoded.contains(name)
            || area.decoding.contains_key(name)
            || pending.mat_decode_tasks.contains_key(name)
        {
            continue;
        }
        let center = Vec2::new(
            0.5 * (prop.bounds.min[0] + prop.bounds.max[0]),
            0.5 * (prop.bounds.min[2] + prop.bounds.max[2]),
        );
        if let Some(score) = cone_preload_score(eye, forward_xz, center, max_dist) {
            scored.push((score, name.as_str()));
        }
    }
    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut spawned = 0usize;
    for (_, name) in scored {
        if area.decoding.len() + pending.mat_decode_tasks.len() >= MAX_CONCURRENT_DECODES
            || spawned >= MAX_NEW_PER_CALL
        {
            break;
        }
        if pending.mat_decode_tasks.contains_key(name) {
            continue;
        }
        let wanted = name.to_string();
        pending.mat_decode_tasks.insert(
            wanted.clone(),
            spawn_prop_material_decode(Pace::now(0), area.install.clone(), wanted),
        );
        spawned += 1;
    }
}

pub fn stream_prop_chunks(
    mut commands: Commands,
    camera: Query<&Transform, With<MainCamera>>,
    mut chunks: Option<ResMut<PropChunks>>,
    small_props: Query<(&AreaProp, &Reveal)>,
    mut pending: Option<ResMut<PendingPropMaterials>>,
    mut area: Option<ResMut<AreaMaterials>>,
    ahead: Option<Res<view_ahead::ViewsAhead>>,
    mut last_draw_setting: Local<Option<f32>>,
    mut last_fwd: Local<Option<Vec2>>,
    (mut more_pending, mut last_ahead): (Local<bool>, Local<Vec<Vec2>>),
) {
    let _slow = SlowSystem::new("stream_prop_chunks");
    let Ok(cam) = camera.single() else {
        return;
    };
    let eye = Vec2::new(cam.translation.x, cam.translation.z);
    let fwd_3d = cam.forward().as_vec3();
    let forward_xz = Vec2::new(fwd_3d.x, fwd_3d.z).normalize_or_zero();
    let draw_distance = viewer::draw_distance();
    let turned = last_fwd.is_none_or(|prev| prev.dot(forward_xz) < 0.96);
    // The places where the camera will be soon.
    let places: Vec<Vec2> = ahead.map_or(vec![], |ahead| ahead.places().collect());

    if let Some(chunks) = chunks.as_deref_mut() {
        // The View Distance option changes the load radii live. The unload
        // radii keep their margins (60 m and 100 m) past them.
        let (regular, large) = prop_load_radii(draw_distance);
        if last_draw_setting
            .replace(draw_distance)
            .is_some_and(|prev| prev != draw_distance)
            && ((regular - chunks.regular.load_radius).abs() > 0.5
                || (large - chunks.large.load_radius).abs() > 0.5)
        {
            chunks.regular.load_radius = regular;
            chunks.regular.unload_radius = regular + 60.0;
            chunks.large.load_radius = large;
            chunks.large.unload_radius = large + 100.0;
            chunks.last_eye = None;
        }
        let initial = chunks.last_eye.is_none();
        let moved = initial
            || *more_pending
            || *last_ahead != places
            || chunks
                .last_eye
                .is_some_and(|prev| prev.distance_squared(eye) >= 64.0);
        if !moved && !turned {
            return;
        }
        if moved {
            chunks.last_eye = Some(eye);
            let grey = chunks.grey.clone();
            let defer_materials = chunks.defer_materials;
            let eyes: Vec<Vec2> = std::iter::once(eye).chain(places.iter().copied()).collect();
            let more_regular = stream_prop_tier(
                &mut chunks.regular,
                &eyes,
                initial,
                &grey,
                defer_materials,
                &mut commands,
                pending.as_deref_mut(),
            );
            let more_large = stream_prop_tier(
                &mut chunks.large,
                &eyes,
                initial,
                &grey,
                defer_materials,
                &mut commands,
                pending.as_deref_mut(),
            );
            // The rest load over the next frames, a few chunks at a time.
            *more_pending = more_regular || more_large;
        }
        let guess = places.is_empty();
        *last_ahead = places;
        // Where the next places are known, nothing has to be guessed from the
        // way the camera looks.
        if (moved || turned)
            && guess
            && let (Some(area), Some(pending)) = (area.as_deref_mut(), pending.as_deref_mut())
            && !sync_materials()
        {
            *last_fwd = Some(forward_xz);
            prewarm_cone_materials(
                &chunks.regular,
                &chunks.large,
                eye,
                forward_xz,
                area,
                pending,
            );
        }
    } else if turned
        && let (Some(area), Some(pending)) = (area.as_deref_mut(), pending.as_deref_mut())
        && !sync_materials()
    {
        *last_fwd = Some(forward_xz);
        prewarm_small_area_cone(&small_props, eye, forward_xz, draw_distance, area, pending);
    }
}

trait ClampSubF32 {
    fn saturating_sub_f32(self, rhs: f32) -> f32;
}
impl ClampSubF32 for f32 {
    #[inline]
    fn saturating_sub_f32(self, rhs: f32) -> f32 {
        (self - rhs).max(0.0)
    }
}

/// On a prop whose [`NoSunShadow`] was added because the prop is beyond the
/// shadow distance. Only such a prop gets the sun's shadow back when the
/// camera comes near.
#[derive(Component, Clone, Copy, Default)]
pub struct SunDistanceSuppressed;

/// Effective visibility state of a prop tracked by [`PropOcclusionCache`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PropVisState {
    #[default]
    Hidden,
    Visible,
    ShadowOnly,
}

/// A prop that waits for its material.
#[derive(Debug, Clone, Copy)]
pub struct WaitingProp {
    entity: Entity,
    /// Its place in the lists of [`PropOcclusionCache`].
    at: usize,
    /// Whether it is beside or behind the camera.
    out_of_frame: bool,
    distance_sq: f32,
}

impl WaitingProp {
    /// What the camera sees comes first. Of two props that are both seen, or
    /// both not, the nearer one comes first.
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        self.out_of_frame
            .cmp(&other.out_of_frame)
            .then(self.distance_sq.total_cmp(&other.distance_sq))
    }
}

/// Cached per-area prop snapshot, CSR support graph, and scratch buffers for [`occlude`].
#[derive(Default)]
pub struct PropOcclusionCache {
    pub entities: Vec<Entity>,
    pub bounds: Vec<Box3>,
    pub occluders: Vec<Option<Occluder>>,
    /// At which distances each prop is drawn.
    pub details: Vec<Option<PropDetail>>,
    /// Props the last pass left out by their size on screen. They cast no
    /// shadow from the sun either. Lamps near them still draw the last level
    /// of a model that is too small.
    pub detail_out: Vec<bool>,
    /// The [`distance_scale`] of the last pass.
    pub last_detail_scale: Option<f32>,
    pub has_reveal: Vec<bool>,
    /// The shadow maps each prop is drawn into while it is near the camera.
    pub casters: Vec<ShadowCasterKind>,
    /// Props the sun's maps leave out by their distance from the camera.
    pub shadow_dist_suppressed: Vec<bool>,
    pub room_ids: Vec<u32>,
    pub room_names: Vec<String>,
    pub room_lookup: std::collections::HashMap<String, u32>,
    pub room_visible_mask: Vec<bool>,
    /// The rooms the last full pass had in sight, in lower case. `None` when
    /// it drew every room.
    pub seen_rooms: Option<std::collections::HashSet<String>>,
    pub vis_states: Vec<PropVisState>,
    /// Pixels each prop covered in the last full pass, 0 out of the frame.
    pub screen_pixels: Vec<f32>,
    pub support_graph: swtor_world::occlusion::SupportGraph,
    pub support_scratch: swtor_world::occlusion::SupportScratch,
    pub select_scratch: swtor_world::occlusion::SelectScratch,
    pub occluder_chosen: Vec<(f32, usize)>,
    pub occluder_indices: Vec<usize>,
    pub keep: Vec<bool>,
    pub pending_rebuild: bool,
    pub to_reveal: Vec<WaitingProp>,
    pub last_view: Option<([f32; 3], [f32; 4], f32, f32, usize, Option<usize>, bool)>,
    pub had_pending_reveals: bool,
    pub has_pending_shadow_transitions: bool,
    pub last_occluder_count: usize,
    pub grid_buf: Option<Occlusion>,
    pub last_draw_setting: Option<f32>,
    pub open_rooms: open_rooms::OpenRooms,
    pub cached_outdoor_built: bool,
    /// The lamps that cast shadows now: where each one is and how far in
    /// metres it reaches.
    pub casting_lamps: Vec<(Entity, Vec3, f32)>,
}

impl PropOcclusionCache {
    /// Sorts the area's rooms into open ground and the rest when the area or
    /// its lists are new, and forgets those of an area that is gone. Says
    /// whether the result differs from the one before.
    fn read_open_rooms(
        &mut self,
        lighting: Option<&viewer_lighting::AreaLighting>,
        pvs: Option<&RoomPvs>,
        changed: bool,
    ) -> bool {
        if lighting.is_some() && self.cached_outdoor_built && !changed {
            return false;
        }
        let rooms = lighting.map(|al| {
            let no_lists = std::collections::HashMap::new();
            open_rooms::OpenRooms::new(
                al.zones.iter().map(|z| open_rooms::RoomLook::of(&z.zone)),
                &al.portal_quads,
                pvs.map_or(&no_lists, |p| &p.visible_rooms),
            )
        });
        self.cached_outdoor_built = rooms.is_some();
        let known = std::mem::replace(&mut self.open_rooms, rooms.unwrap_or_default());
        self.open_rooms != known
    }
}

#[cfg(test)]
thread_local! {
    static TEST_SUPPORT_REBUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn record_support_rebuild_for_test() {
    TEST_SUPPORT_REBUILDS.with(|c| c.set(c.get() + 1));
}

#[cfg(test)]
fn test_support_rebuilds() -> usize {
    TEST_SUPPORT_REBUILDS.with(|c| c.get())
}

const SHADOW_DIST_OUT_MARGIN_M: f32 = 15.0;
const SHADOW_DIST_IN_MARGIN_M: f32 = 5.0;
const MAX_PROP_SHADOW_TRANSITIONS_PER_FRAME: usize = 32;

/// Whether the ball around a part drawn on its own can be in the shadow map of
/// a lamp.
fn ball_near_casting_lamp(lamps: &[(Entity, Vec3, f32)], centre: Vec3, radius: f32) -> bool {
    lamps
        .iter()
        .any(|&(_, at, reach)| centre.distance_squared(at) <= (reach + radius).powi(2))
}

/// Whether a prop with these bounds can be in the shadow map of a lamp.
fn near_casting_lamp(lamps: &[(Entity, Vec3, f32)], bounds: &Box3) -> bool {
    lamps
        .iter()
        .any(|&(_, at, reach)| bounds.distance_sq(at.to_array()) <= reach * reach)
}

/// Takes a prop far from the camera out of the sun's shadow maps, or puts it
/// back. Only a prop that the sun's maps draw may be given. The maps of lamps
/// are not touched. `NotShadowCaster` is not used here, because other systems
/// add it for reasons of their own and it must then stay.
#[allow(clippy::too_many_arguments)]
fn apply_prop_shadow_distance_transition(
    commands: &mut Commands,
    entities: &[Entity],
    shadow_dist_suppressed: &mut [bool],
    has_pending_shadow_transitions: &mut bool,
    idx: usize,
    prop_dist_sq: f32,
    shadow_out_sq: f32,
    shadow_in_sq: f32,
    shadow_transitions_left: &mut usize,
) {
    let suppressed = shadow_dist_suppressed[idx];
    let needs_suppress = !suppressed && prop_dist_sq > shadow_out_sq;
    let needs_restore = suppressed && prop_dist_sq < shadow_in_sq;
    if !needs_suppress && !needs_restore {
        return;
    }
    if *shadow_transitions_left == 0 {
        *has_pending_shadow_transitions = true;
        return;
    }
    *shadow_transitions_left -= 1;
    shadow_dist_suppressed[idx] = needs_suppress;
    let mut prop = commands.entity(entities[idx]);
    if needs_suppress {
        prop.try_insert((NoSunShadow, SunDistanceSuppressed));
    } else {
        prop.try_remove::<(NoSunShadow, SunDistanceSuppressed)>();
    }
}

/// The height of a camera's picture in pixels.
fn view_height(camera: Option<&Camera>) -> f32 {
    camera
        .and_then(Camera::physical_viewport_size)
        .map(|size| size.y as f32)
        .filter(|height| *height > 0.0)
        .unwrap_or(1080.0)
}

/// How many pixels the longest edge of `bounds` covers when it is seen from
/// `eye` at the distance of the box's centre. `pixels_per_slope` is half the
/// view's height in pixels over the tangent of half its field of view.
fn size_on_screen(bounds: &Box3, eye: [f32; 3], pixels_per_slope: f32) -> f32 {
    let (min, max) = (Vec3::from(bounds.min), Vec3::from(bounds.max));
    let distance = ((min + max) * 0.5).distance(Vec3::from(eye)).max(1e-5);
    (max - min).max_element().max(0.0) * pixels_per_slope / distance
}

/// The room `name` in the area's list of rooms.
fn zone_named(lighting: Option<&viewer_lighting::AreaLighting>, name: &str) -> Option<usize> {
    let mut zones = lighting?.zones.iter();
    zones.position(|z| z.zone.room.eq_ignore_ascii_case(name))
}

/// The rooms that a camera sees, in lower case, or `None` when no room is out
/// of sight. `active_zone` is the player's room.
///
/// The camera's room is the one that owns the floor under it, as in the game.
/// The rooms' boxes are used only when no room's floor is there. Every room
/// stays visible when the camera stands on open ground, or when its room or the
/// player's room is outdoor.
fn rooms_in_sight(
    lighting: Option<&viewer_lighting::AreaLighting>,
    pvs: Option<&RoomPvs>,
    open_rooms: &open_rooms::OpenRooms,
    (walk, floor_rooms): (Option<&Walk>, Option<&viewer_lighting::FloorRooms>),
    active_zone: Option<usize>,
    transform: &Transform,
    projection: &Projection,
) -> Option<std::collections::HashSet<String>> {
    let al = lighting?;
    let at = transform.translation;
    let eye = at.to_array();
    let cam_outside = viewer_lighting::open_ground_at(walk, floor_rooms, &open_rooms.outdoor, at);
    let floor_zone = viewer_lighting::floor_room_at(walk, floor_rooms, at)
        .filter(|room| !open_rooms.outdoor.contains(*room))
        .and_then(|room| {
            al.zones
                .iter()
                .position(|z| z.zone.room.eq_ignore_ascii_case(room))
        });
    let cam_zone = floor_zone
        .or_else(|| swtor_world::lighting::zone_at_iter(al.zones.iter().map(|z| &z.zone), eye));
    let secondary_idx = match (cam_zone, active_zone) {
        (Some(c), Some(a)) if c != a => Some(a),
        _ => None,
    };
    let room_of = |idx: usize| Some(al.zones.get(idx)?.zone.room.to_ascii_lowercase());
    let p_room = room_of(cam_zone.or(active_zone)?)?;
    let s_room = secondary_idx.and_then(room_of);
    // A room that calls itself outdoor without a sun only has a window, and
    // tells what is seen from it.
    let outdoor = |room: &String| open_rooms.outdoor.contains(room);
    if cam_outside || outdoor(&p_room) || s_room.as_ref().is_some_and(outdoor) {
        return None;
    }
    let view_proj =
        (projection.get_clip_from_view() * transform.to_matrix().inverse()).to_cols_array_2d();
    let no_lists = std::collections::HashMap::new();
    let none = std::collections::HashSet::new();
    let seen_from = |room: &str| {
        swtor_world::lighting::visible_rooms_with_pvs(
            room,
            false,
            open_rooms.seen_from(room, &none),
            eye,
            view_proj,
            &al.portal_quads,
            pvs.map_or(&no_lists, |p| &p.visible_rooms),
        )
    };
    let mut seen = seen_from(&p_room)?;
    if let Some(s_room) = &s_room {
        seen.extend(seen_from(s_room)?);
    }
    Some(seen)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn occlude(
    mut commands: Commands,
    game: Res<Game>,
    mut area: Option<ResMut<AreaMaterials>>,
    mut pending: Option<ResMut<PendingPropMaterials>>,
    area_lighting: Option<Res<viewer_lighting::AreaLighting>>,
    (transition, light_room, room_pvs, walk, floor_rooms, walls): (
        Option<Res<viewer_lighting::RoomTransition>>,
        Option<Res<viewer_lighting::LightRoom>>,
        Option<Res<RoomPvs>>,
        Option<Res<Walk>>,
        Option<Res<viewer_lighting::FloorRooms>>,
        Option<ResMut<crate::occluder_walls::OccluderWalls>>,
    ),
    camera: Query<(&Transform, &Projection, Option<&Camera>), With<MainCamera>>,
    dir_lights: Query<
        (
            Entity,
            &DirectionalLight,
            Option<&bevy::light::CascadeShadowConfig>,
            Option<&bevy::camera::visibility::RenderLayers>,
        ),
        Without<AreaProp>,
    >,
    mut props: Query<(
        Entity,
        &AreaProp,
        Option<&PropRoom>,
        &mut Visibility,
        Option<&mut bevy::camera::visibility::RenderLayers>,
        Option<&Reveal>,
        (
            Has<bevy::light::NotShadowCaster>,
            Has<NoSunShadow>,
            Has<NoLampShadow>,
            Has<SunDistanceSuppressed>,
        ),
        Option<&PropDetail>,
    )>,
    added_props: Query<(), Added<AreaProp>>,
    mut removed_props: RemovedComponents<AreaProp>,
    mut prop_lods: Query<(&PropDetail, &mut PropLod, &mut Mesh3d)>,
    // Doors and other parts drawn on their own, which nothing else here hides.
    mut lone_parts: Query<
        (
            &PropDetail,
            Option<&PropRoom>,
            &mut bevy::camera::visibility::RenderLayers,
            Has<bevy::light::NotShadowCaster>,
            Has<NoLampShadow>,
        ),
        (Without<AreaProp>, Without<DirectionalLight>),
    >,
    lamps: Query<
        (Entity, &GlobalTransform, &SpotLight),
        With<viewer::swtor_lights::SwtorLocalLightSource>,
    >,
    mut mip_stream: Option<ResMut<crate::uploads::MipStreamState>>,
    mut cache: Local<PropOcclusionCache>,
) {
    let _slow = SlowSystem::new("occlude");
    let started = std::time::Instant::now();
    let cache: &mut PropOcclusionCache = &mut cache;
    for gone in removed_props.read() {
        cache.pending_rebuild = true;
        if let Some(ms) = mip_stream.as_deref_mut() {
            ms.unlink_entity(gone);
        }
    }
    // The light of a new area arrives a few frames before its materials, and
    // says only once that it is new. So this comes before the return below.
    let rooms_changed = area_lighting.as_ref().is_some_and(|al| al.is_changed())
        || room_pvs.as_ref().is_some_and(|pvs| pvs.is_changed());
    if cache.read_open_rooms(area_lighting.as_deref(), room_pvs.as_deref(), rooms_changed)
        && walls.is_some()
    {
        // The walls' rooms go by this list, also while the camera is still.
        cache.last_view = None;
    }
    let (Ok((transform, projection, view_camera)), Some(area)) = (camera.single(), area.as_mut())
    else {
        return;
    };
    let view_height = view_height(view_camera);
    let detail_scale = match projection {
        Projection::Perspective(p) => distance_scale(view_height, p.fov),
        _ => f32::MAX,
    };
    // Ensure shadow-casting directional lights see SHADOW_ONLY_RENDER_LAYER so
    // main-camera-occluded structures continue casting directional shadows.
    let mut has_dir_shadows = false;
    let mut max_shadow_dist: f32 = 0.0;
    let shadow_layer = bevy::camera::visibility::RenderLayers::layer(SHADOW_ONLY_RENDER_LAYER);
    for (light_ent, dir_light, cascade_cfg, layers) in &dir_lights {
        if dir_light.shadow_maps_enabled {
            has_dir_shadows = true;
            let dist = cascade_cfg
                .and_then(|c| c.bounds.last().copied())
                .unwrap_or(140.0);
            max_shadow_dist = max_shadow_dist.max(dist);
            if layers.is_none_or(|l| !l.intersects(&shadow_layer)) {
                let new_layers = layers
                    .cloned()
                    .unwrap_or_else(|| bevy::camera::visibility::RenderLayers::layer(0))
                    .with(SHADOW_ONLY_RENDER_LAYER);
                commands.entity(light_ent).insert(new_layers);
            }
        }
    }
    let max_shadow_dist_sq = max_shadow_dist * max_shadow_dist;
    // The props are chosen again when other lamps cast, also while the camera
    // is still.
    let mut casting_lamps: Vec<(Entity, Vec3, f32)> = lamps
        .iter()
        .filter(|(_, _, light)| light.shadow_maps_enabled)
        .map(|(lamp, at, light)| (lamp, at.translation(), light.range))
        .collect();
    casting_lamps.sort_unstable_by_key(|&(lamp, _, _)| lamp);
    // A small move of a lamp does not matter, because its reach is wide.
    let same_lamps = cache.casting_lamps.len() == casting_lamps.len()
        && cache.casting_lamps.iter().zip(&casting_lamps).all(
            |(&(old, was, reach), &(lamp, at, wide))| {
                old == lamp && reach == wide && was.distance_squared(at) < 0.25
            },
        );
    if !same_lamps {
        cache.casting_lamps = casting_lamps;
        cache.last_view = None;
    }
    let eye_at = transform.translation;
    for (detail, room, mut layers, no_shadow, no_lamp_shadow) in &mut lone_parts {
        let near_enough = detail.drawn(eye_at, detail_scale);
        let room_seen = room.is_none_or(|room| in_seen_room(&room.0, cache.seen_rooms.as_ref()));
        let wanted = if near_enough && room_seen {
            bevy::camera::visibility::RenderLayers::layer(0)
        } else if !no_shadow
            && !no_lamp_shadow
            && (near_enough || detail.too_small(eye_at, detail_scale))
            && ball_near_casting_lamp(&cache.casting_lamps, detail.centre, detail.radius)
        {
            shadow_layer.clone()
        } else {
            bevy::camera::visibility::RenderLayers::none()
        };
        if *layers != wanted {
            *layers = wanted;
        }
    }

    if walls.as_ref().is_some_and(|w| !w.rooms_chosen()) {
        cache.last_view = None;
    }
    // The light changes to a room that the program names later in the frame.
    let active_zone = light_room
        .as_deref()
        .and_then(|room| zone_named(area_lighting.as_deref(), room.0.as_deref()?))
        .or_else(|| transition.as_deref()?.active_zone);

    // The options' prop detail, unless `OPENHERO_PROP_BUDGET` sets it. A
    // change chooses the props again at once.
    let budget = viewer::prop_budget_override().unwrap_or_else(|| game.menu.gameplay.prop_budget());
    if budget != area.prop_budget {
        area.prop_budget = budget;
        cache.last_view = None;
    }
    // The View Distance option, likewise, once it changes (an area loads
    // with the current one). An area loaded with distance culling off
    // (`OPENHERO_DRAW_DISTANCE=off`) keeps it off.
    let draw_distance = viewer::draw_distance();
    if cache
        .last_draw_setting
        .replace(draw_distance)
        .is_some_and(|prev| prev != draw_distance)
        && area.draw_distance > 0.0
        && draw_distance > 0.0
    {
        area.draw_distance = draw_distance;
        cache.last_view = None;
    }
    if !area.enabled && area.draw_distance <= 0.0 && area.prop_budget == 0 {
        // Without any limit, every prop was given its material from the start.
        if let Some(pending) = pending.as_deref_mut() {
            pending.untextured = Some(Default::default());
        }
        cache.seen_rooms = None;
        return;
    }
    let Projection::Perspective(perspective) = projection else {
        return;
    };
    // The field of view is part of `view_key` below; the window's height is
    // only in here.
    if cache.last_detail_scale.replace(detail_scale) != Some(detail_scale) {
        cache.last_view = None;
    }
    let prop_count = props.iter().len();
    let prop_set_changed =
        cache.pending_rebuild || !added_props.is_empty() || cache.entities.len() != prop_count;
    let eye = transform.translation.to_array();
    let rotation = transform.rotation;
    let view_key = (
        eye,
        rotation.to_array(),
        perspective.fov,
        perspective.aspect_ratio,
        prop_count,
        active_zone,
        has_dir_shadows,
    );
    let camera_unchanged = !prop_set_changed
        && cache.last_view.is_some_and(|prev| {
            prev.4 == view_key.4
                && prev.5 == view_key.5
                && prev.6 == view_key.6
                && prev.2 == view_key.2
                && prev.3 == view_key.3
                && (Vec3::from_array(prev.0) - transform.translation).length_squared() < 0.04
                && Vec4::from_array(prev.1)
                    .dot(Vec4::from_array(view_key.1))
                    .abs()
                    > 0.9999
        });
    let has_decode_tasks = !area.decoding.is_empty()
        || pending
            .as_deref()
            .is_some_and(|p| !p.mat_decode_tasks.is_empty());
    let needs_measure = mip_stream.as_deref().is_some_and(|ms| ms.needs_measure);
    if camera_unchanged
        && !needs_measure
        && !cache.had_pending_reveals
        && !has_decode_tasks
        && !cache.has_pending_shadow_transitions
    {
        return;
    }
    if !camera_unchanged {
        cache.last_view = Some(view_key);
        for (detail, mut lod, mut mesh) in &mut prop_lods {
            let resolved = lod.level_at(detail.distance(transform.translation), detail_scale);
            if resolved != lod.active
                && let Some(handle) = lod.levels[resolved as usize].clone()
            {
                lod.active = resolved;
                mesh.0 = handle;
            }
        }
    }

    let view = View {
        eye,
        right: (rotation * Vec3::X).to_array(),
        up: (rotation * Vec3::Y).to_array(),
        forward: (rotation * Vec3::NEG_Z).to_array(),
        fov_y: perspective.fov.to_degrees(),
        aspect: perspective.aspect_ratio,
    };

    let pixels_per_slope = 0.5 * view_height / (perspective.fov * 0.5).tan();

    cache.to_reveal.clear();
    let (mut hidden, mut in_view, mut away) = (0, 0, 0);
    let occluder_count;

    if camera_unchanged {
        occluder_count = cache.last_occluder_count;
        if cache.has_pending_shadow_transitions {
            cache.has_pending_shadow_transitions = false;
            if has_dir_shadows {
                let shadow_out_sq = (max_shadow_dist + SHADOW_DIST_OUT_MARGIN_M).powi(2);
                let shadow_in_sq = (max_shadow_dist + SHADOW_DIST_IN_MARGIN_M).powi(2);
                let mut shadow_transitions_left = MAX_PROP_SHADOW_TRANSITIONS_PER_FRAME;
                for idx in 0..cache.entities.len() {
                    if cache.casters[idx].sun() {
                        let prop_dist_sq = cache.bounds[idx].distance_sq(eye);
                        apply_prop_shadow_distance_transition(
                            &mut commands,
                            &cache.entities,
                            &mut cache.shadow_dist_suppressed,
                            &mut cache.has_pending_shadow_transitions,
                            idx,
                            prop_dist_sq,
                            shadow_out_sq,
                            shadow_in_sq,
                            &mut shadow_transitions_left,
                        );
                    }
                }
            }
        }
        // Props that got their materials since the last pass are measured now,
        // so their textures promote while the camera stands still.
        if needs_measure && let Some(ms) = mip_stream.as_deref_mut() {
            ms.begin_measure();
            for idx in 0..cache.entities.len() {
                let pixels = cache.screen_pixels[idx];
                if pixels > 0.0 {
                    ms.measure_entity(cache.entities[idx], pixels);
                }
            }
        }
        for idx in 0..cache.entities.len() {
            match cache.vis_states[idx] {
                PropVisState::Hidden | PropVisState::ShadowOnly => hidden += 1,
                PropVisState::Visible => {
                    in_view += 1;
                    if cache.has_reveal[idx] {
                        cache.to_reveal.push(WaitingProp {
                            entity: cache.entities[idx],
                            at: idx,
                            out_of_frame: cache.screen_pixels[idx] <= 0.0,
                            distance_sq: cache.bounds[idx].distance_sq(eye),
                        });
                    }
                }
            }
        }
    } else {
        if prop_set_changed {
            cache.pending_rebuild = false;
            cache.entities.clear();
            cache.bounds.clear();
            cache.occluders.clear();
            cache.details.clear();
            cache.has_reveal.clear();
            cache.casters.clear();
            cache.shadow_dist_suppressed.clear();
            cache.room_ids.clear();
            cache.room_names.clear();
            cache.room_lookup.clear();
            cache.vis_states.clear();
            cache.entities.reserve(prop_count);
            cache.bounds.reserve(prop_count);
            cache.occluders.reserve(prop_count);
            cache.details.reserve(prop_count);
            cache.has_reveal.reserve(prop_count);
            cache.casters.reserve(prop_count);
            cache.shadow_dist_suppressed.reserve(prop_count);
            cache.room_ids.reserve(prop_count);
            cache.vis_states.reserve(prop_count);
            for (
                entity,
                prop,
                prop_room,
                visibility,
                layers,
                reveal,
                (no_shadow, no_sun_shadow, no_lamp_shadow, dist_suppressed),
                detail,
            ) in &props
            {
                cache.entities.push(entity);
                cache.bounds.push(prop.bounds);
                cache.occluders.push(prop.occluder);
                cache.details.push(detail.copied());
                cache.has_reveal.push(reveal.is_some());
                cache.casters.push(ShadowCasterKind::new(
                    !no_shadow && (!no_sun_shadow || dist_suppressed),
                    !no_shadow && !no_lamp_shadow,
                ));
                cache.shadow_dist_suppressed.push(dist_suppressed);
                let rid = match prop_room {
                    // Without the room file of a placeable its room name is
                    // made up. No room lists that name, so no room hides it.
                    Some(PropRoom(r))
                        if !swtor_world::lighting::is_global_room(r) && !is_placeable_room(r) =>
                    {
                        let lower = r.to_ascii_lowercase();
                        if let Some(&id) = cache.room_lookup.get(&lower) {
                            id
                        } else {
                            let id = cache.room_names.len() as u32;
                            cache.room_names.push(lower.clone());
                            cache.room_lookup.insert(lower, id);
                            id
                        }
                    }
                    _ => u32::MAX,
                };
                cache.room_ids.push(rid);
                let init_state = match *visibility {
                    Visibility::Hidden => PropVisState::Hidden,
                    _ => {
                        if layers.is_some_and(|l| l.intersects(&shadow_layer)) {
                            PropVisState::ShadowOnly
                        } else {
                            PropVisState::Visible
                        }
                    }
                };
                cache.vis_states.push(init_state);
            }
            if area.enabled {
                let started = std::time::Instant::now();
                swtor_world::occlusion::supports_into(
                    &cache.bounds,
                    &mut cache.support_graph,
                    &mut cache.support_scratch,
                );
                #[cfg(test)]
                record_support_rebuild_for_test();
                if viewer_bodies::hitch_log() {
                    eprintln!(
                        "occlude: support links for {} props in {:.1} ms",
                        cache.bounds.len(),
                        started.elapsed().as_secs_f64() * 1000.0
                    );
                }
            } else {
                cache.support_graph.clear();
            }
        } else if area.enabled && cache.support_graph.len() != cache.bounds.len() {
            swtor_world::occlusion::supports_into(
                &cache.bounds,
                &mut cache.support_graph,
                &mut cache.support_scratch,
            );
            #[cfg(test)]
            record_support_rebuild_for_test();
        }
        let visible_rooms_set = rooms_in_sight(
            area_lighting.as_deref(),
            room_pvs.as_deref(),
            &cache.open_rooms,
            (walk.as_deref(), floor_rooms.as_deref()),
            active_zone,
            transform,
            projection,
        );
        // The game draws the open world's cell from every room. Terrain and
        // grass are left out here only when no chain of doorways leads
        // outdoors, so turning around inside a doorway never hides them.
        let no_lists = std::collections::HashMap::new();
        let listed = room_pvs.as_deref().map_or(&no_lists, |p| &p.visible_rooms);
        let portals = area_lighting
            .as_deref()
            .map_or(&[][..], |al| &al.portal_quads);
        let hide_outdoor = visible_rooms_set.as_ref().is_some_and(|set| {
            !set.iter().any(|room| {
                swtor_world::lighting::leads_outdoors(
                    room,
                    &cache.open_rooms.outdoor,
                    portals,
                    listed,
                )
            })
        });
        if let Some(pending_res) = pending.as_deref_mut()
            && pending_res.hide_outdoor != hide_outdoor
        {
            pending_res.hide_outdoor = hide_outdoor;
        }
        if let Some(mut walls) = walls {
            walls.choose_rooms(
                transform.translation,
                visible_rooms_set.as_ref(),
                &cache.open_rooms.outdoor,
            );
        }
        // The parts drawn on their own go by this from the next frame on.
        if cache.seen_rooms != visible_rooms_set {
            cache.seen_rooms.clone_from(&visible_rooms_set);
        }
        cache.room_visible_mask.clear();
        match &visible_rooms_set {
            Some(set) => {
                cache.room_visible_mask.reserve(cache.room_names.len());
                for name in &cache.room_names {
                    cache.room_visible_mask.push(set.contains(name));
                }
            }
            None => {
                cache.room_visible_mask.resize(cache.room_names.len(), true);
            }
        }

        PropBudget {
            draw_distance: area.draw_distance,
            max_visible: area.prop_budget,
        }
        .select_supported_in_rooms_into(
            eye,
            &cache.bounds,
            &cache.support_graph,
            &cache.room_ids,
            &cache.room_visible_mask,
            &mut cache.keep,
            &mut cache.select_scratch,
        );
        // The View Distance option above is one limit, the size on screen is
        // the other. A prop left out here hides nothing behind it.
        cache.detail_out.clear();
        for (detail, keep) in cache.details.iter().zip(&mut cache.keep) {
            let out = detail.is_some_and(|d| !d.drawn(transform.translation, detail_scale));
            cache.detail_out.push(out);
            *keep &= !out;
        }

        let mut grid = if area.enabled {
            let g = match cache.grid_buf.as_mut() {
                Some(g) => {
                    g.reset(view, swtor_world::occlusion::COLUMNS);
                    g
                }
                None => cache
                    .grid_buf
                    .insert(Occlusion::new(view, swtor_world::occlusion::COLUMNS)),
            };
            // Only a prop covering a good part of the frame can hide anything worth
            // the work, and only the biggest of those are rastered. `tor occlusion`
            // chooses with the same function, so it names the same structures.
            swtor_world::occlusion::occluders_in_frame_split_into(
                &view,
                &cache.bounds,
                &cache.occluders,
                &cache.keep,
                &mut cache.occluder_chosen,
                &mut cache.occluder_indices,
            );
            for &at in &cache.occluder_indices {
                if let Some(occluder) = cache.occluders[at] {
                    g.add(&occluder);
                }
            }
            Some(g)
        } else {
            None
        };
        occluder_count = grid.as_ref().map_or(0, |g| g.occluders());
        cache.last_occluder_count = occluder_count;

        cache.has_pending_shadow_transitions = false;
        if let Some(ms) = mip_stream.as_deref_mut() {
            ms.begin_measure();
        }
        cache.screen_pixels.clear();
        cache.screen_pixels.resize(cache.entities.len(), 0.0);
        let shadow_out_sq = (max_shadow_dist + SHADOW_DIST_OUT_MARGIN_M).powi(2);
        let shadow_in_sq = (max_shadow_dist + SHADOW_DIST_IN_MARGIN_M).powi(2);
        let mut shadow_transitions_left = MAX_PROP_SHADOW_TRANSITIONS_PER_FRAME;

        for idx in 0..cache.entities.len() {
            let prop_dist_sq = cache.bounds[idx].distance_sq(eye);
            let caster = cache.casters[idx];
            if has_dir_shadows && caster.sun() {
                apply_prop_shadow_distance_transition(
                    &mut commands,
                    &cache.entities,
                    &mut cache.shadow_dist_suppressed,
                    &mut cache.has_pending_shadow_transitions,
                    idx,
                    prop_dist_sq,
                    shadow_out_sq,
                    shadow_in_sq,
                    &mut shadow_transitions_left,
                );
            }
            let mut out_of_frame = false;
            let entity = cache.entities[idx];
            let main_visible = if !cache.keep[idx] {
                false
            } else {
                let sight = grid
                    .as_mut()
                    .map_or(Sight::Visible, |g| g.sight(&cache.bounds[idx]));
                match sight {
                    Sight::Hidden => false,
                    Sight::Visible => true,
                    Sight::OutOfFrame => {
                        out_of_frame = true;
                        true
                    }
                }
            };
            let wanted_state = if main_visible {
                if out_of_frame {
                    away += 1;
                } else {
                    in_view += 1;
                    let pixels = size_on_screen(&cache.bounds[idx], eye, pixels_per_slope);
                    cache.screen_pixels[idx] = pixels;
                    if let Some(ms) = mip_stream.as_deref_mut() {
                        ms.measure_entity(entity, pixels);
                    }
                    if cache.has_reveal[idx] {
                        cache.to_reveal.push(WaitingProp {
                            entity,
                            at: idx,
                            out_of_frame: false,
                            distance_sq: prop_dist_sq,
                        });
                    }
                }
                PropVisState::Visible
            } else {
                hidden += 1;
                let detail_out = cache.detail_out[idx];
                let for_sun = !detail_out
                    && caster.sun()
                    && has_dir_shadows
                    && prop_dist_sq <= max_shadow_dist_sq;
                // The game has no limit by size for the maps of lamps.
                let for_lamps = || {
                    caster.lamps()
                        && (!detail_out
                            || cache.details[idx]
                                .is_some_and(|d| d.too_small(transform.translation, detail_scale)))
                        && near_casting_lamp(&cache.casting_lamps, &cache.bounds[idx])
                };
                if for_sun || for_lamps() {
                    PropVisState::ShadowOnly
                } else {
                    PropVisState::Hidden
                }
            };
            if cache.vis_states[idx] != wanted_state {
                cache.vis_states[idx] = wanted_state;
                if let Ok((_, _, _, mut visibility, layers, _, _, _)) = props.get_mut(entity) {
                    match wanted_state {
                        PropVisState::Visible => {
                            if *visibility != Visibility::Inherited {
                                *visibility = Visibility::Inherited;
                            }
                            if let Some(mut layers) = layers {
                                let target = bevy::camera::visibility::RenderLayers::layer(0);
                                if *layers != target {
                                    *layers = target;
                                }
                            }
                        }
                        PropVisState::ShadowOnly => {
                            if *visibility != Visibility::Inherited {
                                *visibility = Visibility::Inherited;
                            }
                            if let Some(mut layers) = layers {
                                if *layers != shadow_layer {
                                    *layers = shadow_layer.clone();
                                }
                            } else {
                                commands.entity(entity).insert(shadow_layer.clone());
                            }
                        }
                        PropVisState::Hidden => {
                            if *visibility != Visibility::Hidden {
                                *visibility = Visibility::Hidden;
                            }
                        }
                    }
                }
            }
        }
    }

    let AreaMaterials {
        install,
        enabled,
        decode_budget,
        counts,
        cost,
        last_report,
        decoding: decoding_tasks,
        decoded: decoded_names,
        ..
    } = &mut **area;
    let mut untextured: std::collections::HashSet<Entity> = cache
        .to_reveal
        .iter()
        .filter(|prop| !prop.out_of_frame)
        .map(|prop| prop.entity)
        .collect();
    let pace = Pace::now(untextured.len());
    let remaining_after_budget =
        pace == Pace::Play && *decode_budget > 0 && cache.to_reveal.len() > *decode_budget;
    if remaining_after_budget {
        cache
            .to_reveal
            .select_nth_unstable_by(*decode_budget - 1, WaitingProp::order);
        cache.to_reveal.truncate(*decode_budget);
    } else if pace != Pace::Play {
        cache.to_reveal.sort_unstable_by(WaitingProp::order);
    }
    cache.had_pending_reveals = remaining_after_budget || !decoding_tasks.is_empty();
    let sync = sync_materials();
    for idx in 0..cache.to_reveal.len() {
        let WaitingProp {
            entity,
            at: cache_idx,
            ..
        } = cache.to_reveal[idx];
        let Ok((_, _, _, _, _, Some(Reveal(name)), _, _)) = props.get(entity) else {
            cache.has_reveal[cache_idx] = false;
            untextured.remove(&entity);
            continue;
        };
        let name = name.clone();
        // Not decoded yet: a worker decodes its maps and prebuilds mip chains,
        // and the prop stays as it is until then (`OPENHERO_SYNC_MATERIALS=1`
        // decodes in `drain_pending_prop_materials`).
        if !decoded_names.contains(&name) && !sync {
            let already_in_flight = decoding_tasks.contains_key(&name)
                || pending
                    .as_deref()
                    .is_some_and(|p| p.mat_decode_tasks.contains_key(&name));
            if !already_in_flight
                && let Some(pending_res) = pending.as_deref_mut()
                && decoding_tasks.len() + pending_res.mat_decode_tasks.len() < pace.decodes()
            {
                pending_res.mat_decode_tasks.insert(
                    name.clone(),
                    spawn_prop_material_decode(pace, install.clone(), name),
                );
            }
            cache.had_pending_reveals = true;
            continue;
        }
        if let Some(pending) = pending.as_deref_mut() {
            pending.reveals.push((entity, name));
            cache.has_reveal[cache_idx] = false;
        }
    }
    if let Some(pending) = pending.as_deref_mut() {
        // A prop that is in `reveals` since an earlier pass still counts.
        if let Some(before) = &pending.untextured {
            let queued = pending.reveals.iter().map(|(entity, _)| *entity);
            untextured.extend(queued.filter(|entity| before.contains(entity)));
        }
        pending.untextured = Some(untextured);
    }
    if *enabled {
        let pass = started.elapsed();
        cost.sample(pass.as_secs_f32() * 1000.0);
        let now = (hidden, in_view, away);
        if now != *counts || started.duration_since(*last_report).as_secs_f32() >= 0.5 {
            *counts = now;
            *last_report = started;
            if let Some(pending) = pending.as_deref_mut() {
                pending.logs.push((
                    "occlusion: ",
                    cost.line(hidden, in_view, away, occluder_count),
                ));
            }
        }
    }
}

/// The meshes of a prop's levels of detail, a box around all of them, and
/// which part is the finest.
type CollapsedLevels = (
    [Option<Handle<Mesh>>; LEVELS],
    Option<bevy::camera::primitives::Aabb>,
    usize,
);

/// Puts the levels of detail of one placement and material on one entity (a
/// [`PropLod`]), when each level has one part at most. The box is around every
/// level, so frustum culling stays right after a swap.
///
/// `reached` marks the levels the model draws at some distance. The material
/// must have a part at each of them: one that is missing from a level is not
/// drawn there, and its parts stay entities of their own. `part_idx` is the
/// first of the parts met, and the others are marked in `consumed_lod_parts`.
/// `inspect` gives a part's material, its level if it is ever drawn, its mesh
/// and its box.
fn try_collapse_prop_lod<'a, F>(
    part_idx: usize,
    part_material: Option<&str>,
    sibling_indices: &[usize],
    consumed_lod_parts: &mut [bool],
    reached: [bool; LEVELS],
    mut inspect: F,
) -> Option<CollapsedLevels>
where
    F: FnMut(
        usize,
    ) -> (
        Option<&'a str>,
        Option<usize>,
        Handle<Mesh>,
        Option<bevy::camera::primitives::Aabb>,
    ),
{
    let mut found: [Option<usize>; LEVELS] = [None; LEVELS];
    let mut levels: [Option<Handle<Mesh>>; LEVELS] = Default::default();
    let mut union_aabb: Option<bevy::camera::primitives::Aabb> = None;
    for &sib_idx in sibling_indices {
        let (sib_mat, sib_level, sib_handle, sib_aabb) = inspect(sib_idx);
        if sib_mat != part_material {
            continue;
        }
        let Some(level) = sib_level.filter(|&l| l < LEVELS) else {
            continue;
        };
        if found[level].replace(sib_idx).is_some() {
            return None;
        }
        levels[level] = Some(sib_handle);
        union_aabb = match (union_aabb, sib_aabb) {
            (Some(a), Some(b)) => Some(bevy::camera::primitives::Aabb::from_min_max(
                Vec3::from(a.min()).min(Vec3::from(b.min())),
                Vec3::from(a.max()).max(Vec3::from(b.max())),
            )),
            (a, b) => a.or(b),
        };
    }
    if (0..LEVELS).any(|level| reached[level] != found[level].is_some())
        || found.iter().flatten().count() < 2
        || !found.contains(&Some(part_idx))
    {
        return None;
    }
    for &idx in found.iter().flatten() {
        if idx != part_idx {
            consumed_lod_parts[idx] = true;
        }
    }
    let finest = found.iter().flatten().next().copied()?;
    Some((levels, union_aabb, finest))
}

/// Hands the diffuse of a prop's material to the mip stream when a worker cut
/// it to a tail, and counts the material's other maps, which stay at full size.
/// Every tail must be registered here, because nothing else can bring its full
/// image back.
fn register_prop_mip_stream(
    entity: Entity,
    mat_name: &str,
    mat_handle: &Handle<StandardMaterial>,
    materials: &Assets<StandardMaterial>,
    images: &Assets<Image>,
    mip_stream: Option<&mut crate::uploads::MipStreamState>,
    vram_tracker: Option<&mut crate::uploads::TextureVramTracker>,
) {
    let (Some(ms), Some(tracker)) = (mip_stream, vram_tracker) else {
        return;
    };
    let Some(mat) = materials.get(mat_handle) else {
        return;
    };
    if let Some(base_tex) = mat.base_color_texture.as_ref() {
        let id = base_tex.id();
        if let Some(tail) = ms.tails.remove(mat_name) {
            ms.register(id, tail, images.get(base_tex), tracker);
        }
        // Linked even while the image is not registered, because another
        // material that shares it may register it later.
        ms.link_entity_image(entity, id);
    }
    // The maps the world shaders sample past the `StandardMaterial`.
    if let Some(surface) = viewer::world_surface::surface(mat_handle.id()) {
        for (map, tex) in [
            (SurfaceMap::Gloss, surface.gloss.as_ref()),
            (SurfaceMap::Detail, surface.detail.as_ref()),
        ] {
            let Some(tex) = tex else {
                continue;
            };
            if let Some(tail) = ms.tails.remove(&map.tail_name(mat_name)) {
                ms.register(tex.id(), tail, images.get(tex), tracker);
            }
            ms.link_entity_image(entity, tex.id());
        }
        let layers = surface.layers.as_ref();
        for tex in [
            surface.gloss.as_ref(),
            surface.detail.as_ref(),
            layers.and_then(|l| l.diffuse2.as_ref()),
            layers.and_then(|l| l.normal2.as_ref()),
            layers.and_then(|l| l.gloss2.as_ref()),
            layers.and_then(|l| l.mask2.as_ref()),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(img) = images.get(tex) {
                ms.count_fixed(tex.id(), img, tracker);
            }
        }
    }
    for tex in [
        mat.base_color_texture.as_ref(),
        mat.normal_map_texture.as_ref(),
        mat.metallic_roughness_texture.as_ref(),
        mat.emissive_texture.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(img) = images.get(tex) {
            ms.count_fixed(tex.id(), img, tracker);
        }
    }
}

/// Whether a prop waits for its material, or a worker decodes one.
fn props_wait(pending: &PendingPropMaterials) -> bool {
    !pending.chunk_materials.is_empty()
        || !pending.reveals.is_empty()
        || !pending.mat_decode_tasks.is_empty()
}

/// Frees the decoded textures of the props that have their materials. The GPU
/// has its own copy of each. A worker decodes every prop material that comes
/// later in a library of its own, so it never looked for them here. A
/// background thread frees the memory, because that can take several
/// milliseconds for an area's worth of textures.
fn release_prop_textures(library: &mut viewer::materials::Library) {
    let released = library.release_built();
    let bytes = released.bytes;
    if bytes == 0 {
        return;
    }
    match bevy::tasks::AsyncComputeTaskPool::try_get() {
        Some(pool) => pool.spawn(async move { drop(released) }).detach(),
        None => drop(released),
    }
    let megabytes = bytes as f64 / 1.0e6;
    if megabytes >= 10.0 {
        info!("perf: released {megabytes:.0} MB of prop textures from system memory");
    } else {
        debug!("perf: released {megabytes:.1} MB of prop textures from system memory");
    }
}

/// Applies queued prop materials, finishes background material/image decode
/// tasks, and flushes occlusion/material status logs. Guarded by
/// [`has_pending_prop_materials`] so steady-state frames never lock
/// `ResMut<Assets<StandardMaterial>>`, `ResMut<Assets<Image>>`, or `ResMut<Game>`.
#[allow(clippy::too_many_arguments)]
pub fn drain_pending_prop_materials(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut area: Option<ResMut<AreaMaterials>>,
    mut pending: ResMut<PendingPropMaterials>,
    mut rebind: viewer::materials::RebindMaterials,
    mut images: ResMut<Assets<Image>>,
    mut mip_stream: Option<ResMut<crate::uploads::MipStreamState>>,
    mut vram_tracker: Option<ResMut<crate::uploads::TextureVramTracker>>,
) {
    let _slow = SlowSystem::new("drain_pending_prop_materials");
    let pace = pending.pace();
    let frame_time = pace.frame_time();
    let mut decoding = std::time::Duration::ZERO;
    let mut decoded_maps = 0usize;
    let mut decoded = false;
    let had_props_waiting = props_wait(&pending);

    if let Some(area) = area.as_deref_mut() {
        let AreaMaterials {
            install,
            library,
            reported,
            enabled,
            cost,
            decoding: decoding_tasks,
            decoded: decoded_names,
            ..
        } = area;
        let had_work = had_props_waiting || !decoding_tasks.is_empty();
        // The renderer takes all textures of a frame at once.
        let sent_before = library.sent_bytes();
        let frame_bytes = pace.frame_bytes();

        // Apply non-deferred chunk prop materials queued by `stream_prop_chunks` within budget.
        let mut applied_chunks = 0usize;
        for (idx, (entity, name)) in pending.chunk_materials.iter().enumerate() {
            if decoding >= frame_time {
                break;
            }
            // Its chunk was unloaded while it waited.
            if commands.get_entity(*entity).is_err() {
                applied_chunks = idx + 1;
                continue;
            }
            let step_started = std::time::Instant::now();
            if let Some(mat) = {
                let Some(materials) = rebind.world.standard.as_deref_mut() else {
                    break;
                };
                library.named(install, name, materials, &mut images)
            } {
                if let Some(materials) = rebind.world.standard.as_deref() {
                    register_prop_mip_stream(
                        *entity,
                        name,
                        &mat,
                        materials,
                        &images,
                        mip_stream.as_deref_mut(),
                        vram_tracker.as_deref_mut(),
                    );
                }
                commands.entity(*entity).try_insert(MeshMaterial3d(mat));
            }
            decoding += step_started.elapsed();
            applied_chunks = idx + 1;
        }
        if applied_chunks > 0 {
            pending.chunk_materials.drain(..applied_chunks);
        }

        // Poll finished background map decode workers within `frame_time`.
        let mut finished_names: Vec<String> = Vec::new();
        for (name, task) in decoding_tasks.iter_mut() {
            let step_started = std::time::Instant::now();
            if let Some(made) = bevy::tasks::block_on(bevy::tasks::poll_once(task)) {
                let before = library.textures_read();
                library.absorb_gpu_images(made.gpu_images);
                library.absorb_with_images(vec![made.library], made.images);
                decoded_maps += library.textures_read() - before;
                finished_names.push(name.clone());
                decoding += step_started.elapsed();
                if decoding >= frame_time {
                    break;
                }
            }
        }
        if !finished_names.is_empty() {
            decoded = true;
            for name in finished_names {
                decoding_tasks.remove(&name);
                decoded_names.insert(name);
            }
        }

        // Poll worker-sliced material decode tasks within `frame_time`.
        let mut finished_sliced: Vec<String> = Vec::new();
        for (name, task) in pending.mat_decode_tasks.iter_mut() {
            if decoding >= frame_time {
                break;
            }
            let step_started = std::time::Instant::now();
            if let Some(DecodedPropWithTail {
                made,
                tail,
                surface_tails,
            }) = bevy::tasks::block_on(bevy::tasks::poll_once(task))
            {
                if let Some(ms) = mip_stream.as_deref_mut() {
                    if let Some(tail) = tail {
                        ms.add_tail(name, tail);
                    }
                    for (map, tail) in surface_tails {
                        ms.add_tail(&map.tail_name(name), tail);
                    }
                }
                let before = library.textures_read();
                library.absorb_gpu_images(made.gpu_images);
                library.absorb_with_images(vec![made.library], made.images);
                decoded_maps += library.textures_read() - before;
                finished_sliced.push(name.clone());
                decoding += step_started.elapsed();
            }
        }
        if !finished_sliced.is_empty() {
            decoded = true;
            for name in finished_sliced {
                pending.mat_decode_tasks.remove(&name);
                decoded_names.insert(name);
            }
        }

        // Apply queued reveals within `frame_time` and `frame_bytes`.
        let mut applied = 0usize;
        for (idx, (entity, name)) in pending.reveals.iter().enumerate() {
            if decoding >= frame_time || library.sent_bytes() - sent_before >= frame_bytes {
                break;
            }
            // Its chunk was unloaded while it waited.
            if commands.get_entity(*entity).is_err() {
                applied = idx + 1;
                continue;
            }
            let before = library.textures_read();
            let look = std::time::Instant::now();
            if let Some(material) = {
                let Some(materials) = rebind.world.standard.as_deref_mut() else {
                    continue;
                };
                library.named(install, name, materials, &mut images)
            } {
                if let Some(materials) = rebind.world.standard.as_deref() {
                    register_prop_mip_stream(
                        *entity,
                        name,
                        &material,
                        materials,
                        &images,
                        mip_stream.as_deref_mut(),
                        vram_tracker.as_deref_mut(),
                    );
                }
                commands
                    .entity(*entity)
                    .try_remove::<viewer::uber::PendingReveal>()
                    .try_remove::<MeshMaterial3d<viewer::uber::UberMaterial>>();
                if library.is_vegetation(&material) {
                    commands
                        .entity(*entity)
                        .try_insert(viewer::vegetation::VegetationMesh);
                } else if library.is_glass(&material) {
                    commands
                        .entity(*entity)
                        .try_insert(viewer::glass::GlassMesh);
                } else if library.is_ice(&material) {
                    commands.entity(*entity).try_insert(viewer::ice::IceMesh);
                } else if library.is_skydome(&material) {
                    commands
                        .entity(*entity)
                        .try_insert(viewer::skydome::SkydomeMesh);
                } else if let Some(fade) = library.opacity_fade(&material) {
                    commands
                        .entity(*entity)
                        .try_insert(viewer::opacity_fade::OpacityFadeMesh(fade));
                }
                commands
                    .entity(*entity)
                    .try_insert(MeshMaterial3d(material));
            }
            commands.entity(*entity).try_remove::<Reveal>();
            decoding += look.elapsed();
            decoded_maps += library.textures_read() - before;
            decoded = true;
            applied = idx + 1;
        }
        if applied > 0 {
            let PendingPropMaterials {
                reveals,
                untextured,
                ..
            } = &mut *pending;
            for (entity, _) in reveals.drain(..applied) {
                if let Some(untextured) = untextured {
                    untextured.remove(&entity);
                }
            }
        }

        if decoded && library.textures_read() != *reported {
            *reported = library.textures_read();
            log_line(&mut game, "materials: ", library.report());
        }
        if *enabled && decoded_maps > 0 {
            cost.decoded(decoded_maps, decoding.as_secs_f64() * 1000.0);
        }
        // An area whose chunks decode on this thread keeps its textures,
        // because the next chunk would read the shared ones again here.
        if had_work
            && !props_wait(&pending)
            && decoding_tasks.is_empty()
            && applied_chunks == 0
            && !sync_materials()
        {
            release_prop_textures(library);
        }
    } else {
        pending.chunk_materials.clear();
        pending.reveals.clear();
        pending.untextured = None;
    }

    for (prefix, line) in pending.logs.drain(..) {
        log_line(&mut game, prefix, line);
    }
    if let (Some(mip_stream), Some(tracker)) =
        (mip_stream.as_deref_mut(), vram_tracker.as_deref_mut())
    {
        tracker.sync_render_targets(&images);
        mip_stream.step(
            area.as_deref().map(|a| &a.install),
            tracker,
            &mut images,
            pace.frame_bytes(),
        );
        mip_stream.flush_material_rebinds(&mut rebind);
    }
}

/// Switches distant `.hms` terrain tiles to their coarser LOD mesh and hides
/// tiles beyond the outdoor terrain draw distance.
pub fn update_terrain_lod(
    camera: Query<&Transform, With<MainCamera>>,
    pending: Option<Res<PendingPropMaterials>>,
    mut tiles: Query<(&mut TerrainTile, &mut Mesh3d, &mut Visibility)>,
    mut last_eye: Local<Option<Vec3>>,
    mut last_hide_outdoor: Local<bool>,
) {
    let _slow = SlowSystem::new("update_terrain_lod");
    let Ok(cam) = camera.single() else {
        return;
    };
    if tiles.is_empty() {
        return;
    }
    let hide_outdoor = pending.as_deref().is_some_and(|p| p.hide_outdoor);
    let eye = cam.translation;
    if *last_hide_outdoor == hide_outdoor
        && last_eye.is_some_and(|prev| prev.distance_squared(eye) < 16.0)
    {
        return;
    }
    *last_hide_outdoor = hide_outdoor;
    *last_eye = Some(eye);
    const TERRAIN_HYSTERESIS_M: f32 = 20.0;
    let max_dist = terrain_draw_distance();
    let (show_sq, hide_sq) = if max_dist > 0.0 {
        (
            Some(max_dist * max_dist),
            Some((max_dist + TERRAIN_HYSTERESIS_M) * (max_dist + TERRAIN_HYSTERESIS_M)),
        )
    } else {
        (None, None)
    };
    let eye_arr = eye.to_array();
    for (mut tile, mut mesh, mut vis) in &mut tiles {
        let d2 = tile.bounds.distance_sq(eye_arr);
        let visible = !hide_outdoor
            && match (*vis, show_sq, hide_sq) {
                (Visibility::Hidden, Some(show), _) => d2 <= show,
                (_, _, Some(hide)) => d2 <= hide,
                _ => true,
            };
        let wanted_vis = if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != wanted_vis {
            *vis = wanted_vis;
        }
        if !visible {
            continue;
        }
        let wanted_lod = tile
            .reduced
            .iter()
            .take_while(|(from, _)| d2 > from * from)
            .count();
        if wanted_lod != usize::from(tile.lod) {
            mesh.0 = match wanted_lod.checked_sub(1) {
                Some(level) => tile.reduced[level].1.clone(),
                None => tile.fine.clone(),
            };
            tile.lod = wanted_lod as u8;
        }
    }
}

#[derive(Default)]
pub struct StagedLookAssets {
    pub libraries: Vec<swtor_world::materials::Library>,
    pub images: Vec<((usize, bool), Image)>,
    pub gpu_images: Vec<((usize, bool), Image)>,
    pub skins: Vec<viewer::materials::PreparedSkin>,
}

/// Lets the loading threads use every core behind a loading screen, and holds
/// them back while the player is playing.
pub fn hold_back_loading_in_play(loading: Query<(), With<LoadingScreen>>) {
    tor_vfs::priority::set_playing(loading.is_empty());
}

/// When a person's turn to be dressed comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Turn {
    /// A scene or the loading screen waits for this person.
    Awaited,
    InSight,
    /// The player's missions hide this person. The body is still made, because
    /// a scene can use it and the next step of a mission can show it.
    Hidden,
}

impl Turn {
    /// The turn of `spawner`. `first` has the names of those somebody waits for.
    fn of(
        spawner: &viewer::model::Spawner,
        first: &std::collections::HashSet<String>,
        game: &Game,
    ) -> Self {
        if first.contains(&spawner.name) {
            return Self::Awaited;
        }
        let place = move_points::NpcPlace::of(spawner).0;
        let hidden = game
            .npcs
            .iter()
            .any(|npc| npc.phased_out && npc.position == place && npc.record == spawner.fqn);
        if hidden { Self::Hidden } else { Self::InSight }
    }

    /// How many workers may read looks at the same time when this person's
    /// look is next. Nobody misses a hidden person, so those are read one
    /// after the other. So are people whom a loading screen does not wait
    /// for, because the same threads load what it does wait for.
    fn workers(self, pace: Pace) -> usize {
        match (self, pace) {
            (Self::Awaited, _) | (Self::InSight, Pace::Play | Pace::Hurry) => 3,
            (Self::InSight, Pace::Loading) | (Self::Hidden, _) => 1,
        }
    }
}

/// Streams deferred creature spawners into the scene as the player approaches
/// them, dressing at most a small budget per frame so large hubs and planets
/// stay smooth while walking. People whom the player's missions hide come last.
#[allow(clippy::too_many_arguments)]
pub fn stream_area_npcs(
    mut commands: Commands,
    mut game: ResMut<Game>,
    walk: Option<Res<Walk>>,
    camera: Query<&Transform, With<MainCamera>>,
    area_lighting: Option<Res<AreaLighting>>,
    room_ramps: Option<Res<viewer::uber::SwtorRoomRamps>>,
    mut pending: Option<ResMut<PendingAreaNpcs>>,
    mut pending_enemies: Option<ResMut<openhero_state::PendingAreaEnemies>>,
    area_patrols: Option<Res<AreaNpcPatrols>>,
    mut speaker_aliases: Option<ResMut<SpeakerAliases>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    (phase_state, mut quest_index, area_play, uploads, loading): (
        Option<Res<openhero_state::phases::PhaseState>>,
        Option<ResMut<openhero_state::QuestIndex>>,
        Option<Res<AreaPlay>>,
        Option<ResMut<crate::uploads::StagedUploads>>,
        Query<(), With<LoadingScreen>>,
    ),
    mut staged_assets: Local<std::collections::HashMap<String, StagedLookAssets>>,
) {
    let _slow = SlowSystem::new("stream_area_npcs");
    let Some(pending) = pending.as_deref_mut() else {
        return;
    };
    if pending.pending.is_empty() {
        release_look_textures(pending);
        return;
    }
    let origin = if let Some(walk) = walk.as_deref() {
        viewer::area_to_bevy(walk.motion.feet)
    } else if let Ok(cam) = camera.single() {
        cam.translation
    } else {
        return;
    };
    let r2 = pending.stream_radius * pending.stream_radius;
    let first = &pending.first;
    let mut ready_indices: Vec<(usize, f32, Turn)> = pending
        .pending
        .iter()
        .enumerate()
        .filter_map(|(idx, s)| {
            let d2 = Vec3::from(s.position).distance_squared(origin);
            (d2 <= r2).then(|| (idx, d2, Turn::of(s, first, &game)))
        })
        .collect();
    // The loading screen waits for the arrival's NPCs. One that the player
    // has walked away from is not dressed any more, so the screen would wait
    // its full ten seconds for it.
    if !pending.arrival.is_empty() {
        let near: std::collections::HashSet<&str> = ready_indices
            .iter()
            .map(|(idx, ..)| pending.pending[*idx].name.as_str())
            .collect();
        pending.arrival.retain(|name| near.contains(name.as_str()));
    }
    if ready_indices.is_empty() {
        release_look_textures(pending);
        return;
    }
    // By their turn, and the nearest first.
    ready_indices.sort_by(|a, b| a.2.cmp(&b.2).then(a.1.total_cmp(&b.1)));
    // One a frame in play: with its look read on a worker, dressing an NPC
    // still costs 30-50 ms (its meshes, images and handles), so two a frame
    // doubled the hitch. Nobody sees a hitch behind a loading screen, and
    // every frame takes its time for everything else as well.
    let (pace, most, budget) = if loading.is_empty() {
        (Pace::Play, 1, std::time::Duration::from_millis(6))
    } else {
        (Pace::Loading, 8, std::time::Duration::from_millis(40))
    };
    let started = std::time::Instant::now();
    let mut to_remove: Vec<usize> = Vec::new();
    let mut fallback_aliases = std::collections::HashMap::new();
    let aliases_map = speaker_aliases
        .as_deref_mut()
        .map(|a| &mut a.0)
        .unwrap_or(&mut fallback_aliases);
    let PendingAreaNpcs {
        install,
        catalog,
        pending: list,
        looks_enabled,
        sets,
        clip_names,
        shared_clip_names,
        placed_looks,
        look_library,
        mesh_cache,
        reading,
        read,
        prepared,
        arrival,
        ..
    } = pending;
    let mut steps = openhero_state::SlowSteps::new("stream_area_npcs");
    // Finished reads: their materials and worker-built geometry join the area state.
    let done: Vec<String> = reading
        .iter_mut()
        .filter_map(|(name, task)| {
            bevy::tasks::block_on(bevy::tasks::poll_once(task)).map(|made| {
                staged_assets.insert(
                    name.clone(),
                    StagedLookAssets {
                        libraries: made.libraries.into_iter().map(|(lib, _)| lib).collect(),
                        images: made.images,
                        gpu_images: made.gpu_images,
                        skins: made.skins,
                    },
                );
                if let Some((body, set, names)) = made.body {
                    if clip_names.is_none() {
                        *clip_names = Some((*names).clone());
                        *shared_clip_names = Some(names);
                    }
                    // Errors are left for `body_set`, which logs why.
                    if let Ok(set) = set {
                        sets.entry(body).or_insert(Some(set));
                    }
                }
                read.insert(name.clone(), made.look);
                prepared.insert(name.clone(), made.prepared);
                name.clone()
            })
        })
        .collect();
    for name in done {
        reading.remove(&name);
    }
    steps.mark("taking finished reads");
    // The nearest NPCs whose look or geometry is not prepared yet: start their workers.
    if *looks_enabled && !sync_materials() {
        // Listed for the first worker of the frame, and not at all in a frame
        // that starts none.
        let mut cached_mesh_keys: Option<std::collections::HashSet<(String, String)>> = None;
        for (idx, _, turn) in ready_indices.iter().take(8) {
            let spawner = &list[*idx];
            let key = spawner_look_key(spawner);
            if reading.contains_key(&key) || reading.len() >= turn.workers(pace) {
                continue;
            }
            if let Some(existing) = read.get(&key) {
                let Ok(existing_look) = existing else {
                    continue;
                };
                if prepared.contains_key(&key) {
                    continue;
                }
                let install = install.clone();
                let mut look_clone = existing_look.clone();
                let cached_keys = cached_mesh_keys
                    .get_or_insert_with(|| mesh_cache.mesh_keys())
                    .clone();
                let pre_set = sets
                    .get(&look_clone.outfit.body_type)
                    .and_then(|s| s.as_ref())
                    .cloned();
                let known_body = sets.contains_key(&look_clone.outfit.body_type);
                let names = shared_clip_names.clone();
                reading.insert(
                    key,
                    pace.spawn(async move {
                        if look_clone.prefetched_models.is_empty() {
                            viewer_bodies::prefetch_look_models(&install, &mut look_clone);
                        }
                        let body_type = look_clone.outfit.body_type.clone();
                        let set_res = match pre_set {
                            Some(s) => Ok(s),
                            None => viewer_bodies::cached_body_set(&install, &body_type),
                        };
                        let prepared_geo = set_res.as_ref().ok().map(|set| {
                            viewer_bodies::prepare_npc_geometry_with_set(
                                &install,
                                &look_clone,
                                set.clone(),
                                &cached_keys,
                            )
                        });
                        let body = (!known_body).then(|| {
                            let names = names.unwrap_or_else(|| {
                                std::sync::Arc::new(
                                    viewer_bodies::cached_clip_names(&install).to_string(),
                                )
                            });
                            (body_type, set_res, names)
                        });
                        NpcLookRead {
                            look: Ok(look_clone),
                            libraries: Vec::new(),
                            skins: Vec::new(),
                            images: Vec::new(),
                            gpu_images: Vec::new(),
                            body,
                            prepared: prepared_geo,
                        }
                    }),
                );
                continue;
            }
            let (install, catalog, spawner) = (install.clone(), catalog.clone(), spawner.clone());
            let known_sets: std::collections::HashMap<String, std::sync::Arc<AnimationSet>> = sets
                .iter()
                .filter_map(|(k, v)| v.as_ref().map(|s| (k.clone(), s.clone())))
                .collect();
            let known_keys: std::collections::HashSet<String> = sets.keys().cloned().collect();
            let names = shared_clip_names.clone();
            let built_skins = look_library.built_skins();
            let cached_keys = cached_mesh_keys
                .get_or_insert_with(|| mesh_cache.mesh_keys())
                .clone();
            reading.insert(
                key,
                pace.spawn(async move {
                    let mut look = viewer_bodies::read_area_look(&install, &catalog, &spawner);
                    if let Ok(ref mut l) = look {
                        viewer_bodies::prefetch_look_models(&install, l);
                    }
                    let jobs: Vec<_> = look.as_ref().map(|l| l.material_jobs()).unwrap_or_default();
                    // The same cap the dressing asks for
                    // (`Library::at_dressed`), so the dressing finds these
                    // materials instead of decoding them again.
                    let libraries = viewer_bodies::decode_look_materials_capped(
                        &install,
                        &jobs,
                        viewer::materials::HEAD_MAX_SIDE,
                    );
                    let skins = look
                        .as_ref()
                        .map(|l| {
                            viewer_bodies::prepare_look_skins(
                                &install,
                                l,
                                libraries.iter().map(|(lib, _)| lib),
                                &built_skins,
                            )
                        })
                        .unwrap_or_default();
                    let images =
                        viewer::materials::prebuild_images(libraries.iter().map(|(lib, _)| lib));
                    let gpu_images = viewer::materials::prebuild_gpu_images(
                        libraries.iter().map(|(lib, _)| lib),
                    );
                    let mut prepared_geo = None;
                    let body = match look.as_ref() {
                        Ok(l) => {
                            let body_type = l.outfit.body_type.clone();
                            let set_res = match known_sets.get(&body_type).cloned() {
                                Some(s) => Ok(s),
                                None => viewer_bodies::cached_body_set(&install, &body_type),
                            };
                            if let Ok(ref set) = set_res {
                                prepared_geo = Some(viewer_bodies::prepare_npc_geometry_with_set(
                                    &install,
                                    l,
                                    set.clone(),
                                    &cached_keys,
                                ));
                            }
                            (!known_keys.contains(&body_type)).then(|| {
                                let names = names.unwrap_or_else(|| {
                                    std::sync::Arc::new(
                                        viewer_bodies::cached_clip_names(&install).to_string(),
                                    )
                                });
                                (body_type, set_res, names)
                            })
                        }
                        Err(_) => None,
                    };
                    NpcLookRead {
                        look,
                        libraries,
                        skins,
                        images,
                        gpu_images,
                        body,
                        prepared: prepared_geo,
                    }
                }),
            );
        }
    }
    steps.mark("starting reads");
    // While the player plays, the textures of a dressed person go to the
    // graphics chip a little each frame. No loading screen hides a long frame
    // then.
    let mut uploads = uploads.filter(|_| loading.is_empty());
    let queue_full = uploads.as_ref().is_some_and(|u| u.worn_queue_is_full());
    for (idx, ..) in ready_indices.into_iter().take(8) {
        if to_remove.len() >= most || queue_full {
            break;
        }
        let spawner = &list[idx];
        let key = spawner_look_key(spawner);
        // Its look or geometry is still being prepared: dressed in a later frame.
        if *looks_enabled
            && !sync_materials()
            && (!read.contains_key(&key)
                || (read.get(&key).is_some_and(|r| r.is_ok()) && !prepared.contains_key(&key)))
        {
            continue;
        }
        let early = read.get(&key).and_then(|r| r.as_ref().ok());
        let prep = prepared
            .remove(&key)
            .flatten()
            .filter(|p| early.is_some_and(|l| p.body_type == l.outfit.body_type));
        if let Some(staged) = staged_assets.remove(&key) {
            look_library.absorb_gpu_images(staged.gpu_images);
            look_library.absorb_with_images(staged.libraries, staged.images);
            look_library.add_prepared(staged.skins);
        }
        steps.mark("taking textures");
        let missions_ref = quest_index.as_deref_mut().and_then(|q| q.loaded());
        let allow_dedup = spawner_allows_look_dedup(spawner, &game, missions_ref);
        steps.mark("its missions");
        let images_before = uploads
            .is_some()
            .then(|| crate::uploads::ImagesBefore::take(&images));
        let outcome = if *looks_enabled {
            match (early, prep) {
                (Some(look), Some(prep)) => viewer_bodies::dress_area_npc_prepared(
                    &mut commands,
                    &mut game,
                    install,
                    spawner,
                    look,
                    prep,
                    sets,
                    placed_looks,
                    aliases_map,
                    look_library,
                    mesh_cache,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    allow_dedup,
                ),
                _ => viewer_bodies::dress_area_npc_cached(
                    &mut commands,
                    &mut game,
                    install,
                    catalog,
                    spawner,
                    early,
                    sets,
                    clip_names,
                    placed_looks,
                    aliases_map,
                    look_library,
                    mesh_cache,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    allow_dedup,
                ),
            }
        } else {
            viewer_bodies::DressAreaOutcome::Failed
        };
        steps.mark("dressing");
        if let (Some(uploads), Some(before)) = (uploads.as_deref_mut(), &images_before) {
            crate::uploads::stage_worn(before, &mut images, uploads);
        }
        steps.mark("setting its textures aside");
        let spawned_entity = match outcome {
            viewer_bodies::DressAreaOutcome::Spawned(entity) => Some(entity),
            viewer_bodies::DressAreaOutcome::Deduplicated => None,
            viewer_bodies::DressAreaOutcome::Failed => {
                if !catalog.spawns_nothing(install, spawner) {
                    Some(spawn_area_npc(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        None,
                        spawner,
                        None,
                    ))
                } else {
                    None
                }
            }
        };
        if let Some(entity) = spawned_entity {
            commands
                .entity(entity)
                .insert(move_points::NpcPlace::of(spawner));
            let area_id = area_play.as_deref().map_or("", |a| a.id.as_str());
            let pctx = build_player_phase_context(
                &game,
                area_id,
                missions_ref,
                Some(install),
                Some(catalog),
                phase_state.as_deref(),
            );
            steps.mark("the player's phase");
            let quest_step_refs = pctx.quest_step_refs();
            if !eval_spawner_visibility_at_spawn(
                install,
                catalog,
                spawner,
                area_id,
                &game,
                phase_state.as_deref(),
                missions_ref,
                &pctx,
                &quest_step_refs,
            ) {
                hide_at_spawn(&mut commands, entity, spawner, (install, catalog));
                phase_out_npcs(&mut game, spawner, phase_state.as_deref());
            }
            // A ship is larger than the way it waits below the floor, so it
            // would reach into the room. The scene shows it when it places it,
            // and hides it again at its end.
            if waits_for_scene(spawner) {
                commands
                    .entity(entity)
                    .try_insert(Visibility::Hidden)
                    .try_remove::<HiddenAtSpawn>();
            }
            steps.mark("whether it shows");
            if let Some(ramps) = room_ramps.as_deref() {
                let handle = viewer_lighting::resolve_npc_room_handle(
                    None,
                    Vec3::from(spawner.position),
                    area_lighting.as_deref(),
                    ramps,
                );
                commands
                    .entity(entity)
                    .insert(viewer::uber::RoomLighting(handle));
            }
            if let Some(ap) = area_patrols.as_deref() {
                attach_npc_patrol(&mut commands, entity, spawner, &ap.0, (install, catalog));
            }
            attach_placed_idle(&mut commands, entity, spawner, (install, catalog));
            if let Some(enemies) = pending_enemies.as_deref_mut() {
                enemies.queue.push((entity, spawner.clone()));
            } else {
                commands.insert_resource(openhero_state::PendingAreaEnemies {
                    queue: vec![(entity, spawner.clone())],
                    ..Default::default()
                });
            }
        }
        to_remove.push(idx);
        if started.elapsed() >= budget {
            break;
        }
    }
    steps.mark("room, patrol and enemy");
    let dressed_any = !to_remove.is_empty();
    to_remove.sort_unstable_by(|a, b| b.cmp(a));
    for idx in to_remove {
        let gone = list.swap_remove(idx);
        let key = spawner_look_key(&gone);
        arrival.remove(&gone.name);
        read.remove(&key);
        prepared.remove(&key);
        staged_assets.remove(&key);
    }
    // The loading screen's worker decoded the textures of every arrival NPC
    // together. Freeing them after the first one would make this thread
    // decode the rest again, at 100 to 350 ms a head.
    if dressed_any && arrival.is_empty() && look_library.holds_decoded() {
        let bytes = look_library.release_decoded();
        bevy::log::debug!(
            "perf: released {:.0} MB of NPC look textures from system memory after dressing NPC",
            bytes as f64 / 1.0e6
        );
    }
    steps.mark("releasing textures");
}

/// Frees the NPC look textures held in system memory once no NPC in range
/// waits to be dressed and no look is being read on a worker. The GPU keeps
/// its copy of every texture a dressed NPC wears. Without this, every texture
/// decoded for every NPC stayed in memory until the area was left.
fn release_look_textures(pending: &mut PendingAreaNpcs) {
    if !pending.reading.is_empty() || !pending.look_library.holds_decoded() {
        return;
    }
    let bytes = pending.look_library.release_decoded();
    bevy::log::info!(
        "perf: released {:.0} MB of NPC look textures from system memory",
        bytes as f64 / 1.0e6
    );
}

/// Assigns per-room [`viewer::uber::RoomLighting`] handles to any newly spawned
/// [`AreaNpc`] that does not already carry one (such as conversation cast NPCs
/// dressed by `viewer_talk`), so every NPC shades with its owning room's ramp
/// and fog instead of sharing the player's global ramp.
pub fn assign_npc_room_lighting(
    mut commands: Commands,
    npcs: Query<(Entity, &Transform), (Added<AreaNpc>, Without<viewer::uber::RoomLighting>)>,
    area_lighting: Option<Res<AreaLighting>>,
    room_ramps: Option<Res<viewer::uber::SwtorRoomRamps>>,
) {
    let Some(ramps) = room_ramps.as_deref() else {
        return;
    };
    for (entity, tf) in &npcs {
        let handle = viewer_lighting::resolve_npc_room_handle(
            None,
            tf.translation,
            area_lighting.as_deref(),
            ramps,
        );
        commands
            .entity(entity)
            .insert(viewer::uber::RoomLighting(handle));
    }
}

/// The room tracker an [`AreaNpc`] is lit by, kept by [`track_npc_rooms`].
#[derive(Component, Clone, Default)]
pub struct NpcRoomZone {
    tracker: swtor_world::lighting::RoomTracker,
    /// Where the NPC stood when a look at their room changed nothing. While
    /// they stand there, another look would change nothing either.
    settled_at: Option<[f32; 3]>,
}

impl NpcRoomZone {
    /// Puts this on the NPC `entity`, who has `before`.
    fn keep(self, commands: &mut Commands, entity: Entity, before: Option<Mut<Self>>) {
        if let Some(mut before) = before {
            *before = self;
        } else {
            commands.entity(entity).insert(self);
        }
    }
}

/// In how many passes of [`track_npc_rooms`] each NPC who stands still is
/// looked at once. A pass comes 4 times a second, so this is every 4 seconds.
/// It finds out when the ground around an NPC changes.
const SETTLED_NPC_PASSES: u32 = 16;

/// Moves each [`AreaNpc`] to the lighting of the room it stands in.
///
/// The game draws every object with the scheme of the room it is in, so an
/// NPC that walks through a doorway takes the next room's lighting at once.
/// Four times a second this picks each NPC's room with the same unified
/// [`swtor_world::lighting::RoomTracker`] rule as the player and cutscene
/// cameras (doorway portals -> floor collider owning room -> sticky room
/// boxes). When the room's lighting differs, it swaps the NPC's
/// [`viewer::uber::RoomLighting`], reusing cached upgraded materials in place
/// or marking the mesh for a one-time rebuild on cache miss.
/// An NPC in Force ghost or stealth rendering is left until that effect ends,
/// because those effects keep their own copy of the materials. A hologram keeps
/// its ordinary materials, so it takes the light of its room too.
#[allow(clippy::type_complexity)]
/// Cached upgraded character material handle keyed by `(SourceMaterial, RoomLighting)`
/// so [`track_npc_rooms`] swaps `MeshMaterial3d` directly in place without
/// `RebuildMaterial` archetype churn.
#[derive(Clone)]
enum CachedNpcMaterial {
    Uber(Handle<viewer::uber::UberMaterial>),
    UberHueable(Handle<viewer::uber_hueable::UberHueableMaterial>),
    Skin(Handle<viewer::skin::SkinMaterial>),
    Hair(Handle<viewer::hair::HairMaterial>),
    Eye(Handle<viewer::eye::EyeMaterial>),
    Garment(Handle<viewer::garment::GarmentMaterial>),
    GarmentScrolling(Handle<viewer::garment_scrolling::GarmentScrollingMaterial>),
    Creature(Handle<viewer::creature::CreatureMaterial>),
    AtlasChar(Handle<viewer::atlas_char::AtlasCharMaterial>),
}

#[derive(Default)]
pub struct NpcRoomMaterialCache {
    entries:
        std::collections::HashMap<(AssetId<StandardMaterial>, AssetId<Image>), CachedNpcMaterial>,
    outdoor_rooms: std::collections::HashSet<String>,
    known_indoor_rooms: std::collections::HashSet<String>,
    room_sets_built: bool,
    generation: u32,
    /// How many times [`track_npc_rooms`] has looked at the NPCs.
    passes: u32,
    /// The rooms or the ground are new, so the next pass looks at everybody.
    look_at_all: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn track_npc_rooms(
    mut commands: Commands,
    time: Res<Time>,
    mut since: Local<f32>,
    mut cache: Local<NpcRoomMaterialCache>,
    area_gen: Option<Res<crate::area_switch::AreaGeneration>>,
    (walk, floor_rooms): (
        Option<Res<viewer::state::Walk>>,
        Option<Res<viewer_lighting::FloorRooms>>,
    ),
    mut npcs: Query<
        (
            Entity,
            &GlobalTransform,
            &mut viewer::uber::RoomLighting,
            Option<&mut NpcRoomZone>,
            Has<viewer::force_ghost::ForceGhostActor>,
            Has<viewer::force_ghost::StealthActor>,
        ),
        With<AreaNpc>,
    >,
    children: Query<&Children>,
    mut sources: Query<(
        &viewer::upgrades::SourceMaterial,
        Option<&mut MeshMaterial3d<viewer::uber::UberMaterial>>,
        Option<&mut MeshMaterial3d<viewer::uber_hueable::UberHueableMaterial>>,
        Option<&mut MeshMaterial3d<viewer::skin::SkinMaterial>>,
        Option<&mut MeshMaterial3d<viewer::hair::HairMaterial>>,
        Option<&mut MeshMaterial3d<viewer::eye::EyeMaterial>>,
        Option<&mut MeshMaterial3d<viewer::garment::GarmentMaterial>>,
        Option<&mut MeshMaterial3d<viewer::garment_scrolling::GarmentScrollingMaterial>>,
        Option<&mut MeshMaterial3d<viewer::creature::CreatureMaterial>>,
        Option<&mut MeshMaterial3d<viewer::atlas_char::AtlasCharMaterial>>,
    )>,
    area_lighting: Option<Res<AreaLighting>>,
    room_ramps: Option<Res<viewer::uber::SwtorRoomRamps>>,
) {
    let cur_gen = area_gen.map_or(0, |g| g.0);
    if cache.generation != cur_gen {
        cache.entries.clear();
        cache.outdoor_rooms.clear();
        cache.known_indoor_rooms.clear();
        cache.room_sets_built = false;
        cache.generation = cur_gen;
    }
    cache.look_at_all |= area_lighting.as_ref().is_some_and(|a| a.is_changed())
        || floor_rooms.as_ref().is_some_and(|f| f.is_changed());
    *since += time.delta_secs();
    if *since < 0.25 {
        return;
    }
    *since = 0.0;
    let (Some(al), Some(ramps)) = (area_lighting.as_deref(), room_ramps.as_deref()) else {
        return;
    };
    if al.zones.is_empty() {
        return;
    }
    cache.passes = cache.passes.wrapping_add(1);
    let look_at_all = std::mem::take(&mut cache.look_at_all);
    if !cache.room_sets_built || area_lighting.as_ref().is_some_and(|a| a.is_changed()) {
        cache.outdoor_rooms.clear();
        cache.known_indoor_rooms.clear();
        for z in &al.zones {
            let key = z.zone.room.to_ascii_lowercase();
            if z.zone.lighting.outdoor {
                cache.outdoor_rooms.insert(key);
            } else {
                cache.known_indoor_rooms.insert(key);
            }
        }
        cache.room_sets_built = true;
    }
    for (entity, tf, mut lighting, zone, ghost, stealth) in &mut npcs {
        let pos = tf.translation();
        let settled = zone.as_ref().and_then(|z| z.settled_at) == Some(pos.to_array());
        let turn = entity.index_u32().wrapping_add(cache.passes) % SETTLED_NPC_PASSES;
        if settled && turn != 0 && !look_at_all {
            continue;
        }
        let floor_room =
            viewer_lighting::floor_room_at(walk.as_deref(), floor_rooms.as_deref(), pos);
        let before = zone.as_ref().map(|z| z.tracker.clone());
        let mut tracker = before.clone().unwrap_or_default();
        let prev_zone = tracker.current_zone.filter(|&z| z < al.zones.len());
        let open_zone = viewer_lighting::open_ground_at(
            walk.as_deref(),
            floor_rooms.as_deref(),
            &cache.outdoor_rooms,
            pos,
        )
        .then(|| {
            swtor_world::lighting::outdoor_room_at(al.zones.iter().map(|z| &z.zone), pos.to_array())
        })
        .flatten();
        if open_zone.is_some() {
            tracker.current_zone = open_zone;
            tracker.last_pos = Some(pos.to_array());
        }
        let Some(idx) = open_zone.or_else(|| {
            tracker.update(
                &al.zones,
                |z| &z.zone,
                &al.portal_quads,
                &cache.outdoor_rooms,
                &cache.known_indoor_rooms,
                pos.to_array(),
                floor_room,
                false,
            )
        }) else {
            let settled = NpcRoomZone {
                tracker: before.unwrap_or_default(),
                settled_at: Some(pos.to_array()),
            };
            settled.keep(&mut commands, entity, zone);
            continue;
        };
        if prev_zone == Some(idx) {
            let settled = before.as_ref() == Some(&tracker);
            let room = NpcRoomZone {
                tracker,
                settled_at: settled.then_some(pos.to_array()),
            };
            room.keep(&mut commands, entity, zone);
            continue;
        }
        let handle = ramps.for_room(&al.zones[idx].zone.room);
        let old_lighting_id = lighting.0.lighting.id();
        let new_lighting_id = handle.lighting.id();
        let room = NpcRoomZone {
            tracker,
            settled_at: None,
        };
        if new_lighting_id == old_lighting_id {
            room.keep(&mut commands, entity, zone);
            continue;
        }
        if ghost || stealth {
            continue;
        }
        lighting.0 = handle;
        room.keep(&mut commands, entity, zone);
        for child in children.iter_descendants(entity) {
            let Ok((
                source,
                mut uber,
                mut hue,
                mut skin,
                mut hair,
                mut eye,
                mut garment,
                mut gscroll,
                mut creature,
                mut atlas,
            )) = sources.get_mut(child)
            else {
                continue;
            };
            let source_id = source.0.id();
            // Record the child's current upgraded handle for its previous room
            // so future crossings back into that room swap in place.
            let old_key = (source_id, old_lighting_id);
            if let std::collections::hash_map::Entry::Vacant(e) = cache.entries.entry(old_key) {
                let current_handle = if let Some(m) = uber.as_deref() {
                    Some(CachedNpcMaterial::Uber(m.0.clone()))
                } else if let Some(m) = hue.as_deref() {
                    Some(CachedNpcMaterial::UberHueable(m.0.clone()))
                } else if let Some(m) = skin.as_deref() {
                    Some(CachedNpcMaterial::Skin(m.0.clone()))
                } else if let Some(m) = hair.as_deref() {
                    Some(CachedNpcMaterial::Hair(m.0.clone()))
                } else if let Some(m) = eye.as_deref() {
                    Some(CachedNpcMaterial::Eye(m.0.clone()))
                } else if let Some(m) = garment.as_deref() {
                    Some(CachedNpcMaterial::Garment(m.0.clone()))
                } else if let Some(m) = gscroll.as_deref() {
                    Some(CachedNpcMaterial::GarmentScrolling(m.0.clone()))
                } else if let Some(m) = creature.as_deref() {
                    Some(CachedNpcMaterial::Creature(m.0.clone()))
                } else {
                    atlas
                        .as_deref()
                        .map(|m| CachedNpcMaterial::AtlasChar(m.0.clone()))
                };
                if let Some(h) = current_handle {
                    e.insert(h);
                }
            }
            // Swap MeshMaterial3d directly in place when (SourceMaterial, RoomLighting)
            // is already cached; fall back to a one-time RebuildMaterial only on miss.
            let new_key = (source_id, new_lighting_id);
            let swapped = match cache.entries.get(&new_key) {
                Some(CachedNpcMaterial::Uber(h)) => {
                    if let Some(m) = uber.as_deref_mut() {
                        m.0 = h.clone();
                        true
                    } else {
                        false
                    }
                }
                Some(CachedNpcMaterial::UberHueable(h)) => {
                    if let Some(m) = hue.as_deref_mut() {
                        m.0 = h.clone();
                        true
                    } else {
                        false
                    }
                }
                Some(CachedNpcMaterial::Skin(h)) => {
                    if let Some(m) = skin.as_deref_mut() {
                        m.0 = h.clone();
                        true
                    } else {
                        false
                    }
                }
                Some(CachedNpcMaterial::Hair(h)) => {
                    if let Some(m) = hair.as_deref_mut() {
                        m.0 = h.clone();
                        true
                    } else {
                        false
                    }
                }
                Some(CachedNpcMaterial::Eye(h)) => {
                    if let Some(m) = eye.as_deref_mut() {
                        m.0 = h.clone();
                        true
                    } else {
                        false
                    }
                }
                Some(CachedNpcMaterial::Garment(h)) => {
                    if let Some(m) = garment.as_deref_mut() {
                        m.0 = h.clone();
                        true
                    } else {
                        false
                    }
                }
                Some(CachedNpcMaterial::GarmentScrolling(h)) => {
                    if let Some(m) = gscroll.as_deref_mut() {
                        m.0 = h.clone();
                        true
                    } else {
                        false
                    }
                }
                Some(CachedNpcMaterial::Creature(h)) => {
                    if let Some(m) = creature.as_deref_mut() {
                        m.0 = h.clone();
                        true
                    } else {
                        false
                    }
                }
                Some(CachedNpcMaterial::AtlasChar(h)) => {
                    if let Some(m) = atlas.as_deref_mut() {
                        m.0 = h.clone();
                        true
                    } else {
                        false
                    }
                }
                None => false,
            };
            if !swapped {
                commands
                    .entity(child)
                    .remove::<viewer::upgrades::RebuildMaterial>()
                    .insert((
                        MeshMaterial3d(source.0.clone()),
                        viewer::upgrades::RebuildMaterial,
                    ));
            }
        }
    }
}

/// Writes `line` over the last log line starting with `prefix`, or adds it:
/// a count that keeps changing is read where it stands rather than scrolling
/// the log away.
pub fn log_line(game: &mut Game, prefix: &str, line: String) {
    match game.log.iter().rposition(|line| line.starts_with(prefix)) {
        Some(at) => game.log[at] = line,
        None => game.log.push(line),
    }
}

/// A placeholder body for a spawner the area data places. The client-side
/// area files carry no NPC model reference, so the anchor and its name are
/// what matter here.
pub fn spawn_area_npc(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    animation: Option<std::sync::Arc<AnimationSet>>,
    spawner: &viewer::model::Spawner,
    head: Option<HeadAssets>,
) -> Entity {
    let gold = materials.add(StandardMaterial {
        base_color: Color::srgb(0.72, 0.58, 0.3),
        metallic: 0.35,
        perceptual_roughness: 0.55,
        ..default()
    });
    if let Some(set) = animation {
        let root = commands
            .spawn((
                Transform::from_translation(Vec3::from(spawner.position))
                    .with_rotation(viewer::model::npc_spawn_rotation(spawner.rotation)),
                Visibility::Inherited,
                AreaNpc,
            ))
            .id();
        attach_animated_body(commands, meshes, set, root, gold, head);
        return root;
    }
    let dark = materials.add(StandardMaterial {
        base_color: Color::srgb(0.12, 0.1, 0.08),
        perceptual_roughness: 0.8,
        ..default()
    });
    let torso = meshes.add(Cuboid::new(0.42, 0.6, 0.28));
    let face_cube = meshes.add(Cuboid::new(0.24, 0.22, 0.22));
    let leg = meshes.add(Cuboid::new(0.12, 0.68, 0.16));
    let arm = meshes.add(Cuboid::new(0.1, 0.55, 0.1));
    commands
        .spawn((
            Transform::from_translation(Vec3::from(spawner.position))
                .with_rotation(viewer::model::bevy_turn(spawner.rotation)),
            Visibility::Inherited,
            AreaNpc,
        ))
        .with_children(|p| {
            p.spawn((
                Mesh3d(torso),
                MeshMaterial3d(gold.clone()),
                Transform::from_xyz(0.0, 1.0, 0.0),
            ));
            match head {
                Some(head) => {
                    let HeadAssets {
                        meshes: pieces,
                        material,
                    } = head;
                    for mesh in pieces {
                        p.spawn((
                            Mesh3d(mesh),
                            MeshMaterial3d(material.clone()),
                            Transform::from_xyz(0.0, 1.45, 0.0),
                        ));
                    }
                }
                None => {
                    p.spawn((
                        Mesh3d(face_cube),
                        MeshMaterial3d(gold.clone()),
                        Transform::from_xyz(0.0, 1.45, 0.0),
                    ));
                }
            }
            p.spawn((
                Mesh3d(meshes.add(Cuboid::new(0.18, 0.05, 0.02))),
                MeshMaterial3d(dark.clone()),
                Transform::from_xyz(0.0, 1.46, -0.12),
            ));
            for x in [-0.13, 0.13] {
                p.spawn((
                    Mesh3d(leg.clone()),
                    MeshMaterial3d(gold.clone()),
                    Transform::from_xyz(x, 0.4, 0.0),
                ));
                p.spawn((
                    Mesh3d(arm.clone()),
                    MeshMaterial3d(gold.clone()),
                    Transform::from_xyz(x * 2.1, 1.0, 0.0),
                ));
            }
        })
        .id()
}

/// A visible placeable anchor: placeables have no stand-in body, so a
/// linked one gets a bright post at the point the room places it.
/// Debug pedestal marking an interactive placeable spawner; hidden during
/// cutscenes so it never blocks camera framing.
#[derive(Component)]
pub struct PlaceableMarker;

pub fn spawn_placeable_marker(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    spawner: &viewer::model::Spawner,
) {
    let marker = materials.add(StandardMaterial {
        base_color: Color::srgb(0.95, 0.78, 0.2),
        metallic: 0.5,
        perceptual_roughness: 0.35,
        ..default()
    });
    commands
        .spawn((
            Transform::from_translation(Vec3::from(spawner.position))
                .with_rotation(viewer::model::bevy_turn(spawner.rotation)),
            Visibility::Inherited,
            PlaceableMarker,
        ))
        .with_children(|p| {
            p.spawn((
                Mesh3d(meshes.add(Cuboid::new(0.22, 1.15, 0.22))),
                MeshMaterial3d(marker.clone()),
                Transform::from_xyz(0.0, 0.58, 0.0),
            ));
            p.spawn((
                Mesh3d(meshes.add(Cuboid::new(0.52, 0.12, 0.52))),
                MeshMaterial3d(marker),
                Transform::from_xyz(0.0, 1.2, 0.0),
            ));
        });
}

// The gesture timings (crossfade, hold, release and the pose snapshot's fade)
// are in `data/tuning/animation.txt` (`viewer::tune::Animation`).

// How far the chest turns to aim is `aim_limit_degrees` in
// `data/tuning/animation.txt`.

#[cfg(test)]
mod m4_tests {
    use super::*;
    use bevy::ecs::schedule::SingleThreadedExecutor;
    use fmt_swtor::clo::{Cloth, ClothBone, Edge, Particle, fnv1a_lower};
    use fmt_swtor::gr2::{Attachment, Bone, Kind, Mat4, Mesh as GMesh, Model, Piece, Vertex};
    use fmt_swtor::jba::{BoneKeys, Jba, RootMotion};
    use fmt_swtor::math::{Quat as JQuat, V3};
    use swtor_world::materials::{Files, Library as SwLibrary, Maps};
    use viewer::appearance::{FaceLayers, Outfit, Part, WeaponMeshes};
    use viewer::materials::{
        DecodedPropMaterial, PROP_MAX_SIDE, TEXEL_BUDGET, prebuild_prop_images,
    };
    use viewer::model::{Spawner, SpawnerKind};

    struct MemFiles(std::collections::HashMap<String, Vec<u8>>);

    impl MemFiles {
        fn new() -> Self {
            Self(std::collections::HashMap::new())
        }

        fn file(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
            self.0.insert(path.to_string(), bytes.into());
            self
        }
    }

    impl Files for MemFiles {
        fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
            self.0.get(path).map(|b| Ok(b.clone()))
        }
    }

    fn make_dds_rgba(
        width: u32,
        height: u32,
        mut pixel_fn: impl FnMut(u32, u32) -> [u8; 4],
    ) -> Vec<u8> {
        let mut out = vec![0u8; 128 + (width * height * 4) as usize];
        out[0..4].copy_from_slice(b"DDS ");
        out[4..8].copy_from_slice(&124u32.to_le_bytes());
        out[12..16].copy_from_slice(&height.to_le_bytes());
        out[16..20].copy_from_slice(&width.to_le_bytes());
        out[76..80].copy_from_slice(&32u32.to_le_bytes());
        out[88..92].copy_from_slice(&32u32.to_le_bytes());
        for (i, mask) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]
            .iter()
            .enumerate()
        {
            out[92 + i * 4..96 + i * 4].copy_from_slice(&mask.to_le_bytes());
        }
        let mut at = 128;
        for y in 0..height {
            for x in 0..width {
                let c = pixel_fn(x, y);
                out[at..at + 4].copy_from_slice(&[c[2], c[1], c[0], c[3]]);
                at += 4;
            }
        }
        out
    }

    pub(super) fn make_temp_install(
        tag: &str,
    ) -> (std::path::PathBuf, std::sync::Arc<tor_vfs::Install>) {
        let dir = std::env::temp_dir().join(format!("openhero-m4-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = std::sync::Arc::new(tor_vfs::Install::open(&dir).unwrap());
        (dir, install)
    }

    fn synthetic_15k_props() -> (Vec<Box3>, Vec<Option<Occluder>>) {
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next_u64 = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut next_f32 = |lo: f32, hi: f32| -> f32 {
            let t = ((next_u64() >> 40) as f32) / ((1u64 << 24) as f32);
            lo + (hi - lo) * t
        };
        let count = 15_000usize;
        let mut boxes = Vec::with_capacity(count);
        let mut occluders = Vec::with_capacity(count);
        for s in 0..(count / 3) {
            let x = ((s % 70) as f32 - 35.0) * 6.0 + next_f32(-0.5, 0.5);
            let z = ((s / 70) as f32 - 35.0) * 6.0 + next_f32(-0.5, 0.5);
            let plinth = Box3::new([x - 1.2, 0.0, z - 1.2], [x + 1.2, 1.0, z + 1.2]);
            let planter = Box3::new([x - 0.8, 0.85, z - 0.8], [x + 0.8, 2.2, z + 0.8]);
            let tree = Box3::new([x - 3.5, 2.0, z - 3.5], [x + 3.5, 16.0, z + 3.5]);
            for (tier_idx, b) in [plinth, planter, tree].into_iter().enumerate() {
                let occ = if tier_idx == 2 || (s % 7 == 0 && tier_idx == 0) {
                    Some(Occluder::placed(
                        &b,
                        [0.0; 3],
                        fmt_swtor::math::Quat::IDENTITY,
                        [1.0; 3],
                    ))
                } else {
                    None
                };
                boxes.push(b);
                occluders.push(occ);
            }
        }
        while boxes.len() < count {
            let x = next_f32(-220.0, 220.0);
            let y = next_f32(0.0, 12.0);
            let z = next_f32(-220.0, 220.0);
            let hx = next_f32(0.3, 8.0);
            let hy = next_f32(0.3, 8.0);
            let hz = next_f32(0.3, 8.0);
            let b = Box3::new([x - hx, y - hy, z - hz], [x + hx, y + hy, z + hz]);
            let occ = if hx * hy * hz > 12.0 {
                Some(Occluder::placed(
                    &b,
                    [0.0; 3],
                    fmt_swtor::math::Quat::IDENTITY,
                    [1.0; 3],
                ))
            } else {
                None
            };
            boxes.push(b);
            occluders.push(occ);
        }
        (boxes, occluders)
    }

    #[test]
    fn a_condition_is_read_once_for_each_spawner() {
        let mut cache = std::collections::HashMap::new();
        let mut reads = 0;
        for (name, answer) in [("a", Some(5)), ("b", None), ("a", Some(5)), ("b", None)] {
            let got = remembered(&mut cache, name, || {
                reads += 1;
                answer
            });
            assert_eq!(got, answer);
        }
        assert_eq!(reads, 2, "an answer of nothing is kept too");
        assert_eq!(cache.len(), 2);
    }

    /// Two props and what a release of the area's textures leaves of them.
    /// The first has its material. The second was decoded ahead, and nothing
    /// has asked for it yet.
    #[test]
    fn releasing_prop_textures_keeps_what_was_decoded_ahead() {
        let (tmp, install) = make_temp_install("release-props");
        let material = |name: &str| {
            format!(
                r#"<Material><Derived>Uber</Derived><AlphaMode>None</AlphaMode>
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\{name}_d</value></input>
                </Material>"#
            )
        };
        let files = MemFiles::new()
            .file("resources/art/worn.mat", material("worn"))
            .file("resources/art/ahead.mat", material("ahead"))
            .file(
                "resources/art/worn_d.dds",
                make_dds_rgba(16, 16, |x, _| [x as u8, 150, 100, 255]),
            )
            .file(
                "resources/art/ahead_d.dds",
                make_dds_rgba(8, 8, |_, y| [40, y as u8, 9, 255]),
            );
        let build = |release: bool| {
            let mut decoded = SwLibrary::with_budget(TEXEL_BUDGET);
            for path in ["resources/art/worn.mat", "resources/art/ahead.mat"] {
                assert!(
                    decoded
                        .capped_maps_dyed(&files, path, PROP_MAX_SIDE, Maps::All, None)
                        .is_some()
                );
            }
            let mut materials = Assets::<StandardMaterial>::default();
            let mut images = Assets::<Image>::default();
            let mut library = viewer::materials::Library::with_budget(TEXEL_BUDGET);
            let built = prebuild_prop_images(&decoded);
            library.absorb_with_images(vec![decoded], built);
            let worn = library.named(&install, r"\art\worn", &mut materials, &mut images);
            assert!(worn.is_some());
            let texels = library.texels();
            if release {
                assert!(library.release_built().bytes >= 16 * 16 * 4);
                assert_eq!(library.texels(), texels);
                assert_eq!(library.release_built().bytes, 0, "nothing is left to free");
            }
            // The install holds no files, so both come from the library.
            let again = library.named(&install, r"\art\worn", &mut materials, &mut images);
            assert_eq!(again, worn, "the prop keeps its material");
            let ahead = library
                .named(&install, r"\art\ahead", &mut materials, &mut images)
                .expect("decoded ahead");
            let texture = materials
                .get(&ahead)
                .and_then(|m| m.base_color_texture.clone())
                .expect("a diffuse");
            let pixels = images.get(&texture).and_then(|image| image.data.clone());
            (pixels.expect("pixels"), images.len())
        };
        assert_eq!(build(true), build(false));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn occlude_skips_support_rebuild_on_reveal_removal_and_drains_tasks_when_stationary() {
        bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let (tmp, install) = make_temp_install("occlude-state");

        let mat_a_xml = r#"<Material><Derived>Uber</Derived><AlphaMode>None</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\m4_a_d</value></input>
        </Material>"#;
        let files = MemFiles::new()
            .file("resources/art/m4_prop_a.mat", mat_a_xml)
            .file(
                "resources/art/m4_a_d.dds",
                make_dds_rgba(8, 8, |_, _| [200, 150, 100, 255]),
            );
        let mut sw_lib = SwLibrary::with_budget(TEXEL_BUDGET);
        assert!(
            sw_lib
                .capped_maps_dyed(
                    &files,
                    "resources/art/m4_prop_a.mat",
                    PROP_MAX_SIDE,
                    Maps::All,
                    None
                )
                .is_some()
        );

        let mut world = bevy::prelude::World::new();
        world.insert_resource(crate::config::new_game(false));
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        let mut viewer_lib = viewer::materials::Library::with_budget(TEXEL_BUDGET);
        viewer_lib.absorb(&mut sw_lib);
        let area = AreaMaterials {
            install: install.clone(),
            library: viewer_lib,
            reported: 0,
            enabled: true,
            draw_distance: 150.0,
            prop_budget: 500,
            decode_budget: 24,
            counts: (0, 0, 0),
            cost: viewer::PassCost::default(),
            last_report: std::time::Instant::now(),
            decoding: Default::default(),
            decoded: [r"\art\m4_prop_a".to_string()].into_iter().collect(),
        };
        world.insert_resource(area);

        let cam = world
            .spawn((
                MainCamera,
                Transform::from_translation(Vec3::new(0.0, 2.0, 0.0)),
                Projection::Perspective(PerspectiveProjection::default()),
            ))
            .id();

        let mut near_reveal_entities = Vec::new();
        for i in 0..40 {
            let z = -10.0 - (i as f32) * 1.5;
            let bounds = Box3::new([-1.0, 0.0, z - 0.5], [1.0, 2.0, z + 0.5]);
            let e = world
                .spawn((
                    AreaProp {
                        bounds,
                        occluder: None,
                    },
                    Visibility::Hidden,
                    Reveal(r"\art\m4_prop_a".to_string()),
                ))
                .id();
            near_reveal_entities.push(e);
        }
        // Spawn far props that remain Hidden, plus an already-Visible prop.
        let mut far_entities = Vec::new();
        for i in 0..20 {
            let z = -500.0 - (i as f32) * 5.0;
            let bounds = Box3::new([-0.5, 0.0, z - 0.5], [0.5, 1.0, z + 0.5]);
            far_entities.push(
                world
                    .spawn((
                        AreaProp {
                            bounds,
                            occluder: None,
                        },
                        Visibility::Hidden,
                    ))
                    .id(),
            );
        }
        let pre_visible = world
            .spawn((
                AreaProp {
                    bounds: Box3::new([-1.0, 0.0, -5.0], [1.0, 2.0, -3.0]),
                    occluder: None,
                },
                Visibility::Inherited,
            ))
            .id();

        world.insert_resource(PendingPropMaterials::default());
        let mut sched = Schedule::default();
        sched.set_executor(SingleThreadedExecutor::new());
        sched.add_systems(
            (
                occlude,
                drain_pending_prop_materials.run_if(has_pending_prop_materials),
            )
                .chain(),
        );

        // Frame 1: initial rebuild + reveals upgraded (Reveal removed from near props).
        let r0 = test_support_rebuilds();
        sched.run(&mut world);
        world.flush();
        let r1 = test_support_rebuilds();
        assert_eq!(r1 - r0, 1, "initial frame must build SupportGraph once");
        assert_eq!(
            *world.get::<Visibility>(pre_visible).unwrap(),
            Visibility::Inherited
        );
        for &e in &far_entities {
            assert_eq!(*world.get::<Visibility>(e).unwrap(), Visibility::Hidden);
        }
        let revealed_count = near_reveal_entities
            .iter()
            .filter(|&&e| world.get::<Reveal>(e).is_none())
            .count();
        assert!(revealed_count > 0, "visible props should lose Reveal");

        // Drain any remaining Reveal props on subsequent frames before panning.
        for _ in 0..4 {
            sched.run(&mut world);
            world.flush();
        }
        assert!(
            near_reveal_entities
                .iter()
                .all(|&e| world.get::<Reveal>(e).is_none()),
            "all in-view Reveal props should finish upgrading"
        );

        // Frame after Reveal removal: move camera enough to force full visibility pass.
        // SupportGraph MUST NOT rebuild because no AreaProp was added or removed.
        world.get_mut::<Transform>(cam).unwrap().translation = Vec3::new(3.5, 2.0, 0.0);
        let r_before_pan = test_support_rebuilds();
        sched.run(&mut world);
        world.flush();
        let r_after_pan = test_support_rebuilds();
        assert_eq!(
            r_after_pan - r_before_pan,
            0,
            "Reveal removal reorders archetypes but must NOT rebuild SupportGraph"
        );

        // Despawn one prop: SupportGraph MUST rebuild once.
        world.despawn(far_entities[0]);
        let r_before_despawn = test_support_rebuilds();
        sched.run(&mut world);
        world.flush();
        assert_eq!(
            test_support_rebuilds() - r_before_despawn,
            1,
            "removing an AreaProp must rebuild SupportGraph"
        );

        // Stationary camera must continue draining leftover decoding_tasks across frames
        // even when to_reveal is empty.
        let gate = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done_signal = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ready_task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
            DecodedPropMaterial {
                library: SwLibrary::with_budget(TEXEL_BUDGET),
                images: Vec::new(),
                gpu_images: Vec::new(),
            }
        });
        let gate_clone = gate.clone();
        let done_clone = done_signal.clone();
        let gated_task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
            while !gate_clone.load(std::sync::atomic::Ordering::Acquire) {
                std::thread::yield_now();
            }
            done_clone.store(true, std::sync::atomic::Ordering::Release);
            DecodedPropMaterial {
                library: SwLibrary::with_budget(TEXEL_BUDGET),
                images: Vec::new(),
                gpu_images: Vec::new(),
            }
        });
        // Wait for ready_task to complete before running stationary frame.
        while !ready_task.is_finished() {
            std::thread::yield_now();
        }
        {
            let mut area = world.resource_mut::<AreaMaterials>();
            area.decoding.insert("task_ready".to_string(), ready_task);
            area.decoding.insert("task_gated".to_string(), gated_task);
        }
        // Stationary frame 1: drains task_ready, keeps had_pending_reveals = true for task_gated.
        sched.run(&mut world);
        world.flush();
        {
            let area = world.resource::<AreaMaterials>();
            assert!(area.decoded.contains("task_ready"));
            assert!(!area.decoded.contains("task_gated"));
            assert_eq!(area.decoding.len(), 1);
        }

        // Release task_gated and wait for completion, then run stationary frame 2.
        gate.store(true, std::sync::atomic::Ordering::Release);
        while !done_signal.load(std::sync::atomic::Ordering::Acquire) {
            std::thread::yield_now();
        }
        while !world
            .resource::<AreaMaterials>()
            .decoding
            .get("task_gated")
            .is_some_and(|t| t.is_finished())
        {
            std::thread::yield_now();
        }
        sched.run(&mut world);
        world.flush();
        {
            let area = world.resource::<AreaMaterials>();
            assert!(
                area.decoded.contains("task_gated"),
                "stationary camera must finish draining leftover decoding_tasks"
            );
            assert!(area.decoding.is_empty());
        }

        // Verify that the limits of one frame split heavy synchronous material upgrades across
        // stationary frames without blocking one frame for all props.
        // Their textures together are more than a loading screen sends in a frame.
        const HEAVY: usize = 48;
        let heavy_files = (0..HEAVY).fold(MemFiles::new(), |acc, i| {
            let mat_path = format!("resources/art/m4_heavy_{i}.mat");
            let diff_path = format!("resources/art/m4_heavy_{i}_d.dds");
            let norm_path = format!("resources/art/m4_heavy_{i}_n.dds");
            let mat_xml = format!(
                r#"<Material><Derived>Uber</Derived><AlphaMode>Test</AlphaMode>
                    <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\m4_heavy_{i}_d</value></input>
                    <input><semantic>RotationMap1</semantic><type>texture</type><value>\art\m4_heavy_{i}_n</value></input>
                </Material>"#
            );
            acc.file(&mat_path, mat_xml)
                .file(
                    &diff_path,
                    make_dds_rgba(512, 512, |x, y| {
                        [180, 140, 100, if (x + y) % 8 == 0 { 255 } else { 0 }]
                    }),
                )
                .file(&norm_path, make_dds_rgba(512, 512, |_, _| [0, 140, 255, 160]))
        });
        let mut heavy_sw = SwLibrary::with_budget(TEXEL_BUDGET);
        let mut heavy_entities = Vec::new();
        for i in 0..HEAVY {
            let mat_path = format!("resources/art/m4_heavy_{i}.mat");
            assert!(
                heavy_sw
                    .capped_maps_dyed(&heavy_files, &mat_path, PROP_MAX_SIDE, Maps::All, None)
                    .is_some()
            );
            let mat_name = format!(r"\art\m4_heavy_{i}");
            world
                .resource_mut::<AreaMaterials>()
                .decoded
                .insert(mat_name.clone());
            heavy_entities.push(
                world
                    .spawn((
                        AreaProp {
                            bounds: Box3::new([-1.0, 0.0, -12.0], [1.0, 2.0, -10.0]),
                            occluder: None,
                        },
                        Visibility::Hidden,
                        Reveal(mat_name),
                    ))
                    .id(),
            );
        }
        world
            .resource_mut::<AreaMaterials>()
            .library
            .absorb(&mut heavy_sw);
        // Frame 1 spawns/visibility-checks heavy props and upgrades what fits into it.
        sched.run(&mut world);
        world.flush();
        let remaining_after_first = heavy_entities
            .iter()
            .filter(|&&e| world.get::<Reveal>(e).is_some())
            .count();
        assert!(
            remaining_after_first > 0,
            "the limits of a frame should split 48x512x512 unprebuilt upgrades across frames"
        );
        // Subsequent stationary frames must drain all remaining Reveal props.
        for _ in 0..32 {
            if heavy_entities
                .iter()
                .all(|&e| world.get::<Reveal>(e).is_none())
            {
                break;
            }
            sched.run(&mut world);
            world.flush();
        }
        assert!(
            heavy_entities
                .iter()
                .all(|&e| world.get::<Reveal>(e).is_none()),
            "stationary camera must drain all budgeted reveals"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn prebuild_prop_images_and_absorb_with_images_parity() {
        let (tmp, install) = make_temp_install("prop-images-parity");

        let uber_mat = r#"<Material><Derived>Uber</Derived><AlphaMode>Test</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\p_diff</value></input>
            <input><semantic>RotationMap1</semantic><type>texture</type><value>\art\p_norm</value></input>
            <input><semantic>GlossMap</semantic><type>texture</type><value>\art\p_gloss</value></input>
            <input><semantic>EmissiveMap</semantic><type>texture</type><value>\art\p_emit</value></input>
        </Material>"#;
        let anim_uv_mat = r#"<Material><Derived>AnimatedUV</Derived><AlphaMode>Blend</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\p_uv_d</value></input>
            <input><semantic>AnimatedTexture1</semantic><type>texture</type><value>\art\p_uv_l1</value></input>
            <input><semantic>AnimatedTexture2</semantic><type>texture</type><value>\art\p_uv_l2</value></input>
            <input><semantic>FresnelGradient</semantic><type>texture</type><value>\art\p_uv_fr</value></input>
        </Material>"#;

        // 16x16 cutout diffuse & emissive (1-texel stripes boost alpha on WorldColor mip chains),
        // non-flat normal map (chain_normal renormalizes mip vectors).
        let files = MemFiles::new()
            .file("resources/art/p_uber.mat", uber_mat)
            .file("resources/art/p_anim.mat", anim_uv_mat)
            .file(
                "resources/art/p_diff.dds",
                make_dds_rgba(16, 16, |x, _| {
                    [220, 120, 60, if x % 8 == 0 { 255 } else { 0 }]
                }),
            )
            .file(
                "resources/art/p_emit.dds",
                make_dds_rgba(16, 16, |_, y| {
                    [40, 200, 240, if y % 8 == 0 { 255 } else { 0 }]
                }),
            )
            .file(
                "resources/art/p_norm.dds",
                make_dds_rgba(16, 16, |x, _| [0, 140, 255, if x < 8 { 170 } else { 90 }]),
            )
            .file(
                "resources/art/p_gloss.dds",
                make_dds_rgba(16, 16, |_, _| [180, 120, 60, 200]),
            )
            .file(
                "resources/art/p_uv_d.dds",
                make_dds_rgba(8, 8, |_, _| [180, 180, 220, 255]),
            )
            .file(
                "resources/art/p_uv_l1.dds",
                make_dds_rgba(8, 8, |_, _| [128, 128, 128, 255]),
            )
            .file(
                "resources/art/p_uv_l2.dds",
                make_dds_rgba(8, 8, |_, _| [64, 96, 200, 255]),
            )
            .file(
                "resources/art/p_uv_fr.dds",
                make_dds_rgba(8, 8, |_, _| [255, 255, 255, 192]),
            );

        let mut sw_sync = SwLibrary::with_budget(TEXEL_BUDGET);
        let mut sw_worker = SwLibrary::with_budget(TEXEL_BUDGET);
        for lib in [&mut sw_sync, &mut sw_worker] {
            assert!(
                lib.capped_maps_dyed(
                    &files,
                    "resources/art/p_uber.mat",
                    PROP_MAX_SIDE,
                    Maps::All,
                    None
                )
                .is_some()
            );
            assert!(
                lib.capped_maps_dyed(
                    &files,
                    "resources/art/p_anim.mat",
                    PROP_MAX_SIDE,
                    Maps::All,
                    None
                )
                .is_some()
            );
        }

        let prebuilt = prebuild_prop_images(&sw_worker);
        assert_eq!(
            prebuilt.len(),
            9,
            "expected 9 unique prebuilt images (5 uber: diffuse/emissive/normal/roughness/gloss + 4 animated_uv)"
        );

        let mut mats = Assets::<StandardMaterial>::default();
        let mut imgs_sync = Assets::<Image>::default();
        let mut imgs_async = Assets::<Image>::default();

        let mut lib_sync = viewer::materials::Library::with_budget(TEXEL_BUDGET);
        lib_sync.absorb(&mut sw_sync);
        let sync_uber = lib_sync
            .named(&install, r"\art\p_uber", &mut mats, &mut imgs_sync)
            .unwrap();
        let sync_anim = lib_sync
            .named(&install, r"\art\p_anim", &mut mats, &mut imgs_sync)
            .unwrap();

        let mut lib_async = viewer::materials::Library::with_budget(TEXEL_BUDGET);
        lib_async.absorb_with_images(vec![sw_worker], prebuilt);
        let async_uber = lib_async
            .named(&install, r"\art\p_uber", &mut mats, &mut imgs_async)
            .unwrap();
        let async_anim = lib_async
            .named(&install, r"\art\p_anim", &mut mats, &mut imgs_async)
            .unwrap();

        let assert_img_eq = |label: &str, h_sync: &Handle<Image>, h_async: &Handle<Image>| {
            let a = imgs_sync.get(h_sync).unwrap();
            let b = imgs_async.get(h_async).unwrap();
            assert_eq!(
                a.texture_descriptor.format, b.texture_descriptor.format,
                "{label} format"
            );
            assert_eq!(
                a.texture_descriptor.mip_level_count, b.texture_descriptor.mip_level_count,
                "{label} mip count"
            );
            assert_eq!(a.asset_usage, b.asset_usage, "{label} asset_usage");
            assert_eq!(a.data, b.data, "{label} mip bytes");
        };

        let mu_s = mats.get(&sync_uber).unwrap().clone();
        let mu_a = mats.get(&async_uber).unwrap().clone();
        assert_img_eq(
            "prop diffuse (WorldColor)",
            mu_s.base_color_texture.as_ref().unwrap(),
            mu_a.base_color_texture.as_ref().unwrap(),
        );
        assert_eq!(
            imgs_async
                .get(mu_a.base_color_texture.as_ref().unwrap())
                .unwrap()
                .texture_descriptor
                .format,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb
        );
        assert_img_eq(
            "prop emissive (WorldColor)",
            mu_s.emissive_texture.as_ref().unwrap(),
            mu_a.emissive_texture.as_ref().unwrap(),
        );
        assert_eq!(
            imgs_async
                .get(mu_a.emissive_texture.as_ref().unwrap())
                .unwrap()
                .texture_descriptor
                .format,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            "prop emissive must use WorldColor / Rgba8UnormSrgb"
        );
        assert_img_eq(
            "prop normal (Normal)",
            mu_s.normal_map_texture.as_ref().unwrap(),
            mu_a.normal_map_texture.as_ref().unwrap(),
        );
        assert_img_eq(
            "prop roughness (LinearData)",
            mu_s.metallic_roughness_texture.as_ref().unwrap(),
            mu_a.metallic_roughness_texture.as_ref().unwrap(),
        );

        let ma_s = mats.get(&sync_anim).unwrap().clone();
        let ma_a = mats.get(&async_anim).unwrap().clone();
        assert_img_eq(
            "animated_uv diffuse",
            ma_s.base_color_texture.as_ref().unwrap(),
            ma_a.base_color_texture.as_ref().unwrap(),
        );
        let layered_s = viewer::animated_uv::layered(sync_anim.id()).expect("sync layered");
        let layered_a = viewer::animated_uv::layered(async_anim.id()).expect("async layered");
        assert_img_eq(
            "animated_uv layer1",
            layered_s.ext.layer1.as_ref().unwrap(),
            layered_a.ext.layer1.as_ref().unwrap(),
        );
        assert_img_eq(
            "animated_uv layer2",
            layered_s.ext.layer2.as_ref().unwrap(),
            layered_a.ext.layer2.as_ref().unwrap(),
        );
        assert_img_eq(
            "animated_uv fresnel",
            layered_s.ext.fresnel.as_ref().unwrap(),
            layered_a.ext.fresnel.as_ref().unwrap(),
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn occlude_15000_props_chunk_stream_and_camera_pan_benchmark() {
        let (tmp, install) = make_temp_install("occlude-15k");
        let (boxes, occluders) = synthetic_15k_props();

        let mut world = bevy::prelude::World::new();
        let game = crate::config::new_game(false);
        let budget_cap =
            viewer::prop_budget_override().unwrap_or_else(|| game.menu.gameplay.prop_budget());
        world.insert_resource(game);
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.insert_resource(AreaMaterials {
            install: install.clone(),
            library: viewer::materials::Library::with_budget(TEXEL_BUDGET),
            reported: 0,
            enabled: true,
            draw_distance: 150.0,
            prop_budget: budget_cap,
            decode_budget: 24,
            counts: (0, 0, 0),
            cost: viewer::PassCost::default(),
            last_report: std::time::Instant::now(),
            decoding: Default::default(),
            decoded: Default::default(),
        });

        let cam_pos = Vec3::new(12.0, 3.0, -18.0);
        let cam_rot = Quat::IDENTITY;
        let proj = PerspectiveProjection::default();
        let cam = world
            .spawn((
                MainCamera,
                Transform::from_translation(cam_pos).with_rotation(cam_rot),
                Projection::Perspective(proj.clone()),
            ))
            .id();

        let mut prop_entities = Vec::with_capacity(boxes.len());
        for (&b, &occ) in boxes.iter().zip(&occluders) {
            prop_entities.push(
                world
                    .spawn((
                        AreaProp {
                            bounds: b,
                            occluder: occ,
                        },
                        Visibility::Hidden,
                    ))
                    .id(),
            );
        }

        world.insert_resource(PendingPropMaterials::default());
        let mut sched = Schedule::default();
        sched.set_executor(SingleThreadedExecutor::new());
        sched.add_systems(
            (
                occlude,
                drain_pending_prop_materials.run_if(has_pending_prop_materials),
            )
                .chain(),
        );

        // Warm once.
        sched.run(&mut world);
        world.flush();

        // Verify bit-for-bit Visibility parity with legacy occlusion pipeline.
        let eye = cam_pos.to_array();
        let view = View {
            eye,
            right: (cam_rot * Vec3::X).to_array(),
            up: (cam_rot * Vec3::Y).to_array(),
            forward: (cam_rot * Vec3::NEG_Z).to_array(),
            fov_y: proj.fov.to_degrees(),
            aspect: proj.aspect_ratio,
        };
        let t_leg_sup = std::time::Instant::now();
        let legacy_held = swtor_world::occlusion::supports(&boxes);
        let legacy_sup_ms = t_leg_sup.elapsed().as_secs_f64() * 1000.0;

        let mut legacy_keep = Vec::new();
        let t_leg_pan = std::time::Instant::now();
        PropBudget {
            draw_distance: 150.0,
            max_visible: budget_cap,
        }
        .select_supported(eye, &boxes, &legacy_held, &mut legacy_keep);
        let kept_occ: Vec<(Box3, Option<Occluder>)> = boxes
            .iter()
            .zip(&occluders)
            .enumerate()
            .filter(|(i, _)| legacy_keep[*i])
            .map(|(_, (&b, &o))| (b, o))
            .collect();
        let mut legacy_grid = Occlusion::new(view, swtor_world::occlusion::COLUMNS);
        for at in swtor_world::occlusion::occluders_in_frame(&view, &kept_occ) {
            if let Some(o) = kept_occ[at].1 {
                legacy_grid.add(&o);
            }
        }
        let mut legacy_vis = Vec::with_capacity(boxes.len());
        for (i, b) in boxes.iter().enumerate() {
            if !legacy_keep[i] {
                legacy_vis.push(Visibility::Hidden);
            } else {
                match legacy_grid.sight(b) {
                    Sight::Hidden => legacy_vis.push(Visibility::Hidden),
                    Sight::Visible | Sight::OutOfFrame => legacy_vis.push(Visibility::Inherited),
                }
            }
        }
        let legacy_pan_ms = t_leg_pan.elapsed().as_secs_f64() * 1000.0;

        for (i, &e) in prop_entities.iter().enumerate() {
            assert_eq!(
                *world.get::<Visibility>(e).unwrap(),
                legacy_vis[i],
                "visibility mismatch at prop {i}"
            );
        }

        // Measure steady-state camera-pan frame with PropOcclusionCache.
        world.get_mut::<Transform>(cam).unwrap().translation = Vec3::new(15.0, 3.0, -21.0);
        let t_fast_pan = std::time::Instant::now();
        sched.run(&mut world);
        world.flush();
        let fast_pan_ms = t_fast_pan.elapsed().as_secs_f64() * 1000.0;

        // Measure chunk-stream rebuild (adding 500 props to the 15k scene).
        for i in 0..500 {
            let x = (i as f32 - 250.0) * 0.5;
            world.spawn((
                AreaProp {
                    bounds: Box3::new([x - 1.0, 0.0, -25.0], [x + 1.0, 2.0, -23.0]),
                    occluder: None,
                },
                Visibility::Hidden,
            ));
        }
        let t_fast_chunk = std::time::Instant::now();
        sched.run(&mut world);
        world.flush();
        let fast_chunk_ms = t_fast_chunk.elapsed().as_secs_f64() * 1000.0;

        // Measure worker-decoded material absorption vs synchronous mip generation on 8x 512x512 prop mats.
        let mut mat_files = MemFiles::new();
        for i in 0..8 {
            let xml = format!(
                r#"<Material><Derived>Uber</Derived><AlphaMode>Test</AlphaMode>
                    <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\b_{i}_d</value></input>
                    <input><semantic>RotationMap1</semantic><type>texture</type><value>\art\b_{i}_n</value></input>
                    <input><semantic>GlossMap</semantic><type>texture</type><value>\art\b_{i}_s</value></input>
                    <input><semantic>EmissiveMap</semantic><type>texture</type><value>\art\b_{i}_e</value></input>
                </Material>"#
            );
            mat_files = mat_files
                .file(&format!("resources/art/b_{i}.mat"), xml)
                .file(
                    &format!("resources/art/b_{i}_d.dds"),
                    make_dds_rgba(512, 512, |x, _| {
                        [200, 140, 80, if x % 8 == 0 { 255 } else { 0 }]
                    }),
                )
                .file(
                    &format!("resources/art/b_{i}_n.dds"),
                    make_dds_rgba(512, 512, |_, _| [0, 140, 255, 160]),
                )
                .file(
                    &format!("resources/art/b_{i}_s.dds"),
                    make_dds_rgba(512, 512, |_, _| [128, 128, 128, 255]),
                )
                .file(
                    &format!("resources/art/b_{i}_e.dds"),
                    make_dds_rgba(512, 512, |_, _| [40, 200, 240, 255]),
                );
        }
        let mut sync_sw = SwLibrary::with_budget(TEXEL_BUDGET);
        let mut worker_results = Vec::new();
        for i in 0..8 {
            let p = format!("resources/art/b_{i}.mat");
            sync_sw.capped_maps_dyed(&mat_files, &p, PROP_MAX_SIDE, Maps::All, None);
            let mut w_sw = SwLibrary::with_budget(TEXEL_BUDGET);
            w_sw.capped_maps_dyed(&mat_files, &p, PROP_MAX_SIDE, Maps::All, None);
            let imgs = prebuild_prop_images(&w_sw);
            worker_results.push(DecodedPropMaterial {
                library: w_sw,
                images: imgs,
                gpu_images: Vec::new(),
            });
        }

        let mut mats_sync = Assets::<StandardMaterial>::default();
        let mut imgs_sync = Assets::<Image>::default();
        let mut vlib_sync = viewer::materials::Library::with_budget(TEXEL_BUDGET);
        vlib_sync.absorb(&mut sync_sw);
        let t_mat_sync = std::time::Instant::now();
        for i in 0..8 {
            let _ = vlib_sync.named(
                &install,
                &format!(r"\art\b_{i}"),
                &mut mats_sync,
                &mut imgs_sync,
            );
        }
        let mat_sync_ms = t_mat_sync.elapsed().as_secs_f64() * 1000.0;

        let mut mats_async = Assets::<StandardMaterial>::default();
        let mut imgs_async = Assets::<Image>::default();
        let mut vlib_async = viewer::materials::Library::with_budget(TEXEL_BUDGET);
        let t_mat_async = std::time::Instant::now();
        for made in worker_results {
            vlib_async.absorb_with_images(vec![made.library], made.images);
        }
        for i in 0..8 {
            let _ = vlib_async.named(
                &install,
                &format!(r"\art\b_{i}"),
                &mut mats_async,
                &mut imgs_async,
            );
        }
        let mat_async_ms = t_mat_async.elapsed().as_secs_f64() * 1000.0;

        eprintln!(
            "occlude 15k bench: legacy_supports={legacy_sup_ms:.3} ms, fast_chunk_rebuild={fast_chunk_ms:.3} ms | legacy_pan={legacy_pan_ms:.3} ms, fast_pan={fast_pan_ms:.3} ms | mat_sync={mat_sync_ms:.3} ms, mat_absorb_prebuilt={mat_async_ms:.3} ms"
        );
        assert!(mat_async_ms < mat_sync_ms);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn make_test_skeleton_for_stream() -> Model {
        const ID: Mat4 = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let bone = |name: &str, parent: Option<u32>, y: f32| {
            let mut local = ID;
            local[3][1] = y;
            Bone {
                name: name.into(),
                parent,
                local,
                inverse_bind: ID,
            }
        };
        Model {
            kind: Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                bone("Root", None, 0.0),
                bone("Pelvis", Some(0), 0.1),
                bone("RootSpine", Some(0), 0.05),
                bone("Chest", Some(2), 0.04),
                bone("RightCollar", Some(3), 0.02),
                bone("Neck", Some(3), 0.03),
                bone("Neck1", Some(5), 0.02),
                bone("Head", Some(6), 0.02),
                bone("RightWeapon", Some(3), 0.01),
                bone("LeftWeapon", Some(3), 0.01),
                bone("socket_saber_left", Some(1), 0.0),
                bone("Bip01", Some(0), 0.0),
            ],
            attachments: vec![],
        }
    }

    fn make_test_anim_set_for_stream(skeleton: Model) -> std::sync::Arc<AnimationSet> {
        let compiled = std::sync::Arc::new(viewer::model::CompiledSkeleton::new(&skeleton));
        let track = |name: &str| BoneKeys {
            name: Some(name.into()),
            decoding: Default::default(),
            rotations: vec![JQuat::IDENTITY, JQuat::IDENTITY],
            translations: vec![V3::ZERO, V3::ZERO],
            moves: true,
        };
        let idle = std::sync::Arc::new(Jba {
            length: 1.0,
            fps: 1.0,
            frames: 2,
            bones: vec![
                track("Pelvis"),
                track("Chest"),
                track("Neck1"),
                track("Head"),
            ],
            root_motion: RootMotion::default(),
        });
        let idle_bone = viewer::model::match_bones(&skeleton, &idle);
        let rest_joint_transforms = viewer::model::joint_transforms(&viewer::model::pose_world(
            &skeleton, &idle, &idle_bone, 0.0,
        ));
        let base_inverse_binds = viewer::model::inverse_bindposes(&skeleton);
        std::sync::Arc::new(AnimationSet {
            folder: "bmnnew".into(),
            rig: "bmnnew".into(),
            anim_path: None,
            actions: None,
            skeleton: std::sync::Arc::new(skeleton),
            compiled,
            idle: idle.clone(),
            walk: idle.clone(),
            run: idle.clone(),
            walk_back: idle.clone(),
            run_back: idle,
            idle_bone: idle_bone.clone(),
            walk_bone: idle_bone.clone(),
            run_bone: idle_bone.clone(),
            walk_back_bone: idle_bone.clone(),
            run_back_bone: idle_bone,
            rest_joint_transforms,
            base_inverse_binds,
        })
    }

    fn make_test_grid_model(
        name: &str,
        bone_names: Vec<String>,
        cols: usize,
        rows: usize,
    ) -> Model {
        let mut vertices = Vec::with_capacity(cols * rows);
        for r in 0..rows {
            for c in 0..cols {
                let idx = r * cols + c;
                vertices.push(Vertex {
                    position: [c as f32 * 0.02, r as f32 * 0.02, 0.01 * (c % 3) as f32],
                    normal: [0.0, 0.0, 1.0],
                    uv: [[c as f32 / cols as f32, r as f32 / rows as f32]; 3],
                    bones: [(idx % bone_names.len()) as u8, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    ..Default::default()
                });
            }
        }
        let mut indices = Vec::with_capacity((rows - 1) * (cols - 1) * 6);
        for r in 0..(rows - 1) {
            for c in 0..(cols - 1) {
                let i0 = (r * cols + c) as u16;
                let i1 = i0 + 1;
                let i2 = i0 + cols as u16;
                let i3 = i2 + 1;
                indices.extend_from_slice(&[i0, i1, i2, i1, i3, i2]);
            }
        }
        let total_faces = (indices.len() / 3) as u32;
        Model {
            kind: Kind::Model,
            bounds: Default::default(),
            meshes: vec![GMesh {
                name: name.into(),
                vertex_size: 24,
                vertices,
                indices,
                pieces: vec![Piece {
                    first_face: 0,
                    faces: total_faces,
                    material: Some(0),
                    bounds: Default::default(),
                }],
                bones: bone_names,
            }],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        }
    }

    fn make_cloth_84_model(rows: usize) -> (Model, Cloth) {
        const CLOTH_BONES: usize = 84;
        let mut bone_names = vec!["Root".to_string(), "Pelvis".to_string()];
        for i in 0..CLOTH_BONES {
            bone_names.push(format!("newtonparticle{i:02}"));
        }
        let bone_name_hashes = bone_names.iter().map(|n| fnv1a_lower(n)).collect();
        let mut cloth_bones = Vec::with_capacity(CLOTH_BONES);
        let mut particles = Vec::with_capacity(CLOTH_BONES);
        let mut edges = Vec::new();
        for i in 0..CLOTH_BONES {
            let strand = i / 6;
            let seg = i % 6;
            let parent_name_idx = if seg == 0 { 1 } else { (2 + i - 1) as u32 };
            let y_off = 0.08 - (seg as f32) * 0.015;
            let x_off = (strand as f32 - 6.5) * 0.01;
            cloth_bones.push(ClothBone {
                bone_to_parent_rot: [0.0, 0.0, 0.0, 1.0],
                bone_to_parent_trans: if seg == 0 {
                    [x_off, y_off, 0.0]
                } else {
                    [0.0, -0.015, 0.0]
                },
                root_to_bone_rot: [0.0, 0.0, 0.0, 1.0],
                root_to_bone_trans: [-x_off, -(0.1 + y_off), 0.0],
                rest_dir_local: [0.0, -1.0, 0.0],
                start_particle: i as i32,
                end_particle: if seg + 1 < 6 { (i + 1) as i32 } else { -1 },
                bone_name_idx: (2 + i) as u32,
                parent_name_idx,
            });
            particles.push(Particle {
                damping: 0.1,
                movement_force_factor: 0.5,
                bone_name_idx: (2 + i) as u32,
                inv_sim_weight: if seg == 0 { 1.0 } else { 0.0 },
                is_pinned: seg == 0,
                is_fully_simulated: seg != 0,
                collider_mask: 0,
            });
            if seg > 0 {
                edges.push(Edge {
                    node1: (i - 1) as u32,
                    node2: i as u32,
                    rest_length: 0.015,
                    max_length: 0.02,
                    spring_strength: 1.0,
                    weight_mode: 0,
                    min_length: 0.01,
                });
            }
        }
        let clo = Cloth {
            gravity: [0.0, -0.98, 0.0],
            flags: 0,
            lod_scale: 1.0,
            lod_dist_sq: [0.0; 4],
            bone_names,
            bone_name_hashes,
            cloth_bones,
            particles,
            init_positions: None,
            collidable_particles: vec![],
            edges,
            colliders: vec![],
            angle_constraints: vec![],
            triangles: vec![],
        };
        let cols = 12usize;
        let rows = rows.max(2);
        let mut vertices = Vec::with_capacity(cols * rows);
        for r in 0..rows {
            for c in 0..cols {
                vertices.push(Vertex {
                    position: [c as f32 * 0.01, 0.1 - r as f32 * 0.01, 0.02],
                    normal: [0.0, 0.0, 1.0],
                    uv: [[c as f32 / cols as f32, r as f32 / rows as f32]; 3],
                    bones: [((r * cols + c) % CLOTH_BONES) as u8, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    ..Default::default()
                });
            }
        }
        let mut indices = Vec::with_capacity((rows - 1) * (cols - 1) * 6);
        for r in 0..(rows - 1) {
            for c in 0..(cols - 1) {
                let i0 = (r * cols + c) as u16;
                let i1 = i0 + 1;
                let i2 = i0 + cols as u16;
                let i3 = i2 + 1;
                indices.extend_from_slice(&[i0, i1, i2, i1, i3, i2]);
            }
        }
        let model = Model {
            kind: Kind::Cloth,
            bounds: Default::default(),
            meshes: vec![GMesh {
                name: "robe_skirt_cloth".into(),
                vertex_size: 24,
                vertices,
                indices,
                pieces: vec![],
                bones: (0..CLOTH_BONES)
                    .map(|i| format!("newtonparticle{i:02}"))
                    .collect(),
            }],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };
        (model, clo)
    }

    #[test]
    fn stream_area_npcs_headless_end_to_end_and_timing_benchmark() {
        let (tmp, install) = make_temp_install("npc-stream");
        let set = make_test_anim_set_for_stream(make_test_skeleton_for_stream());
        let (cloth_model, clo) = make_cloth_84_model(48);
        let chest_model = make_test_grid_model(
            "chest_heavy",
            vec!["Root".into(), "Chest".into(), "Pelvis".into()],
            36,
            36,
        );
        let legs_model =
            make_test_grid_model("legs_heavy", vec!["Root".into(), "Pelvis".into()], 24, 24);
        let head_model =
            make_test_grid_model("head_heavy", vec!["Head".into(), "Neck1".into()], 24, 24);
        let mut saber_model = make_test_grid_model("saber", vec!["RightWeapon".into()], 8, 8);
        saber_model.meshes[0].bones.clear();
        for v in &mut saber_model.meshes[0].vertices {
            v.weights = [0.0; 4];
        }
        saber_model.attachments.push(Attachment {
            name: "fx_saber".into(),
            bone: String::new(),
            matrix: [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.02, 0.0, 1.0,
            ],
        });
        saber_model.attachments.push(Attachment {
            name: "fx_clash".into(),
            bone: String::new(),
            matrix: [
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.12, 0.0, 1.0,
            ],
        });

        let chest_path = "/resources/art/dynamic/chest/m4_armor.gr2".to_string();
        let legs_path = "/resources/art/dynamic/leg/m4_legs.gr2".to_string();
        let head_path = "/resources/art/dynamic/head/m4_head.gr2".to_string();
        let robe_path = "/resources/art/dynamic/robe/m4_skirt.gr2".to_string();
        let saber_path = "/resources/art/dynamic/weapon/m4_saber.gr2".to_string();

        let mut prefetched_models = std::collections::HashMap::new();
        prefetched_models.insert(
            chest_path.clone(),
            std::sync::Arc::new(viewer_bodies::PrefetchedGr2 {
                model: chest_model,
                cloth: None,
            }),
        );
        prefetched_models.insert(
            legs_path.clone(),
            std::sync::Arc::new(viewer_bodies::PrefetchedGr2 {
                model: legs_model,
                cloth: None,
            }),
        );
        prefetched_models.insert(
            head_path.clone(),
            std::sync::Arc::new(viewer_bodies::PrefetchedGr2 {
                model: head_model,
                cloth: None,
            }),
        );
        prefetched_models.insert(
            robe_path.clone(),
            std::sync::Arc::new(viewer_bodies::PrefetchedGr2 {
                model: cloth_model,
                cloth: Some(clo),
            }),
        );
        prefetched_models.insert(
            saber_path.clone(),
            std::sync::Arc::new(viewer_bodies::PrefetchedGr2 {
                model: saber_model,
                cloth: None,
            }),
        );

        let armor_look = viewer_bodies::AreaLook {
            outfit: Outfit {
                body_type: "bmn".into(),
                parts: vec![
                    Part {
                        slot: "chest".into(),
                        model: 1,
                        mesh: chest_path.clone(),
                        material: None,
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                    Part {
                        slot: "leg".into(),
                        model: 2,
                        mesh: legs_path.clone(),
                        material: None,
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                    Part {
                        slot: "head".into(),
                        model: 3,
                        mesh: head_path.clone(),
                        material: None,
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                ],
                no_index: vec![],
                unresolved: vec![],
                player: false,
            },
            skin: None,
            skin_palette: None,
            dyes: Default::default(),
            face: FaceLayers::default(),
            weapons: WeaponMeshes {
                melee: Some(saber_path.clone()),
                ..Default::default()
            },
            weapon_materials: vec![],
            prefetched_models: prefetched_models.clone(),
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        };

        let cloth_look = viewer_bodies::AreaLook {
            outfit: Outfit {
                body_type: "bmn".into(),
                parts: vec![
                    Part {
                        slot: "chest".into(),
                        model: 1,
                        mesh: chest_path,
                        material: None,
                        overrides: vec![],
                        attachments: vec![robe_path],
                        skin_group: None,
                    },
                    Part {
                        slot: "head".into(),
                        model: 2,
                        mesh: head_path,
                        material: None,
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                ],
                no_index: vec![],
                unresolved: vec![],
                player: false,
            },
            skin: None,
            skin_palette: None,
            dyes: Default::default(),
            face: FaceLayers::default(),
            weapons: WeaponMeshes::default(),
            weapon_materials: vec![],
            prefetched_models,
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        };

        let spawner_armor = Spawner {
            name: "spn_armor".into(),
            path: "spn_armor".into(),
            fqn: "npc.m4.armor".into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0, 0.0, -5.0],
            rotation: JQuat::IDENTITY,
        };
        let spawner_cloth = Spawner {
            name: "spn_cloth_84".into(),
            path: "spn_cloth_84".into(),
            fqn: "npc.m4.cloth84".into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [10.0, 0.0, -5.0],
            rotation: JQuat::IDENTITY,
        };

        // 1. Legacy main-thread baseline timing.
        let mut legacy_world = bevy::prelude::World::new();
        legacy_world.init_resource::<Assets<Mesh>>();
        legacy_world.init_resource::<Assets<StandardMaterial>>();
        legacy_world.init_resource::<Assets<Image>>();
        legacy_world.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        let mut leg_sched = Schedule::default();
        leg_sched.add_systems(viewer_bodies::bind_skins);
        let mut leg_game = crate::config::new_game(false);
        let mut leg_sets = std::collections::HashMap::from([("bmn".into(), Some(set.clone()))]);
        let mut leg_clips = None;
        let mut leg_placed = Vec::new();
        let mut leg_aliases = std::collections::HashMap::new();
        let mut leg_lib = viewer::materials::Library::with_budget(TEXEL_BUDGET);
        let mut leg_cache = viewer_bodies::OutfitMeshCache::default();
        let catalog = std::sync::Arc::new(viewer::talk::PrototypeCatalog::default());

        let t_leg_cloth = std::time::Instant::now();
        let leg_out = legacy_world.resource_scope(|w, mut meshes: Mut<Assets<Mesh>>| {
            w.resource_scope(|w, mut materials: Mut<Assets<StandardMaterial>>| {
                w.resource_scope(|w, mut images: Mut<Assets<Image>>| {
                    let mut commands = w.commands();
                    viewer_bodies::dress_area_npc_cached(
                        &mut commands,
                        &mut leg_game,
                        &install,
                        &catalog,
                        &spawner_cloth,
                        Some(&cloth_look),
                        &mut leg_sets,
                        &mut leg_clips,
                        &mut leg_placed,
                        &mut leg_aliases,
                        &mut leg_lib,
                        &mut leg_cache,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        spawner_cloth.encounter.is_none(),
                    )
                })
            })
        });
        legacy_world.flush();
        leg_sched.run(&mut legacy_world);
        legacy_world.flush();
        let legacy_cloth_ms = t_leg_cloth.elapsed().as_secs_f64() * 1000.0;
        assert!(matches!(
            leg_out,
            viewer_bodies::DressAreaOutcome::Spawned(_)
        ));

        // 2. Headless Bevy App running `stream_area_npcs` + `bind_skins` end-to-end.
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(crate::config::new_game(false));
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        app.world_mut().spawn((
            MainCamera,
            Transform::IDENTITY,
            Projection::Perspective(PerspectiveProjection::default()),
        ));

        // Pre-prepare armor look in `reading` (simulating `NpcLookRead` worker) and leave
        // cloth look in `read` (simulating `leftover` arrival NPC without prepared geometry).
        let set_for_task = set.clone();
        let install_for_task = install.clone();
        let armor_look_for_task = armor_look.clone();
        let armor_task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
            let prepared = viewer_bodies::prepare_npc_geometry_with_set(
                &install_for_task,
                &armor_look_for_task,
                set_for_task,
                &Default::default(),
            );
            NpcLookRead {
                look: Ok(armor_look_for_task),
                libraries: Vec::new(),
                skins: Vec::new(),
                images: Vec::new(),
                gpu_images: Vec::new(),
                body: None,
                prepared: Some(prepared),
            }
        });
        while !armor_task.is_finished() {
            std::thread::yield_now();
        }

        let mut reading = std::collections::HashMap::new();
        reading.insert(spawner_look_key(&spawner_armor), armor_task);
        let mut read = std::collections::HashMap::new();
        read.insert(spawner_look_key(&spawner_cloth), Ok(cloth_look));
        let arrival = [spawner_cloth.name.clone()].into_iter().collect();

        app.insert_resource(PendingAreaNpcs {
            install: install.clone(),
            catalog,
            pending: vec![spawner_armor.clone(), spawner_cloth.clone()],
            stream_radius: 65.0,
            looks_enabled: true,
            sets: std::collections::HashMap::from([("bmn".into(), Some(set))]),
            clip_names: None,
            shared_clip_names: None,
            placed_looks: Vec::new(),
            look_library: viewer::materials::Library::with_budget(TEXEL_BUDGET),
            mesh_cache: viewer_bodies::OutfitMeshCache::default(),
            reading,
            read,
            prepared: Default::default(),
            first: Default::default(),
            arrival,
        });

        app.add_systems(Update, stream_area_npcs);
        app.add_systems(PostUpdate, viewer_bodies::bind_skins);

        let mut max_frame_ms = 0.0f64;
        for _ in 0..200 {
            let t0 = std::time::Instant::now();
            app.update();
            let dt_ms = t0.elapsed().as_secs_f64() * 1000.0;
            max_frame_ms = max_frame_ms.max(dt_ms);
            if app.world().resource::<PendingAreaNpcs>().pending.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        let pending = app.world().resource::<PendingAreaNpcs>();
        assert!(pending.pending.is_empty(), "all NPCs must finish streaming");
        assert!(pending.arrival.is_empty(), "arrival set must be cleared");
        assert!(pending.read.is_empty() && pending.prepared.is_empty());
        assert!(
            !pending.mesh_cache.is_empty(),
            "non-cloth meshes must populate mesh_cache"
        );

        let mut saw_cloth_84 = false;
        let mut bodies_q = app.world_mut().query::<&viewer_bodies::SkinnedBody>();
        let bodies: Vec<_> = bodies_q.iter(app.world()).collect();
        assert_eq!(bodies.len(), 2, "expected both NPCs spawned");
        for body in bodies {
            if !body.cloth.is_empty() {
                saw_cloth_84 = true;
                assert_eq!(body.cloth[0].joints.len(), 84);
                assert_eq!(body.joints.len(), 12 + 84);
            }
            for &piece in &body.pieces {
                assert!(
                    app.world()
                        .get::<bevy::mesh::skinning::SkinnedMesh>(piece)
                        .is_some(),
                    "piece missing SkinnedMesh"
                );
                assert!(
                    app.world()
                        .get::<bevy::camera::visibility::DynamicSkinnedMeshBounds>(piece)
                        .is_none(),
                    "piece should not carry per-piece DynamicSkinnedMeshBounds (shared SkinnedBody Aabb is used)"
                );
            }
        }
        assert!(saw_cloth_84, "expected 84-cloth-joint robed NPC");

        eprintln!(
            "stream_area_npcs bench: legacy_84_cloth_dress={legacy_cloth_ms:.3} ms, stream_area_npcs_max_frame={max_frame_ms:.3} ms"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A person whose one piece wears a texture, dressed by the streamer.
    /// Behind the loading screen the renderer gets the texture at once. While
    /// the player plays it is set aside and comes back later.
    #[test]
    fn textures_of_people_dressed_in_play_are_set_aside() {
        let mat = b"<Material><Derived>Garment</Derived><AlphaMode>None</AlphaMode>\
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\coat_d</value></input>\
            </Material>";
        let dds = make_dds_rgba(8, 8, |x, y| [x as u8, y as u8, 0, 255]);
        let files: [(&str, &[u8]); 2] = [
            ("/resources/art/coat.mat", mat),
            ("/resources/art/coat_d.dds", &dds),
        ];
        let dir = std::env::temp_dir().join(format!("openhero-worn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let built: Vec<_> = files
            .iter()
            .map(|(path, bytes)| (tor_vfs::hash::file_hash(path), *bytes, false))
            .collect();
        std::fs::write(
            dir.join("Assets/main_test_1.tor"),
            tor_vfs::myp::build(&built),
        )
        .unwrap();
        let install = tor_vfs::Install::open(&dir).unwrap();
        install.set_override_dir(None);
        let install = std::sync::Arc::new(install);

        let mesh = "/resources/art/dynamic/chest/coat.gr2".to_string();
        let bones = vec!["Root".into(), "Chest".into(), "Pelvis".into()];
        let model = viewer_bodies::PrefetchedGr2 {
            model: make_test_grid_model("coat", bones, 4, 4),
            cloth: None,
        };
        let look = viewer_bodies::AreaLook {
            outfit: Outfit {
                body_type: "bmn".into(),
                parts: vec![Part {
                    slot: "chest".into(),
                    model: 1,
                    mesh: mesh.clone(),
                    material: Some("/resources/art/coat.mat".into()),
                    overrides: vec![],
                    attachments: vec![],
                    skin_group: None,
                }],
                no_index: vec![],
                unresolved: vec![],
                player: false,
            },
            skin: None,
            skin_palette: None,
            dyes: Default::default(),
            face: FaceLayers::default(),
            weapons: WeaponMeshes::default(),
            weapon_materials: vec![],
            prefetched_models: [(mesh, std::sync::Arc::new(model))].into_iter().collect(),
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        };
        let spawner = Spawner {
            name: "coat_wearer".into(),
            path: "coat_wearer".into(),
            fqn: "npc.test.coat_wearer".into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0, 0.0, -5.0],
            rotation: JQuat::IDENTITY,
        };
        let set = make_test_anim_set_for_stream(make_test_skeleton_for_stream());

        // One frame of the streamer for some people who look alike, with the
        // loading screen up or not, and with the queue of textures full or
        // empty.
        let dress = |count: usize, loading: bool, full: bool| {
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, AssetPlugin::default()))
                .init_asset::<Mesh>()
                .init_asset::<StandardMaterial>()
                .init_asset::<Image>()
                .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
                .init_resource::<viewer::drawn::DrawnFrames>()
                .insert_resource(crate::config::new_game(false));
            app.world_mut().spawn((MainCamera, Transform::IDENTITY));
            if loading {
                app.world_mut().spawn(LoadingScreen);
            }
            let mut uploads = crate::uploads::StagedUploads::default();
            if full {
                uploads.fill_worn_queue(&mut app.world_mut().resource_mut::<Assets<Image>>());
            }
            app.insert_resource(uploads);
            let mut pending = PendingAreaNpcs::new(install.clone(), Default::default(), 65.0);
            pending.sets = [("bmn".to_string(), Some(set.clone()))].into();
            for n in 0..count {
                let person = Spawner {
                    fqn: format!("{}_{n}", spawner.fqn),
                    position: [n as f32, 0.0, -5.0],
                    ..spawner.clone()
                };
                let key = spawner_look_key(&person);
                pending.read.insert(key.clone(), Ok(look.clone()));
                pending.prepared.insert(
                    key,
                    Some(viewer_bodies::prepare_npc_geometry_with_set(
                        &install,
                        &look,
                        set.clone(),
                        &Default::default(),
                    )),
                );
                pending.pending.push(person);
            }
            app.insert_resource(pending);
            app.add_systems(Update, stream_area_npcs);
            app.update();
            app
        };
        let people = |app: &mut App| {
            let world = app.world_mut();
            world
                .query::<&viewer_bodies::SkinnedBody>()
                .iter(world)
                .count()
        };
        let images = |app: &App| app.world().resource::<Assets<Image>>().len();

        let mut app = dress(1, true, false);
        assert_eq!(people(&mut app), 1);
        let made = images(&app);
        assert!(made > 0, "the coat has a texture");

        let mut app = dress(1, false, false);
        assert_eq!(people(&mut app), 1, "the person is there at once");
        assert_eq!(images(&app), 0, "the renderer gets the texture later");
        assert!(
            app.world()
                .resource::<crate::uploads::StagedUploads>()
                .is_empty(),
            "no loading screen waits for it"
        );
        app.add_systems(Update, crate::uploads::drain_staged.after(stream_area_npcs));
        app.update();
        assert_eq!(images(&app), made);

        // With many textures still on their way, the next person waits.
        let mut app = dress(1, false, true);
        assert_eq!(people(&mut app), 0);
        app.add_systems(
            Update,
            crate::uploads::drain_staged.before(stream_area_npcs),
        );
        app.update();
        app.update();
        assert_eq!(people(&mut app), 1, "dressed once the queue has room");

        // In play, one person is dressed in a frame. Behind a loading screen,
        // nobody sees that a frame takes longer. A test machine that is busy
        // can use up the time for one frame with the first person, so there
        // are a few attempts.
        let left = |loading: bool| {
            let app = dress(3, loading, false);
            app.world().resource::<PendingAreaNpcs>().pending.len()
        };
        assert_eq!(left(false), 2);
        assert!((0..5).any(|_| left(true) == 0));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// On Korriban the missions hid 3 of the 12 people who were dressed while
    /// the player walked into the hall.
    #[test]
    fn people_hidden_by_the_missions_are_dressed_last() {
        let dir = std::env::temp_dir().join(format!("openhero-turns-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = std::sync::Arc::new(tor_vfs::Install::open(&dir).unwrap());
        let spawner = |name: &str, metres: f32| Spawner {
            name: name.into(),
            path: name.into(),
            fqn: format!("spn.test.{name}"),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [metres, 0.0, 0.0],
            rotation: JQuat::IDENTITY,
        };
        let people = [
            spawner("hidden_and_near", 1.0),
            spawner("hidden_guard", 2.0),
            // A second place of the same record, where he is in sight.
            Spawner {
                position: [30.0, 0.0, 0.0],
                ..spawner("hidden_guard", 0.0)
            },
            spawner("in_sight", 20.0),
            spawner("hidden_in_the_scene", 40.0),
        ];
        let mut game = crate::config::new_game(false);
        game.npcs = people
            .iter()
            .map(|s| viewer::Npc {
                name: s.name.clone(),
                record: s.fqn.clone(),
                position: move_points::NpcPlace::of(s).0,
                conversation: None,
                screen_name: None,
                phased_out: s.name.starts_with("hidden") && s.position[0] != 30.0,
                vendor_packages: vec![],
                vendor_repair: false,
                encounter: s.encounter_instance,
                stands: None,
            })
            .collect();
        let mut pending = PendingAreaNpcs::new(install, Default::default(), 65.0);
        pending.looks_enabled = false;
        pending.pending = people.to_vec();
        pending.first.insert("hidden_in_the_scene".into());

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .insert_resource(game)
            .insert_resource(pending)
            .add_systems(Update, stream_area_npcs);
        app.world_mut().spawn((MainCamera, Transform::IDENTITY));
        let mut order = Vec::new();
        while order.len() < people.len() {
            let waiting = |app: &App| {
                let pending = app.world().resource::<PendingAreaNpcs>();
                let places = pending.pending.iter().map(|s| s.position[0]);
                places.collect::<Vec<f32>>()
            };
            let before = waiting(&app);
            app.update();
            let after = waiting(&app);
            assert_eq!(before.len(), after.len() + 1, "one person in each frame");
            order.extend(before.into_iter().filter(|at| !after.contains(at)));
        }
        assert_eq!(order, [40.0, 20.0, 30.0, 1.0, 2.0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The player ran off while the loading screen was still up.
    #[test]
    fn the_loading_screen_does_not_wait_for_npcs_out_of_range() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let spawner = |name: &str, x: f32| Spawner {
            name: name.into(),
            path: name.into(),
            fqn: String::new(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [x, 0.0, 0.0],
            rotation: JQuat::IDENTITY,
        };
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(crate::config::new_game(false));
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.world_mut().spawn((MainCamera, Transform::IDENTITY));
        app.insert_resource(PendingAreaNpcs {
            install: std::sync::Arc::new(install),
            catalog: std::sync::Arc::new(viewer::talk::PrototypeCatalog::default()),
            pending: vec![spawner("left behind", 500.0)],
            stream_radius: 65.0,
            looks_enabled: true,
            sets: Default::default(),
            clip_names: None,
            shared_clip_names: None,
            placed_looks: Vec::new(),
            look_library: viewer::materials::Library::with_budget(TEXEL_BUDGET),
            mesh_cache: viewer_bodies::OutfitMeshCache::default(),
            reading: Default::default(),
            read: Default::default(),
            prepared: Default::default(),
            first: Default::default(),
            arrival: ["left behind".to_string()].into_iter().collect(),
        });
        app.add_systems(Update, stream_area_npcs);
        app.update();
        let pending = app.world().resource::<PendingAreaNpcs>();
        assert!(pending.arrival.is_empty());
        assert_eq!(
            pending.pending.len(),
            1,
            "it is still there to come back to"
        );
    }

    #[test]
    #[ignore]
    fn live_tython_and_fleet_props_occlude_timing() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping live props occlude timing: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        for (label, area_id) in [
            ("tython", "4611686019869492753"),
            ("republic_fleet", "4611686198204660000"),
        ] {
            let Ok((_, placed, _)) = viewer::model::area_models(&install, area_id) else {
                continue;
            };
            let parts = viewer::model::placed_parts(&install, &placed);
            let boxes: Vec<Box3> = parts.iter().map(|p| p.bounds).collect();
            let occluders: Vec<Option<Occluder>> = parts.iter().map(|p| p.occluder).collect();
            let eye = boxes
                .first()
                .map(|b| [b.min[0], b.min[1] + 2.0, b.min[2]])
                .unwrap_or([0.0, 2.0, 0.0]);
            let view = View {
                eye,
                right: [1.0, 0.0, 0.0],
                up: [0.0, 1.0, 0.0],
                forward: [0.0, 0.0, -1.0],
                fov_y: 60.0,
                aspect: 16.0 / 9.0,
            };
            let budget = PropBudget {
                draw_distance: 150.0,
                max_visible: 2500,
            };

            let t_leg_sup = std::time::Instant::now();
            let leg_held = swtor_world::occlusion::supports(&boxes);
            let leg_sup_ms = t_leg_sup.elapsed().as_secs_f64() * 1000.0;
            let mut leg_keep = Vec::new();
            let t_leg_sel = std::time::Instant::now();
            budget.select_supported(eye, &boxes, &leg_held, &mut leg_keep);
            let kept: Vec<(Box3, Option<Occluder>)> = boxes
                .iter()
                .zip(&occluders)
                .enumerate()
                .filter(|(i, _)| leg_keep[*i])
                .map(|(_, (&b, &o))| (b, o))
                .collect();
            let _ = swtor_world::occlusion::occluders_in_frame(&view, &kept);
            let leg_sel_ms = t_leg_sel.elapsed().as_secs_f64() * 1000.0;

            let mut graph = swtor_world::occlusion::SupportGraph::default();
            let mut sup_scratch = swtor_world::occlusion::SupportScratch::default();
            swtor_world::occlusion::supports_into(&boxes, &mut graph, &mut sup_scratch);
            let t_fast_sup = std::time::Instant::now();
            swtor_world::occlusion::supports_into(&boxes, &mut graph, &mut sup_scratch);
            let fast_sup_ms = t_fast_sup.elapsed().as_secs_f64() * 1000.0;

            let mut fast_keep = Vec::new();
            let mut sel_scratch = swtor_world::occlusion::SelectScratch::default();
            let mut chosen = Vec::new();
            let mut occ_out = Vec::new();
            budget.select_supported_into(eye, &boxes, &graph, &mut fast_keep, &mut sel_scratch);
            swtor_world::occlusion::occluders_in_frame_split_into(
                &view,
                &boxes,
                &occluders,
                &fast_keep,
                &mut chosen,
                &mut occ_out,
            );
            let t_fast_sel = std::time::Instant::now();
            budget.select_supported_into(eye, &boxes, &graph, &mut fast_keep, &mut sel_scratch);
            swtor_world::occlusion::occluders_in_frame_split_into(
                &view,
                &boxes,
                &occluders,
                &fast_keep,
                &mut chosen,
                &mut occ_out,
            );
            let fast_sel_ms = t_fast_sel.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(fast_keep, leg_keep);

            eprintln!(
                "live_props_occlude ({label}, {} parts): legacy_supports={leg_sup_ms:.3} ms, fast_supports={fast_sup_ms:.3} ms | legacy_select+occ={leg_sel_ms:.3} ms, fast_select+occ={fast_sel_ms:.3} ms",
                boxes.len()
            );
        }
    }

    pub(super) fn test_area_materials(install: std::sync::Arc<tor_vfs::Install>) -> AreaMaterials {
        AreaMaterials {
            install,
            library: viewer::materials::Library::with_budget(TEXEL_BUDGET),
            reported: 0,
            enabled: true,
            draw_distance: 150.0,
            prop_budget: 500,
            decode_budget: 24,
            counts: (0, 0, 0),
            cost: viewer::PassCost::default(),
            last_report: std::time::Instant::now(),
            decoding: Default::default(),
            decoded: Default::default(),
        }
    }

    #[test]
    fn the_loading_screen_waits_for_the_textures_in_view() {
        let _alone = crate::loading_screen::BOOT_TEST
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let (tmp, install) = make_temp_install("screen-waits");
        let start = |since: std::time::Instant| {
            let mut world = bevy::prelude::World::new();
            world.init_resource::<viewer::drawn::DrawnFrames>();
            world.init_resource::<crate::uploads::StagedUploads>();
            world.insert_resource(crate::config::new_game(false));
            world.init_resource::<CutsceneState>();
            world.insert_resource(test_area_materials(install.clone()));
            world.insert_resource(PendingPropMaterials::default());
            world.insert_resource(RevealArea { drawn: 0, since });
            world.spawn(LoadingScreen);
            let mut sched = Schedule::default();
            sched.add_systems(reveal_area);
            (world, sched)
        };
        // Draws some frames and says whether the loading screen still stands.
        fn stands((world, sched): &mut (World, Schedule), frames: u32) -> bool {
            for _ in 0..frames {
                sched.run(world);
                world.resource::<viewer::drawn::DrawnFrames>().add_one();
            }
            world.query::<&LoadingScreen>().iter(world).next().is_some()
        }
        let now = std::time::Instant::now();

        let without_textures = |(world, _): &mut (World, Schedule), count: u32| {
            world.resource_mut::<PendingPropMaterials>().untextured =
                Some((0..count).filter_map(Entity::from_raw_u32).collect());
        };

        let mut area = start(now);
        assert!(stands(&mut area, 6), "nobody has looked at the area yet");
        without_textures(&mut area, 3);
        assert!(stands(&mut area, 6));
        without_textures(&mut area, 0);
        assert!(
            stands(&mut area, LOADING_SCREEN_FRAMES - 1),
            "the area is drawn with its textures first"
        );
        assert!(!stands(&mut area, 1));

        let mut slow = start(now - TEXTURES_LIMIT);
        without_textures(&mut slow, 3);
        assert!(!stands(&mut slow, LOADING_SCREEN_FRAMES + 1));

        // The effects of its rooms are still read.
        let effects = |(world, _): &mut (World, Schedule), count: usize| {
            world.insert_resource(viewer_bodies::fx::EffectsOnTheirWay(count));
        };
        let mut with_effects = start(now);
        without_textures(&mut with_effects, 0);
        effects(&mut with_effects, 2);
        assert!(stands(&mut with_effects, 6));
        effects(&mut with_effects, 0);
        assert!(stands(&mut with_effects, LOADING_SCREEN_FRAMES - 1));
        assert!(!stands(&mut with_effects, 1));

        let mut slow = start(now - TEXTURES_LIMIT);
        without_textures(&mut slow, 0);
        effects(&mut slow, 2);
        assert!(!stands(&mut slow, LOADING_SCREEN_FRAMES + 1));

        // An intro opens behind the screen and begins when the screen goes.
        let mut intro = start(now);
        without_textures(&mut intro, 0);
        intro.0.insert_resource(openhero_state::StoryRun {
            start: swtor_story::story::ClassStart {
                class: String::new(),
                script: String::new(),
                conversation: String::new(),
                npc: String::new(),
                quest: 0,
                step: 0,
                held: Vec::new(),
                node: 0,
                spawner: None,
                area: None,
            },
            since: now,
        });
        assert!(stands(&mut intro, 6), "its cast is still being dressed");
        intro.0.remove_resource::<openhero_state::StoryRun>();
        intro.0.resource_mut::<Game>().talk = Some(test_talk());
        intro.0.insert_resource(CutsceneState {
            active: true,
            loading: true,
            ..default()
        });
        let held = |(world, _): &(World, Schedule)| {
            let talk = world.resource::<Game>().talk.as_ref();
            talk.unwrap().held
        };
        assert!(stands(&mut intro, 6), "its scene is still being read");
        assert!(held(&intro));

        // The first shot is far away. The props there come over some frames,
        // and then their textures.
        let tier = || PropChunkTier {
            cell_size: 32.0,
            load_radius: 100.0,
            unload_radius: 160.0,
            chunks: [((0, 0), vec![])].into_iter().collect(),
            loaded: Default::default(),
        };
        intro.0.insert_resource(PropChunks {
            regular: tier(),
            large: tier(),
            grey: Handle::default(),
            defer_materials: true,
            last_eye: Some(Vec2::ZERO),
            total_streamed_props: 0,
        });
        intro.0.resource_mut::<CutsceneState>().loading = false;
        assert!(stands(&mut intro, 6), "its props are still to be placed");
        let mut chunks = intro.0.resource_mut::<PropChunks>();
        chunks.regular.loaded.insert((0, 0), vec![]);
        chunks.large.loaded.insert((0, 0), vec![]);
        without_textures(&mut intro, 3);
        assert!(stands(&mut intro, 6));
        without_textures(&mut intro, 0);
        intro.0.resource_mut::<CutsceneState>().reading = true;
        assert!(stands(&mut intro, 6), "its clips are still being read");
        intro.0.resource_mut::<CutsceneState>().reading = false;
        assert!(stands(&mut intro, LOADING_SCREEN_FRAMES - 1));
        assert!(held(&intro));
        assert!(!stands(&mut intro, 1));
        assert!(!held(&intro), "the intro begins when the screen goes");

        // What takes too long does not keep the player from the intro.
        let mut slow = start(now - TEXTURES_LIMIT);
        slow.0.resource_mut::<Game>().talk = Some(test_talk());
        without_textures(&mut slow, 3);
        assert!(!stands(&mut slow, LOADING_SCREEN_FRAMES + 1));
        assert!(!held(&slow));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn test_talk() -> viewer::state::Talk {
        viewer::state::Talk {
            walk: viewer::talk::Walk::new(Default::default(), 1),
            selected: 0,
            lit_at: None,
            name: "cnv.test".into(),
            bank: None,
            voiced: None,
            voice: Default::default(),
            unvoiced: 0.0,
            stop_voice: false,
            speakers: Default::default(),
            speaker_fqns: Default::default(),
            lines: Default::default(),
            wheel_lines: Default::default(),
            generic: Default::default(),
            generic_bank: None,
            class: String::new(),
            female: false,
            director: None,
            film: None,
            shot: None,
            framed: None,
            npc: None,
            npc_position: None,
            faced: None,
            held: false,
        }
    }

    #[test]
    fn a_prop_counts_while_the_camera_sees_it_without_its_material() {
        bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let (tmp, install) = make_temp_install("in-view");
        let mut world = bevy::prelude::World::new();
        world.insert_resource(crate::config::new_game(false));
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.insert_resource(test_area_materials(install));
        world.insert_resource(PendingPropMaterials::default());
        world.spawn((
            MainCamera,
            Transform::from_translation(Vec3::new(0.0, 2.0, 0.0)),
            Projection::Perspective(PerspectiveProjection::default()),
        ));
        // 60 props in front of the camera and 10 behind it, each with a
        // material of its own.
        let mut place = |name: &str, z: f32| {
            world
                .spawn((
                    AreaProp {
                        bounds: Box3::new([-1.0, 0.0, z - 0.5], [1.0, 2.0, z + 0.5]),
                        occluder: None,
                    },
                    Visibility::Hidden,
                    Reveal(format!(r"\art\{name}")),
                ))
                .id()
        };
        let front: Vec<Entity> = (0..60)
            .map(|i| place(&format!("front_{i}"), -10.0 - i as f32 * 1.5))
            .collect();
        let behind: Vec<Entity> = (0..10)
            .map(|i| place(&format!("behind_{i}"), 20.0 + i as f32))
            .collect();
        let mut sched = Schedule::default();
        sched.set_executor(SingleThreadedExecutor::new());
        sched.add_systems(
            (
                occlude,
                drain_pending_prop_materials.run_if(has_pending_prop_materials),
            )
                .chain(),
        );
        let waiting = |world: &World| world.resource::<PendingPropMaterials>().untextured.clone();
        assert_eq!(waiting(&world), None, "nobody has looked at the area yet");

        // The materials behind the camera come after those in front of it, and
        // the loading screen does not wait for them.
        let mut passes = 0;
        while waiting(&world).is_none_or(|props| !props.is_empty()) {
            sched.run(&mut world);
            world.flush();
            let props = waiting(&world).unwrap();
            assert!(behind.iter().all(|prop| !props.contains(prop)));
            for &prop in &front {
                let bare = world.entity(prop).contains::<Reveal>();
                assert_eq!(bare, props.contains(&prop), "in pass {passes}");
            }
            passes += 1;
            assert!(passes < 5_000);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(passes > 1, "the workers need some time");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn occlude_area_unload_reload_identical_prop_count_rebuilds_support_graph() {
        let (tmp, install) = make_temp_install("unload-reload");
        let mut world = bevy::prelude::World::new();
        world.insert_resource(crate::config::new_game(false));
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.insert_resource(AreaMaterials {
            install,
            library: viewer::materials::Library::with_budget(TEXEL_BUDGET),
            reported: 0,
            enabled: true,
            draw_distance: 100.0,
            prop_budget: 20,
            decode_budget: 24,
            counts: (0, 0, 0),
            cost: viewer::PassCost::default(),
            last_report: std::time::Instant::now(),
            decoding: Default::default(),
            decoded: Default::default(),
        });
        world.spawn((
            MainCamera,
            Transform::from_translation(Vec3::new(0.0, 2.0, 0.0)),
            Projection::Perspective(PerspectiveProjection::default()),
        ));

        // Area 1: 12 props, all within draw_distance (<= 25m) -> all kept/visible.
        let mut area1 = Vec::new();
        for i in 0..12 {
            let x = (i as f32 - 6.0) * 1.5;
            area1.push(
                world
                    .spawn((
                        AreaProp {
                            bounds: Box3::new([x - 0.4, 0.0, -10.0], [x + 0.4, 1.0, -9.0]),
                            occluder: None,
                        },
                        Visibility::Hidden,
                    ))
                    .id(),
            );
        }

        world.insert_resource(PendingPropMaterials::default());
        let mut sched = Schedule::default();
        sched.set_executor(SingleThreadedExecutor::new());
        sched.add_systems(
            (
                occlude,
                drain_pending_prop_materials.run_if(has_pending_prop_materials),
            )
                .chain(),
        );

        let r0 = test_support_rebuilds();
        sched.run(&mut world);
        world.flush();
        assert_eq!(test_support_rebuilds() - r0, 1);
        for &e in &area1 {
            assert_eq!(*world.get::<Visibility>(e).unwrap(), Visibility::Inherited);
        }

        // Simulate area unload on one frame while camera is stationary, then reload
        // Area 2 with the EXACT SAME prop_count (12) far beyond draw_distance.
        for e in area1 {
            world.despawn(e);
        }
        sched.run(&mut world);
        world.flush();

        let mut area2 = Vec::new();
        for i in 0..12 {
            let x = (i as f32 - 6.0) * 1.5;
            area2.push(
                world
                    .spawn((
                        AreaProp {
                            bounds: Box3::new([x - 0.4, 0.0, -500.0], [x + 0.4, 1.0, -499.0]),
                            occluder: None,
                        },
                        Visibility::Inherited,
                    ))
                    .id(),
            );
        }
        let r_before_reload = test_support_rebuilds();
        sched.run(&mut world);
        world.flush();
        assert_eq!(
            test_support_rebuilds() - r_before_reload,
            1,
            "reloading identical prop_count after unload must still rebuild SupportGraph"
        );
        for &e in &area2 {
            assert_eq!(
                *world.get::<Visibility>(e).unwrap(),
                Visibility::Hidden,
                "Area 2 props beyond draw_distance must be culled after rebuild"
            );
        }

        // Also verify same-frame unload + reload with identical prop_count (12 -> 12).
        for e in area2 {
            world.despawn(e);
        }
        let mut area3 = Vec::new();
        for i in 0..12 {
            let x = (i as f32 - 6.0) * 1.5;
            area3.push(
                world
                    .spawn((
                        AreaProp {
                            bounds: Box3::new([x - 0.4, 0.0, -12.0], [x + 0.4, 1.0, -11.0]),
                            occluder: None,
                        },
                        Visibility::Hidden,
                    ))
                    .id(),
            );
        }
        let r_before_same_frame = test_support_rebuilds();
        sched.run(&mut world);
        world.flush();
        assert_eq!(
            test_support_rebuilds() - r_before_same_frame,
            1,
            "same-frame unload + reload with identical prop_count must rebuild via removed_props"
        );
        for &e in &area3 {
            assert_eq!(*world.get::<Visibility>(e).unwrap(), Visibility::Inherited);
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn prebuild_prop_images_character_emissive_linear_and_stationary_multi_task_drain() {
        bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let (tmp, install) = make_temp_install("char-emit-drain");

        // 1. Character shader emissive (`Garment` -> diffuse_linear = true -> LinearData / Rgba8Unorm)
        //    vs prop shader emissive (`Uber` -> diffuse_linear = false -> WorldColor / Rgba8UnormSrgb).
        let char_mat = r#"<Material><Derived>Garment</Derived><AlphaMode>Test</AlphaMode>
            <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\ce_d</value></input>
            <input><semantic>EmissiveMap</semantic><type>texture</type><value>\art\ce_e</value></input>
        </Material>"#;
        let files = MemFiles::new()
            .file("resources/art/char_emit.mat", char_mat)
            .file(
                "resources/art/ce_d.dds",
                make_dds_rgba(16, 16, |x, _| {
                    [180, 120, 90, if x % 8 == 0 { 255 } else { 0 }]
                }),
            )
            .file(
                "resources/art/ce_e.dds",
                make_dds_rgba(16, 16, |_, y| {
                    [40, 220, 240, if y % 8 == 0 { 255 } else { 0 }]
                }),
            );
        let mut sw_sync = SwLibrary::with_budget(TEXEL_BUDGET);
        let mut sw_worker = SwLibrary::with_budget(TEXEL_BUDGET);
        for lib in [&mut sw_sync, &mut sw_worker] {
            assert!(
                lib.capped_maps_dyed(
                    &files,
                    "resources/art/char_emit.mat",
                    PROP_MAX_SIDE,
                    Maps::All,
                    None
                )
                .is_some()
            );
        }
        let prebuilt = prebuild_prop_images(&sw_worker);
        let mut mats = Assets::<StandardMaterial>::default();
        let mut imgs_sync = Assets::<Image>::default();
        let mut imgs_async = Assets::<Image>::default();

        let mut lib_sync = viewer::materials::Library::with_budget(TEXEL_BUDGET);
        lib_sync.absorb(&mut sw_sync);
        let m_sync = lib_sync
            .named(&install, r"\art\char_emit", &mut mats, &mut imgs_sync)
            .unwrap();

        let mut lib_async = viewer::materials::Library::with_budget(TEXEL_BUDGET);
        lib_async.absorb_with_images(vec![sw_worker], prebuilt);
        let m_async = lib_async
            .named(&install, r"\art\char_emit", &mut mats, &mut imgs_async)
            .unwrap();

        let ms = mats.get(&m_sync).unwrap().clone();
        let ma = mats.get(&m_async).unwrap().clone();
        let es = imgs_sync
            .get(ms.emissive_texture.as_ref().unwrap())
            .unwrap();
        let ea = imgs_async
            .get(ma.emissive_texture.as_ref().unwrap())
            .unwrap();
        assert_eq!(
            ea.texture_descriptor.format,
            bevy::render::render_resource::TextureFormat::Rgba8Unorm,
            "character emissive must stay linear Rgba8Unorm"
        );
        assert_eq!(es.texture_descriptor.format, ea.texture_descriptor.format);
        assert_eq!(
            es.data, ea.data,
            "character emissive mip bytes must match Library::named"
        );

        // 2. Stationary multi-frame drain when >1 heavy finished task exceeds one frame's limits.
        let mut world = bevy::prelude::World::new();
        world.insert_resource(crate::config::new_game(false));
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.insert_resource(AreaMaterials {
            install: install.clone(),
            library: viewer::materials::Library::with_budget(TEXEL_BUDGET),
            reported: 0,
            enabled: true,
            draw_distance: 150.0,
            prop_budget: 500,
            decode_budget: 24,
            counts: (0, 0, 0),
            cost: viewer::PassCost::default(),
            last_report: std::time::Instant::now(),
            decoding: Default::default(),
            decoded: Default::default(),
        });
        world.spawn((
            MainCamera,
            Transform::from_translation(Vec3::ZERO),
            Projection::Perspective(PerspectiveProjection::default()),
        ));
        world.insert_resource(PendingPropMaterials::default());
        let mut sched = Schedule::default();
        sched.set_executor(SingleThreadedExecutor::new());
        sched.add_systems(
            (
                occlude,
                drain_pending_prop_materials.run_if(has_pending_prop_materials),
            )
                .chain(),
        );
        // Prime last_view so subsequent runs are stationary.
        sched.run(&mut world);
        world.flush();

        // Spawn 4 finished heavy tasks (>4 ms total absorb_with_images work across 4x8 512x512 maps)
        let mut task_names = Vec::new();
        for t in 0..4 {
            let mut task_files = MemFiles::new();
            let mut sw = SwLibrary::with_budget(TEXEL_BUDGET);
            for k in 0..8 {
                let mp = format!("resources/art/drain_{t}_{k}.mat");
                let dp = format!("resources/art/drain_{t}_{k}_d.dds");
                let xml = format!(
                    r#"<Material><Derived>Uber</Derived><AlphaMode>None</AlphaMode>
                    <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\drain_{t}_{k}_d</value></input>
                    </Material>"#
                );
                task_files = task_files.file(&mp, xml).file(
                    &dp,
                    make_dds_rgba(512, 512, |_, _| [t as u8 * 40, k as u8 * 25, 180, 255]),
                );
                assert!(
                    sw.capped_maps_dyed(&task_files, &mp, PROP_MAX_SIDE, Maps::All, None)
                        .is_some()
                );
            }
            let images = prebuild_prop_images(&sw);
            let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                DecodedPropMaterial {
                    library: sw,
                    images,
                    gpu_images: Vec::new(),
                }
            });
            while !task.is_finished() {
                std::thread::yield_now();
            }
            let name = format!("drain_task_{t}");
            task_names.push(name.clone());
            world
                .resource_mut::<AreaMaterials>()
                .decoding
                .insert(name, task);
        }

        // Run stationary frames until all 4 finished tasks drain.
        for _ in 0..16 {
            if world.resource::<AreaMaterials>().decoding.is_empty() {
                break;
            }
            sched.run(&mut world);
            world.flush();
        }
        let area = world.resource::<AreaMaterials>();
        assert!(
            area.decoding.is_empty(),
            "all tasks must drain while camera is stationary"
        );
        for name in &task_names {
            assert!(area.decoded.contains(name), "missing drained task {name}");
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn stream_area_npcs_concurrent_worker_dedup_and_84_cloth_child_hierarchy() {
        let (tmp, install) = make_temp_install("npc-conc-dedup");
        let set = make_test_anim_set_for_stream(make_test_skeleton_for_stream());
        let (cloth_model, clo) = make_cloth_84_model(12);
        let chest_model = make_test_grid_model(
            "chest_conc",
            vec!["Root".into(), "Chest".into(), "Pelvis".into()],
            16,
            16,
        );
        let head_model =
            make_test_grid_model("head_conc", vec!["Head".into(), "Neck1".into()], 12, 12);

        let chest_path = "/resources/art/dynamic/chest/conc_armor.gr2".to_string();
        let head_path = "/resources/art/dynamic/head/conc_head.gr2".to_string();
        let robe_path = "/resources/art/dynamic/robe/conc_skirt.gr2".to_string();

        let mut prefetched_models = std::collections::HashMap::new();
        prefetched_models.insert(
            chest_path.clone(),
            std::sync::Arc::new(viewer_bodies::PrefetchedGr2 {
                model: chest_model,
                cloth: None,
            }),
        );
        prefetched_models.insert(
            head_path.clone(),
            std::sync::Arc::new(viewer_bodies::PrefetchedGr2 {
                model: head_model,
                cloth: None,
            }),
        );
        prefetched_models.insert(
            robe_path.clone(),
            std::sync::Arc::new(viewer_bodies::PrefetchedGr2 {
                model: cloth_model,
                cloth: Some(clo),
            }),
        );

        let look = viewer_bodies::AreaLook {
            outfit: Outfit {
                body_type: "bmn".into(),
                parts: vec![
                    Part {
                        slot: "chest".into(),
                        model: 1,
                        mesh: chest_path,
                        material: None,
                        overrides: vec![],
                        attachments: vec![robe_path],
                        skin_group: None,
                    },
                    Part {
                        slot: "head".into(),
                        model: 2,
                        mesh: head_path,
                        material: None,
                        overrides: vec![],
                        attachments: vec![],
                        skin_group: None,
                    },
                ],
                no_index: vec![],
                unresolved: vec![],
                player: false,
            },
            skin: None,
            skin_palette: None,
            dyes: Default::default(),
            face: FaceLayers::default(),
            weapons: WeaponMeshes::default(),
            weapon_materials: vec![],
            prefetched_models,
            scale: 1.0,
            placement: ([0.0; 3], [0.0; 3]),
        };

        let spawner_a = Spawner {
            name: "conc_a".into(),
            path: "conc_a".into(),
            fqn: "npc.conc.a".into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0, 0.0, -5.0],
            rotation: JQuat::IDENTITY,
        };
        let spawner_b = Spawner {
            name: "conc_b".into(),
            path: "conc_b".into(),
            fqn: "npc.conc.b".into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [12.0, 0.0, -5.0],
            rotation: JQuat::IDENTITY,
        };

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(crate::config::new_game(false));
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        app.world_mut().spawn((
            MainCamera,
            Transform::IDENTITY,
            Projection::Perspective(PerspectiveProjection::default()),
        ));

        // Simulate two concurrent NpcLookRead worker tasks that BOTH saw empty `cached_mesh_keys`.
        let mut reading = std::collections::HashMap::new();
        for spn in [&spawner_a, &spawner_b] {
            let set_c = set.clone();
            let inst_c = install.clone();
            let look_c = look.clone();
            let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                let prepared = viewer_bodies::prepare_npc_geometry_with_set(
                    &inst_c,
                    &look_c,
                    set_c,
                    &Default::default(),
                );
                NpcLookRead {
                    look: Ok(look_c),
                    libraries: Vec::new(),
                    skins: Vec::new(),
                    images: Vec::new(),
                    gpu_images: Vec::new(),
                    body: None,
                    prepared: Some(prepared),
                }
            });
            while !task.is_finished() {
                std::thread::yield_now();
            }
            reading.insert(spawner_look_key(spn), task);
        }

        app.insert_resource(PendingAreaNpcs {
            install,
            catalog: std::sync::Arc::new(viewer::talk::PrototypeCatalog::default()),
            pending: vec![spawner_a, spawner_b],
            stream_radius: 65.0,
            looks_enabled: true,
            sets: std::collections::HashMap::from([("bmn".into(), Some(set))]),
            clip_names: None,
            shared_clip_names: None,
            placed_looks: Vec::new(),
            look_library: viewer::materials::Library::with_budget(TEXEL_BUDGET),
            mesh_cache: viewer_bodies::OutfitMeshCache::default(),
            reading,
            read: Default::default(),
            prepared: Default::default(),
            first: Default::default(),
            arrival: Default::default(),
        });

        app.add_systems(Update, stream_area_npcs);
        app.add_systems(PostUpdate, viewer_bodies::bind_skins);

        for _ in 0..32 {
            app.update();
            if app.world().resource::<PendingAreaNpcs>().pending.is_empty() {
                break;
            }
        }
        assert!(app.world().resource::<PendingAreaNpcs>().pending.is_empty());

        // First NPC adds 2 non-cloth (chest + head) + 1 cloth = 3 meshes.
        // Second concurrent NPC must reuse chest + head from mesh_cache and add ONLY 1 cloth mesh -> 4 total!
        assert_eq!(
            app.world().resource::<Assets<Mesh>>().len(),
            4,
            "concurrent workers must deduplicate non-cloth Mesh assets on main thread"
        );

        let mut bodies_q = app
            .world_mut()
            .query::<(Entity, &viewer_bodies::SkinnedBody, &Children)>();
        let bodies: Vec<_> = bodies_q
            .iter(app.world())
            .map(|(root, body, children)| {
                (
                    root,
                    body.cloth[0].joints.clone(),
                    body.joints.clone(),
                    body.pieces.clone(),
                    children.iter().collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(bodies.len(), 2);
        for (root, cloth_joints, all_joints, pieces, root_children) in bodies {
            assert_eq!(cloth_joints.len(), 84);
            for cj in &cloth_joints {
                assert_eq!(
                    app.world().get::<ChildOf>(*cj).map(|c| c.parent()),
                    Some(root),
                    "cloth joint must have ChildOf(root)"
                );
                assert!(root_children.contains(cj));
            }
            for j in &all_joints {
                assert_eq!(
                    app.world().get::<ChildOf>(*j).map(|c| c.parent()),
                    Some(root),
                    "skeleton/cloth joint must have ChildOf(root)"
                );
            }
            for p in &pieces {
                assert_eq!(
                    app.world().get::<ChildOf>(*p).map(|c| c.parent()),
                    Some(root),
                    "skinned piece must have ChildOf(root)"
                );
            }
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn spawner_look_key_distinguishes_shared_encounter_names() {
        let make = |slot: &str, pos: [f32; 3]| viewer::model::Spawner {
            name: "e01_gnarls_sf01".into(),
            path: "enc.location.tython.world.e01_gnarls".into(),
            fqn: "enc.location.tython.world.e01_gnarls".into(),
            kind: viewer::model::SpawnerKind::Creature,
            encounter: Some(swtor_world::spawners::EncounterSlot {
                fqn: "enc.location.tython.world.e01_gnarls".into(),
                slot: slot.into(),
            }),
            encounter_instance: Some(12345),
            idle: None,
            position: pos,
            rotation: fmt_swtor::math::Quat::IDENTITY,
        };
        let a = make("bantha_slot", [1.0, 2.0, 3.0]);
        let b = make("flesh_raider_slot", [1.0, 2.0, 3.0]);
        let c = make("bantha_slot", [4.0, 2.0, 3.0]);
        assert_ne!(spawner_look_key(&a), spawner_look_key(&b));
        assert_ne!(spawner_look_key(&a), spawner_look_key(&c));
        assert_eq!(spawner_look_key(&a), spawner_look_key(&a));
    }

    #[test]
    fn occlude_culls_unreachable_rooms_and_preserves_shadow_only_casters() {
        let (tmp, install) = make_temp_install("occlude-pvs-shadow");
        let empty_profile = swtor_world::lighting::Profile::read("test", "~0|1|1|a|1|b|").unwrap();
        let make_zone = |room: &str, min_x: f32, max_x: f32| viewer_lighting::LoadedZone {
            zone: swtor_world::lighting::RoomZone {
                room: room.to_string(),
                min: [min_x, -10.0, -10.0],
                max: [max_x, 10.0, 10.0],
                lighting: swtor_world::lighting::Lighting::of(&empty_profile),
            },
            room: viewer_lighting::RoomLight {
                ambient: Color::WHITE,
                brightness: 1.0,
                lights: Vec::new(),
            },
            ramp: None,
            ramp_shadow: None,
            lamps: Vec::new(),
            environment: None,
            color_cube: None,
            cloud_texture: None,
            cloud_mask_texture: None,
        };
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .insert_resource(crate::config::new_game(false))
            .insert_resource(PendingPropMaterials::default())
            .insert_resource(AreaMaterials {
                install,
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: true,
                draw_distance: 200.0,
                prop_budget: 1000,
                decode_budget: 16,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            })
            .insert_resource(viewer_lighting::AreaLighting {
                lighting: swtor_world::lighting::Lighting::of(&empty_profile),
                lamps: vec![],
                fx_lights: vec![],
                ramp: None,
                ramp_shadow: None,
                environment: None,
                color_cube: None,
                identity_lut: Handle::default(),
                cloud_texture: None,
                cloud_mask_texture: None,
                zones: vec![
                    make_zone("room_a", -10.0, 10.0),
                    make_zone("room_b", 20.0, 40.0),
                ],
                portals: Default::default(),
                portal_quads: vec![],
                sky_anchors: Default::default(),
            })
            .insert_resource(viewer_lighting::RoomTransition {
                active_zone: Some(0),
                active_sky: None,
                lut_blend: 1.0,
                active_rim: 0.0,
            })
            .insert_resource(RoomPvs {
                visible_rooms: std::collections::HashMap::from([("room_a".to_string(), vec![])]),
            })
            .add_systems(Update, occlude);

        app.world_mut().spawn((
            MainCamera,
            Transform::from_xyz(0.0, 1.5, 0.0).looking_at(Vec3::new(0.0, 1.5, -10.0), Vec3::Y),
            Projection::Perspective(PerspectiveProjection::default()),
        ));
        let dir_light = app
            .world_mut()
            .spawn((
                DirectionalLight {
                    shadow_maps_enabled: true,
                    ..default()
                },
                bevy::light::CascadeShadowConfig::default(),
            ))
            .id();

        let prop_a = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([-1.0, 0.0, -6.0], [1.0, 2.0, -4.0]),
                    occluder: None,
                },
                PropRoom("room_a".to_string()),
                Visibility::Hidden,
                bevy::camera::visibility::RenderLayers::layer(0),
            ))
            .id();

        // Unreachable room_b shadow-casting structure within directional shadow distance.
        let prop_b_caster = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([-2.0, 0.0, 25.0], [2.0, 10.0, 29.0]),
                    occluder: None,
                },
                PropRoom("room_b".to_string()),
                Visibility::Inherited,
                bevy::camera::visibility::RenderLayers::layer(0),
            ))
            .id();

        // Unreachable room_b non-shadow-casting clutter must be Visibility::Hidden.
        let prop_b_clutter = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([-0.5, 0.0, 25.0], [0.5, 0.5, 26.0]),
                    occluder: None,
                },
                PropRoom("room_b".to_string()),
                Visibility::Inherited,
                bevy::camera::visibility::RenderLayers::layer(0),
                bevy::light::NotShadowCaster,
            ))
            .id();

        app.update();

        assert_eq!(
            *app.world().get::<Visibility>(prop_a).unwrap(),
            Visibility::Inherited
        );
        assert_eq!(
            *app.world()
                .get::<bevy::camera::visibility::RenderLayers>(prop_a)
                .unwrap(),
            bevy::camera::visibility::RenderLayers::layer(0)
        );
        assert_eq!(
            *app.world().get::<Visibility>(prop_b_caster).unwrap(),
            Visibility::Inherited,
            "culled shadow caster within shadow range must keep Inherited visibility"
        );
        assert_eq!(
            *app.world()
                .get::<bevy::camera::visibility::RenderLayers>(prop_b_caster)
                .unwrap(),
            bevy::camera::visibility::RenderLayers::layer(SHADOW_ONLY_RENDER_LAYER),
            "culled shadow caster must move to SHADOW_ONLY_RENDER_LAYER"
        );
        assert_eq!(
            *app.world().get::<Visibility>(prop_b_clutter).unwrap(),
            Visibility::Hidden,
            "culled non-shadow-caster must be Hidden"
        );
        assert!(
            app.world()
                .get::<bevy::camera::visibility::RenderLayers>(dir_light)
                .unwrap()
                .intersects(&bevy::camera::visibility::RenderLayers::layer(
                    SHADOW_ONLY_RENDER_LAYER
                )),
            "shadow-casting DirectionalLight must include SHADOW_ONLY_RENDER_LAYER"
        );

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn occlude_hides_culled_props_without_shadow_layer_when_dir_shadows_disabled() {
        let (tmp, install) = make_temp_install("occlude-no-dir-shadows");
        let empty_profile = swtor_world::lighting::Profile::read("test", "~0|1|1|a|1|b|").unwrap();
        let make_zone = |room: &str, min_x: f32, max_x: f32| viewer_lighting::LoadedZone {
            zone: swtor_world::lighting::RoomZone {
                room: room.to_string(),
                min: [min_x, -5.0, -5.0],
                max: [max_x, 5.0, 5.0],
                lighting: swtor_world::lighting::Lighting::of(&empty_profile),
            },
            room: viewer_lighting::RoomLight {
                ambient: Color::WHITE,
                brightness: 1.0,
                lights: Vec::new(),
            },
            ramp: None,
            ramp_shadow: None,
            lamps: Vec::new(),
            environment: None,
            color_cube: None,
            cloud_texture: None,
            cloud_mask_texture: None,
        };
        let mut pvs = std::collections::HashMap::new();
        pvs.insert("room_a".to_string(), vec![]);
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .insert_resource(crate::config::new_game(false))
            .insert_resource(PendingPropMaterials::default())
            .insert_resource(AreaMaterials {
                install,
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: false,
                draw_distance: 200.0,
                prop_budget: 1000,
                decode_budget: 16,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            })
            .insert_resource(RoomPvs { visible_rooms: pvs })
            .insert_resource(viewer_lighting::AreaLighting {
                lighting: swtor_world::lighting::Lighting::of(&empty_profile),
                lamps: vec![],
                fx_lights: vec![],
                ramp: None,
                ramp_shadow: None,
                environment: None,
                color_cube: None,
                identity_lut: Handle::default(),
                cloud_texture: None,
                cloud_mask_texture: None,
                zones: vec![
                    make_zone("room_a", -5.0, 5.0),
                    make_zone("room_b", 20.0, 30.0),
                ],
                portals: Default::default(),
                portal_quads: vec![],
                sky_anchors: Default::default(),
            })
            .insert_resource(viewer_lighting::RoomTransition {
                active_zone: Some(0),
                active_sky: None,
                lut_blend: 1.0,
                active_rim: 0.0,
            })
            .add_systems(Update, occlude);

        // DirectionalLight has shadow_maps_enabled = false (sealed interior).
        app.world_mut().spawn(DirectionalLight {
            shadow_maps_enabled: false,
            ..default()
        });
        app.world_mut().spawn((
            MainCamera,
            Transform::from_xyz(0.0, 1.5, 0.0).looking_at(Vec3::new(0.0, 1.5, -10.0), Vec3::Y),
            Projection::Perspective(PerspectiveProjection::default()),
        ));

        let culled_prop = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([22.0, 0.0, -2.0], [26.0, 4.0, 2.0]),
                    occluder: None,
                },
                PropRoom("room_b".to_string()),
                Visibility::Inherited,
                bevy::camera::visibility::RenderLayers::layer(0),
            ))
            .id();
        // This one also lost the sun's shadow by its distance from the camera.
        let far_prop = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([22.0, 0.0, -2.0], [26.0, 4.0, 2.0]),
                    occluder: None,
                },
                PropRoom("room_b".to_string()),
                Visibility::Inherited,
                bevy::camera::visibility::RenderLayers::layer(0),
                NoSunShadow,
                SunDistanceSuppressed,
            ))
            .id();

        app.update();

        assert_eq!(
            *app.world().get::<Visibility>(culled_prop).unwrap(),
            Visibility::Hidden,
            "culled prop in sealed interior with dir shadows off must be Hidden"
        );
        assert_eq!(
            *app.world()
                .get::<bevy::camera::visibility::RenderLayers>(culled_prop)
                .unwrap(),
            bevy::camera::visibility::RenderLayers::layer(0),
            "culled prop must NOT move to SHADOW_ONLY_RENDER_LAYER when dir shadows are disabled"
        );
        assert!(
            app.world().resource::<PendingPropMaterials>().hide_outdoor,
            "sealed interior with no outdoor rooms visible must set hide_outdoor"
        );

        // A lamp that casts shadows and reaches the props keeps both in its
        // map, although the camera does not move. One that ends short of them
        // does not.
        let spawn_lamp = |app: &mut App, reach: f32| {
            let at = Vec3::new(20.0, 3.0, 0.0);
            app.world_mut()
                .spawn((
                    SpotLight {
                        shadow_maps_enabled: true,
                        range: reach,
                        ..default()
                    },
                    GlobalTransform::from(Transform::from_translation(at)),
                    test_lamp_source(reach),
                ))
                .id()
        };
        let in_shadow_maps = |app: &App, prop: Entity| {
            *app.world().get::<Visibility>(prop).unwrap() == Visibility::Inherited
                && *app
                    .world()
                    .get::<bevy::camera::visibility::RenderLayers>(prop)
                    .unwrap()
                    == bevy::camera::visibility::RenderLayers::layer(SHADOW_ONLY_RENDER_LAYER)
                && !app
                    .world()
                    .entity(prop)
                    .contains::<bevy::light::NotShadowCaster>()
        };
        let short = spawn_lamp(&mut app, 1.0);
        app.update();
        assert!(!in_shadow_maps(&app, culled_prop));
        assert!(!in_shadow_maps(&app, far_prop));
        app.world_mut().despawn(short);
        let lamp = spawn_lamp(&mut app, 10.0);
        app.update();
        assert!(in_shadow_maps(&app, culled_prop));
        assert!(in_shadow_maps(&app, far_prop));
        app.world_mut().despawn(lamp);
        app.update();
        assert!(!in_shadow_maps(&app, culled_prop));

        let _ = std::fs::remove_dir_all(tmp);
    }

    /// A lamp that lights `reach` metres all around it.
    fn test_lamp_source(reach: f32) -> viewer::swtor_lights::SwtorLocalLightSource {
        viewer::swtor_lights::SwtorLocalLightSource {
            light_type: viewer::swtor_lights::SWTOR_LIGHT_TYPE_OMNI,
            color: [1.0; 3],
            intensity: 1.0,
            range: reach,
            half_extents: Vec3::splat(reach),
            inv_rear_falloff: 1.0,
            dir: Vec3::NEG_Y,
            proj_right: Vec3::X,
            proj_up: Vec3::Z,
            inner_angle: 0.5,
            outer_angle: 1.0,
            shadow_angle: 1.0,
            shadow_dead_zone: 0.1,
            shadow_depth_bias: 0.0,
            range_factor: 1.0,
            flags: viewer::swtor_lights::SWTOR_LIGHT_FLAG_CASTS_SHADOWS,
            gobo_uv_rect: [0.0; 4],
            falloff_v: -1.0,
            ramp_v: -1.0,
            room: "room_b".into(),
            restrict_to_room: false,
            fade: 1.0,
            target_fade: 1.0,
        }
    }

    /// Levels of a prop 1.5 m around (0, 1, -100) that change 30 m and 80 m
    /// from its surface, for the default camera in a 1080 pixel window.
    fn three_levels(meshes: [&Handle<Mesh>; 3]) -> (PropDetail, PropLod) {
        let scale = distance_scale(1080.0, PerspectiveProjection::default().fov);
        let [a, b, c] = meshes.map(|m| Some(m.clone()));
        let ends = [30.0 / scale, 80.0 / scale, 1.0, 0.0];
        (
            PropDetail {
                centre: Vec3::new(0.0, 1.0, -100.0),
                radius: 1.5,
                start: 0.0,
                end: 1.0,
                last_level: true,
            },
            PropLod {
                levels: [a, b, c, None],
                ends,
                active: 0,
            },
        )
    }

    #[test]
    fn prop_lod_swaps_mesh_handle_by_camera_distance() {
        let (tmp, install) = make_temp_install("prop-lod-swap");
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .insert_resource(crate::config::new_game(false))
            .insert_resource(PendingPropMaterials::default())
            .insert_resource(AreaMaterials {
                install,
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: true,
                draw_distance: 200.0,
                prop_budget: 1000,
                decode_budget: 16,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            })
            .add_systems(Update, occlude);

        let (h0, h1, h2) = {
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            (
                meshes.add(Mesh::new(
                    bevy::mesh::PrimitiveTopology::TriangleList,
                    bevy::asset::RenderAssetUsages::RENDER_WORLD,
                )),
                meshes.add(Mesh::new(
                    bevy::mesh::PrimitiveTopology::TriangleList,
                    bevy::asset::RenderAssetUsages::RENDER_WORLD,
                )),
                meshes.add(Mesh::new(
                    bevy::mesh::PrimitiveTopology::TriangleList,
                    bevy::asset::RenderAssetUsages::RENDER_WORLD,
                )),
            )
        };

        let cam = app
            .world_mut()
            .spawn((
                MainCamera,
                Transform::from_xyz(0.0, 1.5, 0.0).looking_at(Vec3::new(0.0, 1.5, -10.0), Vec3::Y),
                Projection::Perspective(PerspectiveProjection::default()),
            ))
            .id();

        let prop = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([-1.0, 0.0, -101.0], [1.0, 2.0, -99.0]),
                    occluder: None,
                },
                Transform::from_xyz(0.0, 1.0, -100.0),
                GlobalTransform::from_xyz(0.0, 1.0, -100.0),
                three_levels([&h0, &h1, &h2]),
                Mesh3d(h0.clone()),
                Visibility::Inherited,
            ))
            .id();

        // At ~99 m -> LOD 2.
        app.update();
        assert_eq!(app.world().get::<PropLod>(prop).unwrap().active, 2);
        assert_eq!(app.world().get::<Mesh3d>(prop).unwrap().0.id(), h2.id());

        // Move camera to z = -50 -> ~49 m -> LOD 1.
        app.world_mut()
            .get_mut::<Transform>(cam)
            .unwrap()
            .translation = Vec3::new(0.0, 1.5, -50.0);
        app.update();
        assert_eq!(app.world().get::<PropLod>(prop).unwrap().active, 1);
        assert_eq!(app.world().get::<Mesh3d>(prop).unwrap().0.id(), h1.id());

        // From the same place, a narrower view or a taller window makes the
        // prop larger on screen, so it goes back to LOD 0.
        let set_fov = |app: &mut App, fov: f32| {
            *app.world_mut().get_mut::<Projection>(cam).unwrap() =
                Projection::Perspective(PerspectiveProjection { fov, ..default() });
            app.update();
        };
        set_fov(&mut app, 0.3);
        assert_eq!(app.world().get::<PropLod>(prop).unwrap().active, 0);
        set_fov(&mut app, PerspectiveProjection::default().fov);
        assert_eq!(app.world().get::<PropLod>(prop).unwrap().active, 1);
        for (height, level) in [(3240, 0), (1080, 1)] {
            app.world_mut().entity_mut(cam).insert(Camera {
                viewport: Some(bevy::camera::Viewport {
                    physical_size: UVec2::new(1920, height),
                    ..default()
                }),
                ..default()
            });
            app.update();
            assert_eq!(app.world().get::<PropLod>(prop).unwrap().active, level);
        }

        // Move camera to z = -90 -> ~9 m -> LOD 0.
        app.world_mut()
            .get_mut::<Transform>(cam)
            .unwrap()
            .translation = Vec3::new(0.0, 1.5, -90.0);
        app.update();
        assert_eq!(app.world().get::<PropLod>(prop).unwrap().active, 0);
        assert_eq!(app.world().get::<Mesh3d>(prop).unwrap().0.id(), h0.id());

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn try_collapse_prop_lod_guards_multi_submesh_and_computes_union_aabb() {
        let mut meshes = Assets::<Mesh>::default();
        let h_a0 = meshes.add(Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        ));
        let h_b0 = meshes.add(Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        ));
        let h_1 = meshes.add(Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        ));
        let h_2 = meshes.add(Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        ));

        let aabb0 = bevy::camera::primitives::Aabb::from_min_max(
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, 2.0, 1.0),
        );
        let aabb1 = bevy::camera::primitives::Aabb::from_min_max(
            Vec3::new(-5.0, 0.0, -2.0),
            Vec3::new(4.0, 3.0, 2.0),
        );

        // Multi-submesh at LOD 0 with the same material must NOT collapse.
        let two = [true, true, false, false];
        let multi = [
            (Some("wall"), Some(0), h_a0.clone(), Some(aabb0)),
            (Some("wall"), Some(0), h_b0.clone(), Some(aabb0)),
            (Some("wall"), Some(1), h_1.clone(), Some(aabb1)),
        ];
        let mut consumed = vec![false; multi.len()];
        assert!(
            try_collapse_prop_lod(0, Some("wall"), &[0, 1, 2], &mut consumed, two, |i| multi
                [i]
                .clone())
            .is_none()
        );
        assert_eq!(consumed, vec![false, false, false]);

        // Single submesh per LOD level collapses and computes the union AABB,
        // in whatever order the file lists the levels.
        let four = [true; LEVELS];
        let single = [
            (Some("wall"), Some(2), h_2.clone(), None),
            (Some("wall"), Some(0), h_a0.clone(), Some(aabb0)),
            (Some("wall"), Some(3), h_b0.clone(), None),
            (Some("wall"), Some(1), h_1.clone(), Some(aabb1)),
        ];
        let all = [0, 1, 2, 3];
        let mut consumed = vec![false; single.len()];
        let (levels, union_aabb, finest) =
            try_collapse_prop_lod(0, Some("wall"), &all, &mut consumed, four, |i| {
                single[i].clone()
            })
            .expect("unique per-LOD submeshes should collapse");
        let ids = levels.map(|l| l.expect("every level has a mesh").id());
        assert_eq!(ids, [h_a0.id(), h_1.id(), h_2.id(), h_b0.id()]);
        assert_eq!(finest, 1);
        assert_eq!(consumed, vec![false, true, true, true]);
        let union = union_aabb.expect("union AABB should be present");
        assert_eq!(Vec3::from(union.min()), Vec3::new(-5.0, 0.0, -2.0));
        assert_eq!(Vec3::from(union.max()), Vec3::new(4.0, 3.0, 2.0));

        // A material that is missing from one of the model's levels must go
        // away at that level, so its parts stay apart.
        let mut consumed = vec![false; single.len()];
        assert!(
            try_collapse_prop_lod(0, Some("wall"), &all[..3], &mut consumed, four, |i| {
                single[i].clone()
            })
            .is_none()
        );
        assert_eq!(consumed, vec![false; 4]);
    }

    #[test]
    fn a_prop_too_small_on_screen_casts_only_into_the_maps_of_lamps() {
        let (tmp, install) = make_temp_install("occlude-detail-cull");
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .insert_resource(crate::config::new_game(false))
            .insert_resource(PendingPropMaterials::default())
            .insert_resource(AreaMaterials {
                install,
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: false,
                draw_distance: 200.0,
                prop_budget: 1000,
                decode_budget: 16,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            })
            .add_systems(Update, occlude);
        app.world_mut().spawn(DirectionalLight {
            shadow_maps_enabled: true,
            ..default()
        });
        let cam = app
            .world_mut()
            .spawn((
                MainCamera,
                Transform::from_xyz(0.0, 0.0, 0.0),
                Projection::Perspective(PerspectiveProjection::default()),
            ))
            .id();
        // 0.17 m around its centre, 60 m away: past 0.06 * 0.17 * 2607 = 27 m.
        let bounds = Box3::new([-0.1, -0.1, -60.1], [0.1, 0.1, -59.9]);
        let detail = PropDetail::new(&bounds, (0.0, 0.06));
        let layer = bevy::camera::visibility::RenderLayers::layer;
        let prop = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds,
                    occluder: None,
                },
                detail,
                Transform::from_xyz(0.0, 0.0, -60.0),
                Visibility::Inherited,
                layer(0),
            ))
            .id();
        let door = app.world_mut().spawn((detail, layer(0))).id();
        let state = |app: &App| {
            let layers = |e| {
                app.world()
                    .get::<bevy::camera::visibility::RenderLayers>(e)
                    .cloned()
                    .unwrap()
            };
            (
                *app.world().get::<Visibility>(prop).unwrap(),
                layers(prop),
                layers(door),
            )
        };
        app.update();
        let nowhere = bevy::camera::visibility::RenderLayers::none();
        assert_eq!(state(&app), (Visibility::Hidden, layer(0), nowhere.clone()));

        // Beside a lamp that casts shadows both stay in its map. A level that
        // gives way to a coarser one does not, and neither does a part that
        // casts nothing into lamps.
        let finer = PropDetail {
            last_level: false,
            ..detail
        };
        let finer = app.world_mut().spawn((finer, layer(0))).id();
        let unlit = app.world_mut().spawn((detail, layer(0), NoLampShadow)).id();
        let lamp = app
            .world_mut()
            .spawn((
                SpotLight {
                    shadow_maps_enabled: true,
                    range: 5.0,
                    ..default()
                },
                GlobalTransform::from_xyz(0.0, 3.0, -60.0),
                test_lamp_source(5.0),
            ))
            .id();
        app.update();
        let shadow_only = layer(SHADOW_ONLY_RENDER_LAYER);
        assert_eq!(
            state(&app),
            (Visibility::Inherited, shadow_only.clone(), shadow_only)
        );
        for part in [finer, unlit] {
            let layers = app
                .world()
                .get::<bevy::camera::visibility::RenderLayers>(part);
            assert_eq!(layers, Some(&nowhere));
        }
        app.world_mut().despawn(lamp);
        app.update();
        let (visibility, _, door_layers) = state(&app);
        assert_eq!((visibility, door_layers), (Visibility::Hidden, nowhere));

        app.world_mut()
            .get_mut::<Transform>(cam)
            .unwrap()
            .translation = Vec3::new(0.0, 0.0, -40.0);
        app.update();
        assert_eq!(state(&app), (Visibility::Inherited, layer(0), layer(0)));
        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn material_style_and_size_decide_the_shadow_maps_of_a_part() {
        let mesh = |half: f32| {
            bevy::camera::primitives::Aabb::from_min_max(Vec3::splat(-half), Vec3::splat(half))
        };
        let (large, tiny) = (mesh(1.0), mesh(0.1));
        let kind = |material, sun, lamps, diagonal: f32, mesh| {
            caster_kind(material, sun, lamps, diagonal * diagonal, mesh)
        };
        use ShadowCasterKind::{LampsOnly, Nothing, SunAndLamps, SunOnly};
        assert_eq!(kind(true, true, true, 3.0, Some(&large)), SunAndLamps);
        assert_eq!(kind(true, true, true, 3.0, None), SunAndLamps);
        // Small parts still cast into the maps of lamps.
        assert_eq!(kind(true, true, true, 2.0, Some(&large)), LampsOnly);
        assert_eq!(kind(true, true, true, 3.0, Some(&tiny)), LampsOnly);
        // The placement can turn off either kind of light.
        assert_eq!(kind(true, false, true, 3.0, Some(&large)), LampsOnly);
        assert_eq!(kind(true, true, false, 3.0, Some(&large)), SunOnly);
        assert_eq!(kind(true, true, false, 2.0, Some(&large)), Nothing);
        assert_eq!(kind(true, false, false, 3.0, Some(&large)), Nothing);
        // A blended material or a decal casts nothing at any size.
        assert_eq!(kind(false, true, true, 90.0, Some(&large)), Nothing);
    }

    #[test]
    fn occlude_suppresses_distant_shadow_casters_with_hysteresis() {
        let (tmp, install) = make_temp_install("occlude-shadow-dist-hyst");
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .insert_resource(crate::config::new_game(false))
            .insert_resource(PendingPropMaterials::default())
            .insert_resource(AreaMaterials {
                install,
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: true,
                draw_distance: 300.0,
                prop_budget: 1000,
                decode_budget: 16,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            })
            .add_systems(Update, occlude);

        // DirectionalLight with maximum_distance = 100 m (out at 115 m, in at 105 m).
        let cascades = bevy::light::CascadeShadowConfigBuilder {
            num_cascades: 4,
            maximum_distance: 100.0,
            ..default()
        }
        .build();
        app.world_mut().spawn((
            DirectionalLight {
                shadow_maps_enabled: true,
                ..default()
            },
            cascades,
        ));

        let cam = app
            .world_mut()
            .spawn((
                MainCamera,
                Transform::from_xyz(0.0, 1.5, 0.0).looking_at(Vec3::new(0.0, 1.5, -10.0), Vec3::Y),
                Projection::Perspective(PerspectiveProjection::default()),
            ))
            .id();

        let prop = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([-1.0, 0.0, -122.0], [1.0, 4.0, -120.0]),
                    occluder: None,
                },
                Visibility::Inherited,
                bevy::camera::visibility::RenderLayers::layer(0),
            ))
            .id();

        // The same place again, for a pane of glass and for a small part that
        // the sun's maps leave out at any distance.
        let mut another = || {
            app.world_mut()
                .spawn((
                    AreaProp {
                        bounds: Box3::new([-1.0, 0.0, -122.0], [1.0, 4.0, -120.0]),
                        occluder: None,
                    },
                    Visibility::Inherited,
                    bevy::camera::visibility::RenderLayers::layer(0),
                ))
                .id()
        };
        let (glass, small) = (another(), another());
        app.world_mut().entity_mut(small).insert(NoSunShadow);
        let marks = |app: &App, prop: Entity| {
            let prop = app.world().entity(prop);
            (
                prop.contains::<NoSunShadow>(),
                prop.contains::<SunDistanceSuppressed>(),
                prop.contains::<bevy::light::NotShadowCaster>(),
            )
        };

        // At 120 m (> 100 + 15 m): out of the sun's maps, and of no others.
        app.update();
        assert_eq!(marks(&app, prop), (true, true, false));
        assert_eq!(marks(&app, small), (true, false, false));
        // The glass gets its own material after that, which casts nothing.
        app.world_mut()
            .entity_mut(glass)
            .insert(bevy::light::NotShadowCaster);

        // Move camera to z = -10 -> 110 m (inside 105..115 m hysteresis band): stays suppressed.
        app.world_mut()
            .get_mut::<Transform>(cam)
            .unwrap()
            .translation = Vec3::new(0.0, 1.5, -10.0);
        app.update();
        assert!(
            app.world().get::<SunDistanceSuppressed>(prop).is_some(),
            "prop inside hysteresis band must stay suppressed without churn"
        );

        // Move camera to z = -20 -> 100 m (< 100 + 5 m): restored.
        app.world_mut()
            .get_mut::<Transform>(cam)
            .unwrap()
            .translation = Vec3::new(0.0, 1.5, -20.0);
        app.update();
        assert_eq!(marks(&app, prop), (false, false, false));
        assert_eq!(marks(&app, small), (true, false, false));
        assert_eq!(marks(&app, glass), (false, false, true));

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn cone_preload_prioritizes_forward_chunks_over_rear_chunks() {
        let eye = Vec2::ZERO;
        let forward = Vec2::new(0.0, -1.0);
        // Forward chunk at 60 m is scored and prioritized.
        let fwd_score = super::cone_preload_score(eye, forward, Vec2::new(0.0, -60.0), 120.0);
        assert!(fwd_score.is_some());
        // Rear chunk at 60 m is outside the cone.
        assert!(super::cone_preload_score(eye, forward, Vec2::new(0.0, 60.0), 120.0).is_none());
        // Near-camera radial chunk at 16 m is always preloaded.
        assert!(super::cone_preload_score(eye, forward, Vec2::new(0.0, 16.0), 120.0).is_some());
    }

    #[test]
    fn occlude_portal_pvs_runs_with_obb_grid_disabled_and_keeps_doorway_rooms() {
        let (tmp, install) = make_temp_install("occlude-doorway-pvs");
        let empty_profile = swtor_world::lighting::Profile::read("test", "~0|1|1|a|1|b|").unwrap();
        let make_zone = |room: &str, min_z: f32, max_z: f32| viewer_lighting::LoadedZone {
            zone: swtor_world::lighting::RoomZone {
                room: room.to_string(),
                min: [-10.0, -5.0, min_z],
                max: [10.0, 5.0, max_z],
                lighting: swtor_world::lighting::Lighting::of(&empty_profile),
            },
            room: viewer_lighting::RoomLight {
                ambient: Color::WHITE,
                brightness: 1.0,
                lights: Vec::new(),
            },
            ramp: None,
            ramp_shadow: None,
            lamps: Vec::new(),
            environment: None,
            color_cube: None,
            cloud_texture: None,
            cloud_mask_texture: None,
        };
        // Portal doorway connecting room_a to room_b at z = -5.
        let portal = swtor_world::lighting::RoomPortal {
            from: "room_a".to_string(),
            to: "room_b".to_string(),
            center: [0.0, 1.5, -5.0],
            corners: [
                [-1.5, 0.0, -5.0],
                [1.5, 0.0, -5.0],
                [1.5, 3.0, -5.0],
                [-1.5, 3.0, -5.0],
            ],
            normal: [0.0, 0.0, 1.0],
            axis_u: [1.0, 0.0, 0.0],
            axis_v: [0.0, 1.0, 0.0],
            half_extents_xz: [1.5, 1.5],
        };
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .insert_resource(crate::config::new_game(false))
            .insert_resource(PendingPropMaterials::default())
            .insert_resource(AreaMaterials {
                install,
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: false, // OBB software depth grid off by default
                draw_distance: 200.0,
                prop_budget: 1000,
                decode_budget: 16,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            })
            .insert_resource(viewer_lighting::AreaLighting {
                lighting: swtor_world::lighting::Lighting::of(&empty_profile),
                lamps: vec![],
                fx_lights: vec![],
                ramp: None,
                ramp_shadow: None,
                environment: None,
                color_cube: None,
                identity_lut: Handle::default(),
                cloud_texture: None,
                cloud_mask_texture: None,
                zones: vec![
                    make_zone("room_a", -5.0, 5.0),
                    make_zone("room_b", -25.0, -5.0),
                    make_zone("room_c", 20.0, 40.0),
                ],
                portals: Default::default(),
                portal_quads: vec![portal],
                sky_anchors: Default::default(),
            })
            .insert_resource(viewer_lighting::RoomTransition {
                active_zone: Some(0),
                active_sky: None,
                lut_blend: 1.0,
                active_rim: 0.0,
            })
            .insert_resource(RoomPvs::default())
            .add_systems(Update, occlude);

        app.world_mut().spawn((
            MainCamera,
            Transform::from_xyz(0.0, 1.5, 0.0).looking_at(Vec3::new(0.0, 1.5, -10.0), Vec3::Y),
            Projection::Perspective(PerspectiveProjection::default()),
        ));

        // Bulkhead wall in room_a whose solid OBB spans across the doorway at z = -5.
        let bulkhead_bounds = Box3::new([-8.0, 0.0, -5.5], [8.0, 4.0, -4.5]);
        let bulkhead = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: bulkhead_bounds,
                    occluder: Some(Occluder::placed(
                        &bulkhead_bounds,
                        [0.0; 3],
                        fmt_swtor::math::Quat::IDENTITY,
                        [1.0; 3],
                    )),
                },
                PropRoom("room_a".to_string()),
                Visibility::Hidden,
                bevy::camera::visibility::RenderLayers::layer(0),
            ))
            .id();

        // Object past the doorway in room_b (behind bulkhead's OBB).
        let prop_past_door = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([-1.0, 0.0, -12.0], [1.0, 2.0, -10.0]),
                    occluder: None,
                },
                PropRoom("room_b".to_string()),
                Visibility::Hidden,
                bevy::camera::visibility::RenderLayers::layer(0),
            ))
            .id();

        // Unreachable room_c prop must still be culled by portal/PVS.
        let prop_unreachable = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([-1.0, 0.0, 25.0], [1.0, 2.0, 27.0]),
                    occluder: None,
                },
                PropRoom("room_c".to_string()),
                Visibility::Inherited,
                bevy::camera::visibility::RenderLayers::layer(0),
            ))
            .id();

        app.update();

        assert_eq!(
            *app.world().get::<Visibility>(bulkhead).unwrap(),
            Visibility::Inherited
        );
        assert_eq!(
            *app.world().get::<Visibility>(prop_past_door).unwrap(),
            Visibility::Inherited,
            "object past open doorway must stay visible when OBB depth grid is off"
        );
        assert_eq!(
            *app.world().get::<Visibility>(prop_unreachable).unwrap(),
            Visibility::Hidden,
            "unreachable room behind closed walls must still be culled by portal PVS"
        );

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn occlude_hides_nothing_when_either_camera_or_active_room_is_unknown() {
        let empty_profile = swtor_world::lighting::Profile::read("test", "~0|1|1|a|1|b|").unwrap();
        let make_zone = |room: &str, min_x: f32, max_x: f32| viewer_lighting::LoadedZone {
            zone: swtor_world::lighting::RoomZone {
                room: room.to_string(),
                min: [min_x, -5.0, -5.0],
                max: [max_x, 5.0, 5.0],
                lighting: swtor_world::lighting::Lighting::of(&empty_profile),
            },
            room: viewer_lighting::RoomLight {
                ambient: Color::WHITE,
                brightness: 1.0,
                lights: Vec::new(),
            },
            ramp: None,
            ramp_shadow: None,
            lamps: Vec::new(),
            environment: None,
            color_cube: None,
            cloud_texture: None,
            cloud_mask_texture: None,
        };

        for (cam_x, active_zone_idx, label) in [
            (
                0.0_f32,
                Some(1_usize),
                "known camera room + unknown player room",
            ),
            (
                25.0_f32,
                Some(0_usize),
                "unknown camera room + known player room",
            ),
        ] {
            let (tmp, install) = make_temp_install("occlude-unknown-room");
            let mut pvs = std::collections::HashMap::new();
            // room_a is known (has an explicit PVS entry), room_b is unknown.
            pvs.insert("room_a".to_string(), vec![]);

            let mut app = App::new();
            app.add_plugins((MinimalPlugins, AssetPlugin::default()))
                .init_asset::<Mesh>()
                .init_asset::<StandardMaterial>()
                .init_asset::<Image>()
                .insert_resource(crate::config::new_game(false))
                .insert_resource(PendingPropMaterials::default())
                .insert_resource(AreaMaterials {
                    install,
                    library: viewer::materials::Library::default(),
                    reported: 0,
                    enabled: false,
                    draw_distance: 200.0,
                    prop_budget: 1000,
                    decode_budget: 16,
                    counts: (0, 0, 0),
                    cost: viewer::PassCost::default(),
                    last_report: std::time::Instant::now(),
                    decoding: Default::default(),
                    decoded: Default::default(),
                })
                .insert_resource(RoomPvs { visible_rooms: pvs })
                .insert_resource(viewer_lighting::AreaLighting {
                    lighting: swtor_world::lighting::Lighting::of(&empty_profile),
                    lamps: vec![],
                    fx_lights: vec![],
                    ramp: None,
                    ramp_shadow: None,
                    environment: None,
                    color_cube: None,
                    identity_lut: Handle::default(),
                    cloud_texture: None,
                    cloud_mask_texture: None,
                    zones: vec![
                        make_zone("room_a", -5.0, 5.0),
                        make_zone("room_b", 20.0, 30.0),
                    ],
                    portals: Default::default(),
                    portal_quads: vec![],
                    sky_anchors: Default::default(),
                })
                .insert_resource(viewer_lighting::RoomTransition {
                    active_zone: active_zone_idx,
                    active_sky: None,
                    lut_blend: 1.0,
                    active_rim: 0.0,
                })
                .add_systems(Update, occlude);

            app.world_mut().spawn((
                MainCamera,
                Transform::from_xyz(cam_x, 1.5, 0.0)
                    .looking_at(Vec3::new(cam_x, 1.5, -10.0), Vec3::Y),
                Projection::Perspective(PerspectiveProjection::default()),
            ));

            let prop_in_a = app
                .world_mut()
                .spawn((
                    AreaProp {
                        bounds: Box3::new([-1.0, 0.0, -4.0], [1.0, 2.0, -2.0]),
                        occluder: None,
                    },
                    PropRoom("room_a".to_string()),
                    Visibility::Hidden,
                    bevy::camera::visibility::RenderLayers::layer(0),
                ))
                .id();
            let prop_in_b = app
                .world_mut()
                .spawn((
                    AreaProp {
                        bounds: Box3::new([22.0, 0.0, -4.0], [24.0, 2.0, -2.0]),
                        occluder: None,
                    },
                    PropRoom("room_b".to_string()),
                    Visibility::Hidden,
                    bevy::camera::visibility::RenderLayers::layer(0),
                ))
                .id();

            app.update();

            assert_eq!(
                *app.world().get::<Visibility>(prop_in_a).unwrap(),
                Visibility::Inherited,
                "{label}: prop_in_a must be visible"
            );
            assert_eq!(
                *app.world().get::<Visibility>(prop_in_b).unwrap(),
                Visibility::Inherited,
                "{label}: prop_in_b must be visible"
            );
            let _ = std::fs::remove_dir_all(tmp);
        }
    }

    #[test]
    fn live_rooms_without_portals_or_pvs_hide_nothing_and_known_rooms_still_cull() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let eye = [0.0_f32, 1.5, 0.0];
        let view_proj =
            bevy::math::Mat4::perspective_rh(60_f32.to_radians(), 16.0 / 9.0, 0.1, 1000.0)
                .to_cols_array_2d();

        let mut parsed_areas = 0usize;
        let mut total_unknown = 0usize;
        let mut total_known = 0usize;
        for (label, area_id) in [
            ("nar_main", "4611686027681070173"),
            ("crl_main", "4611686033020472228"),
            ("imperial_fleet", "4611686142106770000"),
            ("republic_fleet", "4611686198204660000"),
            ("enigma_hub", "4611686320204664000"),
        ] {
            let Ok(parsed) = swtor_world::areas::ParsedArea::read(&install, area_id) else {
                continue;
            };
            parsed_areas += 1;
            let portal_quads = swtor_world::lighting::room_portal_quads_from(&parsed);
            let area_dir = swtor_world::areas::area_folder(area_id);
            let mut pvs = std::collections::HashMap::new();
            for room in &parsed.area.rooms {
                if let Some(Ok(bytes)) = install.read(&format!("{area_dir}/{room}.dat"))
                    && let Ok(meta) = fmt_swtor::area::read_room_meta(&bytes)
                    && !meta.visible_rooms.is_empty()
                {
                    pvs.insert(
                        room.to_ascii_lowercase(),
                        meta.visible_rooms
                            .into_iter()
                            .map(|r| r.to_ascii_lowercase())
                            .collect(),
                    );
                }
            }
            let zones = swtor_world::lighting::room_zones_from(&parsed).unwrap_or_default();
            let outdoor: std::collections::HashSet<String> = zones
                .iter()
                .filter(|z| z.lighting.outdoor)
                .map(|z| z.room.to_ascii_lowercase())
                .collect();

            let total_rooms = parsed.area.rooms.len();
            for room in &parsed.area.rooms {
                let lower = room.to_ascii_lowercase();
                if outdoor.contains(&lower) {
                    continue;
                }
                let has_portal = portal_quads.iter().any(|p| p.other_room(&lower).is_some());
                let has_pvs = pvs.contains_key(&lower);
                let vis = swtor_world::lighting::visible_rooms_with_pvs(
                    &lower,
                    false,
                    &outdoor,
                    eye,
                    view_proj,
                    &portal_quads,
                    &pvs,
                );
                if !has_portal && !has_pvs {
                    assert!(
                        vis.is_none(),
                        "{label}/{lower}: room without portal or PVS must return None (hide nothing)"
                    );
                    total_unknown += 1;
                } else if let Some(set) = vis
                    && set.len() < total_rooms
                {
                    total_known += 1;
                }
            }
        }
        assert!(
            parsed_areas >= 3,
            "expected at least 3 of the 5 target areas to parse from live install, got {parsed_areas}"
        );
        assert!(
            total_unknown > 0,
            "expected at least one room without portals or PVS across target areas"
        );
        assert!(
            total_known > 0,
            "expected at least one known indoor room that culls unreachable rooms across target areas"
        );
    }

    #[test]
    fn occlude_drains_pending_shadow_transitions_while_camera_is_stationary() {
        let (tmp, install) = make_temp_install("occlude-shadow-drain");
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .insert_resource(crate::config::new_game(false))
            .insert_resource(PendingPropMaterials::default())
            .insert_resource(AreaMaterials {
                install,
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: false,
                draw_distance: 300.0,
                prop_budget: 1000,
                decode_budget: 16,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            })
            .add_systems(Update, occlude);

        app.world_mut().spawn((
            DirectionalLight {
                shadow_maps_enabled: true,
                ..default()
            },
            bevy::light::CascadeShadowConfig::default(),
        ));
        app.world_mut().spawn((
            MainCamera,
            Transform::from_xyz(0.0, 1.5, 0.0).looking_at(Vec3::new(0.0, 1.5, -10.0), Vec3::Y),
            Projection::Perspective(PerspectiveProjection::default()),
        ));

        let mut props = Vec::new();
        for i in 0..40 {
            let x = i as f32;
            let id = app
                .world_mut()
                .spawn((
                    AreaProp {
                        bounds: Box3::new([x - 0.5, 0.0, -201.0], [x + 0.5, 2.0, -199.0]),
                        occluder: None,
                    },
                    Visibility::Inherited,
                    bevy::camera::visibility::RenderLayers::layer(0),
                ))
                .id();
            props.push(id);
        }

        // Frame 1: capped at 32 transitions.
        app.update();
        let suppressed_after_1 = props
            .iter()
            .filter(|&&e| app.world().get::<SunDistanceSuppressed>(e).is_some())
            .count();
        assert_eq!(suppressed_after_1, 32);

        // Frame 2 with stationary camera: remaining 8 transitions must finish.
        app.update();
        let suppressed_after_2 = props
            .iter()
            .filter(|&&e| app.world().get::<SunDistanceSuppressed>(e).is_some())
            .count();
        assert_eq!(suppressed_after_2, 40);

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn occlude_picks_prop_lod_from_placement_transform_on_spawn_frame() {
        let (tmp, install) = make_temp_install("occlude-spawn-lod");
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .insert_resource(crate::config::new_game(false))
            .insert_resource(PendingPropMaterials::default())
            .insert_resource(AreaMaterials {
                install,
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: false,
                draw_distance: 200.0,
                prop_budget: 1000,
                decode_budget: 16,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            });

        let (h0, h1, h2) = {
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            (
                meshes.add(Mesh::new(
                    bevy::mesh::PrimitiveTopology::TriangleList,
                    bevy::asset::RenderAssetUsages::RENDER_WORLD,
                )),
                meshes.add(Mesh::new(
                    bevy::mesh::PrimitiveTopology::TriangleList,
                    bevy::asset::RenderAssetUsages::RENDER_WORLD,
                )),
                meshes.add(Mesh::new(
                    bevy::mesh::PrimitiveTopology::TriangleList,
                    bevy::asset::RenderAssetUsages::RENDER_WORLD,
                )),
            )
        };

        app.world_mut().spawn((
            MainCamera,
            Transform::from_xyz(0.0, 1.5, 0.0).looking_at(Vec3::new(0.0, 1.5, -10.0), Vec3::Y),
            Projection::Perspective(PerspectiveProjection::default()),
        ));

        // Leave GlobalTransform at IDENTITY to simulate a prop spawned in the
        // same frame before PostUpdate transform propagation.
        let prop = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([-1.0, 0.0, -101.0], [1.0, 2.0, -99.0]),
                    occluder: None,
                },
                Transform::from_xyz(0.0, 1.0, -100.0),
                GlobalTransform::IDENTITY,
                three_levels([&h0, &h1, &h2]),
                Mesh3d(h0.clone()),
                Visibility::Inherited,
            ))
            .id();

        let mut sched = Schedule::default();
        sched.add_systems(occlude);
        sched.run(app.world_mut());

        assert_eq!(app.world().get::<PropLod>(prop).unwrap().active, 2);
        assert_eq!(app.world().get::<Mesh3d>(prop).unwrap().0.id(), h2.id());

        let _ = std::fs::remove_dir_all(tmp);
    }

    #[test]
    fn merged_props_keep_repeated_meshes_apart_and_are_drawn_as_far_as_each_prop() {
        let mut meshes = Assets::<Mesh>::default();
        let repeated = meshes.add(Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        ));
        let rare_a = meshes.add(Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        ));
        let rare_b = meshes.add(Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        ));

        let mut group = vec![rare_a.clone(), rare_b.clone()];
        for _ in 0..5 {
            group.push(repeated.clone());
        }
        let (to_merge, to_keep_instanced) = super::partition_merge_candidates(group, 3, |h| h.id());
        assert_eq!(to_merge.len(), 2);
        assert_eq!(to_keep_instanced.len(), 5);
        assert!(to_keep_instanced.iter().all(|h| h.id() == repeated.id()));

        // Small props do not share a batch with ones drawn much farther.
        let buckets = [0.01, 0.03, 0.06, 0.2, f32::MAX].map(detail_bucket);
        assert_eq!(buckets, [0, 1, 2, 3, 3]);

        // Two props at opposite corners of an 80 m chunk. Wherever either one
        // is drawn on its own, their batch is drawn too.
        let scale = 1870.0;
        let prop = |x: f32, half: f32| {
            let bounds = Box3::new([x - half, 0.0, -half], [x + half, 2.0 * half, half]);
            PropDetail::new(&bounds, (0.0, 0.06))
        };
        let props = [prop(-40.0, 0.2), prop(40.0, 0.3)];
        let batch = PropDetail::batch(Vec3::ZERO, props.into_iter());
        for x in -200..200 {
            let eye = Vec3::new(x as f32, 1.5, 3.0);
            if props.iter().any(|p| p.drawn(eye, scale)) {
                assert!(batch.drawn(eye, scale), "at {eye}");
            }
        }
        assert!(!batch.drawn(Vec3::new(400.0, 0.0, 0.0), scale));
    }

    #[test]
    fn only_a_diffuse_stored_in_one_file_is_cut_to_a_tail() {
        // A 256 x 256 DXT1 file with its mips down to 4 x 4.
        let mut dxt1 = vec![0u8; 128];
        dxt1[0..4].copy_from_slice(b"DDS ");
        dxt1[4..8].copy_from_slice(&124u32.to_le_bytes());
        dxt1[12..16].copy_from_slice(&256u32.to_le_bytes());
        dxt1[16..20].copy_from_slice(&256u32.to_le_bytes());
        dxt1[28..32].copy_from_slice(&7u32.to_le_bytes());
        dxt1[76..80].copy_from_slice(&32u32.to_le_bytes());
        dxt1[80..84].copy_from_slice(&4u32.to_le_bytes());
        dxt1[84..88].copy_from_slice(b"DXT1");
        let mut side = 256usize;
        while side >= 4 {
            dxt1.extend(vec![0x55u8; (side / 4) * (side / 4) * 8]);
            side /= 2;
        }
        let mat = |alpha: &str| {
            format!(
                r#"<Material><Name>m</Name><Derived>Uber</Derived><AlphaMode>{alpha}</AlphaMode><AlphaTestValue>0.5</AlphaTestValue>
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\m_d</value></input>
                <input><semantic>RotationMap1</semantic><type>texture</type><value>\art\m_n</value></input>
                <input><semantic>GlossMap</semantic><type>texture</type><value>\art\m_s</value></input>
            </Material>"#
            )
        };
        let files = MemFiles::new()
            .file("resources/art/solid.mat", mat("None"))
            .file("resources/art/cutout.mat", mat("Test"))
            .file("resources/art/m_d.dds", dxt1.clone())
            .file("resources/art/m_s.dds", dxt1.clone())
            .file("resources/art/m_n.dds", dxt1);
        let decode = |path: &str| {
            let mut library = SwLibrary::with_budget(TEXEL_BUDGET);
            library.set_prefer_gpu_textures(true);
            library
                .capped_maps_dyed(&files, path, PROP_MAX_SIDE, Maps::All, None)
                .expect("material resolves");
            DecodedPropMaterial {
                images: prebuild_prop_images(&library),
                gpu_images: viewer::materials::prebuild_prop_gpu_images(&library),
                library,
            }
        };

        let mut solid = decode("resources/art/solid.mat");
        let tail = take_streamed_tail(&mut solid).expect("a stored diffuse streams");
        assert_eq!(tail.path, "resources/art/m_d.dds");
        assert_eq!(tail.full_side, 256);
        assert_eq!(tail.image.texture_descriptor.size.width, 128);
        assert_eq!(solid.gpu_images[0].1.texture_descriptor.size.width, 128);

        // Its raw gloss map is cut and streamed the same way.
        let mut tails = take_surface_tails(&mut solid);
        assert_eq!(tails.len(), 1);
        let (map, tail) = tails.pop().unwrap();
        assert_eq!(map, SurfaceMap::Gloss);
        assert_eq!(tail.path, "resources/art/m_s.dds");
        assert!(tail.linear);
        assert_eq!(tail.image.texture_descriptor.size.width, 128);
        assert_eq!(
            solid
                .gpu_images
                .iter()
                .filter(|(_, img)| img.texture_descriptor.size.width > 128)
                .count(),
            0
        );

        // The cut-out's opacity is not in the diffuse file, so its image must
        // stay whole.
        let mut cutout = decode("resources/art/cutout.mat");
        assert!(take_streamed_tail(&mut cutout).is_none());
        assert!(
            cutout
                .images
                .iter()
                .any(|(_, img)| img.texture_descriptor.size.width == 256)
        );
    }

    #[test]
    fn every_revealed_tail_is_registered() {
        let mut images = Assets::<Image>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut tracker = crate::uploads::TextureVramTracker::with_budget_mb(64);
        let mut ms = crate::uploads::MipStreamState::default();
        let tail_image = || {
            Image::new(
                bevy::render::render_resource::Extent3d {
                    width: 4,
                    height: 4,
                    depth_or_array_layers: 1,
                },
                bevy::render::render_resource::TextureDimension::D2,
                vec![0u8; 64],
                bevy::render::render_resource::TextureFormat::Rgba8Unorm,
                bevy::asset::RenderAssetUsages::RENDER_WORLD,
            )
        };
        for n in 0..8u32 {
            let name = format!("mat{n}");
            ms.add_tail(
                &name,
                crate::uploads::StreamedTail {
                    // One file, read by eight workers into eight images.
                    path: "shared_d.dds".into(),
                    linear: false,
                    full_max_side: Some(512),
                    full_bytes: 800,
                    full_side: 512,
                    image: tail_image(),
                },
            );
            let mat = materials.add(StandardMaterial {
                base_color_texture: Some(images.add(tail_image())),
                normal_map_texture: Some(images.add(tail_image())),
                ..default()
            });
            register_prop_mip_stream(
                Entity::from_raw_u32(n).unwrap(),
                &name,
                &mat,
                &materials,
                &images,
                Some(&mut ms),
                Some(&mut tracker),
            );
        }
        assert_eq!(ms.entries.len(), 8);
        assert_eq!(ms.entity_images.len(), 8);
        assert!(ms.tails.is_empty());
        // Each tail and each normal map is counted once.
        assert_eq!(tracker.base_texture_mem, 8 * 2 * 64);
    }

    #[test]
    fn chunks_past_the_first_load_come_in_a_few_at_a_time() {
        let blueprint = || PropBlueprint {
            mesh: Handle::default(),
            aabb: None,
            transform: Transform::IDENTITY,
            bounds: Box3::new([0.0; 3], [1.0; 3]),
            occluder: None,
            material_name: None,
            caster: ShadowCasterKind::default(),
            caster_radius: None,
            detail: PropDetail::new(&Box3::new([0.0; 3], [1.0; 3]), (0.0, 1.0)),
            lod: None,
            room_ramp: viewer::uber::SwtorRoomHandle {
                ramp: Handle::default(),
                lighting: Handle::default(),
                cloud_texture: Handle::default(),
                cloud_mask_texture: Handle::default(),
            },
            room: String::new(),
            env_blend: None,
        };
        let tier =
            |chunks: std::collections::HashMap<(i32, i32), Vec<PropBlueprint>>| PropChunkTier {
                cell_size: 10.0,
                load_radius: 100.0,
                unload_radius: 200.0,
                chunks,
                loaded: Default::default(),
            };
        let mut app = App::new();
        app.insert_resource(PropChunks {
            regular: tier((0..10).map(|x| ((x, 0), vec![blueprint()])).collect()),
            large: tier(Default::default()),
            grey: Handle::default(),
            defer_materials: true,
            // The player was here before and has just moved into range.
            last_eye: Some(Vec2::new(-500.0, 0.0)),
            total_streamed_props: 10,
        });
        app.world_mut().spawn((MainCamera, Transform::IDENTITY));
        app.add_systems(Update, stream_prop_chunks);
        for want in [4, 8, 10, 10] {
            app.update();
            let chunks = app.world().resource::<PropChunks>();
            assert_eq!(chunks.regular.loaded.len(), want);
        }
    }

    #[test]
    fn live_path_occlude_and_drain_pending_prop_materials_stream_and_rebind_mips() {
        use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

        let (tmp, install) = make_temp_install("live-mip-stream-rebind");
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<Image>()
            .init_asset::<StandardMaterial>()
            .init_asset::<viewer::uber::UberMaterial>()
            .insert_resource(crate::config::new_game(false))
            .insert_resource(PendingPropMaterials::default())
            .insert_resource(AreaMaterials {
                install,
                library: viewer::materials::Library::default(),
                reported: 0,
                enabled: false,
                draw_distance: 200.0,
                prop_budget: 1000,
                decode_budget: 16,
                counts: (0, 0, 0),
                cost: viewer::PassCost::default(),
                last_report: std::time::Instant::now(),
                decoding: Default::default(),
                decoded: Default::default(),
            });

        let make_gpu_only_img = |h: u32| {
            Image::new(
                Extent3d {
                    width: 4,
                    height: h,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                vec![0u8; 4 * h as usize * 4],
                TextureFormat::Rgba8Unorm,
                bevy::asset::RenderAssetUsages::RENDER_WORLD,
            )
        };
        let (img_near, img_far, mat_far) = {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            let img_near = images.add(make_gpu_only_img(200));
            let img_far = images.add(make_gpu_only_img(200));
            let mut std_mats = app.world_mut().resource_mut::<Assets<StandardMaterial>>();
            let _mat_near = std_mats.add(StandardMaterial {
                base_color_texture: Some(img_near.clone()),
                ..default()
            });
            let mat_far = std_mats.add(StandardMaterial {
                base_color_texture: Some(img_far.clone()),
                ..default()
            });
            (img_near, img_far, mat_far)
        };

        let mut tracker = crate::uploads::TextureVramTracker::with_budget_bytes(3500);
        let mut ms = crate::uploads::MipStreamState::default();
        let mut live = make_gpu_only_img(200);
        live.texture_descriptor.size.width = 8;
        ms.register(
            img_near.id(),
            crate::uploads::StreamedTail {
                path: "near_d.dds".into(),
                linear: false,
                full_max_side: Some(512),
                full_bytes: 4 * 200 * 4,
                full_side: 200,
                image: make_gpu_only_img(16),
            },
            Some(&live),
            &mut tracker,
        );
        let mut live = make_gpu_only_img(200);
        live.texture_descriptor.size.width = 8;
        ms.register(
            img_far.id(),
            crate::uploads::StreamedTail {
                path: "far_d.dds".into(),
                linear: false,
                full_max_side: Some(512),
                full_bytes: 4 * 200 * 4,
                full_side: 200,
                image: make_gpu_only_img(16),
            },
            Some(&live),
            &mut tracker,
        );

        app.world_mut().spawn((
            MainCamera,
            Transform::from_xyz(0.0, 1.5, 0.0).looking_at(Vec3::new(0.0, 1.5, -10.0), Vec3::Y),
            Projection::Perspective(PerspectiveProjection::default()),
        ));

        let prop_near = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([-1.0, 0.0, -11.0], [1.0, 2.0, -9.0]),
                    occluder: None,
                },
                Visibility::Inherited,
                bevy::camera::visibility::RenderLayers::layer(0),
            ))
            .id();
        let prop_far = app
            .world_mut()
            .spawn((
                AreaProp {
                    bounds: Box3::new([-1.0, 0.0, -91.0], [1.0, 2.0, -89.0]),
                    occluder: None,
                },
                Visibility::Inherited,
                bevy::camera::visibility::RenderLayers::layer(0),
            ))
            .id();
        ms.link_entity_image(prop_near, img_near.id());
        ms.link_entity_image(prop_far, img_far.id());

        app.insert_resource(tracker);
        app.insert_resource(ms);
        app.add_systems(
            Update,
            (
                occlude,
                drain_pending_prop_materials.run_if(has_pending_prop_materials),
            )
                .chain(),
        );

        app.update();

        let ms_after = app.world().resource::<crate::uploads::MipStreamState>();
        assert!(ms_after.entries[&img_near.id()].promoted);
        assert!(
            !ms_after.entries[&img_far.id()].promoted,
            "the far prop must be demoted via live occlude + drain_pending_prop_materials"
        );
        assert_eq!(
            app.world()
                .resource::<Assets<Image>>()
                .get(img_far.id())
                .unwrap()
                .texture_descriptor
                .size
                .height,
            16
        );
        let events = app
            .world()
            .resource::<Messages<AssetEvent<StandardMaterial>>>();
        let mut cursor = events.get_cursor();
        assert!(
            cursor.read(events).any(|e| matches!(
                e,
                AssetEvent::Modified { id } if *id == mat_far.id()
            )),
            "mat_far must receive AssetEvent::Modified after demotion"
        );

        // A prop that gets its material while the camera stands still is
        // measured on the next frame.
        {
            let mut ms = app
                .world_mut()
                .resource_mut::<crate::uploads::MipStreamState>();
            ms.begin_measure();
            ms.entity_images.remove(&prop_near);
            ms.link_entity_image(prop_near, img_near.id());
        }
        app.update();
        let ms = app.world().resource::<crate::uploads::MipStreamState>();
        assert!(ms.entries[&img_near.id()].texels_per_pixel.is_finite());

        // A despawned prop leaves no link behind.
        app.world_mut().despawn(prop_far);
        app.update();
        let ms = app.world().resource::<crate::uploads::MipStreamState>();
        assert!(!ms.entity_images.contains_key(&prop_far));

        let _ = std::fs::remove_dir_all(tmp);
    }
}

/// Whether a defeated player can return to where this spawner stands: a
/// planet's medical center or a flashpoint's respawn place. The medical droids
/// that stand beside them do not count.
fn is_med_center(spawner: &viewer::model::Spawner) -> bool {
    let fqn = spawner.fqn.to_ascii_lowercase();
    let name = spawner.name.to_ascii_lowercase();
    if fqn.contains("medic_droid")
        || fqn.contains("medcenter_droid")
        || name.ends_with("_medic_droid")
    {
        return false;
    }
    fqn.contains(".medcenter.")
        || (spawner.encounter.is_none()
            && [&fqn, &name]
                .iter()
                .any(|n| n.contains("medcenter") || n.contains("respawn")))
}

/// Extracts medical center and flashpoint respawn markers (in sim centimetres)
/// from area spawners and `area.dat` paths.
///
/// Preserves planetary `.medcenter.` spawners (excluding `_medic_droid` vendor
/// NPCs) and also captures flashpoint/Esseles respawn spawners and area respawn
/// path markers, keeping `Game::return_to` as the safe fallback when none exist.
pub fn collect_med_centers(
    spawners: Option<&[viewer::model::Spawner]>,
    paths: &[fmt_swtor::area::Path],
) -> Vec<[i32; 3]> {
    let mut centers = Vec::new();
    let mut push_unique = |sim: [i32; 3]| {
        if !centers.contains(&sim) {
            centers.push(sim);
        }
    };
    if let Some(spawners) = spawners {
        for s in spawners.iter().filter(|s| is_med_center(s)) {
            push_unique(viewer::from_bevy(Vec3::from(s.position)).map(|x| x.round() as i32));
        }
    }
    for path in paths {
        if path.points.is_empty() {
            continue;
        }
        let name = path.name.to_ascii_lowercase();
        let fqn = path.fqn.to_ascii_lowercase();
        if (name.contains("respawn")
            || fqn.contains("respawn")
            || name.contains("medcenter")
            || fqn.contains("medcenter")
            || name.contains("med_center")
            || fqn.contains("med_center"))
            && let Some(pt) = path.points.first()
        {
            let bevy = Vec3::from(pt.position) * viewer::model::GR2_TO_METRES;
            push_unique(viewer::from_bevy(bevy).map(|x| x.round() as i32));
        }
    }
    centers
}

#[cfg(test)]
mod terrain_slice_tests {
    use super::{TerrainSlices, plan_terrain_slices, tile_paint};
    use swtor_world::terrain::TerrainLayerMaterial;
    use viewer::terrain_splat::{SLOT_ANTI_TILE, SLOT_SWAPPED, pack_slot};

    fn material(id: u32, diffuse: &str) -> TerrainLayerMaterial {
        TerrainLayerMaterial {
            id,
            name: format!("ter_{id}"),
            diffuse: Some(diffuse.to_string()),
            normal: Some("n".into()),
            gloss: Some("s".into()),
            anti_tile: false,
            distant: None,
            distant_anti_tile: false,
            uv_scale: [2.0, 2.0],
        }
    }

    fn anti(id: u32, diffuse: &str, distant: &str) -> TerrainLayerMaterial {
        TerrainLayerMaterial {
            anti_tile: true,
            distant: Some(distant.to_string()),
            distant_anti_tile: true,
            ..material(id, diffuse)
        }
    }

    fn plan(palette: &[TerrainLayerMaterial]) -> TerrainSlices {
        plan_terrain_slices(palette, |p| p != "missing", |p| p != "patchy")
    }

    #[test]
    fn only_equal_texture_sets_share_a_layer() {
        let other_gloss = TerrainLayerMaterial {
            gloss: None,
            ..material(3, "a")
        };
        let other_normal = TerrainLayerMaterial {
            normal: Some("n2".into()),
            ..material(4, "a")
        };
        let palette = [
            material(1, "a"),
            material(2, "a"),
            other_gloss,
            other_normal,
            material(5, "missing"),
        ];
        let plan = plan(&palette);
        assert_eq!(plan.layers, [0, 2, 3]);
        assert!(plan.distant.is_empty());
        assert_eq!(plan.slot[&1].packed, 0);
        assert_eq!(plan.slot[&1], plan.slot[&2]);
        assert_eq!(plan.slot[&3].packed, 1);
        assert_eq!(plan.slot[&4].packed, 2);
        assert!(!plan.slot.contains_key(&5));
        assert!((plan.slot[&1].scale - 0.2).abs() < 1e-6);
    }

    #[test]
    fn materials_that_share_a_layer_keep_their_own_anti_tiling() {
        let both = SLOT_ANTI_TILE | SLOT_SWAPPED;
        let palette = [
            material(1, "a"),
            anti(2, "a", "far"),
            anti(3, "a", "a"),
            anti(4, "b", "far"),
            anti(5, "b", "patchy"),
            anti(6, "b", "missing"),
        ];
        let plan = plan(&palette);
        // The distant colours follow the two layers, each stored once.
        assert_eq!(plan.layers, [0, 3]);
        assert_eq!(plan.distant, ["far", "patchy"]);
        assert_eq!(plan.slot[&1].packed, pack_slot(0, None, 0));
        assert_eq!(plan.slot[&2].packed, pack_slot(0, Some(2), both));
        assert_eq!(plan.slot[&3].packed, pack_slot(0, Some(0), both));
        assert_eq!(plan.slot[&4].packed, pack_slot(1, Some(2), both));
        assert_eq!(plan.slot[&5].packed, pack_slot(1, Some(3), SLOT_ANTI_TILE));
        assert_eq!(plan.slot[&6].packed, pack_slot(1, None, SLOT_ANTI_TILE));
    }

    #[test]
    fn a_tiles_colour_map_has_a_texel_for_each_grid_point() {
        let mut field = fmt_swtor::hms::Field {
            flags: 0,
            width: 3,
            depth: 2,
            holes: None,
            heights: vec![0.0; 6],
            layers: vec![0; 4],
            weights: vec![255; 5 * 3 * 4],
            colours: Some((0..18).collect()),
            detail: vec![],
        };
        let colours = tile_paint(&field).colours.expect("a colour map");
        assert_eq!((colours.width(), colours.height()), (3, 2));
        assert_eq!(
            colours.data.as_deref().map(|d| &d[12..16]),
            Some(&[9u8, 10, 11, 255][..])
        );
        field.colours = None;
        assert!(tile_paint(&field).colours.is_none());
    }
}

#[cfg(test)]
mod placeable_room_tests {
    use super::{in_seen_room, is_placeable_room, waits_for_scene};
    use swtor_story::placeables;

    #[test]
    fn only_the_made_up_rooms_belong_to_placeables() {
        for room in [
            placeables::PLACEABLE_ROOM,
            placeables::FIXED_PLACEABLE_ROOM,
            placeables::TOGGLEABLE_PLACEABLE_ROOM,
            placeables::SOLID_PLACEABLE_ROOM,
            placeables::ALT_PLACEABLE_ROOM,
        ] {
            assert!(is_placeable_room(room), "{room}");
        }
        assert!(!is_placeable_room("rep_command_bridge"));
    }

    #[test]
    fn a_door_goes_out_of_sight_with_its_room() {
        let seen = std::collections::HashSet::from(["rep_command_bridge".to_string()]);
        assert!(in_seen_room("rep_command_bridge", Some(&seen)));
        assert!(!in_seen_room("imp_tech_lower_room", Some(&seen)));
        // The player is on open ground.
        assert!(in_seen_room("imp_tech_lower_room", None));
        // These belong to no single room.
        assert!(in_seen_room("_everywhere_", Some(&seen)));
        assert!(in_seen_room(placeables::PLACEABLE_ROOM, Some(&seen)));
    }

    #[test]
    fn only_a_scenes_own_ship_waits_for_it_unseen() {
        let body = |path: &str, fqn: &str| viewer::model::Spawner {
            name: "glory".into(),
            path: path.into(),
            fqn: fqn.into(),
            kind: viewer::model::SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0; 3],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        };
        assert!(waits_for_scene(&body("", "plc.test.glory")));
        assert!(!waits_for_scene(&body("glory.spn_p", "plc.test.glory")));
        assert!(!waits_for_scene(&body("", "npc.test.guard")));
    }
}

#[cfg(test)]
mod open_room_cache_tests {
    use super::{Color, Handle, PropOcclusionCache};
    use swtor_world::lighting::{Lighting, Profile, RoomZone};
    use viewer_lighting::{AreaLighting, LoadedZone, RoomLight};

    /// An area with one outdoor room.
    fn area(room: &str) -> AreaLighting {
        let profile = Profile::read("test", "~0|1|1|a|1|b|").unwrap();
        let lighting = Lighting {
            outdoor: true,
            ..Lighting::of(&profile)
        };
        AreaLighting {
            lighting: Lighting::of(&profile),
            lamps: vec![],
            fx_lights: vec![],
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: Handle::default(),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![LoadedZone {
                zone: RoomZone {
                    room: room.into(),
                    min: [-50.0; 3],
                    max: [50.0; 3],
                    lighting,
                },
                room: RoomLight {
                    ambient: Color::WHITE,
                    brightness: 1.0,
                    lights: vec![],
                },
                ramp: None,
                ramp_shadow: None,
                lamps: vec![],
                environment: None,
                color_cube: None,
                cloud_texture: None,
                cloud_mask_texture: None,
            }],
            portals: Default::default(),
            portal_quads: vec![],
            sky_anchors: Default::default(),
        }
    }

    /// The ground of Tython vanished because the list of open rooms stayed
    /// empty, or stayed that of the area before.
    #[test]
    fn a_new_area_gets_its_own_open_rooms() {
        let mut cache = PropOcclusionCache::default();
        let open = |cache: &PropOcclusionCache, room: &str| cache.open_rooms.outdoor.contains(room);
        assert!(cache.read_open_rooms(Some(&area("Gnarls")), None, true));
        assert!(open(&cache, "gnarls"));
        assert!(!cache.read_open_rooms(Some(&area("Gnarls")), None, false));

        // The old area is gone, and the light of the next one comes later.
        assert!(cache.read_open_rooms(None, None, true));
        assert!(!open(&cache, "gnarls"));
        assert!(!cache.read_open_rooms(None, None, false));
        assert!(cache.read_open_rooms(Some(&area("Kalikori")), None, false));
        assert!(open(&cache, "kalikori"));
        assert!(!open(&cache, "gnarls"));
    }
}

#[cfg(test)]
mod sky_order_tests {
    use super::{AlphaMode, is_see_through};

    #[test]
    fn only_blended_sky_layers_take_the_sort_bias() {
        for alpha in [
            AlphaMode::Blend,
            AlphaMode::Add,
            AlphaMode::Multiply,
            AlphaMode::Premultiplied,
        ] {
            assert!(is_see_through(alpha), "{alpha:?}");
        }
        for alpha in [AlphaMode::Opaque, AlphaMode::Mask(0.5)] {
            assert!(!is_see_through(alpha), "{alpha:?}");
        }
    }
}

#[cfg(test)]
mod phase_context_tests {
    use super::{build_player_phase_context, level_and_effects_fingerprint};
    use swtor_combat_data::conditions::Fact;

    fn effect(name: &str, stacks: u32) -> sim::aura::Aura {
        let mut def = sim::aura::AuraDef::new(play::rotation::ability(name), 1_000);
        def.tags = vec![-77];
        sim::aura::Aura {
            def,
            source: sim::demo::PLAYER,
            target: sim::demo::PLAYER,
            stacks,
            started: 0,
            ends: 1_000,
            next_tick: 0,
            absorb_left: Default::default(),
            health_added: Default::default(),
            charges: 0,
            ticks: 0,
            cut: false,
        }
    }

    #[test]
    fn the_players_place_and_effects_are_known() {
        let mut game = crate::config::new_game(false);
        game.world.auras.push(effect("abl.test.carrying", 1));
        let at = |area: &str| build_player_phase_context(&game, area, None, None, None, None);
        let known = at("4611686027681070173").cond_ctx;
        assert_eq!(known.area_id, Some(4_611_686_027_681_070_173));
        let carrying = play::rotation::ability("abl.test.carrying").0;
        assert!(known.effects.contains(&carrying));
        assert!(known.effect_tags.contains(&-77));
        assert!(known.filled.contains(&Fact::Effects));
        assert_eq!(at("").cond_ctx.area_id, None);
    }

    #[test]
    fn the_fingerprint_follows_the_level_and_the_effects() {
        let mut game = crate::config::new_game(false);
        game.world.auras.clear();
        let bare = level_and_effects_fingerprint(&game, true);
        game.world.auras.push(effect("abl.test.a", 1));
        let one = level_and_effects_fingerprint(&game, true);
        assert_ne!(bare, one);
        assert_eq!(level_and_effects_fingerprint(&game, false), bare);
        // More stacks are the same effect.
        game.world.auras[0].stacks = 3;
        assert_eq!(level_and_effects_fingerprint(&game, true), one);
        game.world.auras.clear();
        assert_eq!(level_and_effects_fingerprint(&game, true), bare);
        game.player_level = game.player_level.wrapping_add(1);
        assert_ne!(level_and_effects_fingerprint(&game, true), bare);
    }
}

#[cfg(test)]
mod med_center_tests {
    use super::{collect_med_centers, is_med_center};

    fn spawner(name: &str, fqn: &str, pos: [f32; 3]) -> viewer::model::Spawner {
        viewer::model::Spawner {
            name: name.to_string(),
            path: String::new(),
            fqn: fqn.to_string(),
            kind: viewer::model::SpawnerKind::Placeable,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: pos,
            rotation: fmt_swtor::math::Quat::IDENTITY,
        }
    }

    #[test]
    fn a_medical_center_of_any_kind_of_spawner_counts() {
        let mut center = spawner("med", "spn.location.hoth.medcenter.aurek", [0.0; 3]);
        assert!(is_med_center(&center));
        center.kind = viewer::model::SpawnerKind::Creature;
        assert!(is_med_center(&center));
        let crate_ = spawner("crate", "spn.location.hoth.crate", [0.0; 3]);
        assert!(!is_med_center(&crate_));
    }

    #[test]
    fn collect_med_centers_captures_planet_medcenters_and_esseles_respawns_excluding_droids() {
        let spawners = vec![
            spawner(
                "med_01",
                "spn.location.tython.medcenter.med_temple",
                [10.0, 2.0, -3.0],
            ),
            spawner(
                "med_droid",
                "spn.location.tython.medcenter.med_temple_medic_droid",
                [11.0, 2.0, -3.0],
            ),
            spawner(
                "fp_respawn",
                "spn.location.flashpoint.republic.act_one.capital.respawn_bridge",
                [50.0, 0.0, -10.0],
            ),
        ];
        let paths = vec![
            fmt_swtor::area::Path {
                id: 1,
                name: "respawn_hangar".into(),
                fqn: "pth.location.flashpoint.esseles.respawn_hangar".into(),
                color: [0.0; 4],
                circular: false,
                smooth: false,
                points: vec![fmt_swtor::area::PathPoint {
                    id: 1,
                    position: [2.0, 0.5, 1.0], // 20m, 5m, 10m in Bevy -> [2000, -1000, 500] in sim
                    rotation: [0.0; 3],
                    properties: String::new(),
                }],
            },
            fmt_swtor::area::Path {
                id: 2,
                name: "arrival".into(),
                fqn: String::new(),
                color: [0.0; 4],
                circular: false,
                smooth: false,
                points: vec![fmt_swtor::area::PathPoint {
                    id: 2,
                    position: [0.0, 0.0, 0.0],
                    rotation: [0.0; 3],
                    properties: String::new(),
                }],
            },
        ];

        let centers = collect_med_centers(Some(&spawners), &paths);
        assert_eq!(centers.len(), 3);
        assert!(centers.contains(
            &viewer::from_bevy(bevy::prelude::Vec3::new(10.0, 2.0, -3.0)).map(|x| x.round() as i32)
        ));
        assert!(!centers.contains(
            &viewer::from_bevy(bevy::prelude::Vec3::new(11.0, 2.0, -3.0)).map(|x| x.round() as i32)
        ));
        assert!(
            centers.contains(
                &viewer::from_bevy(bevy::prelude::Vec3::new(50.0, 0.0, -10.0))
                    .map(|x| x.round() as i32)
            )
        );
        assert!(centers.contains(
            &viewer::from_bevy(bevy::prelude::Vec3::new(20.0, 5.0, 10.0)).map(|x| x.round() as i32)
        ));

        // Empty spawners and paths return empty so Game::return_to remains the fallback.
        assert!(collect_med_centers(None, &[]).is_empty());
    }

    #[test]
    fn walk_collision_maps_toggleable_door_and_barrier_indices_accurately() {
        use fmt_swtor::gr2::{Bounds, Kind, Mesh as GMesh, Model, Vertex};
        use swtor_world::materials::Files;

        struct NoFiles;
        impl Files for NoFiles {
            fn read(&self, _: &str) -> Option<Result<Vec<u8>, String>> {
                None
            }
        }

        let box_model = |mat_name: &str| {
            // Simple quad wall blocking Z=0 (x in [-1..1], y in [0..2], 0.1m in GR2 units).
            let v = |x: f32, y: f32| Vertex {
                position: [x * 0.1, y * 0.1, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [[0.0, 0.0]; 3],
                tangent: [0.0; 4],
                bones: [0; 4],
                weights: [0.0; 4],
                colour: [0; 4],
            };
            std::sync::Arc::new(Model {
                kind: Kind::Model,
                bounds: Bounds::default(),
                meshes: vec![GMesh {
                    name: "wall".into(),
                    vertices: vec![v(-1.0, 0.0), v(1.0, 0.0), v(1.0, 2.0), v(-1.0, 2.0)],
                    indices: vec![0, 1, 2, 0, 2, 3],
                    vertex_size: 24,
                    pieces: vec![fmt_swtor::gr2::Piece {
                        first_face: 0,
                        faces: 2,
                        material: Some(0),
                        bounds: Bounds::default(),
                    }],
                    bones: Vec::new(),
                }],
                materials: vec![mat_name.into()],
                skeleton: Vec::new(),
                attachments: Vec::new(),
            })
        };

        let empty_model = std::sync::Arc::new(Model {
            kind: Kind::Model,
            bounds: Bounds::default(),
            meshes: Vec::new(),
            materials: Vec::new(),
            skeleton: Vec::new(),
            attachments: Vec::new(),
        });
        let wall_model = box_model("solid_wall");
        let door_model = box_model("door_leaf");
        let barrier_model = box_model("energy_barrier");

        let placed = vec![
            // 0: skybox (excluded)
            viewer::model::Placed {
                room: "sky_room".into(),
                path: "/art/sky.gr2".into(),
                position: [0.0, 0.0, 0.0],
                scale: [1.0; 3],
                rotation: [0.0; 3],
                model: wall_model.clone(),
                tint: None,
                env_blend: None,
                casts_sun_shadow: true,
                casts_lamp_shadow: true,
            },
            // 1: empty room mesh (in walkable filter, but skipped by ModelBvh::build because 0 tris)
            viewer::model::Placed {
                room: "room_a".into(),
                path: "/art/empty.gr2".into(),
                position: [0.0, 0.0, 0.0],
                scale: [1.0; 3],
                rotation: [0.0; 3],
                model: empty_model,
                tint: None,
                env_blend: None,
                casts_sun_shadow: true,
                casts_lamp_shadow: true,
            },
            // 2: non-toggleable dyn prop (excluded by blocks_walking)
            viewer::model::Placed {
                room: swtor_story::placeables::PLACEABLE_ROOM.into(),
                path: "/art/chair.gr2".into(),
                position: [0.0, 0.0, 0.0],
                scale: [1.0; 3],
                rotation: [0.0; 3],
                model: wall_model.clone(),
                tint: None,
                env_blend: None,
                casts_sun_shadow: true,
                casts_lamp_shadow: true,
            },
            // 3: toggleable door leaf (even with path containing "phase"/"door") -> walkable collider 0
            viewer::model::Placed {
                room: swtor_story::placeables::TOGGLEABLE_PLACEABLE_ROOM.into(),
                path: "/art/doors/phase_door_leaf.gr2".into(),
                position: [0.0, 0.0, 0.0],
                scale: [1.0; 3],
                rotation: [0.0; 3],
                model: door_model,
                tint: None,
                env_blend: None,
                casts_sun_shadow: true,
                casts_lamp_shadow: true,
            },
            // 4: translucent toggleable barrier (has PlacedPart with occluder: None, path contains "barrier") -> walkable collider 1
            viewer::model::Placed {
                room: swtor_story::placeables::TOGGLEABLE_PLACEABLE_ROOM.into(),
                path: "/art/fx/energy_barrier.gr2".into(),
                position: [10.0, 0.0, 0.0],
                scale: [1.0; 3],
                rotation: [0.0; 3],
                model: barrier_model,
                tint: None,
                env_blend: None,
                casts_sun_shadow: true,
                casts_lamp_shadow: true,
            },
        ];

        let parts = vec![swtor_world::areas::PlacedPart {
            placement: 4,
            index: 0,
            material: Some("energy_barrier".into()),
            bounds: swtor_world::occlusion::Box3::new([9.0, 0.0, -0.1], [11.0, 2.0, 0.1]),
            occluder: None,
        }];

        let (mut collision, map) =
            super::walk_collision(&NoFiles, &placed, &parts, &|r| r == "sky_room");
        assert_eq!(map, vec![None, None, None, Some(0), Some(1)]);

        // Walking through Z=0 at x=0 is blocked by door (index 0) until set_instance_active(0, false).
        let body = viewer::collision::Body::default();
        let step_through = |col: &viewer::collision::Collision, start_x: f32| {
            let mut m = viewer::collision::Motion {
                feet: fmt_swtor::math::V3::new(start_x, 0.0, 0.5),
                grounded: true,
                ..Default::default()
            };
            for _ in 0..10 {
                m.grounded = true;
                m.feet.y = 0.0;
                col.step(
                    &body,
                    &mut m,
                    fmt_swtor::math::V3::new(0.0, 0.0, -0.1),
                    0.016,
                );
            }
            m
        };

        let m = step_through(&collision, 0.0);
        assert!(
            m.feet.z > 0.0,
            "closed door must block walking at z={}",
            m.feet.z
        );

        collision.set_instance_active(0, false);
        let m_open = step_through(&collision, 0.0);
        assert!(
            m_open.feet.z < 0.0,
            "opened door must allow walking through z={}",
            m_open.feet.z
        );

        // Barrier at x=10 (index 1) blocks until toggled off.
        let mb = step_through(&collision, 10.0);
        assert!(
            mb.feet.z > 0.0,
            "active barrier must block walking at z={}",
            mb.feet.z
        );
        collision.set_instance_active(1, false);
        let mb_open = step_through(&collision, 10.0);
        assert!(
            mb_open.feet.z < 0.0,
            "deactivated barrier must allow walking through z={}",
            mb_open.feet.z
        );
    }

    #[test]
    fn walk_collision_blocks_closed_forcefields_and_allows_passable_ones() {
        use fmt_swtor::gr2::{Bounds, Kind, Mesh as GMesh, Model, Vertex};
        use swtor_world::materials::Files;

        struct FakeMaterials;
        impl Files for FakeMaterials {
            fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
                match path.trim_start_matches('/') {
                    "resources/art/shaders/materials/all_vfx_forcefield_suv_blue_01.mat" => Some(Ok(
                        b"<Material><PolyType>None</PolyType><AlphaMode>Add</AlphaMode></Material>"
                            .to_vec(),
                    )),
                    "resources/art/shaders/materials/all_arch_rep_wallset_containment_mod.mat" => {
                        Some(Ok(
                            b"<Material><PolyType>Collide</PolyType><AlphaMode>None</AlphaMode></Material>"
                                .to_vec(),
                        ))
                    }
                    "resources/art/shaders/materials/passable_curtain.mat" => Some(Ok(
                        b"<Material><PolyType>Ignore</PolyType><AlphaMode>Add</AlphaMode></Material>"
                            .to_vec(),
                    )),
                    _ => None,
                }
            }
        }

        let wall_model = |mat_name: &str| {
            let v = |x: f32, y: f32| Vertex {
                position: [x * 0.1, y * 0.1, 0.0],
                normal: [0.0, 0.0, 1.0],
                uv: [[0.0, 0.0]; 3],
                tangent: [0.0; 4],
                bones: [0; 4],
                weights: [0.0; 4],
                colour: [0; 4],
            };
            std::sync::Arc::new(Model {
                kind: Kind::Model,
                bounds: Bounds::default(),
                meshes: vec![GMesh {
                    name: "field".into(),
                    vertices: vec![v(-1.0, 0.0), v(1.0, 0.0), v(1.0, 2.0), v(-1.0, 2.0)],
                    indices: vec![0, 1, 2, 0, 2, 3],
                    vertex_size: 24,
                    pieces: vec![fmt_swtor::gr2::Piece {
                        first_face: 0,
                        faces: 2,
                        material: Some(0),
                        bounds: Bounds::default(),
                    }],
                    bones: Vec::new(),
                }],
                materials: vec![mat_name.into()],
                skeleton: Vec::new(),
                attachments: Vec::new(),
            })
        };

        let placed = vec![
            // 0: static translucent blue force field on Tython (PolyType None, AlphaMode Add) -> blocks
            viewer::model::Placed {
                room: "gnarls_new".into(),
                path: "\\art\\fx\\geometry\\all_vfx_forcefield_blue_suv_02.gr2".into(),
                position: [0.0, 0.0, 0.0],
                scale: [1.0; 3],
                rotation: [0.0; 3],
                model: wall_model("all_vfx_forcefield_suv_blue_01"),
                tint: None,
                env_blend: None,
                casts_sun_shadow: true,
                casts_lamp_shadow: true,
            },
            // 1: static containment forcefield gate (PolyType Collide, AlphaMode None) -> blocks
            viewer::model::Placed {
                room: "gnarls_new".into(),
                path: "\\art\\static\\area\\all_all\\arch\\all_arch_rep_wallset_rep_containment_forcefield_gate.gr2".into(),
                position: [10.0, 0.0, 0.0],
                scale: [1.0; 3],
                rotation: [0.0; 3],
                model: wall_model("all_arch_rep_wallset_containment_mod"),
                tint: None,
                env_blend: None,
                casts_sun_shadow: true,
                casts_lamp_shadow: true,
            },
            // 2: static passable energy curtain (PolyType Ignore, AlphaMode Add) -> passable
            viewer::model::Placed {
                room: "gnarls_new".into(),
                path: "\\art\\fx\\geometry\\passable_forcefield.gr2".into(),
                position: [20.0, 0.0, 0.0],
                scale: [1.0; 3],
                rotation: [0.0; 3],
                model: wall_model("passable_curtain"),
                tint: None,
                env_blend: None,
                casts_sun_shadow: true,
                casts_lamp_shadow: true,
            },
            // 3: toggleable force field placeable -> blocks while active, passable once deactivated
            viewer::model::Placed {
                room: swtor_story::placeables::TOGGLEABLE_PLACEABLE_ROOM.into(),
                path: "\\art\\fx\\geometry\\all_vfx_forcefield_blue_suv_02.gr2".into(),
                position: [30.0, 0.0, 0.0],
                scale: [1.0; 3],
                rotation: [0.0; 3],
                model: wall_model("all_vfx_forcefield_suv_blue_01"),
                tint: None,
                env_blend: None,
                casts_sun_shadow: true,
                casts_lamp_shadow: true,
            },
        ];

        // Even with occluder: None on the translucent force fields, PolyType governs collision.
        let parts = vec![
            swtor_world::areas::PlacedPart {
                placement: 0,
                index: 0,
                material: Some("all_vfx_forcefield_suv_blue_01".into()),
                bounds: swtor_world::occlusion::Box3::new([-1.0, 0.0, -0.1], [1.0, 2.0, 0.1]),
                occluder: None,
            },
            swtor_world::areas::PlacedPart {
                placement: 2,
                index: 0,
                material: Some("passable_curtain".into()),
                bounds: swtor_world::occlusion::Box3::new([19.0, 0.0, -0.1], [21.0, 2.0, 0.1]),
                occluder: None,
            },
        ];

        let (mut collision, map) =
            super::walk_collision(&FakeMaterials, &placed, &parts, &|_| false);
        assert_eq!(map, vec![Some(0), Some(1), None, Some(2)]);

        let body = viewer::collision::Body::default();
        let step_through = |col: &viewer::collision::Collision, start_x: f32| {
            let mut m = viewer::collision::Motion {
                feet: fmt_swtor::math::V3::new(start_x, 0.0, 0.5),
                grounded: true,
                ..Default::default()
            };
            for _ in 0..10 {
                m.grounded = true;
                m.feet.y = 0.0;
                col.step(
                    &body,
                    &mut m,
                    fmt_swtor::math::V3::new(0.0, 0.0, -0.1),
                    0.016,
                );
            }
            m
        };

        let m_blue = step_through(&collision, 0.0);
        assert!(
            m_blue.feet.z > 0.0,
            "closed static blue forcefield must block walking at z={}",
            m_blue.feet.z
        );

        let m_gate = step_through(&collision, 10.0);
        assert!(
            m_gate.feet.z > 0.0,
            "containment forcefield gate must block walking at z={}",
            m_gate.feet.z
        );

        let m_ignore = step_through(&collision, 20.0);
        assert!(
            m_ignore.feet.z < 0.0,
            "forcefield with PolyType Ignore must stay passable at z={}",
            m_ignore.feet.z
        );

        let m_toggle_closed = step_through(&collision, 30.0);
        assert!(
            m_toggle_closed.feet.z > 0.0,
            "active toggleable forcefield must block walking at z={}",
            m_toggle_closed.feet.z
        );

        collision.set_instance_active(2, false);
        let m_toggle_open = step_through(&collision, 30.0);
        assert!(
            m_toggle_open.feet.z < 0.0,
            "deactivated toggleable forcefield must allow walking through z={}",
            m_toggle_open.feet.z
        );
    }

    #[test]
    fn classify_placeable_kind_distinguishes_loot_chests_from_doors_terminals_and_quest_crates() {
        use play::interact::InteractableKind;

        assert_eq!(
            super::classify_placeable_kind(
                "plc.esseles.treasure_chest",
                false,
                false,
                false,
                false,
                false
            ),
            InteractableKind::LootChest
        );
        assert_eq!(
            super::classify_placeable_kind(
                "plc.esseles.security_container",
                false,
                false,
                true,
                false,
                false
            ),
            InteractableKind::LootChest
        );
        assert_eq!(
            super::classify_placeable_kind(
                "plc.esseles.chest_door",
                true,
                false,
                true,
                false,
                false
            ),
            InteractableKind::Door
        );
        assert_eq!(
            super::classify_placeable_kind(
                "plc.tython.supply_crate",
                false,
                false,
                false,
                false,
                true
            ),
            InteractableKind::MissionObject
        );
        assert_eq!(
            super::classify_placeable_kind(
                "plc.esseles.destroyable_crate",
                false,
                true,
                false,
                false,
                false
            ),
            InteractableKind::MissionObject
        );
    }

    /// A world with two rooms side by side. `room_a` ends and `room_b` begins
    /// at x = 0.
    fn two_rooms() -> (bevy::ecs::world::World, [viewer::uber::SwtorRoomHandle; 2]) {
        use super::*;

        let mut world = bevy::ecs::world::World::new();
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_secs(1));
        world.insert_resource(time);

        let mut images = Assets::<Image>::default();

        let room_a = viewer::uber::SwtorRoomHandle {
            ramp: images.add(Image::default()),
            lighting: images.add(Image::default()),
            cloud_texture: images.add(Image::default()),
            cloud_mask_texture: images.add(Image::default()),
        };
        let room_b = viewer::uber::SwtorRoomHandle {
            ramp: images.add(Image::default()),
            lighting: images.add(Image::default()),
            cloud_texture: images.add(Image::default()),
            cloud_mask_texture: images.add(Image::default()),
        };

        let mut by_room = std::collections::HashMap::new();
        by_room.insert("room_a".to_string(), room_a.clone());
        by_room.insert("room_b".to_string(), room_b.clone());
        world.insert_resource(viewer::uber::SwtorRoomRamps {
            outdoor: room_a.clone(),
            by_room,
            outdoor_uniform: Default::default(),
            by_room_uniform: Default::default(),
        });

        let empty_profile = swtor_world::lighting::Profile::read("test", "~0|1|1|a|1|b|").unwrap();
        let make_zone = |room: &str, min_x: f32, max_x: f32| viewer_lighting::LoadedZone {
            zone: swtor_world::lighting::RoomZone {
                room: room.to_string(),
                min: [min_x, -10.0, -10.0],
                max: [max_x, 10.0, 10.0],
                lighting: swtor_world::lighting::Lighting::of(&empty_profile),
            },
            room: viewer_lighting::RoomLight {
                ambient: Color::WHITE,
                brightness: 1.0,
                lights: Vec::new(),
            },
            ramp: None,
            ramp_shadow: None,
            lamps: Vec::new(),
            environment: None,
            color_cube: None,
            cloud_texture: None,
            cloud_mask_texture: None,
        };
        world.insert_resource(AreaLighting {
            lighting: swtor_world::lighting::Lighting::of(&empty_profile),
            lamps: Vec::new(),
            fx_lights: Vec::new(),
            ramp: None,
            ramp_shadow: None,
            environment: None,
            color_cube: None,
            identity_lut: images.add(Image::default()),
            cloud_texture: None,
            cloud_mask_texture: None,
            zones: vec![
                make_zone("room_a", -10.0, 0.0),
                make_zone("room_b", 0.0, 10.0),
            ],
            portals: Default::default(),
            portal_quads: Vec::new(),
            sky_anchors: Default::default(),
        });
        (world, [room_a, room_b])
    }

    #[test]
    fn track_npc_rooms_swaps_cached_material_without_rebuild() {
        use super::*;
        use bevy::ecs::schedule::SingleThreadedExecutor;

        let (mut world, [room_a, _]) = two_rooms();
        let mut std_mats = Assets::<StandardMaterial>::default();
        let src_mat = std_mats.add(StandardMaterial::default());
        let skin_a: Handle<viewer::skin::SkinMaterial> = Handle::Uuid(
            bevy::asset::uuid::Uuid::from_u128(0x1001),
            std::marker::PhantomData,
        );
        let skin_b: Handle<viewer::skin::SkinMaterial> = Handle::Uuid(
            bevy::asset::uuid::Uuid::from_u128(0x1002),
            std::marker::PhantomData,
        );

        let child = world
            .spawn((
                viewer::upgrades::SourceMaterial(src_mat.clone()),
                MeshMaterial3d(skin_a.clone()),
            ))
            .id();
        let npc = world
            .spawn((
                AreaNpc,
                GlobalTransform::from_translation(Vec3::new(5.0, 0.0, 0.0)),
                viewer::uber::RoomLighting(room_a.clone()),
                NpcRoomZone {
                    tracker: swtor_world::lighting::RoomTracker {
                        current_zone: Some(0),
                        last_pos: None,
                    },
                    settled_at: None,
                },
            ))
            .add_child(child)
            .id();

        let mut sched = Schedule::default();
        sched.set_executor(SingleThreadedExecutor::new());
        sched.add_systems(super::track_npc_rooms);

        // First transition A -> B: caches (src_mat, room_a) -> skin_a, falls back to RebuildMaterial once.
        sched.run(&mut world);
        world.flush();
        assert!(
            world
                .get::<viewer::upgrades::RebuildMaterial>(child)
                .is_some(),
            "first uncached room transition should request one-time RebuildMaterial"
        );

        // Simulate upgrade system completing for room B.
        world
            .entity_mut(child)
            .remove::<viewer::upgrades::RebuildMaterial>()
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert(MeshMaterial3d(skin_b.clone()));

        // Transition back B -> A: must hit cache and swap MeshMaterial3d directly without RebuildMaterial!
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs(1));
        *world.get_mut::<GlobalTransform>(npc).unwrap() =
            GlobalTransform::from_translation(Vec3::new(-5.0, 0.0, 0.0));
        sched.run(&mut world);
        world.flush();
        assert!(
            world
                .get::<viewer::upgrades::RebuildMaterial>(child)
                .is_none(),
            "cached room transition B -> A must not insert RebuildMaterial"
        );
        assert_eq!(
            world
                .get::<MeshMaterial3d<viewer::skin::SkinMaterial>>(child)
                .unwrap()
                .0
                .id(),
            skin_a.id(),
            "cached room transition B -> A must restore skin_a directly"
        );

        // Transition again A -> B: now room B is cached too, so zero RebuildMaterial!
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs(1));
        *world.get_mut::<GlobalTransform>(npc).unwrap() =
            GlobalTransform::from_translation(Vec3::new(5.0, 0.0, 0.0));
        sched.run(&mut world);
        world.flush();
        assert!(
            world
                .get::<viewer::upgrades::RebuildMaterial>(child)
                .is_none(),
            "cached room transition A -> B must not insert RebuildMaterial"
        );
        assert_eq!(
            world
                .get::<MeshMaterial3d<viewer::skin::SkinMaterial>>(child)
                .unwrap()
                .0
                .id(),
            skin_b.id(),
            "cached room transition A -> B must restore skin_b directly"
        );
    }

    #[test]
    fn an_npc_who_stands_still_is_only_looked_at_every_four_seconds() {
        use super::*;
        use bevy::ecs::schedule::SingleThreadedExecutor;

        let (mut world, [room_a, room_b]) = two_rooms();
        let npc = world
            .spawn((
                AreaNpc,
                GlobalTransform::from_translation(Vec3::new(5.0, 0.0, 0.0)),
                viewer::uber::RoomLighting(room_a.clone()),
            ))
            .id();
        let mut sched = Schedule::default();
        sched.set_executor(SingleThreadedExecutor::new());
        sched.add_systems(super::track_npc_rooms);
        let mut look = |world: &mut bevy::ecs::world::World| {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs(1));
            sched.run(world);
            world.flush();
            let lighting = world.get::<viewer::uber::RoomLighting>(npc).unwrap();
            lighting.0.lighting.id()
        };
        let swap_rooms = |al: &mut AreaLighting| {
            let (a, b) = al.zones.split_at_mut(1);
            std::mem::swap(&mut a[0].zone.min, &mut b[0].zone.min);
            std::mem::swap(&mut a[0].zone.max, &mut b[0].zone.max);
        };
        let (in_a, in_b) = (room_a.lighting.id(), room_b.lighting.id());
        assert_eq!(look(&mut world), in_b);
        assert_eq!(look(&mut world), in_b);

        // Something around them changes, and nobody says so.
        swap_rooms(
            world
                .resource_mut::<AreaLighting>()
                .bypass_change_detection(),
        );
        let found = (1..=SETTLED_NPC_PASSES).filter(|_| look(&mut world) == in_b);
        let passes = found.count() as u32;
        assert!(passes < SETTLED_NPC_PASSES, "they were never looked at");
        assert_eq!(look(&mut world), in_a);
        assert_eq!(look(&mut world), in_a);

        // New rooms are noticed at once, and so is a step into another room.
        swap_rooms(&mut world.resource_mut::<AreaLighting>());
        assert_eq!(look(&mut world), in_b);
        assert_eq!(look(&mut world), in_b);
        *world.get_mut::<GlobalTransform>(npc).unwrap() =
            GlobalTransform::from_translation(Vec3::new(-5.0, 0.0, 0.0));
        assert_eq!(look(&mut world), in_a);
    }

    #[test]
    fn sky_extent_uses_farthest_box_corner_and_scales_down_oversized_domes() {
        let anchor = bevy::prelude::Vec3::ZERO;
        // Off-center box from [40, 0, 0] to [80, 30, 0]: farthest corner is (80, 30, 0).
        let extent = super::sky_box_corner_extent(anchor, [40.0, 0.0, 0.0], [80.0, 30.0, 0.0]);
        let expected = bevy::prelude::Vec3::new(80.0, 30.0, 0.0).length();
        assert!((extent - expected).abs() < 1e-4);

        // Oversized skybox authored beyond SKY_DEPTH (7000 m) must scale down below 1.0
        // so it stays inside the 10,000 m far clip plane.
        let down_scale = super::compute_sky_scale(14_000.0);
        assert!((down_scale - 0.5).abs() < 1e-4);
        assert!(down_scale * 14_000.0 <= super::SKY_DEPTH + 1e-2);

        // Smaller authored skybox scales up to SKY_DEPTH.
        let up_scale = super::compute_sky_scale(100.0);
        assert!((up_scale - 70.0).abs() < 1e-4);
    }
}

#[cfg(test)]
mod area_read_tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// Both tests use what the workers share.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn made_up_area(id: &str) -> Arc<swtor_world::areas::ParsedArea> {
        Arc::new(swtor_world::areas::ParsedArea {
            area_id: id.into(),
            area_bytes: vec![],
            area: fmt_swtor::area::Area {
                rooms: vec![],
                assets: vec![],
                paths: vec![],
                name: id.into(),
                id: 0,
            },
            rooms: vec![],
            room_schemes: vec![],
        })
    }

    fn wait_for_the_worker() {
        let begun = Instant::now();
        while area_being_read() {
            assert!(begun.elapsed() < Duration::from_secs(20), "it never ends");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn every_loading_reads_its_area_once() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("openhero-area-read-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Assets")).unwrap();
        let install = Arc::new(tor_vfs::Install::open(&root).unwrap());
        let catalog = Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install));
        let mut app = App::new();
        app.insert_resource(viewer::SharedInstall(install))
            .add_systems(Update, start_lighting_prefetch);
        // The area whose models and spawners are being read.
        let being_made = |app: &App| {
            let ahead = app.world().resource::<crate::area_prefetch::WorkersAhead>();
            ahead.area()
        };
        let choose = |app: &mut App, id: &str| {
            app.insert_resource(AreaChoice {
                id: id.into(),
                spawn: None,
            })
            .insert_resource(AreaLoad {
                drawn: 0,
                since: Instant::now(),
            });
        };
        let parsed = made_up_area("made_up");
        let hold_the_parse = || {
            *LIGHTING_PREFETCH.lock().unwrap() = Some(LightingPrefetch {
                area_id: "made_up".into(),
                parsed: Some(parsed.clone()),
                cover: Some(vec![]),
                ..default()
            });
        };
        let kept = || prefetched_parse("made_up").is_some_and(|p| Arc::ptr_eq(&p, &parsed));

        // The area was loaded before, so its parse is there. Its lights were
        // taken, and are read again.
        hold_the_parse();
        choose(&mut app, "made_up");
        app.update();
        wait_for_the_worker();
        assert!(kept());
        assert!(prefetched_fx_lights("made_up").is_some());
        assert!(prefetched_zones("made_up").is_some());
        assert!(being_made(&app).is_none(), "the catalog is not there yet");

        // Nothing is read again while the same loading goes on.
        app.update();
        wait_for_the_worker();
        assert!(prefetched_fx_lights("made_up").is_none());

        // The next loading of the same area reads the lights again.
        app.insert_resource(viewer::SharedCatalog(catalog));
        choose(&mut app, "made_up");
        app.update();
        wait_for_the_worker();
        assert!(kept());
        assert!(prefetched_fx_lights("made_up").is_some());
        assert!(being_made(&app).is_some_and(|p| Arc::ptr_eq(&p, &parsed)));

        // Another area forgets this one. It is not in the install, so its
        // read stops early, and nothing waits for it any more.
        choose(&mut app, "another");
        app.update();
        wait_for_the_worker();
        assert!(LIGHTING_PREFETCH.lock().unwrap().is_none());
        assert!(being_made(&app).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_start_up_waits_until_the_area_is_read() {
        let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let drawn = viewer::drawn::DrawnFrames::default();
        for _ in 0..LOADING_SCREEN_FRAMES {
            drawn.add_one();
        }
        let mut world = World::new();
        world.insert_resource(drawn);
        world.insert_resource(bevy::diagnostic::FrameCount(7));
        world.insert_resource(AreaLoad {
            drawn: 0,
            since: Instant::now(),
        });
        world.add_schedule(Schedule::new(AreaStartup));

        let reading = AreaRead::begin();
        run_area_startup(&mut world);
        assert!(world.contains_resource::<AreaLoad>());
        assert!(!world.contains_resource::<PendingAreaBuild>());

        drop(reading);
        run_area_startup(&mut world);
        assert!(!world.contains_resource::<AreaLoad>());
        assert!(world.contains_resource::<PendingAreaBuild>());
    }
}
