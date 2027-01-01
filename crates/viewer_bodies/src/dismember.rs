//! A lightsaber's killing blow that cuts a part off.
//!
//! Adapted from KJK's joint cuts (MIT, see `THIRD_PARTY_NOTICES.md`). SWTOR
//! has no such effect. The Dismemberment option on the Lightsabers & Blasters page turns it
//! on, and it is off by default.
//!
//! - About one killing blow in three cuts: the head, the waist, an arm, a
//!   forearm or a leg. The victim and the time of the blow decide it. Only
//!   the drawing changes, and the sim never knows.
//! - Only a lightsaber's own swing cuts. A thrown lightsaber, the Force and
//!   damage over time do not.
//! - Only an ordinary enemy is cut, and only one the story does not need
//!   ([`SceneCast`]). Nobody is cut before that is known.
//! - The ragdoll lets the part go, and every piece of clothing and skin is
//!   parted at that joint in the same frame. The wounds are closed by caps
//!   that glow and cool.
//! - The cut is flat: every triangle it goes through is split there, so both
//!   sides end in a straight edge.
//! - A body that revives, or that a scene uses, is whole again.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::mesh::{Indices, MeshVertexAttributeId, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use play::{AbilityId, EntityId};
use swtor_physics::driver::ragdoll::cut::{Cut, SkinnedMesh as Skin, Slice, Sliced, Wound};
use swtor_prep::combat::{Activation, Ms};
use swtor_story::scene_cast::SceneCast;
use viewer::atlas_char::CharacterDissolve;
use viewer::{CutsceneState, Game, PLAYER, SharedCatalog, SharedInstall, Walk, to_bevy};

use crate::driven::{CombatSoundEvent, CombatSoundQueue, DefeatRagdolls, Driven, Fall};
use crate::fx::ability_launches_projectile;
use crate::{Body, SkinnedBody};

/// The strongest rank that is cut: weak (2), standard (3) and strong (4).
/// Elites, champions and bosses stay whole.
const MOST_TOUGHNESS: u8 = 4;
/// How long a killing blow waits for its body to fall, in sim milliseconds.
/// A projectile's death is held until it lands.
const WAIT_MS: Ms = 5_000;
/// How long a wound glows, in seconds.
pub const GLOW_SECS: f32 = 3.0;
/// How fast a light part flies off, in metres a second.
const SPEED: f32 = 2.6;
/// How fast it turns, in radians a second.
const SPIN: f32 = 7.0;

/// A place a body is cut at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    Head,
    Waist,
    LeftArm,
    RightArm,
    LeftForearm,
    RightForearm,
    LeftLeg,
    RightLeg,
}

impl Place {
    /// Every place, with how often it is picked out of 100. The sim knows no
    /// hit location, so these shares are OpenHero's own.
    pub const ALL: [(Place, u64); 8] = [
        (Place::Head, 20),
        (Place::Waist, 14),
        (Place::LeftArm, 10),
        (Place::RightArm, 12),
        (Place::LeftForearm, 10),
        (Place::RightForearm, 16),
        (Place::LeftLeg, 9),
        (Place::RightLeg, 9),
    ];

    /// The ragdoll part that comes off (`SWTOR_PLAN`).
    pub fn part(self) -> &'static str {
        match self {
            Place::Head => "head",
            Place::Waist => "belly",
            Place::LeftArm => "upper arm left",
            Place::RightArm => "upper arm right",
            Place::LeftForearm => "forearm left",
            Place::RightForearm => "forearm right",
            Place::LeftLeg => "thigh left",
            Place::RightLeg => "thigh right",
        }
    }

    /// The skeleton joint the cut is at.
    fn joint(self) -> &'static str {
        match self {
            Place::Head => "Head",
            Place::Waist => "LowerBack",
            Place::LeftArm => "LeftShoulder",
            Place::RightArm => "RightShoulder",
            Place::LeftForearm => "LeftElbow",
            Place::RightForearm => "RightElbow",
            Place::LeftLeg => "LeftHip",
            Place::RightLeg => "RightHip",
        }
    }

    /// The joint the limb runs to from the cut.
    fn toward(self) -> Option<&'static str> {
        Some(match self {
            Place::Head => return None,
            Place::Waist => "Chest",
            Place::LeftArm => "LeftElbow",
            Place::RightArm => "RightElbow",
            Place::LeftForearm => "LeftWrist",
            Place::RightForearm => "RightWrist",
            Place::LeftLeg => "LeftKnee",
            Place::RightLeg => "RightKnee",
        })
    }

    /// How far from the joint a wound's middle can be, in metres.
    fn within(self) -> f32 {
        match self {
            Place::Head => 0.14,
            Place::Waist => 0.22,
            Place::LeftArm | Place::RightArm => 0.15,
            Place::LeftForearm | Place::RightForearm => 0.10,
            Place::LeftLeg | Place::RightLeg => 0.18,
        }
    }
}

/// A lightsaber's killing blow whose victim has not fallen yet.
#[derive(Debug, Clone, Copy)]
pub struct Kill {
    pub by: EntityId,
    pub at: Ms,
    /// The place to cut, whatever the roll says. For tests.
    pub forced: Option<Place>,
    /// What [`choose`] picked. `None` until it has looked.
    cut: Option<Chosen>,
}

/// Where a body is about to be cut.
#[derive(Debug, Clone, Copy)]
struct Chosen {
    place: Place,
    /// The skeleton joint of the cut.
    node: usize,
    /// The joints the two sides are left on.
    stump: u16,
    root: u16,
}

/// The killing blows that may still cut.
#[derive(Resource, Default)]
pub struct Kills {
    pub waiting: HashMap<EntityId, Kill>,
    making: HashMap<EntityId, Making>,
    used: HashMap<EntityId, (AbilityId, Ms)>,
}

/// The parted meshes of a body that is about to be cut. Parting them takes
/// 5 to 25 ms, so it is done on a worker while the blow is still on its way.
struct Making {
    limb: Arc<Vec<bool>>,
    task: Task<(Vec<Made>, Flat)>,
}

/// The flat cut of a body: a place on it, the way to the limb, how far the
/// limb's surface is, and whether the body is close beside it.
#[derive(Debug, Clone, Copy)]
struct Flat {
    at: Vec3,
    way: Vec3,
    reach: f32,
    gated: bool,
}

impl Flat {
    fn slice(&self) -> Slice {
        Slice {
            at: self.at.to_array(),
            way: self.way.to_array(),
            reach: self.reach,
            gated: self.gated,
        }
    }
}

/// How clean a cut came out, over every piece of the body.
#[derive(Debug, Clone, Copy, Default)]
pub struct Edge {
    /// How long the edges of the cut are together, in metres.
    pub length: f32,
    /// How much of that a cap closes, from 0 to 1.
    pub capped: f32,
    /// How far the edges are from the flat cut on average, in metres.
    pub off: f32,
}

