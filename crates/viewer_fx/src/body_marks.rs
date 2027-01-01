//! The glowing cut a lightsaber leaves on a character it hits.
//!
//! Adapted from KJK's `body_marks` module (MIT, see
//! `THIRD_PARTY_NOTICES.md`). Its look is OpenHero's own. SWTOR has slash marks
//! too, mostly on critical hits (`docs/LIGHTSABER-SLASH-MARKS.md`), and OpenHero
//! does not draw those yet. The Lightsaber Marks option on the Lightsaber
//! Effects page turns this effect off, together with [`saber_marks`].
//!
//! - The sim decides a hit when the ability is used, before the swing reaches
//!   its target. A mark waits for the moment the attacker's clip lands its
//!   blow, as the target's reaction does.
//! - Around that moment, each lit blade of the attacker is followed over the
//!   target's skin as it is posed. The path it takes is one cut.
//! - SWTOR lets a melee attack land from about 4 m, where the drawn blade
//!   misses the body. The blade is then slid until it passes through the
//!   target, so every hit leaves a cut at the blade's own angle. A raised
//!   blade is lowered to the chest; otherwise the cut is at its own height.
//! - The blades also cut every other body they pass through while the attack
//!   plays. These bodies are cut only where a blade really is. They take damage
//!   from it only when the player has switched that on (`sim::Rules::sweep`).
//!   The sim is then told whom the player's weapon touched, by [`hit_swept`].
//!   That works with the marks off and with weapons that are no lightsaber.
//! - A cut is a copy of the body's own triangles around the path, a few
//!   millimetres out of the skin, bound to the same joints. The graphics card
//!   bends it with the body.
//! - The path is kept in the bind pose, the pose the body was modelled in, so
//!   it stays put on the skin however the body moves.
//! - A cut never shows on a bare face. Only the blow that kills
//!   the character can cut the face.
//!
//! [`saber_marks`]: crate::saber_marks

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::ecs::system::SystemParam;
use bevy::image::ImageAddressMode;
use bevy::light::NotShadowCaster;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use play::{AbilityId, EntityId, Intent};
use swtor_prep::combat::{Activation, Ms};
use viewer::{Game, PLAYER};
use viewer_bodies::SkinnedBody;
use viewer_bodies::driven::{Driven, HIT_DELAY, WeaponFxAnchor};
use viewer_bodies::fx::{FxId, ability_launches_projectile};

use crate::fx::long_side;
use crate::saber_hits::SaberHits;
use crate::saber_marks::{BLADE_LENGTH, BURN_ORDER, GLOW_ORDER, band, glow_colour, noise, paint};

/// How long a cut lasts, and how much of its end it fades over.
pub const CUT_SECS: f32 = 10.0;
pub(crate) const FADE_SECS: f32 = 2.0;
/// How long a cut glows.
pub const GLOW_SECS: f32 = 3.0;
/// How long before the blow lands the blade is followed from.
const EARLY: f32 = 0.06;
/// How long after the blow lands a blade has to meet the body.
const LATE: f32 = 0.4;
/// How long a blade is followed once it has met the body.
const SWEEP: f32 = 0.2;
/// How long an attacker's body has to start its clip.
pub(crate) const SETTLE: f32 = 0.1;
/// How near the blade's middle line skin has to be to be cut, in metres.
const TOUCH: f32 = 0.06;
/// How far a blade is slid to reach a target the attack hit but the blade
/// does not touch, in metres.
pub(crate) const REACH: f32 = 5.0 * 4.0 / 3.0;
/// A blade slid onto a target is also lowered to this share of its height,
/// so that a raised blade cuts the chest and not the air over the head.
pub(crate) const CHEST: f32 = 0.78;
/// A blow whose blade never meets the body cuts the skin nearest to it, when
/// that is within this distance.
pub(crate) const NEAR: f32 = 0.8;
/// The most a path moves in one frame and is still the same cut.
const MAX_STEP: f32 = 0.35;
/// The longest a cut gets, in metres.
const MOST_LENGTH: f32 = 0.6;
/// The shortest a cut is drawn, in metres.
const LEAST_LENGTH: f32 = 0.14;
/// Half a cut's width, in metres. The textures fade out inside it.
const HALF_WIDTH: f32 = 0.045;
/// How far a cut reaches past either end of its path, in metres.
const PAST_END: f32 = 0.03;
/// How far under and over the path skin is cut, in metres.
const DEPTH: f32 = 0.12;
/// How far a cut stands out of the skin, in metres.
const LIFT: f32 = 0.004;
/// Fights further than this from the camera leave no cuts, in metres.
pub(crate) const RANGE: f32 = 25.0;
/// The most blows followed at once.
const MOST_BLOWS: usize = 16;
/// The most cuts on one body, and on all of them. The oldest goes first.
const MOST_ON_ONE: usize = 8;
const MOST_CUTS: usize = 96;
/// How much of a corner's skinning the head has to hold for the corner to belong
/// to the head. A neck is held by the neck's own joints.
const HEAD_SHARE: f32 = 0.5;
/// How near a corner of a mesh a place has to be to be that corner, in metres.
const SAME_CORNER: f32 = 0.001;
/// How near the skin a passing blade has to be to cut, in metres. It is more
/// than [`TOUCH`] because a creature's corners are far apart.
const GRAZE: f32 = 0.1;
/// The furthest a blade's tip goes between two looks at the bodies around
/// it, in metres, and the most looks in one frame.
const LOOK_STEP: f32 = 0.15;
const MOST_LOOKS: usize = 4;
/// A tip that moves further than this in one frame was put there, by a leap
/// for example, and is not looked at on the way.
const JUMP: f32 = 4.0;
/// How slow a blade's tip can be and still cut a bystander, in metres a
/// second. A blade held still in a guard does not cut.
const LEAST_SPEED: f32 = 1.5;
/// How long a blade is off a body before it can start another cut on it.
const AGAIN: f32 = 0.25;
/// How long a weapon is off a body before its return is another touch, in
/// seconds.
const OFF: f32 = 0.08;
/// The most searches of a body's skin for passing blades in one frame.
const MOST_SEARCHES: usize = 24;

/// A hit whose blow has not finished landing.
struct Blow {
    by: EntityId,
    on: EntityId,
    /// When it was first looked at, and when it lands.
    asked: Option<f32>,
    lands: f32,
    /// When a blade first met the body.
    met: Option<f32>,
    /// It is the blow that killed the body.
    kills: bool,
    paths: Vec<Path>,
}

/// An attacker's latest melee ability, while its animation can cut.
struct Swing {
    /// When it was first looked at.
    asked: Option<f32>,
    /// Those who blocked, parried or dodged it. It does not cut them.
    spared: HashSet<EntityId>,
}

/// A blade passing through a body.
struct Pass {
    by: EntityId,
    on: EntityId,
    /// The sim was told of it, so the hit it causes needs no cut of its own.
    told: bool,
    path: Path,
    last: f32,
}

/// The way one blade has gone over the target's skin, in the bind pose.
struct Path {
    blade: Entity,
    start: Vec3,
    end: Vec3,
    normal: Vec3,
    /// The way the blade was moving where the path is still one point.
    way: Vec3,
    /// The cut drawn for it, by its number.
    cut: u32,
    /// The killing blow made it, so it can go over a bare face.
    kills: bool,
}

/// A cut on a body.
struct Cut {
    id: u32,
    on: Entity,
    /// One of the joints that hold it. A body that is dressed again gets new
    /// ones, and its cuts go with the old.
    joint: Entity,
    laid: f32,
    mesh: Handle<Mesh>,
    burn: (Entity, Handle<StandardMaterial>),
    glow: (Entity, Handle<StandardMaterial>),
}

/// The blows being followed, and the cuts on every body.
#[derive(Resource, Default)]
pub struct BodyMarks {
    blows: Vec<Blow>,
    cuts: VecDeque<Cut>,
    textures: Option<(Handle<Image>, Handle<Image>)>,
    next_id: u32,
    /// What each fighter used last, and when.
    used: HashMap<EntityId, (AbilityId, Ms)>,
    swings: HashMap<EntityId, Swing>,
    /// The attackers and targets whose latest blow was blocked.
    blocked: HashSet<(EntityId, EntityId)>,
    passes: Vec<Pass>,
    /// Where each swinging blade was in the last frame, hilt and tip.
    were: HashMap<Entity, (Vec3, Vec3)>,
    /// Those the player's weapon has just begun to pass through, when that
    /// hurts them.
    touched: Vec<EntityId>,
}

