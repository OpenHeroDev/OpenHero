//! Puts the effect of a hit where the blade or the bolt touched the body.
//!
//! SWTOR plays nearly every impact at one point in the target's chest
//! (`vfx_aim01`), wherever the weapon struck. OpenHero differs on purpose: the
//! effect plays on the skin that the weapon touched, turned the way the skin faces
//! there, and it follows the body.
//!
//! - A script decides what plays when a hit lands. [`super::script`] marks such an
//!   effect with [`OnSkin`], which says what touched the body.
//! - [`place_on_skin`] runs when the bodies stand as they are drawn in the frame,
//!   and right before the effects start their parts. It looks for the contact and
//!   gives the effect a point there, held by the joint under that skin.
//! - A melee attack lands from about 4 m, where the drawn blade misses the body.
//!   The blade is then slid onto the target, as it is for the lightsaber cuts
//!   ([`crate::body_marks`]).
//! - An effect without a contact plays at the bone that its file names. So does
//!   every effect that is no blow on the trunk: one on the ground, on the head or
//!   on a limb, one that lasts, one of a parry or a block, and one that paints the
//!   whole body.

use bevy::camera::primitives::Aabb;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use fmt_swtor::gom::epp::{ActorRole, PlayFx, Who};
use play::EntityId;
use swtor_combat_data::appearance_script::EffResult;
use swtor_combat_data::fx::{NodeRef, Placement, ResolvedFx};
use viewer_bodies::SkinnedBody;
use viewer_bodies::driven::WeaponFxAnchor;

use super::graph::{FxId, FxInstance};
use super::particles::FxNode;
use super::{free_shot, place, sparks};
use crate::body_marks::{Bodies, BodyMarks, CHEST, REACH};
use crate::bolt_hits::LINE;
use crate::saber_marks::BLADE_LENGTH;
use crate::skin_points::{self, Point, SkinPoints};

/// How far off the skin the effect plays, in metres, so that its sprites are not
/// cut in half by the body.
const OFF_SKIN: f32 = 0.03;
/// Where on a blade it is taken to strike, as a share of its length.
const STRIKES: f32 = 0.6;
/// The least height of a strike over the feet, as a share of the body's height.
const LOWEST: f32 = 0.1;
/// How far outside a body the search for its near side starts, in metres. The
/// largest droids are about 10 m across.
const OUTSIDE: f32 = 12.0;
/// How far a hand without a weapon reaches ahead, in metres.
const FIST: f32 = 0.3;

/// What touched the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Touch {
    /// The melee weapon or the fist of this fighter. `left` says which hand, when
    /// the clip says it.
    Blade { by: EntityId, left: Option<bool> },
    /// A shot from this fighter's gun that no projectile was seen of.
    Shot { by: EntityId },
    /// A projectile that flew along this line.
    Line { from: Vec3, to: Vec3 },
}

/// The hand of a weapon's note in a clip: whether it is the left one.
pub(super) fn hand_of_note(note: u32) -> Option<bool> {
    use fmt_swtor::aam::{LEFT_WEAPON_HIT, RIGHT_WEAPON_HIT};
    match note {
        RIGHT_WEAPON_HIT => Some(false),
        LEFT_WEAPON_HIT => Some(true),
        _ => None,
    }
}

/// An impact that waits for its place on the body `on`.
#[derive(Component, Clone, Debug)]
pub struct OnSkin {
    pub(super) on: EntityId,
    pub(super) touch: Touch,
    /// The bones that the effect is meant for. Its parts keep the turn of the
    /// first one that the body has.
    pub(super) bones: Vec<String>,
}

impl FxInstance {
    /// The point on a body where this impact plays, or `None` for an effect that
    /// plays at its bone.
    pub fn struck_point(&self) -> Option<Entity> {
        self.carrier.filter(|_| self.carrier_flight.is_none())
    }
}