/// One piece of a body, parted.
struct Made {
    piece: Entity,
    /// The mesh it was made from.
    of: AssetId<Mesh>,
    /// `None` when the cut does not go through it.
    parted: Option<Mesh>,
    caps: [Skin; 2],
    edge: Edge,
}

/// Everyone the story needs, once it has been read.
#[derive(Resource, Default)]
pub struct Cast(pub Option<Arc<OnceLock<SceneCast>>>);

/// A body with a part cut off: its pieces' whole meshes, and its wounds.
#[derive(Component)]
pub struct Severed {
    pub place: Place,
    /// Measured only for a kill with a forced place.
    pub edge: Edge,
    whole: Vec<(Entity, Handle<Mesh>)>,
    wounds: Option<Entity>,
}

/// A mark on a body's skin: a child of the body with a mesh of its own, held
/// by the same joints. The layers of one mark share their mesh.
#[derive(Component)]
pub struct SkinMark;

/// The caps over a body's wounds.
#[derive(Component)]
pub struct Wounds {
    on: Entity,
    laid: f32,
    /// The caps' own material, which glows and cools.
    pub material: Handle<StandardMaterial>,
    cold: bool,
}

/// A number from the victim and the time of the blow, the same every time.
fn roll(who: EntityId, at: Ms, salt: u64) -> u64 {
    let mut x = u64::from(who.0)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(at.wrapping_mul(0xD1B5_4A32_D192_ED03))
        .wrapping_add(salt);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// The places a blow cuts, the picked one first. The rest follow for a body
/// that cannot be cut there. `rate` is how many blows in a hundred cut, and
/// `heads` whether one can take a head off.
fn places(who: EntityId, kill: &Kill, rate: u32, heads: bool) -> Vec<Place> {
    if let Some(place) = kill.forced {
        return vec![place];
    }
    if roll(who, kill.at, 1) % 100 >= u64::from(rate) {
        return Vec::new();
    }
    let allowed: Vec<(Place, u64)> = Place::ALL
        .into_iter()
        .filter(|(place, _)| heads || *place != Place::Head)
        .collect();
    let all: u64 = allowed.iter().map(|(_, share)| share).sum();
    let mut left = roll(who, kill.at, 2) % all;
    let first = allowed
        .iter()
        .position(|(_, share)| {
            let here = left < *share;
            left = left.saturating_sub(*share);
            here
        })
        .unwrap_or(0);
    (0..allowed.len())
        .map(|i| allowed[(first + i) % allowed.len()].0)
        .collect()
}

/// Reads who the story needs, on a worker, the first time the option is on.
pub fn read_cast(
    game: Option<Res<Game>>,
    install: Option<Res<SharedInstall>>,
    catalog: Option<Res<SharedCatalog>>,
    mut cast: ResMut<Cast>,
) {
    let (Some(game), Some(install), Some(catalog)) = (game, install, catalog) else {
        return;
    };
    if cast.0.is_some() || !game.menu.gameplay.graphics.dismemberment {
        return;
    }
    let slot = Arc::new(OnceLock::new());
    cast.0 = Some(slot.clone());
    let (install, catalog) = (install.0.clone(), catalog.0.clone());
    let spawned = std::thread::Builder::new()
        .name("scene cast".into())
        .spawn(move || {
            tor_vfs::priority::background();
            let _ = slot.set(SceneCast::read(&install, &catalog));
        });
    if let Err(e) = spawned {
        warn!("dismemberment stays off: {e}");
    }
}

/// Takes the lightsaber kills out of a step of the sim. It runs after every
/// step, because each step drops the events of the one before.
pub fn note_kills(game: Option<Res<Game>>, mut kills: ResMut<Kills>, mut seen: Local<Option<Ms>>) {
    let Some(game) = game else {
        return;
    };
    // A conversation stops the sim and leaves its last events standing.
    let before = seen.replace(game.world.now);
    if before == Some(game.world.now) {
        return;
    }
    // The clock goes back when an area loads, and the units are new.
    if before.is_some_and(|b| b > game.world.now) || !game.menu.gameplay.graphics.dismemberment {
        *kills = Kills::default();
    }
    if game.menu.gameplay.graphics.dismemberment {
        kills.note(&game.world);
    }
}

impl Kills {
    fn note(&mut self, world: &sim::World) {
        // The last blow each unit took in this step, if a lightsaber swung it.
        let mut last: HashMap<EntityId, Option<EntityId>> = HashMap::new();
        for event in &world.events {
            match *event {
                sim::Event::Used { by, ability, at } => {
                    self.used.insert(by, (ability, at));
                }
                sim::Event::Hit {
                    by,
                    on,
                    ability,
                    amount,
                    ..
                } if amount > 0 => {
                    let swung = by != on && self.swung(world, by, ability);
                    last.insert(on, swung.then_some(by));
                }
                sim::Event::Died { who } => {
                    if let Some(Some(by)) = last.get(&who) {
                        let kill = Kill {
                            by: *by,
                            at: world.now,
                            forced: None,
                            cut: None,
                        };
                        self.waiting.insert(who, kill);
                    }
                }
                _ => {}
            }
        }
        self.used.retain(|_, (_, at)| *at + 60_000 > world.now);
        self.waiting.retain(|who, kill| {
            kill.at + WAIT_MS > world.now && world.unit(*who).is_some_and(|u| !u.alive())
        });
    }

    /// Whether a hit is the swing of a lightsaber in the hand.
    fn swung(&self, world: &sim::World, by: EntityId, ability: AbilityId) -> bool {
        let Some(def) = world.ability(ability) else {
            return false;
        };
        // An ability's damage over time comes after its swing.
        let lasts = match def.activation {
            Some(Activation::Cast { ms } | Activation::Channel { ms, .. }) => ms,
            None => 0,
        };
        world
            .unit(by)
            .is_some_and(|u| u.blade == sim::Blade::Lightsaber)
            && def.attack == sim::resolve::Attack::Melee
            && def.travel.is_none()
            && !ability_launches_projectile(ability)
            && self.used.get(&by).is_some_and(|(used, at)| {
                *used == ability && world.now <= at + lasts + 4 * sim::TICK
            })
    }
}

/// Whether the sim and the story both let this unit be cut.
fn may_cut(
    game: &Game,
    who: EntityId,
    cast: &SceneCast,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> bool {
    let Some(unit) = game.world.unit(who) else {
        return false;
    };
    if who == PLAYER
        || unit.alive()
        || !unit.hostile
        || unit.master.is_some()
        || unit.companion_brain.is_some()
        || unit.toughness > MOST_TOUGHNESS
    {
        return false;
    }
    let Some(record) = game.foe_records.get(&who) else {
        return false;
    };
    let placed = game.foe_spawners.get(&who);
    let kept = cast.keeps(
        install,
        catalog,
        record,
        placed.map(|(spawner, _)| spawner.as_str()),
        placed.and_then(|(_, encounter)| encounter.as_deref()),
    );
    if let Some(why) = kept {
        debug!("{record} stays whole: {why:?}");
    }
    kept.is_none()
}

/// Which joints of a body go with the skeleton joint `node`, skeleton first
/// and then each cloth's own. `None` when a cloth is held on both sides of
/// the cut: it would be drawn out between them.
fn limb_of(body: &SkinnedBody, node: usize) -> Option<Vec<bool>> {
    let bones = &body.set.skeleton.skeleton;
    let below = |mut at: usize| {
        for _ in 0..bones.len() {
            if at == node {
                return true;
            }
            match bones.get(at).and_then(|b| b.parent) {
                Some(up) => at = up as usize,
                None => return false,
            }
        }
        false
    };
    let mut limb: Vec<bool> = (0..bones.len()).map(below).collect();
    limb.resize(body.joints.len().max(bones.len()), false);
    for run in &body.cloth {
        let bound = &run.sim.bound;
        // The skeleton joint a joint of this cloth hangs from.
        let anchor = |mut at: usize| {
            for _ in 0..=bound.attached_bones.len() {
                match at.checked_sub(bound.base_bone_count) {
                    None => return Some(at),
                    Some(own) => at = bound.attached_bones.get(own)?.parent_idx,
                }
            }
            None
        };
        let mut pinned = bound
            .def
            .particles
            .iter()
            .filter(|p| p.is_pinned)
            .filter_map(|p| anchor(p.bone_idx))
            .map(|at| limb.get(at).copied().unwrap_or(false));
        let side = pinned.next();
        if side.is_some_and(|side| pinned.any(|other| other != side)) {
            return None;
        }
        // Two cloths can share a joint, so each is looked up in the body.
        for (own, joint) in run.joints.iter().enumerate() {
            let with_limb = anchor(bound.base_bone_count + own)
                .and_then(|at| limb.get(at).copied())
                .unwrap_or(false);
            if with_limb && let Some(at) = body.joints.iter().position(|j| j == joint) {
                limb[at] = true;
            }
        }
    }
    Some(limb)
}

/// The joints a cut leaves the two sides on: the nearest one above the cut
/// and the first of the limb, of those the body really has. The spine does
/// not hang from the pelvis, so a body cut at the waist is left on that.
fn ends_of(body: &SkinnedBody, place: Place, node: usize, limb: &[bool]) -> Option<(u16, u16)> {
    let bones = &body.set.skeleton.skeleton;
    let there = |at: &usize| body.joint(*at).is_some();
    let stump = if place == Place::Waist {
        bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case("Pelvis"))
            .filter(there)?
    } else {
        std::iter::successors(bones.get(node)?.parent, |up| {
            bones.get(*up as usize)?.parent
        })
        .map(|up| up as usize)
        .take(bones.len())
        .find(there)?
    };
    let root = (0..bones.len())
        .filter(|&i| limb[i])
        .find(there)
        .filter(|_| limb.get(node) == Some(&true))?;
    let root = Some(node).filter(there).unwrap_or(root);
    Some((u16::try_from(stump).ok()?, u16::try_from(root).ok()?))
}

/// Where this body can be cut, the first of `places` that can be.
fn chosen(body: &SkinnedBody, places: &[Place]) -> Option<Chosen> {
    places.iter().find_map(|&place| {
        let bones = &body.set.skeleton.skeleton;
        let node = bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(place.joint()))?;
        let limb = limb_of(body, node)?;
        let (stump, root) = ends_of(body, place, node, &limb)?;
        Some(Chosen {
            place,
            node,
            stump,
            root,
        })
    })
}