impl BodyMarks {
    /// How many cuts there are on every body.
    pub fn len(&self) -> usize {
        self.cuts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cuts.is_empty()
    }

    /// Whether the latest blow from `by` on `on` was blocked.
    pub(crate) fn was_blocked(&self, by: EntityId, on: EntityId) -> bool {
        self.blocked.contains(&(by, on))
    }

    /// Takes in the events of the sim's last step. Blocked, parried, dodged
    /// and missed blows have events of their own and leave no cut, and
    /// neither does a thrown lightsaber.
    fn note(&mut self, world: &sim::World, hits: &mut SaberHits) {
        // Who dealt the last damage to each unit in this step, when that was the
        // swing of a lightsaber.
        let mut last: HashMap<EntityId, Option<EntityId>> = HashMap::new();
        let melee = |ability| {
            world.ability(ability).is_some_and(|def| {
                def.attack == sim::resolve::Attack::Melee
                    && (def.damage > 0 || !def.follow_ups.is_empty())
                    && def.travel.is_none()
                    && !ability_launches_projectile(ability)
            })
        };
        for event in &world.events {
            match *event {
                sim::Event::Used { by, ability, at } => {
                    self.used.insert(by, (ability, at));
                    if melee(ability) {
                        let swing = Swing {
                            asked: None,
                            spared: HashSet::new(),
                        };
                        self.swings.insert(by, swing);
                    } else {
                        self.swings.remove(&by);
                    }
                }
                // A later swing of the same attack. Whoever turned the one before
                // away can be cut by this one.
                sim::Event::Swing { by, ability } => {
                    self.used.insert(by, (ability, world.now));
                    if let Some(swing) = self.swings.get_mut(&by) {
                        swing.spared.clear();
                    }
                }
                sim::Event::Hit {
                    by,
                    on,
                    ability,
                    periodic,
                    ..
                } => {
                    let swung = world.ability(ability).is_some_and(|def| {
                        melee(ability)
                            && self.used.get(&by).is_some_and(|(last, at)| {
                                *last == ability && swinging(def, *at, world.now)
                            })
                    });
                    if !periodic {
                        self.blocked.remove(&(by, on));
                    }
                    let cut = |p: &Pass| p.told && p.by == by && p.on == on;
                    if swung && !self.passes.iter().any(cut) {
                        self.strike(by, on);
                        hits.strike(by, on);
                    }
                    last.insert(on, (swung && !periodic).then_some(by));
                }
                sim::Event::Died { who } => {
                    self.blocked.retain(|(by, on)| *by != who && *on != who);
                    if let Some(by) = last.remove(&who).flatten() {
                        self.kill(by, who);
                    }
                }
                sim::Event::Blocked { by, on, .. }
                | sim::Event::Defended { by, on, .. }
                | sim::Event::Avoided { by, on, .. } => {
                    // One that the blade only passed through can turn away this
                    // swing and be hurt by the next.
                    let told = |p: &Pass| p.told && p.by == by && p.on == on;
                    if !self.passes.iter().any(told)
                        && let Some(swing) = self.swings.get_mut(&by)
                    {
                        swing.spared.insert(on);
                    }
                    // A blocked blow still does some damage, so it can kill. It
                    // leaves no cut.
                    if matches!(event, sim::Event::Blocked { .. }) {
                        self.blocked.insert((by, on));
                        last.insert(on, None);
                    }
                }
                _ => {}
            }
        }
        self.used.retain(|_, (_, at)| *at + 60_000 > world.now);
    }

    /// Notes that a lightsaber blow from `by` is about to land on `on`.
    pub fn strike(&mut self, by: EntityId, on: EntityId) {
        let known = |b: &Blow| b.by == by && b.on == on && b.asked.is_none();
        if by != on && self.blows.len() < MOST_BLOWS && !self.blows.iter().any(known) {
            self.blows.push(Blow {
                by,
                on,
                asked: None,
                lands: 0.0,
                met: None,
                kills: false,
                paths: Vec::new(),
            });
        }
    }

    /// Notes that the blow from `by` that is about to land on `on` kills it.
    fn kill(&mut self, by: EntityId, on: EntityId) {
        let latest = |b: &&mut Blow| b.by == by && b.on == on && b.asked.is_none();
        if let Some(blow) = self.blows.iter_mut().rev().find(latest) {
            blow.kills = true;
        }
    }
}

/// Takes the lightsaber hits out of a step of the sim. It runs after every
/// step, because a slow frame has several and each one drops the events of
/// the one before.
pub fn note_strikes(
    game: Option<Res<Game>>,
    mut marks: ResMut<BodyMarks>,
    mut hits: ResMut<SaberHits>,
    mut seen: Local<Option<Ms>>,
) {
    let Some(game) = game else {
        return;
    };
    // A conversation stops the sim and leaves its last events standing. The
    // hits are heard with the marks off too, and `mark_bodies` drops the rest.
    if seen.replace(game.world.now) != Some(game.world.now) {
        marks.note(&game.world, &mut hits);
    }
}

/// Whether a use of `def` at `used` can still be swinging at `now`. Its
/// damage over time comes later than that.
fn swinging(def: &sim::AbilityDef, used: Ms, now: Ms) -> bool {
    let lasts = match def.activation {
        Some(Activation::Cast { ms } | Activation::Channel { ms, .. }) => ms,
        None => 0,
    };
    now <= used + lasts + 4 * sim::TICK
}

/// When the blow of the ability clip `driven` is playing lands, in seconds
/// from now. A blow that was due already, such as a later one of a channel,
/// lands now. `None` when no such clip plays, or it does not say.
pub(crate) fn lands_in(driven: Option<&Driven>) -> Option<f32> {
    let driven = driven?;
    let pose = driven.pose.as_ref()?;
    let playing = [&pose.full, &pose.upper]
        .into_iter()
        .flatten()
        .find(|play| Some(&play.clip) == driven.ability_clip.as_ref())?;
    Some((driven.strike? - playing.time).max(0.0))
}

/// Whether the body plays an ability clip that began no more than [`SETTLE`]
/// before `asked`. The clips of a flurry's later blows begin after it.
fn attacks(driven: &Driven, asked: f32, now: f32) -> bool {
    let Some(pose) = driven.pose.as_ref() else {
        return false;
    };
    [&pose.full, &pose.upper].into_iter().flatten().any(|play| {
        Some(&play.clip) == driven.ability_clip.as_ref() && now - play.time >= asked - SETTLE
    })
}

/// Whether the line from `a` to `b` comes within the box.
fn crosses(a: Vec3, b: Vec3, low: Vec3, high: Vec3) -> bool {
    let along = b - a;
    let (mut enter, mut leave) = (0.0f32, 1.0f32);
    for axis in 0..3 {
        if along[axis].abs() < 1e-6 {
            if a[axis] < low[axis] || a[axis] > high[axis] {
                return false;
            }
            continue;
        }
        let one = (low[axis] - a[axis]) / along[axis];
        let two = (high[axis] - a[axis]) / along[axis];
        enter = enter.max(one.min(two));
        leave = leave.min(one.max(two));
    }
    enter <= leave
}

/// What the bodies are made of.
#[derive(SystemParam)]
pub struct Bodies<'w, 's> {
    bodies: Query<
        'w,
        's,
        (
            Entity,
            &'static FxId,
            &'static SkinnedBody,
            &'static GlobalTransform,
            Option<&'static Driven>,
        ),
    >,
    pieces: Query<
        'w,
        's,
        (
            &'static Mesh3d,
            &'static SkinnedMesh,
            Option<&'static InheritedVisibility>,
        ),
    >,
    blades: Query<'w, 's, (&'static WeaponFxAnchor, &'static GlobalTransform)>,
    weapons: Query<
        'w,
        's,
        (
            &'static Aabb,
            &'static GlobalTransform,
            &'static Visibility,
            Option<&'static WeaponFxAnchor>,
        ),
    >,
    pub(crate) places: Query<'w, 's, &'static GlobalTransform>,
    bindposes: Res<'w, Assets<SkinnedMeshInverseBindposes>>,
}