/// Whether a bone is in the trunk of a body, where SWTOR plays its impacts. An
/// empty name stands for `Bip01`. `fx_clash` is a point on the target's weapon
/// that some impacts try before the chest.
fn in_trunk(bone: &str) -> bool {
    [
        "",
        "vfx_aim01",
        "vfx_chest",
        "chest",
        "chest1",
        "chest2",
        "bip01",
        "bip_01",
        "fx_clash",
    ]
    .iter()
    .any(|b| b.eq_ignore_ascii_case(bone.trim()))
}

/// The bones that an impact on the target's trunk is meant for. `None` when the
/// effect belongs elsewhere: on the attacker, on the ground, on the head or on a
/// limb. `from_target` says that the target is the effect's own caster. `named` are
/// the script's own bones for the caster and the target of the effect. They win over
/// those of the parts.
fn trunk_bones(
    fx: &ResolvedFx,
    from_target: bool,
    named: (Option<&str>, Option<&str>),
) -> Option<Vec<String>> {
    // A projector that paints a whole body has to hang from that body.
    let paints = fx.projectors.iter().any(|p| {
        let whole = p.projection_shape.eq_ignore_ascii_case("UVSPACE")
            || p.project_on_characters && !p.project_on_objects && !p.project_on_heightmaps;
        whole && matches!(p.place.attach, NodeRef::Caster | NodeRef::Target)
    });
    if paints || !fx.lightning.is_empty() {
        return None;
    }
    let places = (fx.dummies.iter().map(|n| &n.place))
        .chain(fx.emitters.iter().map(|n| &n.place))
        .chain(fx.models.iter().map(|n| &n.place))
        .chain(fx.projectors.iter().map(|n| &n.place))
        .chain(fx.lights.iter().map(|n| &n.place))
        .chain(fx.sounds.iter().map(|n| &n.place));
    let list = |bones: Option<&str>| {
        bones
            .map(swtor_combat_data::fx::bone_list)
            .filter(|bones| !bones.is_empty())
    };
    let (for_caster, for_target) = (list(named.0), list(named.1));
    let mut found: Option<Vec<String>> = None;
    for place in places {
        if place.mover.is_some() {
            return None;
        }
        let Some((who, own)) = seat(place) else {
            continue;
        };
        if *who == NodeRef::Caster && !from_target {
            return None;
        }
        let named = if *who == NodeRef::Caster {
            &for_caster
        } else {
            &for_target
        };
        let bones = named.as_deref().unwrap_or(own);
        let first = bones.first().map_or("", String::as_str);
        if !in_trunk(first) {
            return None;
        }
        // A part that names a bone says more than one that does not.
        if found.as_ref().is_none_or(Vec::is_empty) {
            found = Some(bones.to_vec());
        }
    }
    found
}

/// The body that a part sits on or starts at, and its bones. A part that is
/// attached does not use its start.
fn seat(place: &Placement) -> Option<(&NodeRef, &[String])> {
    let (who, bones) = if place.attach == NodeRef::None {
        (&place.start, &place.start_bones)
    } else {
        (&place.attach, &place.attach_bones)
    };
    matches!(who, NodeRef::Caster | NodeRef::Target).then_some((who, bones.as_slice()))
}

/// Whether the effect that `cmd` starts is a blow on the trunk of the target, and
/// which bones it is meant for. `result` is that of the hit, and `named` are the
/// bones that the script gives for the effect's caster and target.
pub(super) fn blow_on_trunk(
    cmd: &PlayFx,
    fx: &ResolvedFx,
    result: EffResult,
    named: (Option<&str>, Option<&str>),
) -> Option<Vec<String>> {
    // A blow that the target turned away shows at the target's weapon.
    let weapon = |role: Option<ActorRole>| {
        free_shot::on_target(role)
            && !matches!(role, Some(ActorRole::Target | ActorRole::PreviousTarget))
    };
    if cmd.is_projectile()
        || cmd.is_looping
        || fx.is_looping
        || !crate::bolt_hits::hits(result)
        || weapon(cmd.fx_caster_role)
        || weapon(cmd.fx_target_role)
    {
        return None;
    }
    let from = free_shot::on_target(cmd.fx_caster_role) || cmd.fx_caster == Some(Who::Target);
    let to = free_shot::on_target(cmd.fx_target_role) || cmd.fx_target == Some(Who::Target);
    (from || to).then(|| trunk_bones(fx, from, named)).flatten()
}

