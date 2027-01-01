//! Effect node placement, written from the SWTOR client's rules.
//!
//! `docs/FX-PLACEMENT-SPEC.md` states the rules. In short:
//!
//! - A node whose `_fxAttachTo` names the caster, the target or another
//!   node is parented to that object. On a body it hangs from the first bone
//!   of `_fxAttachBone` the skeleton has, or from `Bip01` when none is found.
//!   Its local transform is scale, then the attach rotation (degrees), then
//!   the attach position, all in the bone's (or parent node's) own space.
//! - Any other node is free. It starts at its start location (the start
//!   object's bone, plus `_fxStartLocOffset` in world space, unturned) with
//!   `_fxRotation`, and stays in world space.
//! - An emitter's mover flies a free emitter toward its destination, and
//!   with `_fxFacing` turns the node's +Z toward it. `_fxOffset` is the
//!   destination's offset in the destination bone's own space.
//! - A projectile's effect has the flying projectile as both its caster and
//!   its target.

use bevy::prelude::*;
use fmt_swtor::gom::epp::ProjectileTrajectory;
use play::EntityId;
use swtor_combat_data::appearance_script::EffResult;
use swtor_combat_data::fx::{NodeMover, NodeRef, Placement};

use super::*;
use crate::projectile_oracle::{
    FlightEnd, FlightPath, ProjectileOracle, ProjectileTransactionId, Seen, Shot,
};
use crate::skin_hit::{AimPoint, Sight};
use viewer_bodies::SkinnedBody;

/// What an effect's `CASTER` or `TARGET` stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum End {
    /// A body, or the flying projectile.
    Object(Entity),
    /// A place on the ground, or the spot a world effect plays at.
    Point(Vec3),
}

/// A placed node's mover, resolved when the node starts (the client binds
/// the destination object and bone at start).
pub(super) struct PlacedMover {
    pub(super) node: Entity,
    pub(super) name: String,
    /// The destination's bone or object; `None` for a point.
    pub(super) dest: Option<Entity>,
    pub(super) dest_point: Vec3,
    pub(super) offset: Vec3,
    pub(super) speed: f32,
    pub(super) facing: bool,
    /// The node has a parent, so it turns in local space without moving.
    pub(super) attached: bool,
    pub(super) parent: Option<Entity>,
    pub(super) arrived: bool,
}

fn body(
    id: EntityId,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
) -> Option<Entity> {
    bodies
        .iter()
        .find(|(_, b, _, _)| b.0 == id)
        .map(|(e, ..)| e)
}

/// The object or point the effect's `CASTER` (`target = false`) or
/// `TARGET` (`target = true`) stands for.
pub(super) fn end(
    inst: &FxInstance,
    target: bool,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
) -> Option<End> {
    if let Some(c) = inst.carrier {
        return Some(End::Object(c));
    }
    if target && let Some(e) = inst.target_entity {
        return Some(End::Object(e));
    }
    let id = if target {
        inst.target
    } else {
        Some(inst.caster)
    };
    if let Some(e) = id.and_then(|id| body(id, bodies)) {
        return Some(End::Object(e));
    }
    let point = if target {
        inst.ground_pos.or(inst.anchor_override)
    } else {
        inst.anchor_override
    };
    point.map(End::Point)
}

/// The joint a bone list names on a body: the first the skeleton has, or
/// `Bip01` when none is (the client's default bone for a character).
/// A body without a skeleton gives itself.
pub(super) fn bone_on(
    object: Entity,
    bones: &[String],
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
) -> Entity {
    let Ok((_, _, Some(skinned), _)) = bodies.get(object) else {
        return object;
    };
    bones
        .iter()
        .find_map(|b| named_joint(skinned, b))
        .or_else(|| named_joint(skinned, "Bip01"))
        .unwrap_or(object)
}

/// The joint, or the point of a weapon, that `bone` names on a body.
fn named_joint(skinned: &SkinnedBody, bone: &str) -> Option<Entity> {
    if let Some(j) = skinned
        .set
        .compiled
        .index_of(bone)
        .and_then(|i| skinned.joint(i))
    {
        return Some(j);
    }
    // Weapon attachments (`fx_muzzle`, `fx_muzzle_offhand`, `fx_scope`,
    // `fx_saber`, `fx_saber_02`, `fx_clash`, etc.) are tracked on `SkinnedBody`.
    if let Some((_, ent)) = skinned
        .weapon_attachments
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(bone))
    {
        return Some(*ent);
    }
    let lower = bone.to_ascii_lowercase();
    // The blades of a double-bladed lightsaber have numbers. The scripts name the
    // point of a single blade, and the first blade stands for it.
    if lower == "fx_clash" {
        let first = skinned
            .weapon_attachments
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("fx_clash_01"));
        return first.map(|(_, point)| *point);
    }
    (lower.starts_with("fx_muzzle") || lower.starts_with("fx_scope"))
        .then_some(skinned.muzzle)
        .flatten()
}

/// The joint a bone list names on one of the effect's objects. On a weapon the
/// names are its own points.
fn joint_on(
    inst: &FxInstance,
    object: Entity,
    bones: &[String],
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
) -> Entity {
    match &inst.weapon_points {
        Some(points) if inst.target_entity == Some(object) => points.entity(bones, object),
        _ => bone_on(object, bones, bodies),
    }
}

/// Returns `true` when `joint` is `object`'s `Bip01` joint entity.
///
/// Because [`viewer::model::joint_transforms_into`] multiplies each joint by
/// `HALF_TURN_Y` for skinning while `.jba` clips leave `Bip01` unturned, the
/// `Bip01` joint faces 180 degrees opposite to the actor's `+Z` facing.
pub(super) fn is_bip01_joint(
    object: Entity,
    joint: Entity,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
) -> bool {
    let Ok((_, _, Some(skinned), _)) = bodies.get(object) else {
        return false;
    };
    skinned
        .set
        .compiled
        .bip01
        .and_then(|i| skinned.joint(i))
        .is_some_and(|e| e == joint)
}

/// The bone list for `CASTER` or `TARGET`, after the script's bone
/// overrides (which the client puts in the effect's caster and target
/// blocks, and which win over the node's own bone).
fn bones_for<'a>(
    inst: &'a FxInstance,
    target: bool,
    own: &'a [String],
) -> std::borrow::Cow<'a, [String]> {
    let over = if target {
        inst.target_bone_override.as_deref()
    } else {
        inst.caster_bone_override.as_deref()
    };
    match over.filter(|b| !b.trim().is_empty()) {
        Some(b) => std::borrow::Cow::Owned(swtor_combat_data::fx::bone_list(b)),
        None => std::borrow::Cow::Borrowed(own),
    }
}

/// A placed node's world transform, from this frame's spawns when the node
/// is new (its `GlobalTransform` is not computed until the frame ends).
pub(super) fn world_of(
    inst: &FxInstance,
    ent: Entity,
    places: &Query<&GlobalTransform>,
) -> GlobalTransform {
    if let Some(w) = inst.spawn_world.get(&ent) {
        return *w;
    }
    places.get(ent).copied().unwrap_or_default()
}