impl Bodies<'_, '_> {
    /// The body's shown pieces, and the skin they share.
    pub(crate) fn skin(&self, body: &SkinnedBody) -> Option<(Vec<AssetId<Mesh>>, &SkinnedMesh)> {
        let mut shown = Vec::with_capacity(body.pieces.len());
        let mut skin = None;
        for piece in &body.pieces {
            let Ok((mesh, own, visible)) = self.pieces.get(*piece) else {
                continue;
            };
            if visible.is_none_or(|v| v.get()) {
                shown.push(mesh.0.id());
                skin = Some(own);
            }
        }
        Some((shown, skin?))
    }

    /// The body's face, when it is bare. A body has a bare face in two cases:
    ///
    /// - Its look draws the `head` slot. The game takes that slot away under a
    ///   helmet or a mask that closes over the face, so a head that is drawn
    ///   shows its face. A helmet or a mask over it still takes marks.
    /// - Its look is one model from head to foot, as that of a creature is, and
    ///   it is no droid.
    pub(crate) fn bare_face(&self, body: &SkinnedBody) -> Option<BareFace> {
        let skeleton = &body.set.compiled;
        let head = skeleton.head?;
        let shown = |pieces: &[Entity]| -> Vec<AssetId<Mesh>> {
            pieces
                .iter()
                .filter_map(|piece| self.pieces.get(*piece).ok())
                .filter(|(.., visible)| visible.is_none_or(|v| v.get()))
                .map(|(mesh, ..)| mesh.0.id())
                .collect()
        };
        let whole = body.head_pieces.is_empty() && body.helmet_pieces.is_empty();
        let bare = if whole {
            !is_droid(body.set.anim_path.as_deref(), &body.body_type)
        } else {
            !shown(&body.head_pieces).is_empty()
        };
        if !bare {
            return None;
        }
        let mut joints: Vec<bool> = (0..body.joints.len())
            .map(|joint| skeleton.is_descendant(head, joint))
            .collect();
        // The joints of a cloth, such as long hair, come after the skeleton's.
        // They belong to the head when they hang from it.
        for run in &body.cloth {
            let bound = &run.sim.bound;
            for (own, joint) in run.joints.iter().enumerate() {
                let mut at = bound.base_bone_count + own;
                for _ in 0..=bound.attached_bones.len() {
                    let Some(up) = at
                        .checked_sub(bound.base_bone_count)
                        .and_then(|own| bound.attached_bones.get(own))
                    else {
                        break;
                    };
                    at = up.parent_idx;
                }
                if skeleton.is_descendant(head, at)
                    && let Some(place) = body.joints.iter().position(|j| j == joint)
                {
                    joints[place] = true;
                }
            }
        }
        Some(BareFace {
            joints,
            covers: shown(&body.helmet_pieces),
        })
    }

    /// The body's lit lightsaber blades, each from its hilt to its tip.
    fn lit(&self, body: &SkinnedBody) -> Vec<(Entity, Vec3, Vec3)> {
        body.melee_pieces
            .iter()
            .filter_map(|piece| {
                let (anchor, place) = self.blades.get(*piece).ok()?;
                let lit = anchor.lit && anchor.saber;
                let tip = place.transform_point(Vec3::Y * BLADE_LENGTH);
                (lit && tip.is_finite()).then(|| (*piece, place.translation(), tip))
            })
            .collect()
    }

    /// The body's drawn melee weapons that are no lightsabers, each from the
    /// hand to its tip.
    fn plain(&self, body: &SkinnedBody) -> Vec<(Entity, Vec3, Vec3)> {
        body.melee_pieces
            .iter()
            .filter_map(|piece| {
                let (bounds, place, seen, anchor) = self.weapons.get(*piece).ok()?;
                if *seen == Visibility::Hidden || anchor.is_some_and(|a| a.saber || a.hidden) {
                    return None;
                }
                let (hilt, tip) = long_side(bounds);
                let ends = (place.transform_point(hilt), place.transform_point(tip));
                (ends.0.is_finite() && ends.1.is_finite()).then_some((*piece, ends.0, ends.1))
            })
            .collect()
    }

    /// The box around the body's joints, with room for its flesh.
    fn reach(&self, body: &SkinnedBody) -> (Vec3, Vec3) {
        let (low, high) = body
            .active_joints
            .iter()
            .filter_map(|(_, joint)| self.places.get(*joint).ok())
            .map(GlobalTransform::translation)
            .fold((Vec3::MAX, Vec3::MIN), |(l, h), p| (l.min(p), h.max(p)));
        (low - 0.25, high + 0.25)
    }

    /// Where each joint carries the bind pose to in the world.
    pub(crate) fn joints(&self, skin: &SkinnedMesh) -> Option<Vec<Mat4>> {
        let binds = self.bindposes.get(&skin.inverse_bindposes)?;
        Some(
            skin.joints
                .iter()
                .zip(binds.iter())
                .map(|(joint, bind)| {
                    self.places
                        .get(*joint)
                        .map_or(Mat4::NAN, |place| place.to_matrix() * *bind)
                })
                .collect(),
        )
    }
}

/// Whether a body whose look is one model is a droid. The game keeps the clips
/// of most droids in a folder of their own. A few droids have a type with
/// "droid" in its name. The assassin droid moves with a human's clips, and its
/// type is not one of the eight human ones, which are `bfn`, `bms` and the like.
/// A droid that is made on one of those eight types cannot be told from a person.
fn is_droid(clips: Option<&str>, body_type: &str) -> bool {
    let clips = clips.unwrap_or_default();
    let human = ["bfn", "bfs", "bfa", "bfb", "bmn", "bms", "bma", "bmf"]
        .iter()
        .any(|code| body_type.eq_ignore_ascii_case(code));
    clips.contains("/droid/")
        || body_type.to_ascii_lowercase().contains("droid")
        || clips.contains("/humanoid/") && !human
}

/// A face with nothing over it. No mark is drawn on it, except from the blow that
/// kills. The hair and the ears belong to it, and the neck does not.
pub(crate) struct BareFace {
    /// Whether each joint of the skin is the head's or hangs from it.
    pub(crate) joints: Vec<bool>,
    /// The helmet and the mask that are shown. They take marks.
    pub(crate) covers: Vec<AssetId<Mesh>>,
}

/// A mesh of a body that a mark can be cut out of.
#[derive(Clone, Copy)]
pub(crate) struct Piece<'a> {
    mesh: &'a Mesh,
    /// The joints of the bare face, when this piece can show it. No mark goes
    /// there.
    pub(crate) face: Option<&'a [bool]>,
}

impl<'a> From<&'a Mesh> for Piece<'a> {
    fn from(mesh: &'a Mesh) -> Self {
        Piece { mesh, face: None }
    }
}

/// The meshes `ids` of a body, with the bare face that no mark may touch.
pub(crate) fn pieces_of<'a>(
    ids: &[AssetId<Mesh>],
    meshes: &'a Assets<Mesh>,
    face: Option<&'a BareFace>,
) -> Vec<Piece<'a>> {
    ids.iter()
        .filter_map(|id| {
            Some(Piece {
                mesh: meshes.get(*id)?,
                face: face
                    .filter(|face| !face.covers.contains(id))
                    .map(|face| face.joints.as_slice()),
            })
        })
        .collect()
}

/// Whether the head holds a corner of a mesh, by its joints and their weights.
fn is_head(head: &[bool], joints: [u16; 4], weights: [f32; 4]) -> bool {
    let held: f32 = joints
        .into_iter()
        .zip(weights)
        .filter(|(joint, _)| head.get(usize::from(*joint)) == Some(&true))
        .map(|(_, weight)| weight)
        .sum();
    held >= HEAD_SHARE
}

/// Whether the place `at`, a corner of one of these pieces in the bind pose, is
/// on the bare face.
pub(crate) fn on_face(pieces: &[Piece], at: Vec3) -> bool {
    pieces.iter().any(|piece| {
        let (Some(face), Some(parts)) = (piece.face, parts(piece.mesh)) else {
            return false;
        };
        (0..parts.at.len()).any(|i| {
            Vec3::from_array(parts.at[i]).distance_squared(at) < SAME_CORNER * SAME_CORNER
                && is_head(face, parts.joints[i], parts.weights[i])
        })
    })
}

