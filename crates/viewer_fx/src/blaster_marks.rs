//! The burn a blaster bolt leaves on a character it hits. [`surface_marks`]
//! draws the same burn on walls, floors and objects.
//!
//! The effect is OpenHero's own. SWTOR shows sparks and a flash for an ordinary
//! shot and leaves no mark (`docs/LIGHTSABER-SLASH-MARKS.md`). The Blaster Marks
//! option on the Lightsabers & Blasters page turns it off.
//!
//! - A mark is a small charred hole with an uneven molten ring, soft soot and a
//!   few short streaks. The ring is orange for every colour of bolt. It cools as
//!   a lightsaber's cut does.
//! - The place comes from [`BoltHits::contacts`]. The skin is searched once for
//!   each bolt that hits, and the jolt of the body uses the same search.
//! - A mark is a copy of the body's own triangles around the hit, as a cut of
//!   [`body_marks`] is. The graphics card bends it with the body.
//! - A mark has one of three sizes ([`MarkSize`]). The gun and the attack decide
//!   it. The size only scales the mark.
//! - A bare face takes no mark, except from the shot that kills. A helmet, a mask
//!   and a droid's head do take marks.
//! - Every mark shares the same few textures and materials. A mark that cools
//!   changes to the next material, so nothing is painted or uploaded for it.
//!
//! [`body_marks`]: crate::body_marks
//! [`surface_marks`]: crate::surface_marks

use std::collections::{HashMap, VecDeque};
use std::f32::consts::TAU;

use bevy::ecs::system::SystemParam;
use bevy::image::ImageAddressMode;
use bevy::prelude::*;
use sim::AbilityDef;
use swtor_prep::combat::Activation;
use viewer::Game;
use viewer_bodies::SkinnedBody;

use crate::body_marks::{
    Bodies, CUT_SECS, FADE_SECS, GLOW_SECS, RANGE, layer_material, on_face, patch, pieces_of,
    spawn_layer,
};
use crate::bolt_hits::{BoltContact, BoltHits};
use crate::saber_marks::{self, BURN_ORDER, GLOW_ORDER, band, glow_colour, noise, paint};

/// How much larger or smaller than its size a mark can be, as a share.
const SIZE_SPREAD: f32 = 0.1;
/// An instant attack with one blow is a heavy shot from this damage coefficient
/// on. A whole basic attack has 1.0. High Impact Bolt has 1.97 and Quickdraw has
/// 2.51, while Quick Shot has 1.39 and Leg Shot has 0.86.
const HEAVY_COEFFICIENT: f32 = 1.6;
/// The most marks on one body, and on all of them. The oldest goes first.
const MOST_ON_ONE: usize = 12;
const MOST_MARKS: usize = 64;
/// The most marks made in one frame. Each one looks through the triangles of a
/// body.
const MOST_NEW: usize = 4;
/// How many different marks are painted.
pub(crate) const VARIANTS: u32 = 3;
/// How many colours the ring goes through as it cools.
const GLOW_STEPS: u32 = 32;
/// How many strengths the burn goes through as it fades.
const FADE_STEPS: u32 = 16;

/// How large a mark is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MarkSize {
    /// A shot of a blaster pistol.
    Small,
    /// A shot of a rifle or a sniper rifle, and each of the rapid shots of an
    /// assault cannon.
    Medium,
    /// Any other shot of an assault cannon, and a heavy shot of any gun.
    Large,
}

impl MarkSize {
    /// The size for a shot of the ability `def` from a body that holds the weapons
    /// `slots` (see `viewer_bodies::driven::weapon_slots`). `charged` says that it
    /// is a charged heavy attack.
    pub(crate) fn of(slots: &[(i64, i64)], def: Option<&AbilityDef>, charged: bool) -> Self {
        if charged || def.is_some_and(is_heavy) {
            return MarkSize::Large;
        }
        // Slots 2 and 4 hold a gun. The types are 2 for a pistol and 8 for an
        // assault cannon. A sniper rifle has the type of a rifle, which is 6.
        let gun = slots.iter().find(|(slot, _)| matches!(slot, 2 | 4));
        match gun {
            Some((_, 2)) => MarkSize::Small,
            Some((_, 8)) if def.is_some_and(|def| !is_rapid(def)) => MarkSize::Large,
            _ => MarkSize::Medium,
        }
    }

    /// Half the width of the mark, in metres. The ring is about half as wide as
    /// the mark, and the soot and the streaks fill the rest.
    pub(crate) fn half_width(self) -> f32 {
        match self {
            MarkSize::Small => 0.035,
            MarkSize::Medium => 0.05,
            MarkSize::Large => 0.08,
        }
    }

    /// How far under and over the hit skin is burned, in metres. A wider mark
    /// bends farther around a body.
    fn depth(self) -> f32 {
        self.half_width() * 1.2
    }

    /// A bolt that hits this close to an older mark of this size heats that mark
    /// again and makes no new one, in metres.
    pub(crate) fn same_spot(self) -> f32 {
        self.half_width() * 0.6
    }
}