/// A mesh's skin, for cutting. `None` for a mesh without one.
fn skin_of(mesh: &Mesh) -> Option<Skin> {
    let (
        Ok(VertexAttributeValues::Float32x3(positions)),
        Ok(VertexAttributeValues::Uint16x4(joints)),
        Ok(VertexAttributeValues::Float32x4(weights)),
    ) = (
        mesh.try_attribute(Mesh::ATTRIBUTE_POSITION),
        mesh.try_attribute(Mesh::ATTRIBUTE_JOINT_INDEX),
        mesh.try_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT),
    )
    else {
        return None;
    };
    let indices = match mesh.try_indices_option().ok()? {
        Some(list) => list.iter().map(|i| i as u32).collect(),
        None => (0..positions.len() as u32).collect(),
    };
    Some(Skin {
        positions: positions.clone(),
        joints: joints.clone(),
        weights: weights.clone(),
        indices,
        ..Default::default()
    })
}

/// Whether [`add_corners`] knows how to go between two values of every
/// attribute of a mesh.
fn can_slice(mesh: &Mesh) -> bool {
    use VertexAttributeValues as V;
    mesh.attributes().all(|(attribute, values)| {
        attribute.id == Mesh::ATTRIBUTE_JOINT_INDEX.id
            || matches!(
                values,
                V::Float32(_) | V::Float32x2(_) | V::Float32x3(_) | V::Float32x4(_)
            )
    })
}

/// Adds the corners a slice made to one attribute of a mesh.
fn add_corners(
    id: MeshVertexAttributeId,
    values: &mut VertexAttributeValues,
    edges: &[(u32, u32, f32)],
) {
    use VertexAttributeValues as V;
    match values {
        V::Float32(v) => v.extend_from_slice(
            &edges
                .iter()
                .map(|&(a, b, t)| v[a as usize] + (v[b as usize] - v[a as usize]) * t)
                .collect::<Vec<_>>(),
        ),
        V::Float32x2(v) => {
            for &(a, b, t) in edges {
                let (a, b) = (Vec2::from(v[a as usize]), Vec2::from(v[b as usize]));
                v.push(a.lerp(b, t).to_array());
            }
        }
        V::Float32x3(v) => {
            for &(a, b, t) in edges {
                let (a, b) = (Vec3::from(v[a as usize]), Vec3::from(v[b as usize]));
                let mut to = a.lerp(b, t);
                if id == Mesh::ATTRIBUTE_NORMAL.id {
                    to = to.normalize_or(a);
                }
                v.push(to.to_array());
            }
        }
        V::Float32x4(v) => {
            for &(a, b, t) in edges {
                let (a, b) = (Vec4::from(v[a as usize]), Vec4::from(v[b as usize]));
                let mut to = a.lerp(b, t);
                if id == Mesh::ATTRIBUTE_TANGENT.id {
                    // The last value is the way the tangent turns, 1 or -1.
                    to = a
                        .truncate()
                        .lerp(b.truncate(), t)
                        .normalize_or(a.truncate())
                        .extend(a.w);
                }
                v.push(to.to_array());
            }
        }
        // The joints, which are written after this.
        V::Uint16x4(v) => v.resize(v.len() + edges.len(), [0; 4]),
        _ => {}
    }
}