/// A point of the skin, in the bind pose.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Skin {
    pub(crate) at: Vec3,
    pub(crate) normal: Vec3,
    pub(crate) joint: usize,
}

/// The skin a blade meets first, from its hilt, and the skin nearest to it
/// with its distance.
#[derive(Default)]
pub(crate) struct Met {
    pub(crate) touched: Option<Skin>,
    pub(crate) nearest: Option<(f32, Skin)>,
}

/// The attributes of a skinned mesh that a cut needs.
pub(crate) struct Parts<'a> {
    pub(crate) at: &'a [[f32; 3]],
    pub(crate) normals: &'a [[f32; 3]],
    pub(crate) joints: &'a [[u16; 4]],
    pub(crate) weights: &'a [[f32; 4]],
}

pub(crate) fn parts(mesh: &Mesh) -> Option<Parts<'_>> {
    let (
        Some(VertexAttributeValues::Float32x3(at)),
        Some(VertexAttributeValues::Float32x3(normals)),
        Some(VertexAttributeValues::Uint16x4(joints)),
        Some(VertexAttributeValues::Float32x4(weights)),
    ) = (
        mesh.attribute(Mesh::ATTRIBUTE_POSITION),
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
        mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX),
        mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT),
    )
    else {
        return None;
    };
    Some(Parts {
        at,
        normals,
        joints,
        weights,
    })
}

/// Looks for the skin of `meshes` along a blade. Each vertex counts as moving
/// with the joint that holds it most, so the blade is brought into each
/// joint's bind pose once and no vertex has to be posed.
pub(crate) fn meet(meshes: &[&Mesh], joints: &[Mat4], (hilt, tip): (Vec3, Vec3)) -> Met {
    let blades: Vec<Option<(Vec3, Vec3, f32)>> = joints
        .iter()
        .map(|joint| {
            let back = joint.inverse();
            let (h, t) = (back.transform_point3(hilt), back.transform_point3(tip));
            let along = t - h;
            (h.is_finite() && t.is_finite() && along.length_squared() > 1e-6)
                .then(|| (h, along, 1.0 / along.length_squared()))
        })
        .collect();
    let mut met = Met::default();
    let mut first = f32::MAX;
    for parts in meshes.iter().filter_map(|m| parts(m)) {
        for (((at, normal), held), weights) in parts
            .at
            .iter()
            .zip(parts.normals)
            .zip(parts.joints)
            .zip(parts.weights)
        {
            let most = (1..4).fold(0, |m, k| if weights[k] > weights[m] { k } else { m });
            let joint = usize::from(held[most]);
            let Some(&(h, along, inverse)) = blades.get(joint).and_then(Option::as_ref) else {
                continue;
            };
            let at = Vec3::from_array(*at);
            let t = ((at - h).dot(along) * inverse).clamp(0.0, 1.0);
            let off = at.distance_squared(h + along * t);
            let touches = off < TOUCH * TOUCH && t < first;
            let nearer = met.nearest.is_none_or(|(d, _)| off < d);
            if !touches && !nearer {
                continue;
            }
            // Only the side of the body turned towards the hilt is cut.
            let normal = Vec3::from_array(*normal);
            if normal.dot(along) >= 0.0 {
                continue;
            }
            let skin = Skin { at, normal, joint };
            if touches {
                first = t;
                met.touched = Some(skin);
            }
            if nearer {
                met.nearest = Some((off, skin));
            }
        }
    }
    met
}

/// Where a blade cuts a body that stands at `feet` and is `height` tall,
/// sliding the blade onto the body when it does not touch it. With `near`,
/// a blade that still misses cuts the skin nearest to it.
fn contact(
    meshes: &[&Mesh],
    joints: &[Mat4],
    (hilt, tip): (Vec3, Vec3),
    (feet, height): (Vec3, f32),
    near: bool,
) -> Option<Skin> {
    if let Some(skin) = meet(meshes, joints, (hilt, tip)).touched {
        return Some(skin);
    }
    let middle = hilt.lerp(tip, 0.6);
    let level = (feet - middle).with_y(0.0);
    if level.length() > REACH {
        return None;
    }
    let slide = level.with_y((feet.y + height * CHEST - middle.y).min(0.0));
    let met = meet(meshes, joints, (hilt + slide, tip + slide));
    met.touched.or_else(|| {
        let (off, skin) = met.nearest.filter(|_| near)?;
        (off < NEAR * NEAR).then_some(skin)
    })
}

/// The cut along `path`: the body's triangles around it, lifted off the skin,
/// with texture coordinates from 0 to 1 along and across it. `None` when no
/// skin is there.
fn cut_mesh(pieces: &[Piece], path: &Path) -> Option<Mesh> {
    let normal = path.normal.try_normalize()?;
    let gone = (path.end - path.start).reject_from(normal);
    let along = gone
        .try_normalize()
        .filter(|_| gone.length() > 0.02)
        .or_else(|| path.way.reject_from(normal).try_normalize())
        .unwrap_or_else(|| normal.any_orthonormal_vector());
    let middle = (path.start + path.end) / 2.0;
    let half = gone.length().max(LEAST_LENGTH) / 2.0 + PAST_END;
    patch(
        pieces,
        (middle, normal),
        along,
        Vec3::new(half, HALF_WIDTH, DEPTH),
    )
}

/// The body's triangles in a box around `middle`, lifted off the skin, with
/// texture coordinates from 0 to 1 along and across the box. `normal` points
/// out of the skin, and `along` lies at a right angle to it. Both are one metre
/// long. `half` is half the box's size along, across and out of the skin.
/// The triangles of a bare face are left out. `None` when no skin is there.
pub(crate) fn patch(
    pieces: &[Piece],
    (middle, normal): (Vec3, Vec3),
    along: Vec3,
    half: Vec3,
) -> Option<Mesh> {
    let across = along.cross(normal);
    let (mut at, mut normals, mut uvs) = (vec![], vec![], vec![]);
    let (mut joints, mut weights, mut indices) = (vec![], vec![], Vec::<u32>::new());
    for piece in pieces {
        let (Some(parts), Some(list)) = (parts(piece.mesh), piece.mesh.indices()) else {
            continue;
        };
        let spared = |i: usize| {
            piece
                .face
                .is_some_and(|face| is_head(face, parts.joints[i], parts.weights[i]))
        };
        // Each corner's place in the box: along, across, and out of the skin.
        let place = |i: usize| {
            let d = Vec3::from_array(*parts.at.get(i)?) - middle;
            Some(Vec3::new(
                d.dot(along) / half.x,
                d.dot(across) / half.y,
                d.dot(normal) / half.z,
            ))
        };
        let mut taken = HashMap::<usize, u32>::new();
        let mut corners = list.iter();
        while let (Some(a), Some(b), Some(c)) = (corners.next(), corners.next(), corners.next()) {
            let (Some(pa), Some(pb), Some(pc)) = (place(a), place(b), place(c)) else {
                continue;
            };
            let low = pa.min(pb).min(pc);
            let high = pa.max(pb).max(pc);
            if low.cmpgt(Vec3::ONE).any() || high.cmplt(Vec3::NEG_ONE).any() {
                continue;
            }
            let faces: Vec3 = [a, b, c]
                .into_iter()
                .map(|i| Vec3::from_array(parts.normals[i]))
                .sum();
            if faces.normalize_or_zero().dot(normal) < 0.15 || [a, b, c].into_iter().any(spared) {
                continue;
            }
            for (i, p) in [(a, pa), (b, pb), (c, pc)] {
                let index = *taken.entry(i).or_insert_with(|| {
                    let out = Vec3::from_array(parts.normals[i]).normalize_or_zero();
                    at.push((Vec3::from_array(parts.at[i]) + out * LIFT).to_array());
                    normals.push(parts.normals[i]);
                    uvs.push([0.5 + 0.5 * p.x, 0.5 + 0.5 * p.y]);
                    joints.push(parts.joints[i]);
                    weights.push(parts.weights[i]);
                    at.len() as u32 - 1
                });
                indices.push(index);
            }
        }
    }
    (!indices.is_empty()).then(|| {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, at)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            VertexAttributeValues::Uint16x4(joints),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights)
        .with_inserted_indices(Indices::U32(indices))
    })
}