/// A place on a body that a weapon touched.
#[derive(Clone, Copy, Debug)]
struct Contact {
    at: Vec3,
    /// The way the skin faces.
    normal: Vec3,
    /// The way the weapon came from the attacker.
    way: Vec3,
    joint: Entity,
}

/// A body as the search needs it.
struct Stands<'a> {
    skins: &'a [std::sync::Arc<skin_points::Points>],
    joints: &'a [Mat4],
    feet: Vec3,
    height: f32,
}

impl Stands<'_> {
    /// Whether the skin at `point` does not face away from someone at `by`.
    fn faces(&self, point: &Point, by: Vec3) -> bool {
        let way = (self.feet - by).with_y(0.0).normalize_or_zero();
        let normal = self.joints[point.joint].transform_vector3(point.normal);
        normal.normalize_or_zero().dot(way) < 0.3
    }

    /// The skin that `blade` strikes, whose attacker stands at `by`.
    ///
    /// 1. It is the skin that the blade passes through.
    /// 2. A blade that misses is slid onto the target and lowered to its chest. It
    ///    counts where it meets a side that the attacker can reach.
    /// 3. A large body can hold the slid blade whole, and a small one can lie
    ///    beside it. The strike then goes level from the blade's side to the middle
    ///    of the body, at the blade's height.
    fn struck(&self, (hilt, tip): (Vec3, Vec3), by: Vec3) -> Option<(u8, Point)> {
        let blade = |slide: Vec3| {
            let blade = (hilt + slide, tip + slide);
            skin_points::on_blade(self.skins, self.joints, blade)
        };
        if let Some(point) = blade(Vec3::ZERO) {
            return Some((0, point));
        }
        let middle = hilt.lerp(tip, STRIKES);
        let top = self.feet.y + self.height * CHEST;
        let level = (self.feet - middle).with_y(0.0);
        if level.length() <= REACH
            && let Some(point) = blade(level.with_y((top - middle.y).min(0.0)))
            && self.faces(&point, by)
        {
            return Some((1, point));
        }
        let way = [level, (self.feet - by).with_y(0.0)]
            .into_iter()
            .find(|way| way.length() > 0.05)?
            .normalize();
        let least = self.feet.y + self.height * LOWEST;
        let to = self.feet.with_y(middle.y.clamp(least, top.max(least)));
        let line = (to - way * OUTSIDE, to);
        skin_points::on_line(self.skins, self.joints, line).map(|point| (2, point))
    }
}

/// What the fighters hold.
#[derive(SystemParam)]
pub struct Held<'w, 's> {
    bodies: Query<'w, 's, (Entity, &'static FxId, &'static SkinnedBody)>,
    pieces: Query<
        'w,
        's,
        (
            &'static ChildOf,
            &'static GlobalTransform,
            &'static Visibility,
            Option<&'static WeaponFxAnchor>,
            Option<&'static Aabb>,
        ),
    >,
}

impl Held<'_, '_> {
    pub(super) fn body(&self, id: EntityId) -> Option<(Entity, &SkinnedBody)> {
        self.bodies
            .iter()
            .find(|(_, own, _)| own.0 == id)
            .map(|(entity, _, body)| (entity, body))
    }