/// Whether an attack fires many shots: a channel, or a burst of several blows.
fn is_rapid(def: &AbilityDef) -> bool {
    matches!(def.activation, Some(Activation::Channel { .. }))
        || !def.follow_ups.is_empty()
        || def.blows.is_some()
}

/// Whether an attack is a heavy shot. That is one with a cast time, such as
/// Snipe, or an instant one whose single blow is much stronger than a basic
/// attack.
fn is_heavy(def: &AbilityDef) -> bool {
    match def.activation {
        Some(Activation::Cast { ms }) if ms > 0 => true,
        _ => {
            !is_rapid(def)
                && def
                    .formula
                    .is_some_and(|f| f.coefficient >= HEAVY_COEFFICIENT)
        }
    }
}

/// One of the shared looks of a mark's layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Shade {
    /// The burn. 0 is its full strength.
    Burn(u32),
    /// The ring's glow. 0 is the hottest.
    Glow(u32),
}

/// The burn's look `age` seconds after the hit.
fn burn_shade(age: f32) -> Shade {
    let faded = ((age - (CUT_SECS - FADE_SECS)) / FADE_SECS).clamp(0.0, 1.0);
    Shade::Burn((faded * FADE_STEPS as f32).ceil() as u32)
}

/// The glow's look `age` seconds after the hit, or `None` once it is cold. It
/// cools fastest at first, so the first steps are the shortest.
fn glow_shade(age: f32) -> Option<Shade> {
    let share = (age / GLOW_SECS).max(0.0);
    (share < 1.0).then(|| Shade::Glow((share.sqrt() * GLOW_STEPS as f32) as u32))
}

impl Shade {
    fn colour(self) -> Color {
        match self {
            Shade::Burn(step) => {
                Color::linear_rgba(1.0, 1.0, 1.0, 1.0 - step as f32 / FADE_STEPS as f32)
            }
            Shade::Glow(step) => {
                let share = (step as f32 / GLOW_STEPS as f32).powi(2);
                let c = glow_colour(share * saber_marks::GLOW_SECS);
                Color::linear_rgb(c.x, c.y, c.z)
            }
        }
    }
}

/// What the marks are drawn with. Each part is made when it is first needed,
/// and then kept.
#[derive(Default)]
struct Paints {
    /// The burn and the glow of each variant.
    textures: Vec<(Handle<Image>, Handle<Image>)>,
    materials: HashMap<(u32, Shade), Handle<StandardMaterial>>,
}

impl Paints {
    fn material(
        &mut self,
        variant: u32,
        shade: Shade,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Handle<StandardMaterial> {
        if self.textures.is_empty() {
            self.textures = (0..VARIANTS)
                .map(|v| {
                    (
                        images.add(texture(v, burn_texel)),
                        images.add(texture(v, glow_texel)),
                    )
                })
                .collect();
        }
        let (burn, glow) = &self.textures[variant as usize];
        self.materials
            .entry((variant, shade))
            .or_insert_with(|| {
                let layer = match shade {
                    Shade::Burn(_) => layer_material(burn.clone(), AlphaMode::Blend, BURN_ORDER),
                    Shade::Glow(_) => layer_material(glow.clone(), AlphaMode::Add, GLOW_ORDER),
                };
                materials.add(StandardMaterial {
                    base_color: shade.colour(),
                    ..layer
                })
            })
            .clone()
    }
}

/// A mark on a body.
struct Mark {
    on: Entity,
    /// The joint that holds it most. A body that is dressed again gets new
    /// joints, and its marks go with the old ones.
    joint: Entity,
    /// Its middle, in the bind pose.
    at: Vec3,
    size: MarkSize,
    /// The killing shot made it on a body with a bare face. A later shot does not
    /// heat it again.
    last: bool,
    laid: f32,
    variant: u32,
    burn: (Entity, Shade),
    /// The glow has no shade once it is cold, and is hidden then.
    glow: (Entity, Option<Shade>),
}

impl Mark {
    fn remove(&self, commands: &mut Commands) {
        for entity in [self.burn.0, self.glow.0] {
            commands.entity(entity).try_despawn();
        }
    }