/// Takes a new contact into a path. Tells whether the path grew.
fn extend(path: &mut Path, skin: &Skin) -> bool {
    let length = path.start.distance(path.end);
    let reached = path.start.distance(skin.at);
    if skin.at.distance(path.end) > MAX_STEP
        || reached > MOST_LENGTH
        || reached < length + 0.01
        || skin.normal.dot(path.normal) <= 0.0
    {
        return false;
    }
    path.end = skin.at;
    path.normal += skin.normal;
    true
}

/// Follows the blows that are landing, cuts the bodies they land on, and
/// cools the cuts.
#[allow(clippy::too_many_arguments)]
pub fn mark_bodies(
    mut commands: Commands,
    time: Res<Time>,
    game: Option<Res<Game>>,
    (mut state, mut hits): (ResMut<BodyMarks>, ResMut<SaberHits>),
    bodies: Bodies,
    camera: Query<&GlobalTransform, With<viewer::MainCamera>>,
    alive: Query<(), With<Mesh3d>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let state = &mut *state;
    let now = time.elapsed_secs();
    let on = (game.as_ref()).is_none_or(|g| g.menu.gameplay.graphics.saber_marks);
    let hurts = game.as_ref().is_some_and(|g| g.world.rules.sweep);
    if !on {
        state.blows.clear();
        if hurts {
            state.swings.retain(|by, _| *by == PLAYER);
        } else {
            state.swings.clear();
            state.passes.clear();
        }
    }
    cool(
        &mut commands,
        state,
        now,
        on,
        (&alive, &bodies.places),
        &mut materials,
    );

    let eye = camera.iter().next().map(GlobalTransform::translation);
    let mut blows = std::mem::take(&mut state.blows);
    blows.retain_mut(|blow| {
        let find = |id: EntityId| bodies.bodies.iter().find(|(_, own, ..)| own.0 == id);
        let (Some(by), Some(on)) = (find(blow.by), find(blow.on)) else {
            return false;
        };
        let feet = on.3.translation();
        if eye.is_some_and(|eye| eye.distance_squared(feet) > RANGE * RANGE) {
            return false;
        }
        let asked = *blow.asked.get_or_insert(now);
        if now - asked <= SETTLE {
            blow.lands = lands_in(by.4).map_or(asked + HIT_DELAY, |wait| now + wait);
        }
        if now < blow.lands - EARLY {
            return true;
        }
        let over = blow.met.map_or(blow.lands + LATE, |met| met + SWEEP);
        follow(
            &mut commands,
            state,
            blow,
            (by.2, on.0, on.2, feet),
            (now, now >= over),
            &bodies,
            &mut meshes,
            &mut materials,
            &mut images,
        );
        if now >= over {
            // The blade may still be in the body, which is the same cut.
            let (by, id) = (blow.by, blow.on);
            state.passes.extend(blow.paths.drain(..).map(|path| Pass {
                by,
                on: id,
                told: false,
                path,
                last: now,
            }));
        }
        now < over
    });
    blows.append(&mut state.blows);
    state.blows = blows;
    pass_through(
        &mut commands,
        state,
        &mut hits,
        (now, time.delta_secs()),
        (on, hurts),
        eye,
        &bodies,
        &mut meshes,
        &mut materials,
        &mut images,
    );
}

/// Tells the sim whom the player's weapon has touched. The sim decides whether
/// that is a hit.
pub fn hit_swept(mut state: ResMut<BodyMarks>, game: Option<ResMut<Game>>) {
    if state.touched.is_empty() {
        return;
    }
    let touched = std::mem::take(&mut state.touched);
    if let Some(mut game) = game {
        game.queued
            .extend(touched.into_iter().map(Intent::SweepHit));
    }
}

/// Follows a landing blow's blades for one frame.
#[allow(clippy::too_many_arguments)]
fn follow(
    commands: &mut Commands,
    state: &mut BodyMarks,
    blow: &mut Blow,
    (by, on, body, feet): (&SkinnedBody, Entity, &SkinnedBody, Vec3),
    (now, last): (f32, bool),
    bodies: &Bodies,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    let blades = bodies.lit(by);
    if blades.is_empty() {
        return;
    }
    let Some((pieces, skin)) = bodies.skin(body) else {
        return;
    };
    let Some(joints) = bodies.joints(skin) else {
        return;
    };
    let height = body
        .joints
        .iter()
        .filter_map(|j| bodies.places.get(*j).ok())
        .map(|place| place.translation().y - feet.y)
        .fold(0.0, f32::max);
    let near = last && blow.met.is_none();
    for (blade, hilt, tip) in blades {
        let shown: Vec<&Mesh> = pieces.iter().filter_map(|id| meshes.get(*id)).collect();
        let Some(met) = contact(&shown, &joints, (hilt, tip), (feet, height), near) else {
            continue;
        };
        blow.met.get_or_insert(now);
        let known = blow.paths.iter().position(|p| p.blade == blade);
        let path = match known {
            Some(i) => {
                if !extend(&mut blow.paths[i], &met) {
                    continue;
                }
                &blow.paths[i]
            }
            None => {
                let path = begin(state, blade, &met, &joints, tip - hilt, blow.kills);
                blow.paths.push(path);
                &blow.paths[blow.paths.len() - 1]
            }
        };
        let face = bodies.bare_face(body).filter(|_| !path.kills);
        let Some(mesh) = cut_mesh(&pieces_of(&pieces, meshes, face.as_ref()), path) else {
            continue;
        };
        draw(
            commands, state, path.cut, on, skin, mesh, now, meshes, materials, images,
        );
    }
}

/// Starts a path where a blade that points `along` meets the skin. `kills` says
/// that the blow is the one that killed the body.
fn begin(
    state: &mut BodyMarks,
    blade: Entity,
    met: &Skin,
    joints: &[Mat4],
    along: Vec3,
    kills: bool,
) -> Path {
    state.next_id += 1;
    // A blade cuts across its own length.
    let along = joints[met.joint].inverse().transform_vector3(along);
    Path {
        blade,
        start: met.at,
        end: met.at,
        normal: met.normal,
        way: along.cross(met.normal),
        cut: state.next_id,
        kills,
    }
}