    /// The blades in the hand `left`, or in both hands when it is not known or
    /// empty. Each goes from the hand to its tip. A lit lightsaber is its light,
    /// and any other weapon is the long side of its model.
    pub(super) fn blades(&self, body: &SkinnedBody, left: Option<bool>) -> Vec<(Vec3, Vec3)> {
        let hand = |left: bool| {
            let bones = &body.set.compiled;
            let bone = if left {
                bones.left_weapon
            } else {
                bones.right_weapon
            };
            bone.and_then(|i| body.joint(i))
        };
        let wanted = left.and_then(hand);
        // Of each blade: whether it is in the wanted hand, whether it is light, and
        // its two ends.
        let blades: Vec<(bool, bool, (Vec3, Vec3))> = body
            .melee_pieces
            .iter()
            .filter_map(|piece| {
                let (holder, stands, seen, anchor, bounds) = self.pieces.get(*piece).ok()?;
                if *seen == Visibility::Hidden {
                    return None;
                }
                let light = anchor.is_some_and(|a| a.saber && a.lit && !a.hidden);
                let (hilt, tip) = if light {
                    (Vec3::ZERO, Vec3::Y * BLADE_LENGTH)
                } else {
                    long_side(bounds?)
                };
                let ends = (stands.transform_point(hilt), stands.transform_point(tip));
                let held = wanted == Some(holder.parent());
                (ends.0.is_finite() && ends.1.is_finite()).then_some((held, light, ends))
            })
            .collect();
        let held = blades.iter().any(|b| b.0);
        let light = blades.iter().any(|b| b.0 == held && b.1);
        blades
            .into_iter()
            .filter(|b| b.0 == held && b.1 == light)
            .map(|b| b.2)
            .collect()
    }

    /// The empty hands that can strike, each reaching ahead along `way`.
    fn fists(
        &self,
        body: &SkinnedBody,
        left: Option<bool>,
        way: Vec3,
        places: &Query<&GlobalTransform>,
    ) -> Vec<(Vec3, Vec3)> {
        let hand = |names: [&str; 3]| {
            let joint = names.into_iter().find_map(|name| {
                let bones = &body.set.compiled;
                bones.index_of(name).and_then(|i| body.joint(i))
            })?;
            let at = places.get(joint).ok()?.translation();
            at.is_finite().then_some((at, at + way * FIST))
        };
        let right = (left != Some(true)).then(|| hand(["RightHand", "RightWrist", "RightWeapon"]));
        let left = (left != Some(false)).then(|| hand(["LeftHand", "LeftWrist", "LeftWeapon"]));
        right.into_iter().chain(left).flatten().collect()
    }
}

/// The two ends of a model's longest side, the one nearer to its middle point
/// first. A weapon's model has its middle point in the hand.
fn long_side(bounds: &Aabb) -> (Vec3, Vec3) {
    let (middle, half) = (Vec3::from(bounds.center), Vec3::from(bounds.half_extents));
    let axis = half.max_position();
    let mut along = Vec3::ZERO;
    along[axis] = half[axis];
    let (a, b) = (middle - along, middle + along);
    if a.length_squared() <= b.length_squared() {
        (a, b)
    } else {
        (b, a)
    }
}

/// How the point of an impact is turned. `facing` is the way the body faces,
/// `normal` the way the struck skin faces, and `bone` the turn of the bone that
/// the effect was made for. What pointed ahead from the chest then points away from
/// the skin.
fn turned(facing: Vec3, normal: Vec3, bone: Quat) -> Quat {
    place::facing(normal) * place::facing(facing).inverse() * bone
}

/// The joint that an effect with these bones is meant for, and whether it is
/// `Bip01`, which stands in for bones that the body lacks.
fn meant_for(body: &SkinnedBody, bones: &[String]) -> Option<(Entity, bool)> {
    let skeleton = &body.set.compiled;
    let named = bones.iter().find_map(|bone| skeleton.index_of(bone));
    let bone = named.or(skeleton.bip01)?;
    Some((body.joint(bone)?, Some(bone) == skeleton.bip01))
}