/// A mesh's skin sliced: its triangles on both sides, and the skin with the
/// corners the slice made.
fn sliced(mesh: &Mesh, skin: Skin, flat: &Flat, limb: &dyn Fn(u16) -> bool) -> (Skin, Sliced) {
    if !can_slice(mesh) {
        let (stay, go) = skin.sides(limb);
        let edges = Vec::new();
        return (skin, Sliced { edges, stay, go });
    }
    let sliced = skin.slice(limb, &flat.slice());
    let mut skin = skin.with_corners(&sliced.edges);
    let all = sliced.stay.iter().chain(&sliced.go);
    skin.indices = all.flatten().copied().collect();
    (skin, sliced)
}

/// Where a body is sliced: across the line of the joints there, and where on
/// average the skin of its pieces passes from the one side to the other.
fn flat_of(
    joint: impl Fn(&str) -> Option<Vec3>,
    place: Place,
    (at, above): (Vec3, Vec3),
    skins: &[Skin],
    limb: &dyn Fn(u16) -> bool,
) -> Flat {
    let along = (at - above).normalize_or_zero();
    let on = place.toward().and_then(joint);
    let on = on.map_or(Vec3::ZERO, |to| (to - at).normalize_or_zero());
    let mut flat = Flat {
        at,
        way: (along + on).normalize_or(Vec3::Y),
        reach: place.within(),
        // The upper arm passes no other part of the body at the elbow.
        gated: !matches!(place, Place::LeftForearm | Place::RightForearm),
    };
    let slice = flat.slice();
    let mut passes: Vec<f32> = skins
        .iter()
        .flat_map(|s| s.crossings(limb, &slice))
        .collect();
    if !passes.is_empty() {
        let middle = passes.len() / 2;
        let (_, off, _) = passes.select_nth_unstable_by(middle, f32::total_cmp);
        flat.at += flat.way * off.clamp(-flat.reach * 0.5, flat.reach * 0.5);
    }
    flat
}

/// How clean the cut of one piece is.
fn edge_of(skin: &Skin, sliced: &Sliced, caps: &[Skin; 2], flat: &Flat) -> Edge {
    type Side = [[u32; 3]; 2];
    fn sides(points: &[[f32; 3]], t: &[u32; 3]) -> [Side; 3] {
        let p = t.map(|v| points[v as usize].map(f32::to_bits));
        [(0, 1), (1, 2), (2, 0)].map(|(a, b)| [p[a].min(p[b]), p[a].max(p[b])])
    }
    let of = |list: &[[u32; 3]]| -> HashSet<Side> {
        list.iter()
            .flat_map(|t| sides(&skin.positions, t))
            .filter(|s| s[0] != s[1])
            .collect()
    };
    let go = of(&sliced.go);
    let closed: HashSet<Side> = caps[0]
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|t| sides(&caps[0].positions, t))
        .collect();
    let mut edge = Edge::default();
    for side in of(&sliced.stay).intersection(&go) {
        let [a, b] = side.map(|p| Vec3::from_array(p.map(f32::from_bits)));
        let long = a.distance(b);
        edge.length += long;
        edge.off += long * (a.midpoint(b) - flat.at).dot(flat.way).abs();
        edge.capped += long * f32::from(u8::from(closed.contains(side)));
    }
    edge
}

/// The mesh with its two sides apart, each held by its own joints only.
/// `None` when nothing in it spans the cut.
fn part(mesh: &Mesh, skin: &Skin, sliced: &Sliced, cut: &Cut) -> Option<Mesh> {
    let (stay, go) = (&sliced.stay, &sliced.go);
    let stays = stay.len() * 3;
    let order: Vec<u32> = stay.iter().chain(go).flatten().copied().collect();
    // A corner both sides use gets a vertex for each, so they share none.
    let mut slots = vec![[u32::MAX; 2]; skin.positions.len()];
    let mut picks: Vec<(u32, bool)> = Vec::with_capacity(skin.positions.len());
    let list: Vec<u32> = order
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let goes = i >= stays;
            let slot = &mut slots[v as usize][usize::from(goes)];
            if *slot == u32::MAX {
                *slot = picks.len() as u32;
                picks.push((v, goes));
            }
            *slot
        })
        .collect();
    let mut changed = !sliced.edges.is_empty();
    let joints: Vec<[u16; 4]> = picks
        .iter()
        .map(|&(v, goes)| {
            let (joints, weights) = (skin.joints[v as usize], skin.weights[v as usize]);
            let bound = joints.map(|j| match ((cut.limb)(j), !goes) {
                (true, true) => cut.stump,
                (false, false) => cut.root,
                _ => j,
            });
            changed |= (0..4).any(|k| bound[k] != joints[k] && weights[k] > 0.0);
            bound
        })
        .collect();
    if !changed {
        return None;
    }
    let mut out = mesh.clone();
    if !sliced.edges.is_empty() {
        out.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, skin.weights.clone());
        for (attribute, values) in out.attributes_mut() {
            if attribute.id != Mesh::ATTRIBUTE_JOINT_WEIGHT.id {
                add_corners(attribute.id, values, &sliced.edges);
            }
        }
    }
    // Takes the picked vertices with everything they carry.
    let picks = picks.into_iter().map(|(v, _)| v).collect();
    out.try_insert_indices(Indices::U32(picks)).ok()?;
    out.try_duplicate_vertices().ok()?;
    out.insert_attribute(
        Mesh::ATTRIBUTE_JOINT_INDEX,
        VertexAttributeValues::Uint16x4(joints),
    );
    out.insert_indices(Indices::U32(list));
    Some(out)
}