/// Follows every swinging blade through the bodies around it that no blow is
/// landing on. `cuts` says whether the blades leave cuts, and `hurts` whether
/// the sim is told whom the player's weapon touches. Returns how many times it
/// searched a skin.
#[allow(clippy::too_many_arguments)]
fn pass_through(
    commands: &mut Commands,
    state: &mut BodyMarks,
    hits: &mut SaberHits,
    (now, frame): (f32, f32),
    (cuts, hurts): (bool, bool),
    eye: Option<Vec3>,
    bodies: &Bodies,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> usize {
    let were = std::mem::take(&mut state.were);
    state.passes.retain(|p| now - p.last < AGAIN);
    if state.swings.is_empty() {
        return 0;
    }
    // Each blade's looks this frame, with whose it is.
    let mut looks: Vec<(EntityId, Entity, Vec<(Vec3, Vec3)>)> = Vec::new();
    // The weapons among them that are no lightsabers. They cut nobody.
    let mut plain: HashSet<Entity> = HashSet::new();
    for (_, own, body, place, driven) in &bodies.bodies {
        let (Some(swing), Some(driven)) = (state.swings.get_mut(&own.0), driven) else {
            continue;
        };
        let asked = *swing.asked.get_or_insert(now);
        let far = |eye: Vec3| eye.distance_squared(place.translation()) > RANGE * RANGE;
        if eye.is_some_and(far) || !attacks(driven, asked, now) {
            continue;
        }
        let mut blades = bodies.lit(body);
        if blades.is_empty() && hurts && own.0 == PLAYER {
            blades = bodies.plain(body);
            plain.extend(blades.iter().map(|(weapon, ..)| *weapon));
        }
        for (blade, hilt, tip) in blades {
            state.were.insert(blade, (hilt, tip));
            let Some(&(hilt_was, tip_was)) = were.get(&blade) else {
                continue;
            };
            let moved = tip.distance(tip_was);
            if moved > JUMP || moved < LEAST_SPEED * frame {
                continue;
            }
            let count = ((moved / LOOK_STEP).ceil() as usize).clamp(1, MOST_LOOKS);
            let at = |i: usize| {
                let t = i as f32 / count as f32;
                (hilt_was.lerp(hilt, t), tip_was.lerp(tip, t))
            };
            looks.push((own.0, blade, (1..=count).map(at).collect()));
        }
    }
    let mut searches = 0;
    if looks.is_empty() {
        return searches;
    }
    for (on, own, body, ..) in &bodies.bodies {
        let id = own.0;
        let free = |by: EntityId| {
            by != id
                && !state
                    .swings
                    .get(&by)
                    .is_some_and(|s| s.spared.contains(&id))
                && !state.blows.iter().any(|b| b.by == by && b.on == id)
        };
        let (low, high) = bodies.reach(body);
        let near: Vec<(Entity, Vec3, Vec3)> = looks
            .iter()
            .filter(|(by, ..)| free(*by))
            .flat_map(|(_, blade, at)| at.iter().map(|(h, t)| (*blade, *h, *t)))
            .filter(|(_, h, t)| crosses(*h, *t, low, high))
            .collect();
        if near.is_empty() {
            continue;
        }
        let Some((pieces, skin)) = bodies.skin(body) else {
            continue;
        };
        let Some(joints) = bodies.joints(skin) else {
            continue;
        };
        for (blade, hilt, tip) in near {
            if searches >= MOST_SEARCHES {
                return searches;
            }
            searches += 1;
            let shown: Vec<&Mesh> = pieces.iter().filter_map(|m| meshes.get(*m)).collect();
            let found = meet(&shown, &joints, (hilt, tip));
            let grazed = || found.nearest.filter(|(off, _)| *off < GRAZE * GRAZE);
            let Some(met) = found.touched.or_else(|| grazed().map(|(_, skin)| skin)) else {
                continue;
            };
            let known = state
                .passes
                .iter()
                .position(|p| p.on == id && p.path.blade == blade);
            let cut = |path: &Path| {
                if !cuts || plain.contains(&blade) {
                    return None;
                }
                let face = bodies.bare_face(body).filter(|_| !path.kills);
                let mesh = cut_mesh(&pieces_of(&pieces, meshes, face.as_ref()), path)?;
                Some((path.cut, mesh))
            };
            let mesh = match known {
                Some(i) => {
                    let pass = &mut state.passes[i];
                    // The next swing of a flurry comes back so soon that it goes
                    // on with the same cut. It is a hit of its own.
                    if pass.told && now - pass.last > OFF && !state.touched.contains(&id) {
                        state.touched.push(id);
                    }
                    pass.last = now;
                    if !extend(&mut pass.path, &met) {
                        continue;
                    }
                    cut(&pass.path)
                }
                None => {
                    let path = begin(state, blade, &met, &joints, tip - hilt, false);
                    let mesh = cut(&path);
                    let Some((by, ..)) = looks.iter().find(|(_, b, _)| *b == blade) else {
                        continue;
                    };
                    // The sound is that of a lightsaber.
                    if !plain.contains(&blade) {
                        hits.pass(*by, id);
                    }
                    let told = hurts && *by == PLAYER;
                    if told && !state.touched.contains(&id) {
                        state.touched.push(id);
                    }
                    state.passes.push(Pass {
                        by: *by,
                        on: id,
                        told,
                        path,
                        last: now,
                    });
                    mesh
                }
            };
            if let Some((cut, mesh)) = mesh {
                draw(
                    commands, state, cut, on, skin, mesh, now, meshes, materials, images,
                );
            }
        }
    }
    searches
}

/// Draws the cut numbered `id`, or draws it again where it has grown.
#[allow(clippy::too_many_arguments)]
fn draw(
    commands: &mut Commands,
    state: &mut BodyMarks,
    id: u32,
    on: Entity,
    skin: &SkinnedMesh,
    mesh: Mesh,
    now: f32,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    if let Some(cut) = state.cuts.iter_mut().find(|c| c.id == id) {
        cut.laid = now;
        if let Some(mut slot) = meshes.get_mut(&cut.mesh) {
            *slot = mesh;
        }
        return;
    }
    lay(
        commands, state, id, on, skin, mesh, now, meshes, materials, images,
    );
}

/// Puts a new cut on a body, taking the oldest away when there are too many.
#[allow(clippy::too_many_arguments)]
fn lay(
    commands: &mut Commands,
    state: &mut BodyMarks,
    id: u32,
    on: Entity,
    skin: &SkinnedMesh,
    mesh: Mesh,
    now: f32,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    let on_it = state.cuts.iter().filter(|c| c.on == on).count();
    let spent = if on_it >= MOST_ON_ONE {
        state.cuts.iter().position(|c| c.on == on)
    } else {
        (state.cuts.len() >= MOST_CUTS).then_some(0)
    };
    if let Some(cut) = spent.and_then(|i| state.cuts.remove(i)) {
        remove(commands, &cut);
    }
    let (burn, glow) = state
        .textures
        .get_or_insert_with(|| (images.add(burn_texture()), images.add(glow_texture())))
        .clone();
    let mesh = meshes.add(mesh);
    let mut layer = |texture, alpha_mode, depth_bias, name: &'static str| {
        let material = materials.add(layer_material(texture, alpha_mode, depth_bias));
        let entity = spawn_layer(commands, on, skin, &mesh, material.clone(), name);
        (entity, material)
    };
    let cut = Cut {
        id,
        on,
        joint: skin.joints[0],
        laid: now,
        burn: layer(burn, AlphaMode::Blend, BURN_ORDER, "lightsaber cut"),
        glow: layer(glow, AlphaMode::Add, GLOW_ORDER, "lightsaber cut glow"),
        mesh,
    };
    state.cuts.push_back(cut);
}

/// The material of one layer of a mark. `depth_bias` is [`BURN_ORDER`] or
/// [`GLOW_ORDER`].
pub(crate) fn layer_material(
    texture: Handle<Image>,
    alpha_mode: AlphaMode,
    depth_bias: f32,
) -> StandardMaterial {
    StandardMaterial {
        base_color_texture: Some(texture),
        unlit: true,
        fog_enabled: alpha_mode != AlphaMode::Add,
        alpha_mode,
        depth_bias,
        ..default()
    }
}

/// Puts one layer of a mark on the body `on`, held by the joints of `skin`.
pub(crate) fn spawn_layer(
    commands: &mut Commands,
    on: Entity,
    skin: &SkinnedMesh,
    mesh: &Handle<Mesh>,
    material: Handle<StandardMaterial>,
    name: &'static str,
) -> Entity {
    commands
        .spawn((
            Name::new(name),
            viewer_bodies::dismember::SkinMark,
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material),
            skin.clone(),
            Transform::IDENTITY,
            Visibility::Inherited,
            NotShadowCaster,
            NoFrustumCulling,
            ChildOf(on),
        ))
        .id()
}

fn remove(commands: &mut Commands, cut: &Cut) {
    for (entity, _) in [&cut.burn, &cut.glow] {
        commands.entity(*entity).try_despawn();
    }
}

/// Sets each cut's colours for its age, and takes away the ones that are
/// over or whose body is gone.
fn cool(
    commands: &mut Commands,
    state: &mut BodyMarks,
    now: f32,
    on: bool,
    (alive, places): (&Query<(), With<Mesh3d>>, &Query<&GlobalTransform>),
    materials: &mut Assets<StandardMaterial>,
) {
    state.cuts.retain(|cut| {
        let age = now - cut.laid;
        if !on || age >= CUT_SECS || !alive.contains(cut.burn.0) || !places.contains(cut.joint) {
            remove(commands, cut);
            return false;
        }
        if age < GLOW_SECS {
            let c = glow_colour(age / GLOW_SECS * crate::saber_marks::GLOW_SECS);
            if let Some(mut material) = materials.get_mut(&cut.glow.1) {
                material.base_color = Color::linear_rgb(c.x, c.y, c.z);
            }
        } else if alive.contains(cut.glow.0) {
            commands.entity(cut.glow.0).try_despawn();
        }
        if age > CUT_SECS - FADE_SECS
            && let Some(mut material) = materials.get_mut(&cut.burn.1)
        {
            let left = ((CUT_SECS - age) / FADE_SECS).clamp(0.0, 1.0);
            material.base_color = Color::linear_rgba(1.0, 1.0, 1.0, left);
        }
        true
    });
}

const TEXTURE_SIZE: (u32, u32) = (128, 48);