/// Finds where the weapons touched the bodies, and moves the impacts there. An
/// impact without a contact stays at its bone.
pub fn place_on_skin(
    mut commands: Commands,
    mut impacts: Query<(Entity, &OnSkin, &mut FxInstance)>,
    held: Held,
    bodies: Bodies,
    meshes: Res<Assets<Mesh>>,
    marks: Option<Res<BodyMarks>>,
    mut skins: Local<SkinPoints>,
) {
    // One hit plays several effects, and they share one search.
    let mut known: Vec<(EntityId, Touch, Option<Contact>)> = Vec::new();
    for (ent, impact, mut inst) in &mut impacts {
        commands.entity(ent).remove::<OnSkin>();
        // A blow that was blocked with the weapon did not reach the skin.
        let blocked = matches!(impact.touch, Touch::Blade { by, .. }
            if marks.as_ref().is_some_and(|m| m.was_blocked(by, impact.on)));
        if blocked || inst.carrier.is_some() {
            continue;
        }
        let Some((entity, body)) = held.body(impact.on) else {
            continue;
        };
        let Ok(stands) = bodies.places.get(entity) else {
            continue;
        };
        let bone = meant_for(body, &impact.bones);
        let same =
            |k: &&(EntityId, Touch, Option<Contact>)| (k.0, k.1) == (impact.on, impact.touch);
        let shared = known.iter().find(same).map(|k| k.2);
        let contact = match shared {
            Some(contact) => contact,
            None => {
                let aim = bone.and_then(|(joint, _)| bodies.places.get(joint).ok());
                let aim = aim.unwrap_or(stands).translation();
                let found = find(
                    impact.touch,
                    (body, stands),
                    aim,
                    &held,
                    &bodies,
                    &meshes,
                    &mut skins,
                );
                known.push((impact.on, impact.touch, found));
                found
            }
        };
        let Some(contact) = contact else {
            continue;
        };
        let Ok(joint) = bodies.places.get(contact.joint) else {
            continue;
        };
        let (scale, rotation, _) = stands.to_scale_rotation_translation();
        let own = bone.and_then(|(joint, hips)| {
            let own = bodies.places.get(joint).ok()?.rotation();
            // `Bip01` faces backwards (see [`place::is_bip01_joint`]).
            let back = Quat::from_rotation_y(std::f32::consts::PI);
            Some(if hips { own * back } else { own })
        });
        let at = GlobalTransform::from(Transform {
            translation: contact.at + contact.normal * OFF_SKIN,
            rotation: turned(rotation * Vec3::Z, contact.normal, own.unwrap_or(rotation)),
            scale,
        });
        // The joints are in their places already, and the effect reads this one
        // before the next frame, so its place in the world is given here.
        let point = commands
            .spawn((
                at.reparented_to(joint),
                at,
                Visibility::Visible,
                FxNode,
                ChildOf(contact.joint),
            ))
            .id();
        inst.owned.push(point);
        inst.carrier = Some(point);
        // The sparks of a shot are turned already (see [`super::script`]).
        if matches!(impact.touch, Touch::Blade { .. }) && inst.spec.has_sparks() {
            let fx = std::sync::Arc::make_mut(&mut inst.spec);
            sparks::scatter(fx, contact.normal, contact.way);
        }
    }
}