    /// Gives both layers the materials for the mark's age.
    fn cool(
        &mut self,
        commands: &mut Commands,
        paints: &mut Paints,
        now: f32,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) {
        let age = now - self.laid;
        let burn = burn_shade(age);
        if burn != self.burn.1 {
            self.burn.1 = burn;
            let material = paints.material(self.variant, burn, materials, images);
            commands
                .entity(self.burn.0)
                .try_insert(MeshMaterial3d(material));
        }
        let glow = glow_shade(age);
        if glow != self.glow.1 {
            self.glow.1 = glow;
            if let Some(shade) = glow {
                let material = paints.material(self.variant, shade, materials, images);
                commands
                    .entity(self.glow.0)
                    .try_insert((MeshMaterial3d(material), Visibility::Inherited));
            } else {
                commands.entity(self.glow.0).try_insert(Visibility::Hidden);
            }
        }
    }
}

/// The marks on every body, the oldest first.
#[derive(Resource, Default)]
pub struct BlasterMarks {
    marks: VecDeque<Mark>,
    paints: Paints,
    /// How many marks were made so far. It decides the look of the next one.
    made: u32,
}

impl BlasterMarks {
    /// How many marks there are on every body.
    pub fn len(&self) -> usize {
        self.marks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// Takes away the oldest mark when there is no room for another one on the
    /// body `on`.
    fn make_room(&mut self, commands: &mut Commands, on: Entity) {
        let on_it = self.marks.iter().filter(|m| m.on == on).count();
        let spent = if on_it >= MOST_ON_ONE {
            self.marks.iter().position(|m| m.on == on)
        } else {
            (self.marks.len() >= MOST_MARKS).then_some(0)
        };
        if let Some(mark) = spent.and_then(|i| self.marks.remove(i)) {
            mark.remove(commands);
        }
    }
}

/// How the mark with this number is turned, in radians, and its size as a share
/// of the usual one. The same number always gives the same answer.
pub(crate) fn turn_and_size(number: u32) -> (f32, f32) {
    let mut h = number.wrapping_add(1).wrapping_mul(0x9E37_79B1);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 13;
    let share = |bits: u32| (bits & 0xFFFF) as f32 / 65535.0;
    let size = 1.0 + SIZE_SPREAD * (share(h >> 16) * 2.0 - 1.0);
    (share(h) * TAU, size)
}

/// What it takes to draw the marks.
#[derive(SystemParam)]
pub struct Marker<'w, 's> {
    commands: Commands<'w, 's>,
    time: Res<'w, Time>,
    state: ResMut<'w, BlasterMarks>,
    bodies: Bodies<'w, 's>,
    skinned: Query<'w, 's, &'static SkinnedBody>,
    camera: Query<'w, 's, &'static GlobalTransform, With<viewer::MainCamera>>,
    alive: Query<'w, 's, (), With<Mesh3d>>,
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    images: ResMut<'w, Assets<Image>>,
}

impl Marker<'_, '_> {
    /// Cools the marks, takes away the ones that are over or whose body is
    /// gone, and makes one for each new contact. With `on` false it takes every
    /// mark away.
    fn step(&mut self, on: bool, contacts: &[BoltContact]) {
        let Self {
            commands,
            time,
            state,
            bodies,
            skinned,
            camera,
            alive,
            meshes,
            materials,
            images,
        } = self;
        let state = &mut **state;
        let now = time.elapsed_secs();
        let BlasterMarks { marks, paints, .. } = &mut *state;
        marks.retain_mut(|mark| {
            let over = now - mark.laid >= CUT_SECS;
            if !on || over || !alive.contains(mark.burn.0) || !bodies.places.contains(mark.joint) {
                mark.remove(commands);
                return false;
            }
            mark.cool(commands, paints, now, materials, images);
            true
        });
        if !on || contacts.is_empty() {
            return;
        }
        let eye = camera.iter().next().map(GlobalTransform::translation);
        let mut new = 0;
        for hit in contacts {
            let (at, body) = (hit.skin.bind_at, hit.body);
            if eye.is_some_and(|eye| eye.distance_squared(hit.skin.at) > RANGE * RANGE) {
                continue;
            }
            let Ok(dressed) = skinned.get(body) else {
                continue;
            };
            let Some((pieces, skin)) = bodies.skin(dressed) else {
                continue;
            };
            let bare = bodies.bare_face(dressed);
            let mut shown = pieces_of(&pieces, meshes, bare.as_ref());
            let face = bare.is_some() && on_face(&shown, at);
            if hit.kills {
                shown = pieces_of(&pieces, meshes, None);
            } else if face {
                // Only a helmet or a mask in front of the face takes the mark.
                shown.retain(|piece| piece.face.is_none());
                if shown.is_empty() {
                    continue;
                }
            }
            let old = state.marks.iter().position(|m| {
                m.on == body
                    && !m.last
                    && !(hit.kills && face)
                    && m.size >= hit.size
                    && m.at.distance(at) < m.size.same_spot()
            });
            if let Some(mut mark) = old.and_then(|i| state.marks.remove(i)) {
                mark.laid = now;
                mark.cool(commands, &mut state.paints, now, materials, images);
                state.marks.push_back(mark);
                continue;
            }
            let Some(normal) = hit.skin.bind_normal.try_normalize() else {
                continue;
            };
            if new >= MOST_NEW {
                continue;
            }
            new += 1;
            let (turn, spread) = turn_and_size(state.made);
            let along = Quat::from_axis_angle(normal, turn) * normal.any_orthonormal_vector();
            let half = hit.size.half_width() * spread;
            let reach = Vec3::new(half, half, hit.size.depth());
            let Some(mesh) = patch(&shown, (at, normal), along, reach) else {
                continue;
            };
            let mesh = meshes.add(mesh);
            state.make_room(commands, body);
            let variant = state.made % VARIANTS;
            state.made = state.made.wrapping_add(1);
            let mut layer = |shade, name| {
                let material = state.paints.material(variant, shade, materials, images);
                spawn_layer(commands, body, skin, &mesh, material, name)
            };
            let (burn, glow) = (Shade::Burn(0), Shade::Glow(0));
            let mark = Mark {
                on: body,
                joint: hit.skin.joint,
                at,
                size: hit.size,
                last: hit.kills && bare.is_some(),
                laid: now,
                variant,
                burn: (layer(burn, "blaster mark"), burn),
                glow: (layer(glow, "blaster mark glow"), Some(glow)),
            };
            state.marks.push_back(mark);
        }
    }
}

/// Marks the bodies where this frame's blaster bolts hit them.
pub fn mark_bolts(game: Option<Res<Game>>, bolts: Res<BoltHits>, mut marker: Marker) {
    let on = game.is_none_or(|g| g.menu.gameplay.graphics.blaster_marks);
    marker.step(on, &bolts.contacts);
}

/// A mark has about as many pixels to a centimetre as a lightsaber's cut.
pub(crate) const TEXTURE_SIZE: (u32, u32) = (64, 64);

/// One variant's texture for one layer.
fn texture(variant: u32, texel: fn(u32, f32, f32) -> [f32; 4]) -> Image {
    paint(TEXTURE_SIZE, ImageAddressMode::ClampToEdge, |u, v| {
        texel(variant, u, v)
    })
}

/// Where a point of the texture is: how far from the middle (1 at the nearest
/// point of the border), and how far around it, from 0 to 1.
fn around(u: f32, v: f32) -> (f32, f32) {
    let p = Vec2::new(u, v) * 2.0 - 1.0;
    (p.length(), p.y.atan2(p.x) / TAU + 0.5)
}

/// A charred hole with a ragged edge, soft soot around it and a few short
/// streaks that point outwards. It is clear along the whole border.
pub(crate) fn burn_texel(variant: u32, u: f32, v: f32) -> [f32; 4] {
    let seed = 20 + variant * 10;
    let (off, turn) = around(u, v);
    let ragged = 0.7 + 0.2 * noise(turn * 9.0, 0.0, 9, seed);
    let char = (band(off, ragged) * 2.6).min(1.0);
    let soot = 0.4 * band(off, 0.95);
    // Only the highest of these teeth become a streak, so there are few of
    // them. A streak is narrower farther out.
    let tooth = 0.5 + 0.5 * (turn * 30.0 * TAU).cos();
    let height = noise(turn * 30.0, 0.0, 30, seed + 1) * tooth;
    let streak = ((height - 0.4 - 0.9 * (off - 0.5).max(0.0)) / 0.2).clamp(0.0, 1.0);
    let streak = 0.85 * streak * ((0.95 - off) / 0.2).clamp(0.0, 1.0);
    let fine = noise(u * 20.0, v * 20.0, 20, seed + 3);
    let alpha = char.max(soot).max(streak) * (0.8 + 0.2 * fine);
    [0.05, 0.035, 0.03, alpha]
}

/// A lumpy, uneven ring with a soft halo. Its thick places are white and the
/// rest is orange, and the material's colour goes over both.
pub(crate) fn glow_texel(variant: u32, u: f32, v: f32) -> [f32; 4] {
    // With these numbers each variant has one or two thick places.
    let seed = 34 + variant * 10;
    let (off, turn) = around(u, v);
    let lump = noise(turn * 8.0, 0.0, 8, seed);
    let hot = ((lump - 0.6) / 0.25).clamp(0.0, 1.0);
    let ring = (off - 0.44 - 0.1 * noise(turn * 8.0, 0.0, 8, seed + 1)).abs();
    let whole = ((noise(turn * 11.0, 0.0, 11, seed + 2) - 0.15) / 0.35).clamp(0.0, 1.0);
    let whole = (0.3 + 0.7 * whole).max(hot);
    let fine = noise(turn * 24.0, off * 8.0, 24, seed + 3);
    let core = band(ring, 0.12 + 0.16 * lump * lump) * whole;
    let core = core * (0.6 + 0.4 * hot) * (0.75 + 0.25 * fine);
    let alpha = (core + 0.2 * band(ring, 0.4)).min(1.0);
    [1.0, 0.65 + 0.35 * hot, 0.35 + 0.65 * hot, alpha]
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use bevy::mesh::VertexAttributeValues;
    use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
    use play::{AbilityId, EntityId};
    use swtor_combat_data::appearance_script::EffResult;

    use super::*;
    use crate::body_marks::tests::post;
    use crate::skin_hit::SkinHit;

    /// Whether the option is on.
    #[derive(Resource)]
    struct On(bool);

    fn mark(on: Res<On>, bolts: Res<BoltHits>, mut marker: Marker) {
        marker.step(on.0, &bolts.contacts);
    }

    fn stage() -> App {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
            .init_resource::<BoltHits>()
            .init_resource::<BlasterMarks>()
            .insert_resource(On(true))
            .add_systems(Update, mark);
        app
    }

    /// Runs one frame that lasts `secs`, in which these bolts hit.
    fn frame(app: &mut App, secs: f32, contacts: Vec<BoltContact>) {
        let world = app.world_mut();
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(secs));
        world.resource_mut::<BoltHits>().contacts = contacts;
        app.update();
    }