/// How far a point of the texture is from the middle of a cut that narrows to
/// a point at both ends: 0 on its line, 1 at its edge.
fn off_line(u: f32, v: f32) -> f32 {
    let end = (u * 2.0 - 1.0).abs();
    let width = (1.0 - end * end).max(0.0).sqrt();
    (v * 2.0 - 1.0).abs() / width.max(1e-3)
}

/// A charred slit with a ragged edge. Clear along the whole border.
fn burn_texture() -> Image {
    paint(TEXTURE_SIZE, ImageAddressMode::ClampToEdge, |u, v| {
        let ragged = 0.55 + 0.35 * noise(u * 12.0, v * 4.0, 12, 5);
        let char = (band(off_line(u, v), ragged) * 1.7).min(1.0);
        let fine = noise(u * 40.0, v * 14.0, 40, 6);
        [0.05, 0.035, 0.03, border(u, v) * char * (0.8 + 0.2 * fine)]
    })
}

/// A white line with a soft halo; its colour comes from the material.
fn glow_texture() -> Image {
    paint(TEXTURE_SIZE, ImageAddressMode::ClampToEdge, |u, v| {
        let off = off_line(u, v);
        let core = band(off, 0.32 + 0.12 * noise(u * 12.0, v * 4.0, 12, 5));
        let alpha = (core + 0.3 * band(off, 0.95)).min(1.0);
        [1.0, 1.0, 1.0, border(u, v) * alpha]
    })
}