/// Where `touch` meets `body`. `aim` is the place of the bone that the impact is
/// meant for.
fn find(
    touch: Touch,
    (body, stands): (&SkinnedBody, &GlobalTransform),
    aim: Vec3,
    held: &Held,
    bodies: &Bodies,
    meshes: &Assets<Mesh>,
    skins: &mut SkinPoints,
) -> Option<Contact> {
    let (shown, skin) = bodies.skin(body)?;
    let joints = bodies.joints(skin)?;
    let skins = skins.of(&shown, meshes);
    let feet = stands.translation();
    let (way, point) = match touch {
        Touch::Line { from, to } => {
            let point = skin_points::on_line(&skins, &joints, (from, to))?;
            ((to - from).try_normalize()?, point)
        }
        Touch::Shot { by } => {
            let (shooter, by) = held.body(by)?;
            let muzzle = by.muzzle.and_then(|m| bodies.places.get(m).ok());
            let muzzle = muzzle.or_else(|| bodies.places.get(shooter).ok())?;
            let way = (aim - muzzle.translation()).try_normalize()?;
            let point = skin_points::on_line(&skins, &joints, (aim - way * LINE, aim))?;
            (way, point)
        }
        Touch::Blade { by, left } => {
            let (attacker, by) = held.body(by)?;
            let from = bodies.places.get(attacker).ok()?.translation();
            let way = (feet - from).with_y(0.0).normalize_or_zero();
            let height = body
                .active_joints
                .iter()
                .filter_map(|(_, joint)| bodies.places.get(*joint).ok())
                .map(|place| place.translation().y - feet.y)
                .fold(0.0, f32::max);
            let body = Stands {
                skins: &skins,
                joints: &joints,
                feet,
                height,
            };
            let mut blades = held.blades(by, left);
            if blades.is_empty() {
                blades = held.fists(by, left, way, &bodies.places);
            }
            let struck = blades
                .into_iter()
                .filter_map(|blade| body.struck(blade, from));
            (way, struck.min_by_key(|(how, _)| *how)?.1)
        }
    };
    let held = joints.get(point.joint)?;
    let at = held.transform_point3(point.at);
    let normal = held.transform_vector3(point.normal).try_normalize()?;
    at.is_finite().then_some(Contact {
        at,
        normal,
        way,
        joint: *skin.joints.get(point.joint)?,
    })
}

#[cfg(test)]
mod tests {
    use super::super::projector_follow::tests::projector;
    use super::free_shot::tests::{effect, on_the_body};
    use super::*;
    use crate::body_marks::tests::post;
    use fmt_swtor::aam::LEFT_WEAPON_HIT;
    use std::sync::Arc;

    fn at_target(bones: &str) -> ResolvedFx {
        let mut fx = on_the_body();
        let place = &mut fx.dummies[0].place;
        place.attach_bones = swtor_combat_data::fx::bone_list(bones);
        // Many of SWTOR's impacts have this start, which they do not use.
        place.start = NodeRef::Caster;
        fx
    }

    fn hit() -> PlayFx {
        effect(ActorRole::Caster, ActorRole::Target, 1)
    }

    #[test]
    fn only_a_blow_on_the_trunk_moves_to_the_contact() {
        let none = (None, None);
        let ok = EffResult::OK;
        for bones in ["", "vfx_aim01", "Bip01", "fx_clash,vfx_mote,vfx_aim01"] {
            let found = blow_on_trunk(&hit(), &at_target(bones), ok, none);
            assert_eq!(found, Some(swtor_combat_data::fx::bone_list(bones)));
        }
        for bones in ["head", "root", "LeftFoot"] {
            assert_eq!(blow_on_trunk(&hit(), &at_target(bones), ok, none), None);
        }
        let chest = at_target("vfx_aim01");
        let named = (None, Some("head"));
        assert_eq!(blow_on_trunk(&hit(), &chest, ok, named), None);
        for result in [EffResult::PARRY, EffResult::DEFLECT, EffResult::MISS] {
            assert_eq!(blow_on_trunk(&hit(), &chest, result, none), None);
        }
        // A parry plays at the target's weapon, a lasting effect stays where it
        // is, and a swing plays at the attacker.
        let mut parry = hit();
        parry.fx_target_role = Some(ActorRole::TargetPrimaryMelee);
        let mut lasting = hit();
        lasting.is_looping = true;
        let swing = effect(ActorRole::Caster, ActorRole::Caster, 1);
        for cmd in [parry, lasting, swing] {
            assert_eq!(blow_on_trunk(&cmd, &chest, ok, none), None);
        }
    }