    fn marks(app: &App) -> usize {
        app.world().resource::<BlasterMarks>().len()
    }

    /// How many layers of marks are drawn.
    fn layers(app: &mut App) -> usize {
        let world = app.world_mut();
        world
            .query_filtered::<&Visibility, With<viewer_bodies::dismember::SkinMark>>()
            .iter(world)
            .filter(|v| **v != Visibility::Hidden)
            .count()
    }

    /// A body whose only skin is the post, with the joints that hold it. It has
    /// no head.
    fn body(app: &mut App) -> (Entity, Vec<Entity>) {
        body_with(app, "Chest", |_| {})
    }

    /// The same body, whose upper half is held by a joint with the name `upper`.
    /// `dress` changes it before it is spawned.
    fn body_with(
        app: &mut App,
        upper: &str,
        dress: impl FnOnce(&mut SkinnedBody),
    ) -> (Entity, Vec<Entity>) {
        let world = app.world_mut();
        let joints: Vec<Entity> = (0..2)
            .map(|_| world.spawn(GlobalTransform::IDENTITY).id())
            .collect();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(post());
        let binds = SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY; 2]);
        let inverse_bindposes = world
            .resource_mut::<Assets<SkinnedMeshInverseBindposes>>()
            .add(binds);
        let skin = SkinnedMesh {
            inverse_bindposes,
            joints: joints.clone(),
        };
        let piece = world
            .spawn((Mesh3d(mesh), skin, InheritedVisibility::VISIBLE))
            .id();
        let mut look = skinned(vec![piece], joints.clone(), upper);
        dress(&mut look);
        let body = world.spawn((GlobalTransform::IDENTITY, look)).id();
        world.entity_mut(piece).insert(ChildOf(body));
        (body, joints)
    }

    /// A bolt that hit the post's -X side at the height `y`.
    fn hit((body, joints): &(Entity, Vec<Entity>), y: f32) -> BoltContact {
        let at = Vec3::new(-0.2, y, 0.0);
        let held = usize::from(y > 1.0);
        BoltContact {
            body: *body,
            by: EntityId(1),
            on: EntityId(2),
            ability: AbilityId(7),
            skin: SkinHit {
                at,
                bind_at: at,
                bind_normal: Vec3::NEG_X,
                skin_joint: held,
                joint: joints[held],
                bone: None,
            },
            way: Vec3::X,
            hue: None,
            result: EffResult::OK,
            blow: None,
            kills: false,
            size: MarkSize::Medium,
        }
    }

    /// The same bolt, as the one that kills the body.
    fn killing(foe: &(Entity, Vec<Entity>), y: f32) -> BoltContact {
        BoltContact {
            kills: true,
            ..hit(foe, y)
        }
    }

    /// The highest corner of the newest mark.
    fn top_of_newest(app: &App) -> f32 {
        let burn = app.world().resource::<BlasterMarks>().marks.back();
        let burn = burn.expect("a mark").burn.0;
        let mesh = &app.world().get::<Mesh3d>(burn).expect("drawn").0;
        let mesh = app.world().resource::<Assets<Mesh>>().get(mesh).unwrap();
        let Some(VertexAttributeValues::Float32x3(at)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("not a mark's mesh");
        };
        at.iter().fold(f32::MIN, |top, p| top.max(p[1]))
    }

    #[test]
    fn a_bare_face_burns_only_from_the_shot_that_kills() {
        let mut app = stage();
        // A look that is one model and a look with a head of its own.
        let whole = body_with(&mut app, "Head", |_| {});
        let dressed = body_with(&mut app, "Head", |look| {
            look.head_pieces = look.pieces.clone();
        });
        for foe in [whole, dressed] {
            let before = marks(&app);
            frame(&mut app, 0.016, vec![hit(&foe, 1.5)]);
            assert_eq!(marks(&app), before, "the face takes no mark");
            frame(&mut app, 0.016, vec![hit(&foe, 1.0)]);
            assert_eq!(marks(&app), before + 1, "the neck does");
            assert!(top_of_newest(&app) < 1.01, "the mark reaches the face");
            frame(&mut app, 0.016, vec![killing(&foe, 1.5)]);
            assert_eq!(marks(&app), before + 2, "the killing shot marks the face");
            assert!(top_of_newest(&app) > 1.5);
            // Later shots at the dead body neither add to it nor heat it again.
            let laid = |app: &App| {
                app.world()
                    .resource::<BlasterMarks>()
                    .marks
                    .back()
                    .unwrap()
                    .laid
            };
            let was = laid(&app);
            frame(&mut app, 0.1, vec![hit(&foe, 1.5)]);
            assert_eq!((marks(&app), laid(&app)), (before + 2, was));
        }
    }

    #[test]
    fn a_helmet_and_a_droid_s_head_take_marks() {
        let mut app = stage();
        // The game draws no head under a closed helmet.
        let helmet = body_with(&mut app, "Head", |look| {
            look.helmet_pieces = look.pieces.clone();
        });
        let droid = body_with(&mut app, "Head", |look| {
            look.body_type = "battledroid".into()
        });
        frame(&mut app, 0.016, vec![hit(&helmet, 1.5), hit(&droid, 1.5)]);
        assert_eq!(marks(&app), 2);
    }

    fn shot(attack: sim::resolve::Attack, coefficient: f32) -> AbilityDef {
        let mut def = AbilityDef::instant(AbilityId(7), 100, 3_000);
        def.attack = attack;
        def.formula = Some(sim::DamageFormula {
            coefficient,
            share: (0.0, 0.0),
            amount_modifier: 0.0,
            standard_health: 0.0,
            weapon: (0.0, 0.0),
            percent: 100,
        });
        def
    }

    #[test]
    fn the_gun_and_the_attack_decide_the_size() {
        use MarkSize::{Large, Medium, Small};
        use sim::resolve::Attack::{Ranged, Tech};
        use swtor_world::clipset::Weapon;
        let of = |weapon, def: Option<&AbilityDef>, charged| {
            MarkSize::of(&viewer_bodies::driven::weapon_slots(weapon), def, charged)
        };
        let single = shot(Ranged, 0.86);
        let mut burst = shot(Ranged, 1.0);
        burst.follow_ups = vec![100; 6];
        let mut channel = shot(Ranged, 1.05);
        channel.activation = Some(Activation::Channel {
            interval: 1_000,
            ticks: 4,
            ms: 3_000,
            at_once: true,
        });
        let mut snipe = shot(Tech, 1.74);
        snipe.activation = Some(Activation::Cast { ms: 1_500 });
        // High Impact Bolt has no cast time.
        let bolt = shot(Ranged, 1.97);
        for (weapon, one, many) in [
            (Weapon::Pistol, Small, Small),
            (Weapon::DualPistol, Small, Small),
            (Weapon::Rifle, Medium, Medium),
            (Weapon::Cannon, Large, Medium),
            // A droid with a gun built in holds no weapon.
            (Weapon::Unarmed, Medium, Medium),
        ] {
            assert_eq!(of(weapon, Some(&single), false), one, "{weapon:?}");
            assert_eq!(of(weapon, Some(&burst), false), many, "{weapon:?}");
            assert_eq!(of(weapon, Some(&channel), false), many, "{weapon:?}");
            assert_eq!(of(weapon, None, false), many, "{weapon:?}");
            assert_eq!(of(weapon, Some(&burst), true), Large, "{weapon:?}");
            assert_eq!(of(weapon, Some(&snipe), false), Large, "{weapon:?}");
            assert_eq!(of(weapon, Some(&bolt), false), Large, "{weapon:?}");
        }
    }

    /// Half the width of the newest mark, whose middle is at the height `y`. The
    /// texture is as wide as the mark, so a corner straight above or below the
    /// middle tells it.
    fn half_of_newest(app: &App, y: f32) -> f32 {
        let burn = app.world().resource::<BlasterMarks>().marks.back();
        let burn = burn.expect("a mark").burn.0;
        let mesh = &app.world().get::<Mesh3d>(burn).expect("drawn").0;
        let mesh = app.world().resource::<Assets<Mesh>>().get(mesh).unwrap();
        let (
            Some(VertexAttributeValues::Float32x3(at)),
            Some(VertexAttributeValues::Float32x2(uvs)),
        ) = (
            mesh.attribute(Mesh::ATTRIBUTE_POSITION),
            mesh.attribute(Mesh::ATTRIBUTE_UV_0),
        )
        else {
            panic!("not a mark's mesh");
        };
        let (p, uv) = at
            .iter()
            .zip(uvs)
            .find(|(p, _)| p[2].abs() < 1e-4 && (p[1] - y).abs() > 0.01)
            .expect("a corner above or below the middle");
        (p[1] - y).abs() / (Vec2::from_array(*uv) * 2.0 - 1.0).length()
    }

    #[test]
    fn a_mark_on_a_body_is_as_wide_as_its_size() {
        let mut app = stage();
        for size in [MarkSize::Small, MarkSize::Medium, MarkSize::Large] {
            let foe = body(&mut app);
            let contact = BoltContact {
                size,
                ..hit(&foe, 0.5)
            };
            frame(&mut app, 0.016, vec![contact]);
            let share = half_of_newest(&app, 0.5) / size.half_width();
            assert!(
                (share - 1.0).abs() < SIZE_SPREAD + 0.01,
                "{size:?}: {share}"
            );
        }
    }

    #[test]
    fn a_larger_shot_beside_a_smaller_mark_makes_its_own() {
        let mut app = stage();
        let foe = body(&mut app);
        let sized = |y, size| BoltContact {
            size,
            ..hit(&foe, y)
        };
        frame(&mut app, 0.016, vec![sized(0.5, MarkSize::Small)]);
        frame(&mut app, 0.016, vec![sized(0.51, MarkSize::Large)]);
        assert_eq!(marks(&app), 2);
        // A small shot into the large mark only heats it.
        frame(&mut app, 0.016, vec![sized(0.54, MarkSize::Small)]);
        assert_eq!(marks(&app), 2);
        assert!(MarkSize::Small < MarkSize::Medium && MarkSize::Medium < MarkSize::Large);
    }

    #[test]
    fn a_hit_makes_one_mark_at_the_place_it_hit() {
        let mut app = stage();
        let foe = body(&mut app);
        frame(&mut app, 0.0, vec![]);
        assert_eq!(marks(&app), 0, "no bolt, no mark");
        frame(&mut app, 0.016, vec![hit(&foe, 1.2)]);
        assert_eq!(marks(&app), 1);
        assert_eq!(layers(&mut app), 2, "the burn and the glow");

        let burn = app.world().resource::<BlasterMarks>().marks[0].burn.0;
        let on = app.world().get::<ChildOf>(burn).expect("on the body");
        assert_eq!(on.parent(), foe.0);
        let mesh = &app.world().get::<Mesh3d>(burn).expect("drawn").0;
        let mesh = app.world().resource::<Assets<Mesh>>().get(mesh).unwrap();
        let (
            Some(VertexAttributeValues::Float32x3(at)),
            Some(VertexAttributeValues::Float32x2(uvs)),
        ) = (
            mesh.attribute(Mesh::ATTRIBUTE_POSITION),
            mesh.attribute(Mesh::ATTRIBUTE_UV_0),
        )
        else {
            panic!("not a mark's mesh");
        };
        let place = Vec3::new(-0.2, 1.2, 0.0);
        let (middle, _) = at
            .iter()
            .zip(uvs)
            .find(|(_, uv)| Vec2::from(**uv).distance(Vec2::splat(0.5)) < 1e-3)
            .expect("the skin that was hit is the mark's middle");
        assert!(Vec3::from(*middle).distance(place) < 0.01);
        assert!(at.iter().all(|p| Vec3::from(*p).distance(place) < 0.2));
        assert!(at.len() < 50, "only the skin near the hit: {}", at.len());
    }

    #[test]
    fn without_the_option_there_are_no_marks() {
        let mut app = stage();
        let foe = body(&mut app);
        frame(&mut app, 0.016, vec![hit(&foe, 1.2)]);
        app.world_mut().resource_mut::<On>().0 = false;
        frame(&mut app, 0.016, vec![hit(&foe, 0.8)]);
        assert_eq!(marks(&app), 0);
        assert_eq!(layers(&mut app), 0, "turning it off clears the bodies");
    }

    #[test]
    fn two_hits_on_one_spot_are_one_hot_mark() {
        let mut app = stage();
        let foe = body(&mut app);
        frame(&mut app, 0.016, vec![hit(&foe, 1.2)]);
        frame(&mut app, GLOW_SECS + 0.1, vec![]);
        assert_eq!(layers(&mut app), 1, "the glow is cold");
        frame(&mut app, 0.016, vec![hit(&foe, 1.22)]);
        assert_eq!(marks(&app), 1);
        assert_eq!(layers(&mut app), 2, "it glows again");
        // The burn lasts from the second hit.
        frame(&mut app, CUT_SECS - 0.5, vec![]);
        assert_eq!(marks(&app), 1);
        frame(&mut app, 1.0, vec![]);
        assert_eq!((marks(&app), layers(&mut app)), (0, 0));
    }

    #[test]
    fn the_oldest_marks_make_room_for_new_ones() {
        let mut app = stage();
        let foe = body(&mut app);
        for i in 0..MOST_ON_ONE + 3 {
            frame(&mut app, 0.016, vec![hit(&foe, 0.1 + 0.1 * i as f32)]);
        }
        assert_eq!(marks(&app), MOST_ON_ONE);
        let lowest = app.world().resource::<BlasterMarks>().marks[0].at.y;
        assert!((lowest - 0.4).abs() < 1e-3, "three are gone: {lowest}");

        for _ in 0..MOST_MARKS / MOST_ON_ONE + 1 {
            let next = body(&mut app);
            for i in 0..MOST_ON_ONE {
                frame(&mut app, 0.001, vec![hit(&next, 0.1 + 0.1 * i as f32)]);
            }
        }
        assert_eq!(marks(&app), MOST_MARKS);
        assert_eq!(layers(&mut app), 2 * MOST_MARKS);
        // They share their textures and materials.
        let images = app.world().resource::<Assets<Image>>().len();
        assert_eq!(images, 2 * VARIANTS as usize);
        let most = VARIANTS * (GLOW_STEPS + FADE_STEPS + 1);
        let materials = app.world().resource::<Assets<StandardMaterial>>().len();
        assert!(materials <= most as usize, "{materials} materials");
    }

    #[test]
    fn one_frame_makes_only_a_few_marks() {
        let mut app = stage();
        let foe = body(&mut app);
        let volley = (0..10).map(|i| hit(&foe, 0.1 + 0.1 * i as f32)).collect();
        frame(&mut app, 0.016, volley);
        assert_eq!(marks(&app), MOST_NEW);
    }

    #[test]
    fn a_mark_goes_with_its_body_or_its_joints() {
        let mut app = stage();
        let (gone, dressed) = (body(&mut app), body(&mut app));
        frame(&mut app, 0.016, vec![hit(&gone, 1.2), hit(&dressed, 1.2)]);
        assert_eq!(marks(&app), 2);
        app.world_mut().entity_mut(gone.0).despawn();
        frame(&mut app, 0.016, vec![]);
        assert_eq!(marks(&app), 1);
        // A body that is dressed again gets new joints.
        app.world_mut().entity_mut(dressed.1[1]).despawn();
        frame(&mut app, 0.016, vec![]);
        assert_eq!((marks(&app), layers(&mut app)), (0, 0));
    }

    #[test]
    fn a_far_hit_leaves_no_mark() {
        let mut app = stage();
        let foe = body(&mut app);
        let eye = GlobalTransform::from_xyz(RANGE + 5.0, 0.0, 0.0);
        app.world_mut().spawn((viewer::MainCamera, eye));
        frame(&mut app, 0.016, vec![hit(&foe, 1.2)]);
        assert_eq!(marks(&app), 0);
    }

    #[test]
    fn a_mark_cools_and_then_fades() {
        assert_eq!(glow_shade(0.0), Some(Shade::Glow(0)));
        assert_eq!(
            glow_shade(GLOW_SECS - 0.01),
            Some(Shade::Glow(GLOW_STEPS - 1))
        );
        assert_eq!(glow_shade(GLOW_SECS), None);
        assert_eq!(burn_shade(CUT_SECS - FADE_SECS), Shade::Burn(0));
        assert_eq!(burn_shade(CUT_SECS), Shade::Burn(FADE_STEPS));
        let red = |step| Shade::Glow(step).colour().to_linear().red;
        assert!((1..GLOW_STEPS).all(|s| red(s) <= red(s - 1)));
    }

    #[test]
    fn marks_differ_and_the_same_number_gives_the_same_mark() {
        assert_eq!(turn_and_size(5), turn_and_size(5));
        for number in 0..200 {
            let (turn, size) = turn_and_size(number);
            assert!((0.0..=TAU).contains(&turn));
            assert!((size - 1.0).abs() <= SIZE_SPREAD + 1e-5);
            assert!((turn - turn_and_size(number + 1).0).abs() > 1e-4);
        }
    }

    #[test]
    fn the_textures_are_a_dark_hole_in_a_glowing_ring() {
        let (w, h) = (TEXTURE_SIZE.0 as usize, TEXTURE_SIZE.1 as usize);
        for variant in 0..VARIANTS {
            let (burn, glow) = (texture(variant, burn_texel), texture(variant, glow_texel));
            let alpha = |image: &Image, x: usize, y: usize| {
                image.data.as_ref().expect("pixels")[(y * w + x) * 4 + 3]
            };
            for image in [&burn, &glow] {
                assert!((0..w).all(|x| alpha(image, x, 0) == 0 && alpha(image, x, h - 1) == 0));
                assert!((0..h).all(|y| alpha(image, 0, y) == 0 && alpha(image, w - 1, y) == 0));
            }
            assert!(alpha(&burn, w / 2, h / 2) > 180);
            assert!(alpha(&glow, w / 2, h / 2) < 40);
            let brightest = (0..h)
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .map(|(x, y)| alpha(&glow, x, y))
                .max();
            assert!(brightest > Some(150), "{brightest:?}");
        }
    }

    /// A body with these pieces and a skeleton of two bones. The second one has the
    /// name `upper`.
    fn skinned(pieces: Vec<Entity>, joints: Vec<Entity>, upper: &str) -> SkinnedBody {
        use fmt_swtor::gr2::{Bone, Kind, Model};
        use fmt_swtor::jba::{Jba, RootMotion};

        let id = Mat4::IDENTITY.to_cols_array_2d();
        let skeleton = Model {
            kind: Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: [("Root", None), (upper, Some(0))]
                .map(|(name, parent)| Bone {
                    name: name.into(),
                    parent,
                    local: id,
                    inverse_bind: id,
                })
                .into(),
            attachments: vec![],
        };
        let clip = Arc::new(Jba {
            length: 1.0,
            fps: 1.0,
            frames: 1,
            bones: Vec::new(),
            root_motion: RootMotion::default(),
        });
        let map = viewer::model::match_bones(&skeleton, &clip);
        let set = viewer_bodies::AnimationSet {
            folder: "test".into(),
            rig: "test".into(),
            anim_path: None,
            actions: None,
            compiled: Arc::new(viewer::model::CompiledSkeleton::new(&skeleton)),
            skeleton: Arc::new(skeleton),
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
            rest_joint_transforms: Vec::new(),
            base_inverse_binds: Vec::new(),
        };
        SkinnedBody {
            set: Arc::new(set),
            joints,
            active_joints: Vec::new(),
            helper_joint: None,
            pieces,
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
}