/// The caps over the wounds a cut opens in one piece, on both sides.
///
/// A loop the cut made is always a wound. A loop the piece always had, such
/// as the end of a sleeve, is one only when it goes round the limb. The head
/// has eyes and a mouth close to its joint, so there it never is.
fn caps_of(skin: &Skin, sliced: &Sliced, cut: &Cut, at: Vec3, place: Place) -> [Skin; 2] {
    let (stays, goes) = skin.parts(&sliced.stay, &sliced.go, cut);
    let bits = |p: &[f32; 3]| p.map(f32::to_bits);
    let ours: HashSet<[u32; 3]> = stays.positions.iter().map(bits).collect();
    let shared: HashSet<[u32; 3]> = goes
        .positions
        .iter()
        .map(bits)
        .filter(|p| ours.contains(p))
        .collect();
    let wound = |corners: &[[f32; 3]], middle: [f32; 3]| {
        let middle = Vec3::from_array(middle);
        let off = |p: &[f32; 3]| Vec3::from_array(*p).distance(middle);
        // A loop far wider than the limb is a hem, not a wound.
        if corners.iter().map(off).fold(0.0, f32::max) > place.within() * 2.0 {
            return false;
        }
        let new = corners.iter().filter(|p| shared.contains(&bits(p))).count();
        if new * 2 >= corners.len() {
            return true;
        }
        let round = corners.iter().map(off).sum::<f32>() / corners.len() as f32;
        place != Place::Head && round >= place.within() * 0.35
    };
    let cap = |side: &Skin, slot: u16| {
        let at = Wound {
            at: at.to_array(),
            within: place.within(),
            slot,
        };
        side.caps_where(&at, &wound)
    };
    [cap(&stays, cut.stump), cap(&goes, cut.root)]
}

/// Starts parting a body's worn pieces on a worker. `None` when the body
/// cannot be cut there after all.
fn start(
    body: &SkinnedBody,
    chosen: &Chosen,
    measure: bool,
    skins: &Query<(&Mesh3d, &SkinnedMesh)>,
    meshes: &Assets<Mesh>,
) -> Option<Making> {
    let limb = Arc::new(limb_of(body, chosen.node)?);
    let bones = body.set.skeleton.skeleton.clone();
    let rest: Vec<Vec3> = body
        .inverse_bind
        .iter()
        .map(|m| m.inverse().w_axis.truncate())
        .collect();
    let at = rest.get(chosen.node).copied().unwrap_or_default();
    let pieces: Vec<(Entity, AssetId<Mesh>, Mesh)> = body
        .pieces
        .iter()
        .filter_map(|&piece| {
            let of = skins.get(piece).ok()?.0.id();
            Some((piece, of, meshes.get(of)?.clone()))
        })
        .collect();
    let (chosen, with) = (*chosen, limb.clone());
    let task = AsyncComputeTaskPool::get().spawn(async move {
        let in_limb = |j: u16| with.get(usize::from(j)).copied().unwrap_or(false);
        let cut = Cut {
            limb: &in_limb,
            stump: chosen.stump,
            root: chosen.root,
        };
        let joint = |name: &str| {
            let at = bones.iter().position(|b| b.name.eq_ignore_ascii_case(name));
            rest.get(at?).copied()
        };
        let above = rest
            .get(usize::from(chosen.stump))
            .copied()
            .unwrap_or_default();
        let (pieces, skins): (Vec<_>, Vec<Skin>) = pieces
            .into_iter()
            .filter_map(|p| skin_of(&p.2).map(|skin| (p, skin)))
            .unzip();
        let flat = flat_of(joint, chosen.place, (at, above), &skins, &in_limb);
        let made = pieces
            .into_iter()
            .zip(skins)
            .map(|((piece, of, mesh), skin)| {
                let (skin, sliced) = sliced(&mesh, skin, &flat, &in_limb);
                let parted = part(&mesh, &skin, &sliced, &cut);
                let caps = caps_of(&skin, &sliced, &cut, at, chosen.place);
                let edge = if measure {
                    edge_of(&skin, &sliced, &caps, &flat)
                } else {
                    Edge::default()
                };
                Made {
                    piece,
                    of,
                    parted,
                    caps,
                    edge,
                }
            })
            .collect();
        (made, flat)
    });
    Some(Making { limb, task })
}

/// One mesh of every cap. Pieces worn over each other are cut at the same
/// place, so each cap lies a little outside the last.
fn caps_mesh(caps: &[Skin]) -> Option<Mesh> {
    let mut all = Skin::default();
    for (layer, cap) in caps.iter().filter(|c| !c.indices.is_empty()).enumerate() {
        let first = all.positions.len() as u32;
        let out = 0.0004 * (1 + layer % 12) as f32;
        all.positions.extend(
            cap.positions
                .iter()
                .zip(&cap.normals)
                .map(|(p, n)| (Vec3::from_array(*p) + Vec3::from_array(*n) * out).to_array()),
        );
        all.normals.extend(&cap.normals);
        all.uvs.extend(&cap.uvs);
        all.joints.extend(&cap.joints);
        all.weights.extend(&cap.weights);
        all.indices.extend(cap.indices.iter().map(|i| i + first));
    }
    if all.indices.is_empty() {
        return None;
    }
    Some(
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, all.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, all.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, all.uvs)
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            VertexAttributeValues::Uint16x4(all.joints),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, all.weights)
        .with_inserted_indices(Indices::U32(all.indices)),
    )
}

/// The char of a wound that has cooled.
const CHAR: LinearRgba = LinearRgba::rgb(0.004, 0.003, 0.0025);

/// The wound's colour `age` seconds after the cut: near white, then orange,
/// then charred. Values above 1 bloom.
fn glow(age: f32) -> LinearRgba {
    let left = (1.0 - age / GLOW_SECS).clamp(0.0, 1.0);
    LinearRgba::rgb(
        CHAR.red + 7.0 * left * left,
        CHAR.green + 2.6 * left.powi(3),
        CHAR.blue + 0.9 * left.powi(5),
    )
}