    #[test]
    fn an_effect_that_paints_the_whole_body_stays_on_it() {
        let mut fx = at_target("vfx_aim01");
        let mut paint = projector(Placement {
            attach: NodeRef::Target,
            ..Default::default()
        });
        paint.projection_shape = "UVSPACE".into();
        fx.projectors.push(paint);
        assert_eq!(
            blow_on_trunk(&hit(), &fx, EffResult::OK, (None, None)),
            None
        );
    }

    /// Strikes the post, which stands at the origin and is 2 m high.
    fn strike(blade: (Vec3, Vec3), by: Vec3) -> Option<(u8, Point)> {
        let skins = [Arc::new(skin_points::Points::of(&post()).expect("points"))];
        let joints = [Mat4::IDENTITY; 2];
        let body = Stands {
            skins: &skins,
            joints: &joints,
            feet: Vec3::ZERO,
            height: 2.0,
        };
        body.struck(blade, by)
    }

    #[test]
    fn the_contact_is_where_the_blade_is() {
        let by = Vec3::new(-1.0, 0.0, 0.0);
        for y in [0.5, 1.2, 1.7] {
            let hilt = Vec3::new(-0.8, y, 0.0);
            let (how, point) = strike((hilt, hilt + Vec3::X), by).expect("met");
            assert_eq!(how, 0);
            assert!((point.at.y - y).abs() < 0.08, "{}", point.at);
            assert!(point.normal.x < -0.5);
        }
        // From 3 m away the blade is slid on, and keeps its height.
        let hilt = Vec3::new(-3.0, 0.9, 0.0);
        let (how, point) = strike((hilt, hilt + Vec3::X), by * 3.0).expect("slid");
        assert_eq!(how, 1);
        assert!((point.at.y - 0.9).abs() < 0.08, "{}", point.at);
        // A raised one comes down to the chest.
        let hilt = Vec3::new(-3.0, 2.6, 0.0);
        let (_, point) = strike((hilt, hilt + Vec3::X), by * 3.0).expect("slid");
        assert!((point.at.y - 2.0 * CHEST).abs() < 0.08, "{}", point.at);
    }

    #[test]
    fn a_blade_that_points_away_strikes_level() {
        let hilt = Vec3::new(-2.0, 1.1, 0.0);
        let blade = (hilt, hilt - Vec3::X);
        let (how, point) = strike(blade, Vec3::new(-2.0, 0.0, 0.0)).expect("met");
        assert_eq!(how, 2);
        assert!(point.at.x < -0.15 && (point.at.y - 1.1).abs() < 0.08);
    }

    #[test]
    fn the_effect_turns_from_the_chest_to_the_skin() {
        let bone = Quat::from_rotation_x(0.4);
        for facing in [Vec3::Z, Vec3::X, Vec3::new(0.6, 0.0, -0.8)] {
            assert!(turned(facing, facing, bone).angle_between(bone) < 5e-3);
            let side = Vec3::new(0.0, 0.6, 0.8);
            let out = turned(facing, side, bone) * (bone.inverse() * facing);
            assert!(out.distance(side) < 1e-3, "{out}");
        }
    }

    #[test]
    fn a_weapon_without_light_is_its_long_side() {
        let bounds = Aabb::from_min_max(Vec3::new(-0.05, -0.2, -0.02), Vec3::new(0.05, 1.0, 0.02));
        let (hilt, tip) = long_side(&bounds);
        assert!(hilt.distance(Vec3::NEG_Y * 0.2) < 1e-5);
        assert!(tip.distance(Vec3::Y) < 1e-5);
    }

    #[test]
    fn the_note_tells_the_hand() {
        assert_eq!(hand_of_note(fmt_swtor::aam::RIGHT_WEAPON_HIT), Some(false));
        assert_eq!(hand_of_note(LEFT_WEAPON_HIT), Some(true));
        assert_eq!(hand_of_note(51), None);
    }
}