/// The world transform of an object, or of one of its bones.
fn object_world(
    inst: &FxInstance,
    obj: Entity,
    bones: &[String],
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> GlobalTransform {
    let at = joint_on(inst, obj, bones, bodies);
    world_of(inst, at, places)
}

/// The object a name stands for, as the client resolves it: the caster's
/// or target's object, or a node of this effect.
pub(super) fn resolve_ref(
    inst: &FxInstance,
    r: &NodeRef,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
) -> Option<End> {
    match r {
        NodeRef::None => None,
        NodeRef::Caster => end(inst, false, bodies),
        NodeRef::Target => end(inst, true, bodies),
        NodeRef::Node(n) => inst
            .nodes
            .get(&n.to_ascii_lowercase())
            .map(|&e| End::Object(e)),
    }
}

/// The world transform of the object (or its bone) a name stands for.
pub(super) fn ref_world(
    inst: &FxInstance,
    r: &NodeRef,
    bones: &[String],
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> Option<GlobalTransform> {
    match resolve_ref(inst, r, bodies)? {
        End::Object(e) => {
            let bones = match r {
                NodeRef::Caster => bones_for(inst, false, bones),
                NodeRef::Target => bones_for(inst, true, bones),
                _ => std::borrow::Cow::Borrowed(bones),
            };
            Some(object_world(inst, e, &bones, bodies, places))
        }
        End::Point(p) => Some(GlobalTransform::from_translation(p)),
    }
}

/// The entity a name stands for (a bone joint, a body, a node or the
/// projectile), for things that follow it every frame.
pub(super) fn ref_entity(
    inst: &FxInstance,
    r: &NodeRef,
    bones: &[String],
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
) -> Option<Entity> {
    match resolve_ref(inst, r, bodies)? {
        End::Object(e) => {
            let bones = match r {
                NodeRef::Caster => bones_for(inst, false, bones),
                NodeRef::Target => bones_for(inst, true, bones),
                _ => std::borrow::Cow::Borrowed(bones),
            };
            Some(joint_on(inst, e, &bones, bodies))
        }
        End::Point(_) => None,
    }
}

/// Roughly where a node will be, for the effect budget's distance check:
/// its attach object, or its start object, or the effect's own spot.
pub(super) fn rough_position(
    inst: &FxInstance,
    place: &Placement,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> Vec3 {
    let r = if place.attach != NodeRef::None {
        &place.attach
    } else {
        &place.start
    };
    match resolve_ref(inst, r, bodies).or_else(|| end(inst, false, bodies)) {
        Some(End::Object(e)) => world_of(inst, e, places).translation(),
        Some(End::Point(p)) => p,
        None => Vec3::ZERO,
    }
}

fn body_scale_of(
    inst: &FxInstance,
    target: bool,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> Vec3 {
    match end(inst, target, bodies) {
        Some(End::Object(e)) => world_of(inst, e, places).compute_transform().scale,
        _ => Vec3::ONE,
    }
}

/// Where a room places the effect, with the turn and the scale it has there.
/// `None` for an effect that no room places.
fn room_place(
    inst: &FxInstance,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> Option<Transform> {
    if !inst.overrides.takes_caster_scale {
        return None;
    }
    match end(inst, false, bodies) {
        Some(End::Object(e)) => Some(world_of(inst, e, places).compute_transform()),
        _ => None,
    }
}

/// The effect's own spot: its caster, or the point a world effect plays at.
fn own_spot(
    inst: &FxInstance,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> Option<Vec3> {
    Some(match end(inst, false, bodies)? {
        End::Object(e) => world_of(inst, e, places).translation(),
        End::Point(p) => p,
    })
}

/// The place a free node starts at: its expired position, or its start
/// object's bone plus `_fxStartLocOffset` (world space, not turned, scaled by
/// body type when requested and by `effect_scale`). In an effect that a room
/// places, the offset turns and scales as the room places the effect.
fn start_point_scaled(
    inst: &FxInstance,
    place: &Placement,
    use_body_type_scale: bool,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> Vec3 {
    if let Some(p) = place.expired_position {
        return Vec3::from_array(p);
    }
    let base = match &place.start {
        NodeRef::None => {
            // The client starts from the origin here. OpenHero starts from
            // the effect's own spot instead: its caster, or the point a world
            // effect plays at (inferred; see the placement spec).
            own_spot(inst, bodies, places).unwrap_or(Vec3::ZERO)
        }
        r @ (NodeRef::Caster | NodeRef::Target) => {
            let target = matches!(r, NodeRef::Target);
            match end(inst, target, bodies) {
                Some(End::Object(e)) => {
                    let bones = bones_for(inst, target, &place.start_bones);
                    object_world(inst, e, &bones, bodies, places).translation()
                }
                Some(End::Point(p)) => p,
                None => Vec3::ZERO,
            }
        }
        NodeRef::Node(n) => inst
            .nodes
            .get(&n.to_ascii_lowercase())
            .map(|&e| world_of(inst, e, places).translation())
            // A start node that is not there gives the effect's own spot too
            // (inferred), not the middle of the area.
            .or_else(|| own_spot(inst, bodies, places))
            .unwrap_or(Vec3::ZERO),
    };
    if let Some(room) = room_place(inst, bodies, places) {
        let offset = Vec3::from_array(place.start_offset) * inst.effect_scale;
        return base + room.rotation * (offset * room.scale);
    }
    let start_body_scale = if use_body_type_scale {
        let target = matches!(&place.start, NodeRef::Target);
        body_scale_of(inst, target, bodies, places)
    } else {
        Vec3::ONE
    };
    base + Vec3::from_array(place.start_offset) * (inst.effect_scale * start_body_scale)
}

/// The rotation of degrees `(pitch x, yaw y, roll z)` as Direct3D's
/// yaw-pitch-roll builds it.
pub(super) fn rot_deg(deg: [f32; 3]) -> Quat {
    crate::fx_eval::rot_deg_yxz(deg)
}

/// The rotation that turns +Z toward `d`, as the client's facing builds it:
/// pitch `-asin(dy/|d|)`, yaw `atan2(-dz, dx) + π/2`, no roll.
pub(super) fn facing(d: Vec3) -> Quat {
    let len = d.length();
    let pitch = -(d.y / len).clamp(-1.0, 1.0).asin();
    let yaw = (-d.z).atan2(d.x) + std::f32::consts::FRAC_PI_2;
    crate::fx_eval::rot_rad_yxz([pitch, yaw, 0.0])
}

fn nz(v: f32) -> f32 {
    if v.abs() < 1e-6 { 1.0 } else { v }
}

/// The result of placing a node.
pub(super) struct Placed {
    pub(super) entity: Entity,
    /// The node's initial local transform.
    pub(super) local: Transform,
    /// The node's world transform this frame.
    pub(super) world: GlobalTransform,
    /// The node hangs from a parent (a bone, a body, a node or the
    /// projectile) rather than standing free.
    pub(super) attached: bool,
}

/// Spawns a node's entity where the client puts it, registers it under its
/// name, and sets up its mover. `extra` is added to the node entity.
pub(super) fn spawn_placed(
    commands: &mut Commands,
    inst: &mut FxInstance,
    name: &str,
    place: &Placement,
    extra: impl Bundle,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> Placed {
    spawn_placed_scaled(commands, inst, name, place, false, extra, bodies, places)
}

/// A node's rotation after it turned for `dt` seconds. `rate` is in radians per
/// second around the node's own axes, in the order the client applies them.
pub(super) fn spun(rotation: Quat, rate: Vec3, dt: f32) -> Quat {
    let by = rate * dt;
    (rotation * Quat::from_euler(EulerRot::YXZ, by.y, by.x, by.z)).normalize()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_placed_scaled(
    commands: &mut Commands,
    inst: &mut FxInstance,
    name: &str,
    place: &Placement,
    use_body_type_scale: bool,
    extra: impl Bundle,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> Placed {
    let scale = Vec3::from_array(place.scale);
    // Find the parent, if the node is attached.
    // SWTOR's `NamePlate` bone hangs from the hips, so a pose swings it
    // aside and down. A node on it stays upright over the character, above
    // its name, so it hangs from the body at a fixed height instead.
    let mut on_nameplate = false;
    let mut on_bip01 = false;
    let parent: Option<Entity> = match &place.attach {
        NodeRef::None => None,
        r @ (NodeRef::Caster | NodeRef::Target) => {
            let target = matches!(r, NodeRef::Target);
            match end(inst, target, bodies) {
                Some(End::Object(e)) => {
                    let bones = bones_for(inst, target, &place.attach_bones);
                    if bones
                        .first()
                        .is_some_and(|b| b.eq_ignore_ascii_case("nameplate"))
                    {
                        on_nameplate = true;
                        Some(e)
                    } else {
                        let p = joint_on(inst, e, &bones, bodies);
                        on_bip01 = is_bip01_joint(e, p, bodies);
                        Some(p)
                    }
                }
                _ => None,
            }
        }
        NodeRef::Node(n) => inst.nodes.get(&n.to_ascii_lowercase()).copied(),
    };
    let (tf, world) = match parent {
        Some(p) => {
            let pw = world_of(inst, p, places);
            // A body that is not posed yet still has its mirrored joints. The
            // pose takes the mirror away, so only the size counts here.
            let ps = pw.compute_transform().scale.abs();
            let ps = Vec3::new(nz(ps.x), nz(ps.y), nz(ps.z));
            let is_named_node = matches!(&place.attach, NodeRef::Node(_));
            let body_scale = if use_body_type_scale && !is_named_node {
                let target = matches!(&place.attach, NodeRef::Target);
                body_scale_of(inst, target, bodies, places)
            } else {
                Vec3::ONE
            };
            let att_effect_scale = if is_named_node {
                Vec3::ONE
            } else {
                inst.effect_scale
            };
            let scaled_attach_pos =
                Vec3::from_array(place.attach_position) * body_scale * att_effect_scale;
            // Named child nodes inherit their parent node's `_fxScale`
            // (e.g. `dum_Master` scaling a whole vehicle VFX); only body/bone
            // attachments divide by `ps` so body-type scaling stays local.
            let parent_scale_div = if is_named_node || inst.overrides.takes_caster_scale {
                Vec3::ONE
            } else {
                ps
            };
            let mut local = Transform {
                translation: scaled_attach_pos / parent_scale_div,
                rotation: rot_deg(place.attach_rotation),
                scale: scale / parent_scale_div,
            };
            if on_nameplate {
                // The body's scale carries the height, as it does the name.
                local.translation.y +=
                    super::attach::NAMEPLATE_HEIGHT + super::attach::ABOVE_NAMEPLATE;
            }
            if on_bip01 {
                let half_turn = Quat::from_rotation_y(std::f32::consts::PI);
                local.translation = half_turn * local.translation;
                local.rotation = half_turn * local.rotation;
            }
            (local, pw.mul_transform(local))
        }
        None => {
            // A node whose attach object is missing goes to the target's
            // spot (the client's fallback for an attach that finds nothing).
            let pos = match (&place.attach, end(inst, true, bodies)) {
                (NodeRef::None, _) => {
                    start_point_scaled(inst, place, use_body_type_scale, bodies, places)
                }
                (_, Some(End::Point(p))) => p,
                (_, Some(End::Object(e))) => world_of(inst, e, places).translation(),
                (_, None) => start_point_scaled(inst, place, use_body_type_scale, bodies, places),
            };
            // A loose node of an effect a room places turns and scales with
            // the effect too. A force field in a doorway that faces along x
            // would show a second copy of itself across the doorway otherwise.
            let room = room_place(inst, bodies, places).unwrap_or_default();
            // The sparks of an impact are turned the way they fly.
            let turn = place.turn.map_or(Quat::IDENTITY, Quat::from_array);
            let t = Transform::from_translation(pos)
                .with_rotation(room.rotation * turn * rot_deg(place.rotation))
                .with_scale(scale * room.scale);
            (t, GlobalTransform::from(t))
        }
    };
    let (mut tf, mut world) = (tf, world);
    // Resolve the mover's destination now: the client binds it at start, and
    // a facing node turns toward it at once.
    let mover = place
        .mover
        .as_ref()
        .and_then(|m| resolve_mover(inst, m, bodies, places));
    if let Some((m, dest)) = &mover
        && m.facing
    {
        let d = dest - world.translation();
        if d.length() > 1e-6 {
            let wr = facing(d);
            let pr = match parent {
                Some(p) => world_of(inst, p, places).compute_transform().rotation,
                None => Quat::IDENTITY,
            };
            tf.rotation = pr.inverse() * wr;
            let (s, _, t) = world.to_scale_rotation_translation();
            world = GlobalTransform::from(Transform {
                translation: t,
                rotation: wr,
                scale: s,
            });
        }
    }
    let ent = commands
        // Bevy has already worked out this frame's places. Particles and trails
        // read this node's place before the next frame, so it is given here. They
        // would start at the middle of the map otherwise.
        .spawn((tf, world, Visibility::Visible, FxNode, extra))
        .id();
    if let Some(p) = parent {
        try_add_child(commands, p, ent);
    }
    inst.owned.push(ent);
    inst.spawn_world.insert(ent, world);
    if !name.is_empty() {
        inst.nodes.insert(name.to_ascii_lowercase(), ent);
    }
    if let Some((m, _)) = mover
        && m.speed > 0.0
    {
        inst.movers.push(PlacedMover {
            node: ent,
            name: name.to_string(),
            attached: parent.is_some(),
            parent,
            ..m
        });
    }
    if fx_log_enabled() {
        println!(
            "fx[{}] place '{}' attach={:?} bones={:?} parent={:?} carrier={} at {:?} rot(deg yxz)={:?}",
            inst.spec.name,
            name,
            place.attach,
            place.attach_bones,
            parent,
            inst.carrier.is_some(),
            world.translation(),
            {
                let (y, x, z) = world.compute_transform().rotation.to_euler(EulerRot::YXZ);
                [x.to_degrees(), y.to_degrees(), z.to_degrees()]
            }
        );
    }
    Placed {
        entity: ent,
        local: tf,
        world,
        attached: parent.is_some(),
    }
}

/// A mover's destination object (or point) and its world position now.
fn resolve_mover(
    inst: &FxInstance,
    m: &NodeMover,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> Option<(PlacedMover, Vec3)> {
    let offset = Vec3::from_array(m.offset);
    let (dest, dest_point) = match &m.target {
        r @ (NodeRef::Caster | NodeRef::Target) => {
            let target = matches!(r, NodeRef::Target);
            match end(inst, target, bodies)? {
                End::Object(e) => (
                    Some(joint_on(
                        inst,
                        e,
                        &bones_for(inst, target, &m.target_bones),
                        bodies,
                    )),
                    Vec3::ZERO,
                ),
                End::Point(p) => (None, p),
            }
        }
        NodeRef::Node(n) => (Some(*inst.nodes.get(&n.to_ascii_lowercase())?), Vec3::ZERO),
        NodeRef::None => return None,
    };
    let now = match dest {
        Some(e) => world_of(inst, e, places).transform_point(offset),
        None => dest_point + offset,
    };
    Some((
        PlacedMover {
            node: Entity::PLACEHOLDER,
            name: String::new(),
            dest,
            dest_point,
            offset,
            speed: m.speed,
            facing: m.facing,
            attached: false,
            parent: None,
            arrived: false,
        },
        now,
    ))
}

/// One frame of a mover: turn toward the destination and, for a free node,
/// fly toward it. Returns true the frame the node reaches it.
pub(super) fn step_mover(
    m: &mut PlacedMover,
    tf: &mut Transform,
    pos: Vec3,
    parent_world_rot: Option<Quat>,
    dest_world: Option<GlobalTransform>,
    dt: f32,
) -> bool {
    let dest = match (m.dest, dest_world) {
        (Some(_), Some(w)) => w.transform_point(m.offset),
        (Some(_), None) => return false,
        (None, _) => m.dest_point + m.offset,
    };
    let d = dest - pos;
    let dist = d.length();
    if dist <= 1e-6 {
        return false;
    }
    if m.facing {
        let wr = facing(d);
        tf.rotation = if m.attached {
            match parent_world_rot {
                Some(pr) => pr.inverse() * wr,
                None => wr,
            }
        } else {
            wr
        };
    }
    if m.attached || m.arrived {
        return false;
    }
    let step = m.speed * dt;
    if step >= dist {
        tf.translation += d;
        m.arrived = true;
        return true;
    }
    tf.translation += d / dist * step;
    false
}

/// The flight of an effect's carrier.
#[derive(Clone, Copy, Debug)]
pub(super) struct CarrierFlight {
    pub(super) tx: ProjectileTransactionId,
    /// What a homing projectile flies toward. `None` for a fixed point.
    pub(super) dest: Option<AimPoint>,
    /// It has arrived or ended.
    pub(super) over: bool,
}

/// How a projectile command sends its projectile off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Course {
    /// At the target's bone, wherever it goes.
    Homing,
    /// Past the target, to a point near the line to it.
    Scatter,
    /// To where the target's bone is at the launch.
    Straight,
    /// To a place on the ground.
    Ground,
}

/// The result of a shot at a target that its cover protects. OpenHero's fight
/// does not give it yet.
const IN_COVER: EffResult = EffResult(61);

/// The course of a projectile command, by SWTOR's rules. `result` is the result
/// it is launched with, `to_ground` and `to_shooter` say where the command sends
/// it, and `own_target` that it flies to the one it comes from.
pub(super) fn course(
    trajectory: ProjectileTrajectory,
    result: EffResult,
    to_ground: bool,
    to_shooter: bool,
    own_target: bool,
) -> Course {
    let default = trajectory == ProjectileTrajectory::Default;
    if trajectory == ProjectileTrajectory::Ground || default && to_ground {
        Course::Ground
    } else if trajectory == ProjectileTrajectory::Straight || default && own_target {
        Course::Straight
    } else if trajectory == ProjectileTrajectory::Miss
        || default && matches!(result, EffResult::MISS | IN_COVER)
        || result == EffResult::DEFLECT && to_shooter
    {
        Course::Scatter
    } else {
        Course::Homing
    }
}

/// A random number from 0 to 1. Every call gives another one.
fn random() -> f32 {
    let n = CAST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut z = u64::from(n).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    (z >> 40) as f32 / (1u32 << 24) as f32
}

/// The place a scattered projectile flies to, and whether it is on a surface.
/// It lies past the target, up to about a metre and a half off the line. The
/// numbers are SWTOR's, in metres. `forward` is the way the shooter faces,
/// `random` gives numbers from 0 to 1, and `wall` gives the first solid place
/// between two points.
pub(super) fn scatter(
    from: Vec3,
    aim: Vec3,
    forward: Vec3,
    mut random: impl FnMut() -> f32,
    mut wall: impl FnMut(Vec3, Vec3) -> Option<Vec3>,
) -> (Vec3, bool) {
    let distance = from.distance(aim);
    let aim = if distance < 1.0 {
        from + forward * 50.0
    } else {
        aim
    };
    let spread = (distance.clamp(4.0, 30.0) - 4.0) * 0.0307 + 0.2;
    let mut end = (aim, false);
    // An end that is much too close, such as on a pillar beside the shooter,
    // is drawn again.
    for _ in 0..5 {
        let mut at = aim + Vec3::Y * (random() * 2.0 - 1.0) * spread;
        let side = (at - from)
            .cross(Vec3::Y)
            .try_normalize()
            .unwrap_or(Vec3::X);
        at += side * if random() < 0.5 { -0.7 } else { 0.7 };
        at = from + (at - from) * 1.3;
        end = match wall(from, at) {
            Some(hit) => (hit, true),
            None => (at, false),
        };
        if end.0.distance(from) >= distance * 0.5 {
            break;
        }
    }
    end
}

/// The bones a shot at a target in cover tries when something is in front of
/// the one it was meant for.
const COVER_BONES: [&str; 6] = [
    "vfx_head",
    "head",
    "vfx_chest",
    "chest2",
    "vfx_pelvis",
    "pelvis",
];

/// The bones that stand for a body when it has none of those a command names
/// (inferred from the names in SWTOR's skeletons).
const BODY_BONES: [&str; 9] = [
    "vfx_chest",
    "chest2",
    "chest",
    "Bip01 Spine2",
    "Bip01 Spine1",
    "Bip01 Spine",
    "vfx_pelvis",
    "pelvis",
    "Bip01 Pelvis",
];

/// The place on `object` that a projectile leaves from or flies to: the first
/// of `bones` that the body has, or else its chest, or else the middle of its
/// joints. It is never `Bip01`, which stands on the ground.
pub(super) fn aim_on(
    object: Entity,
    bones: &[String],
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
) -> AimPoint {
    let Ok((_, _, Some(skinned), stands)) = bodies.get(object) else {
        return AimPoint::on(object);
    };
    let named = bones
        .iter()
        .map(String::as_str)
        .chain(BODY_BONES)
        .find_map(|b| named_joint(skinned, b));
    if let Some(joint) = named {
        return AimPoint::on(joint);
    }
    let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for at in skinned.joints.iter().filter_map(|j| places.get(*j).ok()) {
        low = low.min(at.translation());
        high = high.max(at.translation());
    }
    let middle = low.midpoint(high);
    AimPoint {
        joint: object,
        offset: if middle.is_finite() {
            stands.affine().inverse().transform_point3(middle)
        } else {
            Vec3::Y
        },
    }
}

/// A projectile launch from a script's projectile command.
#[derive(Clone, Debug)]
pub(super) struct LaunchOrder {
    pub(super) name: String,
    pub(super) caster_bones: Vec<String>,
    pub(super) target_bones: Vec<String>,
    /// Whether it goes to the place under the player's crosshair, whoever its
    /// target is.
    pub(super) crosshair: bool,
    /// Metres per second.
    pub(super) speed: f32,
    pub(super) constant_time: Option<f32>,
    /// The flight time that the fight gives, in seconds. It wins over `speed`
    /// and `constant_time`.
    pub(super) server_time: Option<f32>,
    /// Metres.
    pub(super) start_offset: f32,
    /// The near event fires when less than this time is left, in seconds.
    pub(super) near_secs: f32,
    pub(super) course: Course,
    /// The target is in cover.
    pub(super) in_cover: bool,
    pub(super) shot: Shot,
    /// Set for a shot without a target. The projectile then flies to the
    /// effect's `ground_pos`.
    pub(super) free: Option<viewer::state::FreeShot>,
}

/// Launches an effect's projectile the client's way: a carrier object
/// starts at the caster's bone and flies toward the target's bone, and the
/// effect plays with that carrier as both its `CASTER` and its `TARGET`.
/// Without a shooter or a target nothing is launched, and the answer is false.
/// `sight` is the place under the player's crosshair, and `wall` gives the first
/// solid place between two points.
#[allow(clippy::too_many_arguments)]
pub(super) fn launch_carrier(
    commands: &mut Commands,
    inst: &mut FxInstance,
    mut order: LaunchOrder,
    bodies: &Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
    places: &Query<&GlobalTransform>,
    oracle: &mut ProjectileOracle,
    sight: Option<Sight>,
    mut wall: impl FnMut(Vec3, Vec3) -> Option<Vec3>,
) -> bool {
    let failed = |inst: &FxInstance, name: &str, why: &str| {
        if fx_log_enabled() {
            println!("fx[{}] launch '{name}' failed: {why}", inst.spec.name);
        }
        false
    };
    let Some(caster) = body(inst.caster, bodies) else {
        return failed(inst, &order.name, "no caster body");
    };
    let from = aim_on(caster, &order.caster_bones, bodies, places);
    let Some(muzzle) = from.place(places) else {
        return failed(inst, &order.name, "no place to start from");
    };
    let forward = places
        .get(caster)
        .map_or(Vec3::Z, |xf| xf.rotation() * Vec3::Z);
    let target = inst.target.and_then(|t| body(t, bodies));
    let aim = target.map(|t| aim_on(t, &order.target_bones, bodies, places));
    let aimed = aim.and_then(|a| Some((a, a.place(places)?)));
    let fixed = |at: Vec3, end: FlightEnd| (None, at, FlightPath::Fixed { end });
    let mut given = order.server_time.filter(|t| t.is_finite() && *t > 0.0);
    let mut constant = order
        .constant_time
        .filter(|t| t.is_finite() && *t > 0.0 && given.is_none() && order.speed <= 0.0);
    // Where it would go without the crosshair.
    let usual = match order.free {
        Some(shot) => Some(inst.ground_pos.unwrap_or(shot.point)),
        None => aimed
            .map(|(_, at)| at)
            .filter(|_| inst.target != Some(inst.owner_caster)),
    };
    let sight = sight.filter(|_| order.crosshair);
    let (dest, end, path) = if let (Some(sight), Some(usual)) = (sight, usual) {
        let distance = muzzle.distance(usual);
        // A flight time is the time to the target. The crosshair can be much
        // farther away, so the projectile keeps the speed that this gives.
        if let Some(t) = given.or(constant) {
            order.speed = (distance / t).max(1.0);
            (given, constant) = (None, None);
        }
        let elsewhere = order.free.is_some() || sight.on != inst.target;
        // A shot that strikes nobody passes beside the body that is there.
        let missed = elsewhere
            && sight.on.is_some()
            && order
                .shot
                .result
                .is_some_and(|r| !crate::bolt_hits::hits(r));
        let scattered = order.course == Course::Scatter || missed;
        // A scattered shot flies 1.3 times as far.
        let speed = order.speed / if scattered { 1.3 } else { 1.0 };
        let own = sight.on == inst.target;
        let (spot, at, path) = sight.course(muzzle, speed, own, places);
        order.shot.seen = Some(Seen {
            on: sight.on.filter(|_| !scattered),
            spot: sight.spot.filter(|_| !scattered),
            reaches: if order.free.is_some() {
                (!scattered).then_some(f32::INFINITY)
            } else {
                elsewhere.then(|| (distance - order.start_offset).max(0.0))
            },
            scattered: order.course == Course::Scatter,
        });
        if scattered {
            let (at, surface) = scatter(muzzle, at, forward, random, &mut wall);
            let end = if surface {
                FlightEnd::Wall
            } else {
                FlightEnd::Air
            };
            fixed(at, end)
        } else if order.course == Course::Straight && sight.on.is_some() {
            fixed(at, FlightEnd::Body)
        } else {
            (spot, at, path)
        }
    } else {
        match (order.free, aimed) {
            (Some(shot), _) => fixed(inst.ground_pos.unwrap_or(shot.point), FlightEnd::Air),
            (None, Some((_, at))) if order.course == Course::Straight => fixed(at, FlightEnd::Body),
            (None, Some((_, at))) if order.course == Course::Scatter => {
                let (at, surface) = scatter(muzzle, at, forward, random, &mut wall);
                let end = if surface {
                    FlightEnd::Wall
                } else {
                    FlightEnd::Air
                };
                fixed(at, end)
            }
            (None, _) if order.course == Course::Ground => {
                let feet = target.and_then(|t| Some(places.get(t).ok()?.translation()));
                let Some(at) = inst.ground_pos.or(feet) else {
                    return failed(inst, &order.name, "no place on the ground");
                };
                fixed(at, FlightEnd::Place)
            }
            (None, Some((mut aim, mut at))) => {
                // A shot at someone in cover goes for the first part of the body
                // that shows.
                if order.in_cover
                    && let Some(t) = target
                    && let Ok((_, _, Some(skinned), _)) = bodies.get(t)
                    && wall(muzzle, at).is_some()
                    && let Some(seen) = COVER_BONES.into_iter().find_map(|b| {
                        let aim = AimPoint::on(named_joint(skinned, b)?);
                        let at = aim.place(places)?;
                        wall(muzzle, at).is_none().then_some((aim, at))
                    })
                {
                    (aim, at) = seen;
                }
                (Some(aim), at, FlightPath::Homing { stops: None })
            }
            (None, None) => match inst.ground_pos {
                Some(at) => fixed(at, FlightEnd::Place),
                None => return failed(inst, &order.name, "no target"),
            },
        }
    };
    // A shot at a place close to the muzzle does not start past that place.
    let start_offset = if sight.is_some() {
        order.start_offset.min(muzzle.distance(end) * 0.5)
    } else {
        order.start_offset
    };
    let (start, vel) = launch(muzzle, end, start_offset, order.speed, given.or(constant));
    let speed = vel.length().max(0.01);
    let flight = (end - start).length() / speed;
    let timeout = given.or(constant).map_or(5.0, |t| t + 1.0);
    if order.shot.hue.is_none() {
        order.shot.hue = bodies
            .get(caster)
            .ok()
            .and_then(|(_, _, skinned, _)| skinned?.weapon_color.clone());
    }
    let tx = oracle.launch(
        inst.owner_caster,
        // A bolt that comes back flies to the shooter, but it belongs to the
        // same attack.
        inst.target,
        inst.ability,
        order.name.clone(),
        start,
        end,
        speed,
        constant,
        order.near_secs,
        timeout,
        path,
        order.shot,
    );
    if let Some(mut shot) = order.free {
        if order.crosshair && sight.is_some() {
            shot.point = end;
            shot.surface = path
                == FlightPath::Fixed {
                    end: FlightEnd::Wall,
                };
        }
        oracle.mark_free(tx, shot);
    }
    let tf = Transform::from_translation(start).with_rotation(projectile_rotation(vel));
    let world = GlobalTransform::from(tf);
    let c = commands
        .spawn((tf, world, Visibility::Visible, FxNode))
        .id();
    inst.owned.push(c);
    inst.spawn_world.insert(c, world);
    inst.carrier = Some(c);
    inst.carrier_flight = Some(CarrierFlight {
        tx,
        dest,
        over: false,
    });
    if fx_log_enabled() {
        println!(
            "fx[{}] launch '{}' ({:?}) from {start:?} to {end:?} at {speed:.1} m/s ({flight:.2} s)",
            inst.spec.name, order.name, order.course
        );
    }
    true
}

/// Moves the effect `ent` to the place on the body `on` where a shot along the
/// crosshair landed. The effect was meant for the first of `bones` that the body
/// has. It keeps that bone's turn and follows the body.
pub(super) fn put_on_spot(
    world: &mut World,
    ent: Entity,
    on: EntityId,
    bones: &[String],
    spot: AimPoint,
) {
    let mut bodies = world.query::<(&FxId, &SkinnedBody, &GlobalTransform)>();
    let found = bodies
        .iter(world)
        .find(|(id, ..)| id.0 == on)
        .map(|(_, skinned, stands)| {
            let hips = skinned.set.compiled.bip01.and_then(|i| skinned.joint(i));
            let bone = bones.iter().find_map(|b| named_joint(skinned, b)).or(hips);
            (bone, hips, stands.to_scale_rotation_translation().0)
        });
    let Some((bone, hips, scale)) = found else {
        return;
    };
    let Some(joint) = world.get::<GlobalTransform>(spot.joint).copied() else {
        return;
    };
    let mut rotation = bone
        .and_then(|b| world.get::<GlobalTransform>(b))
        .map_or(Quat::IDENTITY, GlobalTransform::rotation);
    if bone == hips {
        // `Bip01` faces backwards (see [`is_bip01_joint`]).
        rotation *= Quat::from_rotation_y(std::f32::consts::PI);
    }
    let at = GlobalTransform::from(Transform {
        translation: joint.transform_point(spot.offset),
        rotation,
        scale,
    });
    if world.get::<FxInstance>(ent).is_none() {
        return;
    }
    let place = (
        at.reparented_to(&joint),
        Visibility::Visible,
        FxNode,
        ChildOf(spot.joint),
    );
    let point = world.spawn(place).id();
    if let Some(mut inst) = world.get_mut::<FxInstance>(ent) {
        inst.owned.push(point);
        inst.carrier = Some(point);
    }
}

/// The world-space start and velocity of a projectile, as the client
/// launches one: straight from the start toward the destination, moved
/// forward by the start offset, and never longer than 5 seconds of flight.
pub(super) fn launch(
    start: Vec3,
    dest: Vec3,
    start_offset: f32,
    speed: f32,
    constant_time: Option<f32>,
) -> (Vec3, Vec3) {
    let d = dest - start;
    let dist = d.length();
    let dir = if dist > 1e-4 { d / dist } else { Vec3::X };
    let start = start + dir * start_offset;
    if let Some(t) = constant_time.filter(|t| *t > 0.0) {
        return (start, (dest - start) / t);
    }
    let rest = (dest - start).length();
    let cap = speed * 5.0;
    let start = if rest > cap && cap > 0.0 {
        dest - dir * cap
    } else {
        start
    };
    (start, dir * speed)
}

/// The rotation the client gives a flying projectile: its +X along `v`.
pub(super) fn projectile_rotation(v: Vec3) -> Quat {
    let yaw = (-v.z).atan2(v.x);
    let roll = v.y.atan2(Vec3::new(v.x, 0.0, v.z).length());
    crate::fx_eval::rot_rad_yxz([0.0, yaw, roll])
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn a_spinning_node_keeps_the_axis_it_spins_around() {
        // The node's X points along the flight, as a bolt's does.
        let start = super::super::place::projectile_rotation(Vec3::new(1.0, 0.5, -3.0));
        let mut turned = start;
        for _ in 0..30 {
            turned = spun(turned, Vec3::X * 60.0, 1.0 / 60.0);
        }
        assert!((turned * Vec3::X).distance(start * Vec3::X) < 1e-4);
        // 30 radians are four whole turns and 4.87 radians.
        let angle = (start * Vec3::Y).dot(turned * Vec3::Y);
        assert!((angle - 30.0f32.cos()).abs() < 1e-3, "{angle}");
    }

    #[test]
    fn facing_turns_plus_z_toward_the_destination() {
        for d in [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Z,
            Vec3::NEG_Z,
            Vec3::new(1.0, 1.0, 0.5),
            Vec3::new(-2.0, -1.0, 3.0),
        ] {
            let q = facing(d);
            let z = q * Vec3::Z;
            assert!((z - d.normalize()).length() < 1e-4, "{d:?} -> {z:?}");
        }
    }

    #[test]
    fn a_projectile_flies_along_its_plus_x() {
        for v in [
            Vec3::X,
            Vec3::NEG_Z,
            Vec3::new(3.0, 1.0, -2.0),
            Vec3::new(-1.0, -0.5, 0.2),
        ] {
            let x = projectile_rotation(v) * Vec3::X;
            assert!((x - v.normalize()).length() < 1e-4, "{v:?} -> {x:?}");
        }
    }

    #[test]
    fn a_long_flight_starts_five_seconds_out() {
        let (s, v) = launch(Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0), 0.0, 10.0, None);
        assert!((s.x - 50.0).abs() < 1e-4);
        assert!((v.x - 10.0).abs() < 1e-4);
        let (s, v) = launch(Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0), 2.0, 10.0, None);
        assert!((s.x - 2.0).abs() < 1e-4 && (v.x - 10.0).abs() < 1e-4);
        let (s, v) = launch(Vec3::ZERO, Vec3::new(20.0, 0.0, 0.0), 0.0, 10.0, Some(0.5));
        assert!(s.x.abs() < 1e-4 && (v.x - 40.0).abs() < 1e-4);
    }

    #[test]
    fn a_free_mover_flies_and_an_attached_one_only_turns() {
        let mut m = PlacedMover {
            node: Entity::PLACEHOLDER,
            name: "m".into(),
            dest: None,
            parent: None,
            dest_point: Vec3::new(10.0, 0.0, 0.0),
            offset: Vec3::ZERO,
            speed: 4.0,
            facing: true,
            attached: false,
            arrived: false,
        };
        let mut tf = Transform::default();
        assert!(!step_mover(&mut m, &mut tf, Vec3::ZERO, None, None, 1.0));
        assert!((tf.translation.x - 4.0).abs() < 1e-4);
        assert!(((tf.rotation * Vec3::Z) - Vec3::X).length() < 1e-4);
        m.attached = true;
        let mut tf2 = Transform::default();
        step_mover(&mut m, &mut tf2, Vec3::ZERO, None, None, 1.0);
        assert_eq!(tf2.translation, Vec3::ZERO);
        assert!(((tf2.rotation * Vec3::Z) - Vec3::X).length() < 1e-4);
    }

    pub(in crate::fx) fn test_animation_set(
        bone_names: &[&str],
    ) -> std::sync::Arc<viewer_bodies::AnimationSet> {
        use fmt_swtor::gr2::{Bone, Kind, Mat4, Model};
        use fmt_swtor::jba::{Jba, RootMotion};
        use std::sync::Arc;

        const ID: Mat4 = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let skeleton = Model {
            kind: Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: bone_names
                .iter()
                .enumerate()
                .map(|(i, &name)| Bone {
                    name: name.to_string(),
                    parent: if i == 0 { None } else { Some(0) },
                    local: ID,
                    inverse_bind: ID,
                })
                .collect(),
            attachments: vec![],
        };
        let compiled = Arc::new(viewer::model::CompiledSkeleton::new(&skeleton));
        let clip = Arc::new(Jba {
            length: 1.0,
            fps: 1.0,
            frames: 1,
            bones: Vec::new(),
            root_motion: RootMotion::default(),
        });
        let map = viewer::model::match_bones(&skeleton, &clip);
        let rest_joint_transforms = viewer::model::joint_transforms(&viewer::model::pose_world(
            &skeleton, &clip, &map, 0.0,
        ));
        let base_inverse_binds = viewer::model::inverse_bindposes(&skeleton);
        Arc::new(viewer_bodies::AnimationSet {
            folder: "test".into(),
            rig: "test".into(),
            anim_path: None,
            actions: None,
            skeleton: Arc::new(skeleton),
            compiled,
            idle: clip.clone(),
            walk: clip.clone(),
            run: clip.clone(),
            walk_back: clip.clone(),
            run_back: clip,
            idle_bone: map.clone(),
            walk_bone: map.clone(),
            run_bone: map.clone(),
            walk_back_bone: map.clone(),
            run_back_bone: map,
            rest_joint_transforms,
            base_inverse_binds,
        })
    }

    pub(in crate::fx) fn test_skinned_body(
        set: std::sync::Arc<viewer_bodies::AnimationSet>,
        joints: Vec<Entity>,
        helper_joint: Option<Entity>,
    ) -> SkinnedBody {
        SkinnedBody {
            set,
            joints,
            active_joints: Vec::new(),
            helper_joint,
            pieces: Vec::new(),
            speaks: false,
            body_type: "bfn".into(),
            spawner: None,
            weights: [1.0, 0.0, 0.0, 0.0, 0.0],
            phase: 0.0,
            aim: 0.0,
            cutscene_anim: Default::default(),
            weapon: None,
            weapon_color: None,
            melee_sound_type: None,
            melee_offhand_sound_type: None,
            ranged_sound_type: None,
            ranged_offhand_sound_type: None,
            muzzle: None,
            weapon_attachments: Vec::new(),
            ranged_weapon: None,
            weapon_homes: Vec::new(),
            stowed: true,
            stow_wait: 0.0,
            melee_pieces: Vec::new(),
            ranged_pieces: Vec::new(),
            weapon_drawn: false,
            placement: Transform::IDENTITY,
            head_pieces: Vec::new(),
            helmet_pieces: Vec::new(),
            helmet_hidden: false,
            look_at_target: None,
            look_at_yaw: 0.0,
            look_at_pitch: 0.0,
            inverse_bind: Vec::new(),
            cloth: Vec::new(),
            snap_cloth_only: false,
            cloth_skipped_secs: 0.0,
            scratch: Default::default(),
            posed_once: false,
            shadow_culled: false,
            last_reported_weapon: None,
            last_aabb: None,
        }
    }

    #[test]
    fn bone_on_resolves_retained_fx_bones_and_never_returns_helper_joint() {
        use bevy::ecs::system::SystemState;

        let mut world = World::new();
        let set_with_bip01 = test_animation_set(&[
            "Root",
            "Bip01",
            "LeftWrist",
            "Bip01 R Hand",
            "fc_jaw",
            "helper_unused",
        ]);

        let root_ent = world.spawn(GlobalTransform::IDENTITY).id();
        let bip01_ent = world.spawn(GlobalTransform::IDENTITY).id();
        let left_wrist_ent = world.spawn(GlobalTransform::IDENTITY).id();
        let right_hand_ent = world.spawn(GlobalTransform::IDENTITY).id();
        let helper_ent = world.spawn(GlobalTransform::IDENTITY).id();

        let skinned = test_skinned_body(
            set_with_bip01,
            vec![
                root_ent,
                bip01_ent,
                left_wrist_ent,
                right_hand_ent,
                helper_ent,
                helper_ent,
            ],
            Some(helper_ent),
        );
        world
            .entity_mut(root_ent)
            .insert((FxId(EntityId(1)), skinned));

        // Second body where even Bip01 is unspawned (points at helper_ent) -> falls back to object.
        let set_no_bip01 = test_animation_set(&["Root", "fc_jaw"]);
        let fallback_obj = world.spawn(GlobalTransform::IDENTITY).id();
        let helper_ent2 = world.spawn(GlobalTransform::IDENTITY).id();
        let skinned_no_bip01 = test_skinned_body(
            set_no_bip01,
            vec![fallback_obj, helper_ent2],
            Some(helper_ent2),
        );
        world
            .entity_mut(fallback_obj)
            .insert((FxId(EntityId(2)), skinned_no_bip01));

        let mut state: SystemState<Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>> =
            SystemState::new(&mut world);
        let bodies = state.get(&world).unwrap();

        assert_eq!(
            bone_on(root_ent, &["LeftWrist".into()], &bodies),
            left_wrist_ent
        );
        assert_eq!(
            bone_on(root_ent, &["Bip01 R Hand".into()], &bodies),
            right_hand_ent
        );
        assert_eq!(bone_on(root_ent, &["fc_jaw".into()], &bodies), bip01_ent);
        assert_eq!(
            bone_on(root_ent, &["helper_unused".into()], &bodies),
            bip01_ent
        );
        assert_eq!(
            bone_on(fallback_obj, &["fc_jaw".into()], &bodies),
            fallback_obj
        );
    }

    #[test]
    fn fx_saber_axis_matches_live_lightsaber_spec() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
        let Ok(bytes) = install
            .read("/resources/art/dynamic/weapon/model/saber_high01_a01_v01.gr2")
            .expect("read saber gr2")
        else {
            return;
        };
        let model = fmt_swtor::gr2::read(&bytes).expect("parse saber gr2");
        let saber = model
            .attachments
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("fx_saber"))
            .expect("fx_saber attachment");
        let clash = model
            .attachments
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("fx_clash"))
            .expect("fx_clash attachment");
        let from = Vec3::new(saber.matrix[12], saber.matrix[13], saber.matrix[14]);
        let to = Vec3::new(clash.matrix[12], clash.matrix[13], clash.matrix[14]);
        let axis = (to - from).normalize();
        let col_y = Vec3::new(saber.matrix[4], saber.matrix[5], saber.matrix[6]).normalize();
        assert!(axis.dot(col_y) > 0.999, "colY={col_y:?} vs axis={axis:?}");

        let rot = Quat::from_rotation_arc(Vec3::Y, axis);
        // `saber_blade_alpha_blended_p.prt` uses `VPivotOffset = -0.82`, and corners are
        // `center + right * (cx - pu) + up * (cy - pv)`, so `cy = +1` gives `1 - (-0.82) = +1.82` along +Y.
        let blade_tip_dir = (rot * Vec3::new(0.0, 1.82, 0.0)).normalize();
        assert!(
            blade_tip_dir.dot(axis) > 0.999,
            "blade_tip_dir={blade_tip_dir:?} must point along fx_saber->fx_clash axis={axis:?}"
        );
    }

    #[test]
    fn saber_blade_and_glow_prt_extend_upward_along_fx_saber_axis() {
        use std::sync::Arc;
        use swtor_combat_data::fx::ParticleTree;

        let axis = Vec3::new(0.0, 0.0, 1.0);
        let rot = Quat::from_rotation_arc(Vec3::Y, axis);
        let frame = super::super::particle_sim::Frame {
            pos: Vec3::ZERO,
            rot,
            scale: Vec3::ONE,
        };

        let check_prt = |prt_bytes: &[u8], label: &str| {
            let file =
                fmt_swtor::fxspec::read(prt_bytes).unwrap_or_else(|e| panic!("parse {label}: {e}"));
            let particle = fmt_swtor::fxparticle::ParticleSpec::from_properties(&file.properties);
            let mut emitter = fmt_swtor::fxparticle::ParticleSpec::default();
            emitter.particle_type = fmt_swtor::fxparticle::ParticleType::BasicEmitter;
            emitter.number_to_emit = 1;
            let tree = Arc::new(ParticleTree {
                path: label.to_string(),
                spec: emitter,
                child: Some(Arc::new(ParticleTree {
                    path: format!("{label}_child"),
                    spec: particle,
                    child: None,
                })),
            });
            let mut sim = super::super::particle_sim::EmitterSim::new(tree, 0.0, 1, 1.0, [1.0; 4]);
            let cam_pos = Vec3::new(0.0, 3.0, 5.0);
            sim.update(0.05, 0.05, frame, cam_pos, false);
            let mut ribbon = super::super::lightning::Ribbon::default();
            sim.draw(0.05, 0.05, frame, cam_pos, Quat::IDENTITY, &mut ribbon);
            assert!(
                !ribbon.positions.is_empty() && ribbon.positions.len().is_multiple_of(4),
                "{label}: expected quads, got {} verts",
                ribbon.positions.len()
            );
            let projections: Vec<f32> = ribbon
                .positions
                .iter()
                .map(|p| Vec3::from(*p).dot(axis))
                .collect();
            let min_proj = projections.iter().copied().fold(f32::INFINITY, f32::min);
            let max_proj = projections
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            assert!(
                max_proj > 0.5 && min_proj.abs() < max_proj * 0.25,
                "{label} must extend along +axis: min={min_proj}, max={max_proj}"
            );
        };

        if let Some(root) = tor_vfs::Install::find() {
            let install = tor_vfs::Install::open(&root).expect("open live SWTOR install");
            if let Some(Ok(bytes)) =
                install.read("/resources/art/fx/particles/saber_blade_alpha_blended_p.prt")
            {
                check_prt(&bytes, "saber_blade_alpha_blended_p.prt");
            }
            if let Some(Ok(bytes)) =
                install.read("/resources/art/fx/particles/dynamic_saber_glow_01_p.prt")
            {
                check_prt(&bytes, "dynamic_saber_glow_01_p.prt");
            }
        }
    }

    #[test]
    fn bone_on_resolves_weapon_attachments_case_insensitively() {
        use bevy::ecs::system::SystemState;

        let mut world = World::new();
        let set = test_animation_set(&["Root", "Bip01", "RightWeapon"]);
        let root_ent = world.spawn(GlobalTransform::IDENTITY).id();
        let bip01_ent = world.spawn(GlobalTransform::IDENTITY).id();
        let rw_ent = world.spawn(GlobalTransform::IDENTITY).id();
        let muzzle_off = world.spawn(GlobalTransform::IDENTITY).id();
        let mut skinned = test_skinned_body(set, vec![root_ent, bip01_ent, rw_ent], None);
        skinned
            .weapon_attachments
            .push(("fx_muzzle_offhand".into(), muzzle_off));
        world
            .entity_mut(root_ent)
            .insert((FxId(EntityId(7)), skinned));

        let mut state: SystemState<Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>> =
            SystemState::new(&mut world);
        let bodies = state.get(&world).unwrap();
        assert_eq!(
            bone_on(root_ent, &["FX_MUZZLE_OFFHAND".into()], &bodies),
            muzzle_off
        );
    }

    #[test]
    fn step_mover_attached_converts_world_rotation_to_parent_local() {
        let mut m = PlacedMover {
            node: Entity::PLACEHOLDER,
            name: "m".into(),
            dest: None,
            parent: Some(Entity::PLACEHOLDER),
            dest_point: Vec3::new(0.0, 0.0, -10.0),
            offset: Vec3::ZERO,
            speed: 4.0,
            facing: true,
            attached: true,
            arrived: false,
        };
        let parent_rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let mut tf = Transform::default();
        step_mover(&mut m, &mut tf, Vec3::ZERO, Some(parent_rot), None, 0.1);
        let world_z = (parent_rot * tf.rotation) * Vec3::Z;
        assert!(
            (world_z - Vec3::NEG_Z).length() < 1e-4,
            "world Z={world_z:?}"
        );
    }

    /// An effect on the actor 42 with nothing in it.
    fn bare_effect() -> FxInstance {
        use std::collections::{HashMap, HashSet};

        let spec = std::sync::Arc::new(swtor_combat_data::fx::ResolvedFx {
            name: "test".into(),
            ..Default::default()
        });
        FxInstance {
            spec,
            owner_caster: EntityId(42),
            caster: EntityId(42),
            target: Some(EntityId(42)),
            extra_targets: Vec::new(),
            ability: play::AbilityId(0),
            appearance: None,
            saw_arrival: false,
            anchor_override: None,
            ground_pos: None,
            age: 0.0,
            master_next_fire: f32::NAN,
            tick_count: 0,
            oneshot_fired: false,
            sounds_started: HashSet::new(),
            start_delay: 0.0,
            started: true,
            implicit_applied: true,
            lost_target_fired: false,
            max_age: f32::INFINITY,
            effect_scale: Vec3::ONE,
            target_bone_override: None,
            target_entity: None,
            weapon_points: None,
            nodes: HashMap::new(),
            caster_bone_override: None,
            carrier: None,
            carrier_flight: None,
            launch: None,
            spawn_world: HashMap::new(),
            node_emitters: HashMap::new(),
            node_materials: HashMap::new(),
            fired: HashSet::new(),
            group_names: Vec::new(),
            events: Vec::new(),
            group_timeouts: Vec::new(),
            group_fire: Vec::new(),
            groups_stopped: HashSet::new(),
            master_stop_fired: false,
            master_stopped: false,
            master_destroy_at: None,
            master_timed_out: false,
            remove_once_started: false,
            pending: Vec::new(),
            movers: Vec::new(),
            spins: Vec::new(),
            transformers: Vec::new(),
            arcs: Vec::new(),
            faders: Vec::new(),
            owned: Vec::new(),
            fx_model_nodes: Vec::new(),
            fx_model_projectors: Vec::new(),
            overrides: super::graph::FxInstanceOverrides::default(),
        }
    }

    /// A room places a force field in a doorway and turns it by 90 degrees. The
    /// part that hangs from the effect's marker and the part that hangs from
    /// nothing have to lie in the same plane.
    #[test]
    fn a_loose_part_of_an_effect_in_a_room_turns_with_it() {
        use bevy::ecs::system::SystemState;
        use swtor_combat_data::fx::{NodeRef, Placement};

        let put = |place: &Placement, room: Transform, in_room: bool| {
            let mut world = World::new();
            world.spawn((room, GlobalTransform::from(room), FxId(EntityId(42))));
            let mut inst = bare_effect();
            inst.overrides.takes_caster_scale = in_room;
            let mut state: SystemState<(
                Commands,
                Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
                Query<&GlobalTransform>,
            )> = SystemState::new(&mut world);
            let (mut commands, bodies, places) = state.get_mut(&mut world).unwrap();
            let placed = spawn_placed(&mut commands, &mut inst, "", place, (), &bodies, &places);
            placed.world.compute_transform()
        };
        // A part that is turned within a room's uneven scale would be skewed,
        // which the loose part is not. So one case has a turn and the other
        // one has an uneven scale.
        for (scale, own_turn) in [(Vec3::splat(2.0), 10.0), (Vec3::new(2.0, 1.5, 1.0), 0.0)] {
            let room = Transform::from_xyz(145.0, -1.0, 185.0)
                .with_rotation(Quat::from_rotation_y(-90.0_f32.to_radians()))
                .with_scale(scale);
            let hanging = Placement {
                attach: NodeRef::Caster,
                attach_position: [3.0, 2.0, 1.0],
                attach_rotation: [0.0, own_turn, 0.0],
                ..Default::default()
            };
            let loose = Placement {
                start: NodeRef::Caster,
                start_offset: [3.0, 2.0, 1.0],
                rotation: [0.0, own_turn, 0.0],
                ..Default::default()
            };
            let (a, b) = (put(&hanging, room, true), put(&loose, room, true));
            assert!(a.translation.distance(b.translation) < 1e-3, "{a:?} {b:?}");
            assert!(a.rotation.angle_between(b.rotation) < 1e-3, "{a:?} {b:?}");
            assert!(a.scale.distance(b.scale) < 1e-3, "{a:?} {b:?}");
            // A loose part of an effect on a person still stays as it is.
            let c = put(&loose, room, false);
            let want = Vec3::new(148.0, 1.0, 186.0);
            assert!(c.translation.distance(want) < 1e-3, "{c:?}");
            let turn = Quat::from_rotation_y(own_turn.to_radians());
            assert!(c.rotation.angle_between(turn) < 1e-3, "{c:?}");
        }
    }

    #[test]
    fn spawn_placed_on_bip01_undoes_skinning_half_turn() {
        use bevy::ecs::system::SystemState;
        use swtor_combat_data::fx::{NodeRef, Placement};

        let mut world = World::new();
        let set = test_animation_set(&["Root", "Bip01"]);
        let actor_yaw = 111.0_f32.to_radians();
        let actor_rot = Quat::from_rotation_y(actor_yaw);
        let root_ent = world
            .spawn((
                Transform::from_rotation(actor_rot),
                GlobalTransform::from_rotation(actor_rot),
            ))
            .id();
        let bip01_rot = actor_rot * Quat::from_rotation_y(std::f32::consts::PI);
        let bip01_ent = world
            .spawn((
                Transform::from_rotation(bip01_rot),
                GlobalTransform::from_rotation(bip01_rot),
            ))
            .id();

        let skinned = test_skinned_body(set, vec![root_ent, bip01_ent], None);
        world
            .entity_mut(root_ent)
            .insert((FxId(EntityId(42)), skinned));

        let mut inst = bare_effect();
        let place = Placement {
            attach: NodeRef::Caster,
            attach_bones: Vec::new(),
            attach_position: [0.0, 0.0, 1.0],
            attach_rotation: [0.0, -18.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            ..Default::default()
        };

        let mut state: SystemState<(
            Commands,
            Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
            Query<&GlobalTransform>,
        )> = SystemState::new(&mut world);
        let (mut commands, bodies, places) = state.get_mut(&mut world).unwrap();
        let placed = spawn_placed(
            &mut commands,
            &mut inst,
            "dum_Master",
            &place,
            (),
            &bodies,
            &places,
        );
        state.apply(&mut world);

        let expected_rot = Quat::from_rotation_y((111.0_f32 - 18.0).to_radians());
        let world_tf = placed.world.compute_transform();
        assert!(
            world_tf.rotation.abs_diff_eq(expected_rot, 1e-4)
                || world_tf.rotation.abs_diff_eq(-expected_rot, 1e-4),
            "expected {expected_rot:?}, got {:?}",
            world_tf.rotation
        );
        let expected_offset = actor_rot * Vec3::Z;
        assert!(
            (world_tf.translation - expected_offset).length() < 1e-4,
            "expected offset {expected_offset:?}, got {:?}",
            world_tf.translation
        );
    }

    #[test]
    fn each_command_and_result_takes_its_own_course() {
        use ProjectileTrajectory as T;
        let of = |t, result| course(t, result, false, false, false);
        assert_eq!(of(T::Default, EffResult::OK), Course::Homing);
        assert_eq!(of(T::Default, EffResult::DODGE), Course::Homing);
        assert_eq!(of(T::Default, EffResult::PARRY), Course::Homing);
        assert_eq!(of(T::Default, EffResult::MISS), Course::Scatter);
        assert_eq!(of(T::Default, IN_COVER), Course::Scatter);
        assert_eq!(of(T::Miss, EffResult::OK), Course::Scatter);
        assert_eq!(of(T::Straight, EffResult::MISS), Course::Straight);
        assert_eq!(of(T::Ground, EffResult::MISS), Course::Ground);
        assert_eq!(of(T::Default, EffResult::DEFLECT), Course::Homing);
        let default =
            |result, ground, shooter, own| course(T::Default, result, ground, shooter, own);
        assert_eq!(
            default(EffResult::DEFLECT, false, true, false),
            Course::Scatter
        );
        assert_eq!(default(EffResult::MISS, true, false, false), Course::Ground);
        assert_eq!(default(EffResult::OK, false, false, true), Course::Straight);
    }

    #[test]
    fn a_scattered_shot_passes_beside_its_target() {
        let from = Vec3::new(2.0, 1.4, 0.0);
        for (distance, spread) in [(4.0, 0.2), (30.0, 0.998), (60.0, 0.998)] {
            let aim = from + Vec3::X * distance;
            for _ in 0..200 {
                let (at, surface) = scatter(from, aim, Vec3::Z, random, |_, _| None);
                assert!(!surface);
                let off = at - from;
                assert!((off.x - distance * 1.3).abs() < 1e-2, "{off}");
                assert!((off.z.abs() - 0.7 * 1.3).abs() < 1e-2, "{off}");
                assert!(off.y.abs() <= spread * 1.3 + 1e-3, "{off}");
            }
        }
    }

    #[test]
    fn a_scattered_shot_ends_at_a_wall_behind_the_target() {
        let wall = |from: Vec3, to: Vec3| {
            (to.x > 12.0).then(|| from.lerp(to, (12.0 - from.x) / (to.x - from.x)))
        };
        let (at, surface) = scatter(Vec3::ZERO, Vec3::X * 10.0, Vec3::Z, random, wall);
        assert!(surface);
        assert!((at.x - 12.0).abs() < 1e-3);
        // A surface right beside the shooter is tried five times.
        let mut tries = 0;
        let (at, surface) = scatter(Vec3::ZERO, Vec3::X * 10.0, Vec3::Z, random, |_, _| {
            tries += 1;
            Some(Vec3::X)
        });
        assert_eq!((at, surface, tries), (Vec3::X, true, 5));
        // A target inside the muzzle gives no direction, so the shot goes on.
        let (at, _) = scatter(Vec3::ZERO, Vec3::X * 0.5, Vec3::Z, random, |_, _| None);
        assert!(at.z > 60.0, "{at}");
    }

    #[test]
    fn a_shot_never_flies_to_the_feet() {
        use bevy::ecs::system::SystemState;

        let mut world = World::new();
        let place = |world: &mut World, y: f32| {
            let at = Transform::from_xyz(3.0, y, 0.0);
            world.spawn(GlobalTransform::from(at)).id()
        };
        let mut body = |id: u32, names: &[&str]| {
            let joints: Vec<Entity> = (0..names.len())
                .map(|i| place(&mut world, i as f32 * 0.5))
                .collect();
            let object = place(&mut world, 0.0);
            let skinned = test_skinned_body(test_animation_set(names), joints.clone(), None);
            world
                .entity_mut(object)
                .insert((FxId(EntityId(id)), skinned));
            (object, joints)
        };
        let (soldier, joints) = body(1, &["Root", "Bip01", "chest2", "vfx_head"]);
        let (beast, _) = body(2, &["Root", "Bip01", "tail"]);
        #[allow(clippy::type_complexity)]
        let mut state: SystemState<(
            Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
            Query<&GlobalTransform>,
        )> = SystemState::new(&mut world);
        let (bodies, places) = state.get(&world).unwrap();
        let aim = |object, bone: &str| aim_on(object, &[bone.into()], &bodies, &places);
        assert_eq!(aim(soldier, "vfx_head"), AimPoint::on(joints[3]));
        assert_eq!(aim(soldier, "fx_clash"), AimPoint::on(joints[2]));
        let middle = aim(beast, "vfx_head").place(&places).unwrap();
        assert!(middle.distance(Vec3::new(3.0, 0.5, 0.0)) < 1e-4, "{middle}");
    }

    /// Launches a shot from the origin at body 2, which stands 10 m away, and
    /// gives its destination and what the oracle knows of it.
    fn launched(
        course: Course,
        result: EffResult,
        crosshair: bool,
        sight: Option<Sight>,
    ) -> (Vec3, crate::projectile_oracle::TrackedProjectile) {
        use bevy::ecs::system::SystemState;

        let mut world = World::new();
        for (id, x) in [(1, 0.0), (2, 10.0), (3, 30.0)] {
            let at = GlobalTransform::from(Transform::from_xyz(x, 0.0, 0.0));
            world.spawn((at, FxId(EntityId(id))));
        }
        let mut state: SystemState<Commands> = SystemState::new(&mut world);
        super::super::graph::spawn_fx_instance(
            &mut state.get_mut(&mut world).unwrap(),
            std::sync::Arc::default(),
            EntityId(1),
            Some(EntityId(2)),
            play::AbilityId(7),
            Vec3::ZERO,
            f32::INFINITY,
        );
        state.apply(&mut world);
        let order = LaunchOrder {
            name: "bolt".into(),
            caster_bones: Vec::new(),
            target_bones: Vec::new(),
            crosshair,
            speed: 40.0,
            constant_time: None,
            server_time: None,
            start_offset: 0.0,
            near_secs: 0.05,
            course,
            in_cover: false,
            shot: Shot {
                result: Some(result),
                ..Shot::default()
            },
            free: None,
        };
        let mut oracle = ProjectileOracle::default();
        #[allow(clippy::type_complexity)]
        let mut state: SystemState<(
            Commands,
            Query<&mut FxInstance>,
            Query<(Entity, &FxId, Option<&SkinnedBody>, &GlobalTransform)>,
            Query<&GlobalTransform>,
        )> = SystemState::new(&mut world);
        let (mut commands, mut instances, bodies, places) = state.get_mut(&mut world).unwrap();
        let mut inst = instances.single_mut().unwrap();
        assert!(launch_carrier(
            &mut commands,
            &mut inst,
            order,
            &bodies,
            &places,
            &mut oracle,
            sight,
            |_, _| None,
        ));
        let flight = oracle.in_flight().next().unwrap().clone();
        (flight.target_pos, flight)
    }

    fn sight_at(on: Option<u32>, at: Vec3) -> Option<Sight> {
        Some(Sight {
            on: on.map(EntityId),
            spot: None,
            at,
            way: Vec3::ZERO,
            surface: on.is_none(),
        })
    }

    #[test]
    fn a_shot_goes_to_the_place_under_the_crosshair() {
        let at = Vec3::new(20.0, 3.0, 8.0);
        let (to, flight) = launched(Course::Homing, EffResult::OK, true, sight_at(None, at));
        assert_eq!(to, at);
        assert_eq!(
            flight.path,
            FlightPath::Fixed {
                end: FlightEnd::Wall
            }
        );
        // The fight's target stays, and its blow comes after 10 m.
        assert_eq!(flight.target, Some(EntityId(2)));
        assert_eq!(flight.shot.seen.unwrap().reaches, Some(10.0));

        // Another body is drawn as the one the shot reaches.
        let (to, flight) = launched(Course::Homing, EffResult::OK, true, sight_at(Some(3), at));
        assert_eq!(to, at);
        assert_eq!(flight.target, Some(EntityId(2)));
        assert_eq!(flight.shot.elsewhere().unwrap().on, Some(EntityId(3)));

        // On the target itself nothing is brought early.
        let on = Vec3::new(10.0, 1.5, 0.2);
        let (to, flight) = launched(Course::Homing, EffResult::OK, true, sight_at(Some(2), on));
        assert_eq!(to, on);
        assert!(flight.shot.elsewhere().is_none());
    }

    #[test]
    fn a_shot_that_does_not_follow_the_crosshair_flies_to_its_target() {
        let at = Vec3::new(20.0, 3.0, 8.0);
        for (crosshair, sight) in [(false, sight_at(None, at)), (true, None)] {
            let (to, flight) = launched(Course::Homing, EffResult::OK, crosshair, sight);
            assert_eq!(to, Vec3::X * 10.0);
            assert_eq!(flight.shot.seen, None);
            assert_eq!(flight.path, FlightPath::Homing { stops: None });
        }
    }

    #[test]
    fn a_miss_scatters_around_the_crosshair() {
        let at = Vec3::new(0.0, 0.0, 20.0);
        for sight in [sight_at(None, at), sight_at(Some(3), at)] {
            let (to, flight) = launched(Course::Scatter, EffResult::MISS, true, sight);
            assert!((to.z - 26.0).abs() < 1e-2, "{to}");
            assert!((to.x.abs() - 0.7 * 1.3).abs() < 1e-2, "{to}");
            let seen = flight.shot.seen.unwrap();
            assert_eq!((seen.on, seen.scattered), (None, true));
        }
        // A dodged shot does not strike the body under the crosshair either.
        let (to, flight) = launched(
            Course::Homing,
            EffResult::DODGE,
            true,
            sight_at(Some(3), at),
        );
        assert!((to.x.abs() - 0.7 * 1.3).abs() < 1e-2, "{to}");
        assert_eq!(flight.shot.seen.unwrap().on, None);
    }
}