/// 0 on the texture's outermost pixels and 1 inside, so that a triangle that
/// reaches past the cut is clear there.
fn border(u: f32, v: f32) -> f32 {
    let (w, h) = (TEXTURE_SIZE.0 as f32, TEXTURE_SIZE.1 as f32);
    let edge = (u.min(1.0 - u) * w).min(v.min(1.0 - v) * h);
    f32::from(edge >= 1.0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A post 2 m high and 0.4 m thick, its lower half held by joint 0 and
    /// its upper half by joint 1, with a corner every 5 cm.
    pub(crate) fn post() -> Mesh {
        let (sides, rows) = (24u32, 41u32);
        let (mut at, mut normals, mut joints, mut indices) = (vec![], vec![], vec![], vec![]);
        for row in 0..rows {
            for side in 0..sides {
                let turn = side as f32 / sides as f32 * std::f32::consts::TAU;
                let out = Vec3::new(turn.cos(), 0.0, turn.sin());
                let y = row as f32 * 0.05;
                at.push((out * 0.2 + Vec3::Y * y).to_array());
                normals.push(out.to_array());
                joints.push([u16::from(y > 1.0), 0, 0, 0]);
                if row + 1 < rows {
                    let (a, b) = (row * sides + side, row * sides + (side + 1) % sides);
                    indices.extend([a, a + sides, b, b, a + sides, b + sides]);
                }
            }
        }
        let count = at.len();
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, at)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            VertexAttributeValues::Uint16x4(joints),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_JOINT_WEIGHT,
            vec![[1.0f32, 0.0, 0.0, 0.0]; count],
        )
        .with_inserted_indices(Indices::U32(indices))
    }

    /// A level blade pointing along +X at height `y`, its hilt 0.7 m from
    /// the middle of something at `x`.
    fn blade(x: f32, y: f32, z: f32) -> (Vec3, Vec3) {
        let hilt = Vec3::new(x - 0.7, y, z);
        (hilt, hilt + Vec3::X)
    }

    #[test]
    fn a_blade_cuts_the_side_it_comes_from() {
        let post = post();
        let still = [Mat4::IDENTITY; 2];
        let skin = contact(
            &[&post],
            &still,
            blade(0.0, 1.2, 0.0),
            (Vec3::ZERO, 2.0),
            false,
        )
        .expect("met");
        assert!(skin.at.x < -0.15, "the near side: {:?}", skin.at);
        assert!((skin.at.y - 1.2).abs() < TOUCH);
    }

    #[test]
    fn a_blade_that_falls_short_is_slid_onto_the_target_at_its_own_height() {
        let post = post();
        let still = [Mat4::IDENTITY; 2];
        let short = blade(-3.0, 1.4, 0.8);
        let skin = contact(&[&post], &still, short, (Vec3::ZERO, 2.0), false).expect("slid");
        assert!(
            skin.at.x < -0.1 && (skin.at.y - 1.4).abs() < TOUCH,
            "{skin:?}"
        );
        // An attack's target is reached from 6.6 m.
        let edge = blade(-6.5, 1.4, 0.0);
        assert!(contact(&[&post], &still, edge, (Vec3::ZERO, 2.0), true).is_some());
        let far = blade(-6.7, 1.4, 0.0);
        assert!(contact(&[&post], &still, far, (Vec3::ZERO, 2.0), true).is_none());
    }

    #[test]
    fn a_raised_blade_is_lowered_to_the_chest_and_a_miss_cuts_only_at_the_end() {
        let post = post();
        let still = [Mat4::IDENTITY; 2];
        let body = (Vec3::ZERO, 2.0);
        let raised = blade(-2.0, 2.6, 0.0);
        let skin = contact(&[&post], &still, raised, body, false).expect("lowered");
        assert!((skin.at.y - 2.0 * CHEST).abs() < TOUCH, "{skin:?}");
        // This blade points straight down beside the target's feet.
        let hilt = Vec3::new(-1.0, 0.0, 0.0);
        let under = (hilt, hilt - Vec3::Y);
        assert!(contact(&[&post], &still, under, body, false).is_none());
    }

    #[test]
    fn a_contact_is_found_on_the_posed_skin_and_kept_in_the_bind_pose() {
        let post = post();
        // The upper half has moved 5 m along x, and the lower half has not.
        let posed = [
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::new(5.0, 0.0, 0.0)),
        ];
        let feet = Vec3::new(5.0, 0.0, 0.0);
        let skin =
            contact(&[&post], &posed, blade(5.0, 1.5, 0.0), (feet, 2.0), false).expect("met");
        assert_eq!(skin.joint, 1);
        assert!(
            skin.at.x < -0.15 && skin.at.x > -0.21,
            "bind pose: {:?}",
            skin.at
        );
    }

    fn path(start: Vec3, end: Vec3) -> Path {
        Path {
            blade: Entity::PLACEHOLDER,
            start,
            end,
            normal: Vec3::NEG_X,
            way: Vec3::Y,
            cut: 1,
            kills: false,
        }
    }

    #[test]
    fn a_cut_wraps_the_near_side_and_keeps_the_body_s_joints() {
        let post = post();
        let down = path(Vec3::new(-0.2, 1.2, 0.0), Vec3::new(-0.2, 0.8, 0.0));
        let cut = cut_mesh(&[Piece::from(&post)], &down).expect("skin is there");
        let got = parts(&cut).expect("a skinned mesh");
        let ends = got
            .at
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p[1]), h.max(p[1])));
        assert!(
            ends.0 < 0.8 && ends.0 > 0.65 && ends.1 > 1.2 && ends.1 < 1.35,
            "{ends:?}"
        );
        for (p, held) in got.at.iter().zip(got.joints) {
            assert!(p[0] < 0.0, "the far side is not cut: {p:?}");
            let out = Vec2::new(p[0], p[2]).length();
            assert!((out - 0.2 - LIFT).abs() < 1e-3, "off the skin: {out}");
            assert_eq!(held[0], u16::from(p[1] > 1.001));
        }
        assert!(
            got.at.len() < 80,
            "only the skin near the path: {}",
            got.at.len()
        );
    }

    /// How high the triangles of a cut reach.
    fn top_of(cut: &Mesh) -> f32 {
        let got = parts(cut).expect("a skinned mesh");
        got.at.iter().fold(f32::MIN, |top, p| top.max(p[1]))
    }

    #[test]
    fn a_cut_stops_at_a_bare_face_and_goes_over_a_helmet() {
        // Joint 1 holds the upper half of the post, and is the head here.
        let post = post();
        let head = [false, true];
        let bare = Piece {
            mesh: &post,
            face: Some(&head),
        };
        let across = path(Vec3::new(-0.2, 1.2, 0.0), Vec3::new(-0.2, 0.8, 0.0));
        let top = top_of(&cut_mesh(&[bare], &across).expect("the neck is cut"));
        assert!(top < 1.01, "the cut reaches the face: {top}");
        let high = path(Vec3::new(-0.2, 1.6, 0.0), Vec3::new(-0.2, 1.4, 0.0));
        assert!(cut_mesh(&[bare], &high).is_none(), "only the face is there");
        // The same skin as a helmet is cut.
        let top = top_of(&cut_mesh(&[Piece::from(&post)], &high).expect("a helmet"));
        assert!(top > 1.6, "{top}");

        let on = |piece, y| on_face(&[piece], Vec3::new(-0.2, y, 0.0));
        assert!(on(bare, 1.5) && !on(bare, 0.5));
        assert!(!on(Piece::from(&post), 1.5));
    }

    #[test]
    fn a_corner_belongs_to_the_head_when_the_head_holds_half_of_it() {
        let head = [false, true, true];
        assert!(is_head(&head, [0, 1, 2, 0], [0.4, 0.3, 0.3, 0.0]));
        assert!(!is_head(&head, [0, 1, 0, 0], [0.6, 0.4, 0.0, 0.0]));
        // A joint past the end of the list is not the head's.
        assert!(!is_head(&head, [9, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn a_helmet_is_no_part_of_the_bare_face() {
        let mut meshes = Assets::<Mesh>::default();
        let (skin, helmet) = (meshes.add(post()), meshes.add(post()));
        let face = BareFace {
            joints: vec![false, true],
            covers: vec![helmet.id()],
        };
        let ids = [skin.id(), helmet.id()];
        let faces = |face| -> Vec<bool> {
            pieces_of(&ids, &meshes, face)
                .iter()
                .map(|p| p.face.is_some())
                .collect()
        };
        assert_eq!(faces(Some(&face)), [true, false]);
        assert_eq!(faces(None), [false, false]);
    }

    #[test]
    fn droids_are_told_from_people_and_beasts() {
        for (clips, body_type, droid) in [
            ("/resources/anim/droid/battle", "battledroid", true),
            ("/resources/anim/creature/acklaydroid", "acklaydroid", true),
            ("/resources/anim/humanoid/bmnnew", "assassin", true),
            ("/resources/anim/humanoid/bmsnew", "bms", false),
            ("/resources/anim/creature/cat", "cat", false),
        ] {
            assert_eq!(is_droid(Some(clips), body_type), droid, "{body_type}");
        }
        assert!(!is_droid(None, "bfn"));
    }

    #[test]
    fn a_line_is_near_a_box_only_where_it_crosses_it() {
        let (low, high) = (Vec3::ZERO, Vec3::ONE);
        let half = Vec3::splat(0.5);
        assert!(crosses(
            half - Vec3::X * 2.0,
            half + Vec3::X * 2.0,
            low,
            high
        ));
        assert!(crosses(half, half + Vec3::Y * 9.0, low, high));
        assert!(
            !crosses(half - Vec3::X * 2.0, half - Vec3::X, low, high),
            "too short"
        );
        let past = Vec3::new(-1.0, 1.2, 0.5);
        assert!(!crosses(past, past + Vec3::X * 3.0, low, high), "over it");
    }

    #[test]
    fn a_path_grows_one_way_and_does_not_jump() {
        let at = |y: f32| Skin {
            at: Vec3::new(-0.2, y, 0.0),
            normal: Vec3::NEG_X,
            joint: 0,
        };
        let mut p = path(Vec3::new(-0.2, 1.0, 0.0), Vec3::new(-0.2, 1.0, 0.0));
        assert!(extend(&mut p, &at(0.9)));
        assert!(extend(&mut p, &at(0.7)));
        assert!(!extend(&mut p, &at(0.8)), "back over the cut");
        assert!(!extend(&mut p, &at(0.1)), "too far in one frame");
        assert_eq!(p.end.y, 0.7);
        assert!(extend(&mut p, &at(0.45)));
        assert!(!extend(&mut p, &at(0.35)), "longer than a cut gets");
    }

    #[test]
    fn a_cut_s_textures_are_clear_along_the_border() {
        for image in [burn_texture(), glow_texture()] {
            let data = image.data.as_ref().expect("pixels");
            let (w, h) = (TEXTURE_SIZE.0 as usize, TEXTURE_SIZE.1 as usize);
            let alpha = |x: usize, y: usize| data[(y * w + x) * 4 + 3];
            assert!((0..w).all(|x| alpha(x, 0) == 0 && alpha(x, h - 1) == 0));
            assert!((0..h).all(|y| alpha(0, y) == 0 && alpha(w - 1, y) == 0));
            assert!(alpha(w / 2, h / 2) > 180);
        }
    }

    #[test]
    fn only_a_swing_that_got_through_counts() {
        let (by, on) = (EntityId(1), EntityId(2));
        let slash = play::rotation::ability("abl.test.slash");
        let push = play::rotation::ability("abl.test.push");
        let mut world = sim::World::default();
        world.now = 1_000;
        world
            .abilities
            .push(sim::AbilityDef::instant(slash, 100, 450));
        let mut force = sim::AbilityDef::instant(push, 100, 450);
        force.attack = sim::resolve::Attack::Force;
        world.abilities.push(force);
        let used = |ability| sim::Event::Used {
            by,
            ability,
            at: 1_000,
        };
        let hit = |ability, on| sim::Event::Hit {
            by,
            on,
            ability,
            amount: 100,
            critical: false,
            shielded: false,
            absorbed: 0,
            periodic: false,
        };
        let blows = |world: &sim::World, marks: &mut BodyMarks| {
            marks.note(world, &mut SaberHits::default());
            std::mem::take(&mut marks.blows).len()
        };

        let mut marks = BodyMarks::default();
        world.events = vec![used(slash), hit(slash, on), hit(slash, on)];
        assert_eq!(blows(&world, &mut marks), 1, "one swing is one blow");
        world.events = vec![hit(slash, by)];
        assert_eq!(blows(&world, &mut marks), 0, "nobody cuts themselves");
        world.events = vec![used(push), hit(push, on)];
        assert_eq!(blows(&world, &mut marks), 0, "the Force does not cut");
        world.events = vec![
            used(slash),
            sim::Event::Blocked {
                by,
                on,
                ability: slash,
                amount: 10,
                perfect: false,
            },
        ];
        assert_eq!(blows(&world, &mut marks), 0, "a blocked blow does not cut");
        assert!(marks.swings[&by].spared.contains(&on), "nor does its swing");
        assert!(marks.was_blocked(by, on) && !marks.was_blocked(on, by));
        // A second later the same ability's bleed ticks.
        world.now = 2_000;
        world.events = vec![hit(slash, on)];
        assert_eq!(blows(&world, &mut marks), 0, "a bleed does not cut");
        world.events = vec![used(slash), hit(slash, on)];
        marks.note(&world, &mut SaberHits::default());
        assert!(!marks.was_blocked(by, on), "the next blow got through");
    }

    #[test]
    fn only_the_blow_that_kills_is_a_killing_blow() {
        let (by, on) = (EntityId(1), EntityId(2));
        let slash = play::rotation::ability("abl.test.slash");
        let mut world = sim::World::default();
        world.now = 1_000;
        world
            .abilities
            .push(sim::AbilityDef::instant(slash, 100, 450));
        let used = sim::Event::Used {
            by,
            ability: slash,
            at: 1_000,
        };
        let hit = |periodic| sim::Event::Hit {
            by,
            on,
            ability: slash,
            amount: 100,
            critical: false,
            shielded: false,
            absorbed: 0,
            periodic,
        };
        let blocked = sim::Event::Blocked {
            by,
            on,
            ability: slash,
            amount: 10,
            perfect: false,
        };
        let died = || sim::Event::Died { who: on };
        for (events, kills) in [
            (vec![used.clone(), hit(false)], false),
            (vec![used.clone(), hit(false), died()], true),
            // Something else did the last damage.
            (vec![used.clone(), hit(false), hit(true), died()], false),
            (vec![used.clone(), hit(false), blocked, died()], false),
        ] {
            let mut marks = BodyMarks::default();
            world.events = events;
            marks.note(&world, &mut SaberHits::default());
            assert_eq!(marks.blows.len(), 1);
            assert_eq!(marks.blows[0].kills, kills, "{:?}", world.events);
        }
    }
}