/// The glow from a cap's middle to its rim, which is the hottest.
fn glow_texture() -> Image {
    const WIDE: usize = 64;
    let data = (0..WIDE)
        .flat_map(|i| {
            let u = i as f32 / (WIDE - 1) as f32;
            let v = ((0.18 + 0.82 * u.powi(3)) * 255.0) as u8;
            [v, v, v, 255]
        })
        .collect();
    Image::new(
        Extent3d {
            width: WIDE as u32,
            height: 1,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    )
}

/// Puts a body's whole meshes back and takes its wounds away.
fn make_whole(commands: &mut Commands, root: Entity, severed: &Severed) {
    for (piece, mesh) in &severed.whole {
        if let Ok(mut piece) = commands.get_entity(*piece) {
            piece.try_insert(Mesh3d(mesh.clone()));
        }
    }
    if let Some(Ok(mut wounds)) = severed.wounds.map(|w| commands.get_entity(w)) {
        wounds.try_despawn();
    }
    if let Ok(mut root) = commands.get_entity(root) {
        root.try_remove::<Severed>();
    }
}

/// Makes a body whole before it is posed when a scene uses it, or when it
/// was dressed again and its new pieces are not cut.
pub fn mend(
    mut commands: Commands,
    cutscene: Res<CutsceneState>,
    mut ragdolls: ResMut<DefeatRagdolls>,
    bodies: Query<(Entity, &Body, Option<&Severed>), With<SkinnedBody>>,
) {
    if ragdolls.count() == 0 {
        return;
    }
    for (root, body, severed) in &bodies {
        if !ragdolls.is_severed(body.0) {
            continue;
        }
        let staged = cutscene.active
            && (cutscene.primary_npc == Some(root) || cutscene.saved_npcs.contains_key(&root));
        if staged || severed.is_none() {
            ragdolls.remove(body.0);
            if let Some(severed) = severed {
                make_whole(&mut commands, root, severed);
            }
        }
    }
}

/// The way the floor around `at` faces, from its height at four places
/// around it. It is level where there is no floor, a ledge or a wall.
fn floor_faces(area: &viewer::collision::Collision, at: Vec3) -> Vec3 {
    const REACH: f32 = 1.0;
    let rise = |way: Vec3| {
        let height = |to: Vec3| {
            area.floor_y_near(viewer::bevy_to_area(at + to), 1.0)
                .filter(|y| (y - at.y).abs() <= 1.0)
        };
        match (height(way * REACH), height(-way * REACH)) {
            (Some(a), Some(b)) => (a - b) / (2.0 * REACH),
            _ => 0.0,
        }
    };
    Vec3::new(-rise(Vec3::X), 1.0, -rise(Vec3::Z)).normalize()
}

/// Decides which of the new kills cut, and where, before the bodies fall.
/// A body that is to be cut falls as a ragdoll, and any other with its own
/// death animation. With Animated Deaths on, a body that loses its head or an
/// arm starts its death animation too, and goes limp as it drops.
pub fn choose(
    game: Res<Game>,
    cutscene: Res<CutsceneState>,
    (install, catalog, cast): (
        Option<Res<SharedInstall>>,
        Option<Res<SharedCatalog>>,
        Res<Cast>,
    ),
    mut kills: ResMut<Kills>,
    mut ragdolls: ResMut<DefeatRagdolls>,
    walk: Res<Walk>,
    bodies: Query<(
        &SkinnedBody,
        &Body,
        Option<&Driven>,
        Has<Severed>,
        &Transform,
    )>,
    (skins, meshes): (Query<(&Mesh3d, &SkinnedMesh)>, Res<Assets<Mesh>>),
) {
    if !kills.making.is_empty() {
        let Kills {
            waiting, making, ..
        } = &mut *kills;
        making.retain(|who, _| waiting.contains_key(who));
    }
    // Nobody is cut during a scene, not even by a blow from just before it.
    if cutscene.active && !kills.waiting.is_empty() {
        kills.waiting.clear();
    }
    if kills.waiting.values().all(|k| k.cut.is_some()) {
        return;
    }
    // Nor before the story's cast is known.
    let known = cast.0.as_ref().and_then(|c| c.get());
    let (Some(install), Some(catalog), Some(cast)) = (install, catalog, known) else {
        kills.waiting.retain(|_, k| k.cut.is_some());
        return;
    };
    let graphics = game.menu.gameplay.graphics;
    let Kills {
        waiting, making, ..
    } = &mut *kills;
    waiting.retain(|who, kill| {
        if kill.cut.is_some() {
            return true;
        }
        let places = places(
            *who,
            kill,
            graphics.dismemberment_rate(),
            graphics.decapitation,
        );
        if places.is_empty() || !may_cut(&game, *who, cast, &install.0, &catalog.0) {
            return false;
        }
        let body = bodies.iter().find(|(_, body, ..)| body.0 == *who);
        let Some((body, _, Some(driven), false, place)) = body else {
            return false;
        };
        if driven.sets().creature {
            return false;
        }
        kill.cut = chosen(body, &places);
        let started = kill.cut.and_then(|cut| {
            let measure = kill.forced.is_some();
            start(body, &cut, measure, &skins, &meshes)
        });
        if let Some(started) = started {
            making.insert(*who, started);
            let up = floor_faces(&walk.collision, place.translation);
            // Without a leg or its hips a body cannot play its death.
            let stands = !matches!(
                kill.cut.map(|c| c.place),
                Some(Place::Waist | Place::LeftLeg | Place::RightLeg)
            );
            let acted = stands && graphics.animated_deaths;
            ragdolls.falls.insert(*who, Fall { up, acted });
            return true;
        }
        false
    });
}

/// Cuts the bodies whose killing blow has just thrown them down, and makes
/// those that got up again whole. Runs after the bodies are posed.
pub fn dismember(
    mut commands: Commands,
    time: Res<Time>,
    game: Res<Game>,
    mut kills: ResMut<Kills>,
    mut ragdolls: ResMut<DefeatRagdolls>,
    bodies: Query<(
        Entity,
        &SkinnedBody,
        &Body,
        Option<&Severed>,
        Option<&Children>,
    )>,
    (skins, marks, cut_ones): (
        Query<(&Mesh3d, &SkinnedMesh)>,
        Query<&Mesh3d, With<SkinMark>>,
        Query<(), With<Severed>>,
    ),
    (mut meshes, mut materials, mut images): (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<StandardMaterial>>,
        ResMut<Assets<Image>>,
    ),
    mut sounds: ResMut<CombatSoundQueue>,
    mut texture: Local<Option<Handle<Image>>>,
) {
    if kills.waiting.is_empty() && ragdolls.falls.is_empty() && cut_ones.is_empty() {
        return;
    }
    // A blow that has waited too long cuts no more, so its body no longer
    // falls as a ragdoll. It was out of sight all that time.
    if !ragdolls.falls.is_empty() {
        let late: Vec<EntityId> = ragdolls
            .falls
            .keys()
            .filter(|who| !kills.waiting.contains_key(who) && !ragdolls.is_active(**who))
            .copied()
            .collect();
        for who in late {
            ragdolls.falls.remove(&who);
        }
    }
    for (root, body, who, severed, children) in &bodies {
        let who = who.0;
        if let Some(severed) = severed {
            if !ragdolls.is_severed(who) {
                make_whole(&mut commands, root, severed);
            }
            continue;
        }
        if !ragdolls.is_active(who) {
            continue;
        }
        let Some((kill, cut)) = kills.waiting.get(&who).and_then(|k| Some((*k, k.cut?))) else {
            continue;
        };
        // The meshes are nearly always ready before the blow lands. The body
        // falls whole until they are.
        if kills
            .making
            .get(&who)
            .is_some_and(|m| !m.task.is_finished())
        {
            continue;
        }
        let made = kills.making.remove(&who);
        let made = made.map(|m| (m.limb, block_on(m.task)));
        // A body dressed again since then has other meshes, and starts over.
        let same = |made: &(Vec<Made>, Flat)| {
            made.0.iter().all(|m| {
                skins
                    .get(m.piece)
                    .is_ok_and(|(mesh, _)| mesh.0.id() == m.of)
            })
        };
        let Some((limb, (made, flat))) = made.filter(|(_, made)| same(made)) else {
            match start(body, &cut, kill.forced.is_some(), &skins, &meshes) {
                Some(making) => {
                    kills.making.insert(who, making);
                }
                None => {
                    kills.waiting.remove(&who);
                }
            }
            continue;
        };
        kills.waiting.remove(&who);
        let Chosen {
            place,
            stump,
            root: limb_root,
            ..
        } = cut;
        let Some((ragdoll_part, _)) = ragdolls.part_named(who, place.part()) else {
            continue;
        };
        // Across the striker's line, so the part does not hide behind its
        // own body, and up.
        let spot = |id| game.world.unit(id).map(|u| to_bevy(u.position));
        let line = spot(who).unwrap_or_default() - spot(kill.by).unwrap_or_default();
        let line = Vec3::new(line.x, 0.0, line.z).normalize_or(Vec3::Z);
        let hand = if roll(who, kill.at, 3).is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        let side = line.cross(Vec3::Y) * hand;
        let way = (side * 0.75 + line * 0.35 + Vec3::Y * 0.6).normalize();
        if !ragdolls.sever(who, ragdoll_part, way * SPEED, line * hand * SPIN) {
            continue;
        }

        let cuts = &swtor_combat_data::combat_audio::SABER_CUTS;
        let sound = cuts[(roll(who, kill.at, 4) % cuts.len() as u64) as usize];
        let at = spot(who).unwrap_or_default();
        let layers = sound.layers.iter();
        sounds
            .0
            .extend(layers.map(|layer| CombatSoundEvent::one_shot(layer, at, sound.gain)));

        let in_limb = |j: u16| limb.get(usize::from(j)).copied().unwrap_or(false);
        let cut = Cut {
            limb: &in_limb,
            stump,
            root: limb_root,
        };
        let mut whole = Vec::new();
        let mut caps = Vec::new();
        let mut held = None;
        let mut edge = Edge::default();
        for made in made {
            let Ok((mesh3d, skinned)) = skins.get(made.piece) else {
                continue;
            };
            held.get_or_insert_with(|| skinned.clone());
            caps.extend(made.caps);
            edge.length += made.edge.length;
            edge.off += made.edge.off;
            edge.capped += made.edge.capped;
            if let Some(parted) = made.parted {
                whole.push((made.piece, mesh3d.0.clone()));
                let parted = meshes.add(parted);
                commands.entity(made.piece).try_insert(Mesh3d(parted));
            }
        }
        // The marks on the skin are small, and get no caps. Their own meshes
        // change, because the killing blow's mark still grows.
        let mut parted_marks = HashSet::new();
        for mark in children.into_iter().flatten() {
            let Ok(mesh3d) = marks.get(*mark) else {
                continue;
            };
            if !parted_marks.insert(mesh3d.0.id()) {
                continue;
            }
            let parted = meshes.get(&mesh3d.0).and_then(|m| {
                let (skin, sliced) = sliced(m, skin_of(m)?, &flat, &in_limb);
                part(m, &skin, &sliced, &cut)
            });
            if let Some(parted) = parted
                && let Some(mut mesh) = meshes.get_mut(&mesh3d.0)
            {
                *mesh = parted;
            }
        }
        let wounds = held.zip(caps_mesh(&caps)).map(|(skinned, mesh)| {
            let texture = texture
                .get_or_insert_with(|| images.add(glow_texture()))
                .clone();
            let material = materials.add(StandardMaterial {
                base_color: glow(0.0).into(),
                base_color_texture: Some(texture),
                // The viewer draws a lit material with a copy of its own
                // (`viewer::uber`), which would keep the first colour.
                unlit: true,
                cull_mode: None,
                ..default()
            });
            commands
                .spawn((
                    Name::new("lightsaber wound"),
                    Wounds {
                        on: root,
                        laid: time.elapsed_secs(),
                        material: material.clone(),
                        cold: false,
                    },
                    Mesh3d(meshes.add(mesh)),
                    MeshMaterial3d(material),
                    skinned,
                    Transform::IDENTITY,
                    Visibility::Inherited,
                    NotShadowCaster,
                    NoFrustumCulling,
                    ChildOf(root),
                ))
                .id()
        });
        edge.off /= edge.length.max(1e-6);
        edge.capped /= edge.length.max(1e-6);
        commands.entity(root).try_insert(Severed {
            place,
            edge,
            whole,
            wounds,
        });
        info!("dismemberment: {place:?} of #{}", who.0);
    }
}

/// Cools the wounds, and hides those of a body that is fading away.
pub fn cool(
    time: Res<Time>,
    mut wounds: Query<(&mut Wounds, &mut Visibility)>,
    fading: Query<&CharacterDissolve>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (mut wound, mut shown) in &mut wounds {
        let want = if fading.get(wound.on).is_ok_and(|d| d.fade > 0.3) {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        shown.set_if_neq(want);
        if wound.cold {
            continue;
        }
        let age = time.elapsed_secs() - wound.laid;
        if let Some(mut material) = materials.get_mut(&wound.material) {
            material.base_color = glow(age).into();
        }
        if age >= GLOW_SECS {
            wound.cold = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOE: EntityId = EntityId(9);
    const SWING: AbilityId = AbilityId(5);

    /// A tube along Y from 0 to 1, open at both ends. Joint 0 holds the lower
    /// half and joint 1 the upper, with a shared ring in the middle.
    fn tube() -> Mesh {
        const AROUND: u32 = 12;
        let (mut at, mut joints, mut weights, mut list) = (vec![], vec![], vec![], vec![]);
        for ring in 0..5u32 {
            for i in 0..AROUND {
                let turn = i as f32 / AROUND as f32 * std::f32::consts::TAU;
                at.push([turn.cos() * 0.1, ring as f32 * 0.25, turn.sin() * 0.1]);
                joints.push([0u16, 1, 0, 0]);
                let up = [0.0, 0.0, 0.5, 1.0, 1.0][ring as usize];
                weights.push([1.0 - up, up, 0.0, 0.0f32]);
                if ring < 4 {
                    let (a, b) = (ring * AROUND + i, ring * AROUND + (i + 1) % AROUND);
                    let (c, d) = (a + AROUND, b + AROUND);
                    list.extend([a, c, b, b, c, d]);
                }
            }
        }
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, at)
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            VertexAttributeValues::Uint16x4(joints),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights)
        .with_inserted_indices(Indices::U32(list))
    }

    /// The tube cut flat across at a height no ring of it is at.
    const ACROSS: Flat = Flat {
        at: Vec3::new(0.0, 0.43, 0.0),
        way: Vec3::Y,
        reach: 0.12,
        gated: true,
    };

    #[test]
    fn a_parted_mesh_has_no_triangle_held_by_both_sides() {
        let mesh = tube();
        let skin = skin_of(&mesh).expect("a skin");
        let cut = Cut {
            limb: &|j| j == 1,
            stump: 0,
            root: 1,
        };
        let whole = mesh
            .clone()
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[1.0, 0.0, 0.0]; 60])
            .with_inserted_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[0.0, 1.0, 0.0, -1.0]; 60]);
        let (skin, cuts) = sliced(&whole, skin, &ACROSS, cut.limb);
        let parted = part(&whole, &skin, &cuts, &cut).expect("parted");
        let Some(VertexAttributeValues::Float32x4(tangents)) =
            parted.attribute(Mesh::ATTRIBUTE_TANGENT)
        else {
            panic!("no tangents");
        };
        assert!(tangents.iter().all(|t| t[3] == -1.0));
        let parted = skin_of(&parted).expect("a skin");
        assert_eq!(tangents.len(), parted.positions.len());
        // Each of the 24 triangles the cut goes through became three.
        assert_eq!(parted.indices.len(), (96 + 48) * 3);
        let mut seen = [0, 0];
        for t in parted.indices.chunks_exact(3) {
            let sides: HashSet<bool> = t
                .iter()
                .flat_map(|&v| (0..4).map(move |k| (v as usize, k)))
                .filter(|&(v, k)| parted.weights[v][k] > 0.0)
                .map(|(v, k)| parted.joints[v][k] == 1)
                .collect();
            assert_eq!(sides.len(), 1, "a triangle is held by both sides");
            seen[usize::from(sides.contains(&true))] += 1;
        }
        assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
        // A piece on one side only keeps the mesh it has.
        let none = Cut {
            limb: &|j| j == 7,
            stump: 0,
            root: 7,
        };
        let far = Flat {
            at: Vec3::Y * 9.0,
            ..ACROSS
        };
        let (skin, cuts) = sliced(&mesh, skin_of(&mesh).unwrap(), &far, none.limb);
        assert!(part(&mesh, &skin, &cuts, &none).is_none());
    }

    #[test]
    fn a_cut_is_capped_on_both_sides_and_far_openings_are_not() {
        let mesh = tube();
        let skin = skin_of(&mesh).expect("a skin");
        let cut = Cut {
            limb: &|j| j == 1,
            stump: 0,
            root: 1,
        };
        let (skin, cuts) = sliced(&mesh, skin, &ACROSS, cut.limb);
        for place in [Place::Head, Place::LeftForearm] {
            let caps = caps_of(&skin, &cuts, &cut, Vec3::new(0.0, 0.5, 0.0), place);
            // The cut is one straight ring, closed all the way round.
            let edge = edge_of(&skin, &cuts, &caps, &ACROSS);
            assert!((edge.length - 0.62).abs() < 0.02, "{edge:?}");
            assert!(edge.off < 1e-6, "{edge:?}");
            assert!((edge.capped / edge.length - 1.0).abs() < 1e-4, "{edge:?}");
            for (cap, slot) in caps.iter().zip([0u16, 1]) {
                assert!(!cap.indices.is_empty(), "{place:?}");
                assert!(cap.joints.iter().all(|j| j[0] == slot));
                assert!(cap.positions.iter().all(|p| (p[1] - 0.5).abs() < 0.3));
            }
            assert!(caps_mesh(&caps).is_some());
        }
        assert!(caps_mesh(&[]).is_none());
    }

    #[test]
    fn the_rate_is_kept_and_every_allowed_place_is_picked() {
        for (rate, heads) in [(33, true), (33, false), (100, true), (1, false)] {
            let mut first: HashMap<Place, u32> = HashMap::new();
            let mut cuts = 0;
            for at in 0..10_000 {
                let kill = Kill {
                    by: PLAYER,
                    at: at * 100,
                    forced: None,
                    cut: None,
                };
                let picked = places(FOE, &kill, rate, heads);
                if let Some(place) = picked.first() {
                    cuts += 1;
                    *first.entry(*place).or_default() += 1;
                    let kinds = picked.iter().collect::<HashSet<_>>().len();
                    assert_eq!(kinds, if heads { 8 } else { 7 });
                    assert!(heads || !picked.contains(&Place::Head));
                }
            }
            let want = rate as i32 * 100;
            assert!((cuts - want).abs() <= 200, "{rate}%: {cuts}");
            assert_eq!(first.len(), if heads { 8 } else { 7 }, "{first:?}");
        }
        assert_eq!(Place::ALL.iter().map(|(_, share)| share).sum::<u64>(), 100);
    }

    /// The kills noted when this blade kills with this ability, `late` ms
    /// after its use.
    fn noted(blade: sim::Blade, late: Ms, change: impl Fn(&mut sim::AbilityDef)) -> usize {
        let mut world = sim::World::default();
        let mut player = sim::Unit::new(PLAYER, 1_000, [0; 3], false);
        player.blade = blade;
        let mut foe = sim::Unit::new(FOE, 1_000, [0, 100, 0], true);
        foe.hp = 0;
        world.units = vec![player, foe];
        let mut def = sim::AbilityDef::instant(SWING, 10, 450);
        change(&mut def);
        world.abilities = vec![def];
        let mut kills = Kills::default();
        world.now = 10_000;
        world.events = vec![sim::Event::Used {
            by: PLAYER,
            ability: SWING,
            at: world.now,
        }];
        kills.note(&world);
        world.now += late;
        world.events = vec![
            sim::Event::Hit {
                by: PLAYER,
                on: FOE,
                ability: SWING,
                amount: 10,
                critical: false,
                shielded: false,
                absorbed: 0,
                periodic: false,
            },
            sim::Event::Died { who: FOE },
        ];
        kills.note(&world);
        kills.waiting.len()
    }

    #[test]
    fn only_a_lightsabers_own_swing_is_noted() {
        use sim::Blade::{Lightsaber, Melee};
        assert_eq!(noted(Lightsaber, 0, |_| {}), 1);
        assert_eq!(noted(Melee, 0, |_| {}), 0);
        // Burning long after the swing.
        assert_eq!(noted(Lightsaber, 6_000, |_| {}), 0);
        // A Force power.
        let force = |d: &mut sim::AbilityDef| d.attack = sim::resolve::Attack::Force;
        assert_eq!(noted(Lightsaber, 0, force), 0);
    }

    #[test]
    fn a_wound_cools_to_black() {
        assert!(glow(0.0).red > 1.0);
        assert!(glow(1.0).red < glow(0.0).red);
        assert_eq!(glow(GLOW_SECS), CHAR);
    }
}
