//! The fan of light a lightsaber leaves when it is swung fast.
//!
//! In the films a blade moves a long way while one frame of film is exposed,
//! and shows as a solid white wedge with a coloured rim. SWTOR has no such
//! effect. The Lightsaber Smear option on the Lightsabers & Blasters page turns it on.
//!
//! - The blade itself is drawn as it always is. The fan is one more shape
//!   in the blade's own look, solid white with a soft glow in the blade's
//!   colour, from where the blade is to where it was
//!   [`SHUTTER`] seconds before. It has the same length in time at any frame
//!   rate.
//! - Only the turn of a blade makes a fan. A character who runs or leaps with
//!   a still blade has none, because the blade's places are kept from the
//!   body and not from the world.
//! - The fan comes in with the speed of the turn, so a blade that is carried
//!   or held in a guard has none.
//! - A fan is flat, so it would be a thin line from its edge. Crossed planes
//!   along the blade come in as the camera nears that view, and give it the
//!   width of a blade from there too.
//! - The game's own lightsaber attacks leave a coloured trail. A body whose
//!   blades have smears does not show it, because the two would overlap.
//! - Every fan has a mesh of its own, sorted from the middle of its blade, so
//!   it is drawn over the blade's glow and under its core from every side.
//!   The fans share a material for each draw order. A fan's place among the
//!   blade's parts and its length come from the blade's own core. Nothing is
//!   built while no blade swings.
//! - A fan stays out of the bloom amounts in the frame's alpha, as the blade's
//!   own glow does. If its white middle bloomed, that would wash the colour
//!   out of the rim.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::math::bounding::Aabb3d;
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology, VertexAttributeValues};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use play::EntityId;
use swtor_combat_data::fx_hue::FxHueTable;
use viewer::{MainCamera, SharedInstall};
use viewer_bodies::SkinnedBody;
use viewer_bodies::driven::WeaponFxAnchor;
use viewer_bodies::fx::FxId;

use crate::fx::{BladeQuad, FxInstance, FxParticleSystem};
use crate::saber_marks::BLADE_LENGTH;

/// How much time a fan covers, in seconds: how long a film camera's shutter is
/// open for one frame.
pub const SHUTTER: f64 = 1.0 / 48.0;
/// How fast a blade has to turn for its fan to start to show, and to show in
/// full, in radians a second.
const TURN: (f32, f32) = (12.0, 17.0);
/// How the game's own blade (`all_lightsaber_dynamic`) fades out, read from
/// its core's and its glow's textures and the size they are drawn at.
#[derive(Debug, Clone, Copy)]
struct Fade {
    /// How far off, in metres.
    at: f32,
    /// How much of the solid core covers it.
    core: f32,
    /// How bright the glow is there, which picks its colour from the blade's
    /// gradient, and how much of what is behind it shows no more.
    bright: f32,
    cover: f32,
}

const fn fade(at: f32, core: f32, bright: f32, cover: f32) -> Fade {
    Fade {
        at,
        core,
        bright,
        cover,
    }
}

/// Away from the blade's middle, to its side.
const SIDE: [Fade; 9] = [
    fade(0.0, 1.0, 0.55, 1.0),
    fade(0.010, 0.95, 0.45, 1.0),
    fade(0.018, 0.4, 0.35, 1.0),
    fade(0.032, 0.03, 0.2, 0.98),
    fade(0.049, 0.0, 0.07, 0.75),
    fade(0.061, 0.0, 0.035, 0.5),
    fade(0.072, 0.0, 0.015, 0.32),
    fade(0.084, 0.0, 0.005, 0.17),
    fade(0.1, 0.0, 0.0, 0.0),
];
/// Along the blade, which is as long on every hilt, from below the hilt's `fx_saber` point to past the tip.
const ALONG: [Fade; 16] = [
    fade(-0.045, 0.0, 0.0, 0.0),
    fade(-0.023, 0.0, 0.03, 0.3),
    fade(-0.013, 0.05, 0.07, 0.54),
    fade(-0.003, 0.5, 0.15, 0.9),
    fade(0.007, 1.0, 0.5, 1.0),
    fade(0.05, 1.0, 0.5, 1.0),
    fade(0.1, 1.0, 0.5, 1.0),
    fade(0.16, 1.0, 0.5, 1.0),
    fade(1.05, 1.0, 0.5, 1.0),
    fade(1.06, 0.88, 0.3, 1.0),
    fade(1.072, 0.45, 0.15, 0.9),
    fade(1.082, 0.12, 0.08, 0.7),
    fade(1.092, 0.02, 0.04, 0.5),
    fade(1.102, 0.0, 0.02, 0.34),
    fade(1.112, 0.0, 0.01, 0.18),
    fade(1.125, 0.0, 0.0, 0.0),
];
/// How bright the game draws the glow beside its gradient's own colour, and
/// how bright the core. Values above 1 bloom.
const GLOW: f32 = 2.25;
const CORE: f32 = 1.0;
/// How solid the oldest edge of a fan is beside the newest.
const OLDEST: f32 = 1.0;
/// How far up the blade the glow behind the oldest edge takes to reach its
/// full width, in metres, and how much of the width it has at the hilt.
const FLARE: (f32, f32) = (0.16, 0.2);
/// The standard blade's planes, which [`ALONG`] was read from: where they
/// start and how long they are, in metres up the blade.
/// `trace_9_smear_sorts_between_glow_and_core` checks them.
const PLANE: (f32, f32) = (-0.1025, 1.275);
/// How many planes cross along a blade, the fan's own among them, evenly
/// turned around it.
const PLANES: usize = 5;
/// The planes cross at the oldest edge and at every this many edges after it.
const CROSS_EVERY: usize = 5;
/// How far the camera is out of the fan's own plane when the crossed planes
/// are gone, and when they show in full, as the sine of the angle.
const EDGE_ON: (f32, f32) = (0.35, 0.1);
/// How far a crossed plane is turned to the camera when it starts to show,
/// and when it shows in full, as a cosine. The plane that is turned to it most
/// is always past the second.
const TURNED: (f32, f32) = (0.6, 0.9);
/// The same for how far the camera looks across the blade and not along it,
/// as a sine. Down the blade the planes would show as a star.
const ACROSS: (f32, f32) = (0.15, 0.4);
/// The widest turn one slice of a fan covers, in radians.
const SLICE: f32 = 0.08;
/// The most slices in one fan.
const MOST_SLICES: usize = 32;
/// Blades further than this from the camera have no fan, in metres.
const RANGE: f32 = 40.0;
/// How long a blade has been lit before it has a fan, in seconds. It grows
/// out of its hilt in this time.
const IGNITE_SECS: f64 = 0.25;
/// A blade that turns further than this in one frame was put there, by a
/// change of clip for example, in radians.
const JUMP: f32 = 2.6;

/// The material of a fan: a plain unlit one that does not bloom.
pub type SmearMaterial = ExtendedMaterial<StandardMaterial, SmearExt>;

/// Keeps a fan's opacity out of the frame's bloom amounts. See
/// [`viewer::upgrades::effect_alpha_channel_blend`].
#[derive(Asset, AsBindGroup, TypePath, Debug, Clone, Default)]
pub struct SmearExt {}

impl MaterialExtension for SmearExt {
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        viewer::upgrades::effect_alpha_channel_blend(descriptor);
        Ok(())
    }
}

/// A blade at one moment, measured from the body that holds it.
#[derive(Debug, Clone, Copy)]
struct Pose {
    /// In seconds. An `f32` is too coarse for a fan after some hours.
    at: f64,
    hilt: Vec3,
    /// The way it points.
    way: Vec3,
}

/// A blade's colours: its core's, and its glow's from the dimmest to the
/// brightest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colours {
    pub core: Vec3,
    pub glow: [Vec3; 9],
}

/// What a fan takes from its blade's own core.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shape {
    /// Where the fan is drawn among the blade's parts, in half steps of the
    /// draw order. It is just before the core. On a blade that has its glow
    /// drawn over its core, it is just after the glow.
    order: i32,
    /// Where the planes start and how long they are, in metres up the blade.
    plane: (f32, f32),
}

impl Shape {
    /// The standard blade (`all_lightsaber_dynamic`).
    const STANDARD: Shape = Shape {
        order: 1,
        plane: PLANE,
    };

    /// Reads the shape from the planes of a blade. The narrowest one that
    /// stands along the blade is its core. `None` when there is no blade.
    fn read(quads: impl Iterator<Item = (BladeQuad, i32)>) -> Option<Self> {
        let mut blade: Vec<(BladeQuad, i32)> = quads
            .filter(|(q, _)| {
                let up = (q.local_tip - q.local_base).normalize_or_zero();
                up.y > 0.99 && Vec2::new(q.local_base.x, q.local_base.z).length() < 0.05
            })
            .collect();
        let long = |q: &BladeQuad| q.local_tip.y - q.local_base.y;
        // A light on the hilt is short beside the blade.
        let longest = blade.iter().map(|(q, _)| long(q)).fold(0.0, f32::max);
        blade.retain(|(q, _)| long(q) > longest * 0.6);
        let wide = |(q, order): &(BladeQuad, i32)| (q.side.length(), *order);
        let by_width = |a: &(BladeQuad, i32), b: &(BladeQuad, i32)| {
            let ((a, x), (b, y)) = (wide(a), wide(b));
            a.total_cmp(&b).then(x.cmp(&y))
        };
        let (core, order) = blade.iter().copied().min_by(by_width)?;
        let (_, glow) = blade.iter().copied().max_by(by_width)?;
        let (order, glow) = (order.clamp(-10, 10), glow.clamp(-10, 10));
        Some(Shape {
            order: if glow < order {
                glow * 2 - 1
            } else {
                order * 2 + 1
            },
            plane: (core.local_base.y, long(&core)),
        })
    }

    /// Where a place on the standard blade is on this one.
    fn along(&self, at: f32) -> f32 {
        self.plane.0 + (at - PLANE.0) / PLANE.1 * self.plane.1
    }

    /// The middle of the planes, which they are sorted from.
    fn middle(&self) -> f32 {
        self.plane.0 + self.plane.1 * 0.5
    }

    /// The bias that draws the fan there. A whole step of the draw order is a
    /// bias of 0.05.
    fn bias(order: i32) -> f32 {
        -(order as f32) * 0.025
    }
}

/// A lit blade that is followed.
struct Blade {
    since: f64,
    colours: Colours,
    /// The last shape its planes had. Some blades flicker, and draw no plane
    /// for a frame.
    shape: Option<Shape>,
    /// The newest last. The first may be older than the fan.
    poses: VecDeque<Pose>,
}

/// The blades that are followed, and what is drawn.
#[derive(Resource, Default)]
pub struct SaberSmears {
    blades: HashMap<Entity, Blade>,
    drawn: Vec<Drawn>,
    /// One material for each [`Shape::order`].
    materials: HashMap<i32, Handle<SmearMaterial>>,
    fans_buf: Fans,
    edges_buf: Vec<Pose>,
    lit: HashSet<Entity>,
    /// Who holds the lit blades.
    holders: HashSet<EntityId>,
    /// How many fans the last frame drew, and the fastest turn it saw.
    pub fans: usize,
    pub fastest: f32,
}

impl SaberSmears {
    /// Whether this body's blades have smears, so that the trails the game
    /// draws behind its attacks would lie over them.
    pub fn replaces_trails_of(&self, body: EntityId) -> bool {
        self.holders.contains(&body)
    }
}

/// An entity that draws one fan. It is kept for the next swing.
struct Drawn {
    entity: Entity,
    mesh: Handle<Mesh>,
    order: i32,
    shown: bool,
}

/// The corners of one fan's mesh.
#[derive(Default)]
struct Fans {
    at: Vec<[f32; 3]>,
    colours: Vec<[f32; 4]>,
    indices: Vec<u32>,
    /// Where the fan is sorted from: the middle of the live blade.
    middle: Vec3,
    shape: Option<Shape>,
}

/// A blade's colours in the game's own gradient for it, as its glow and its
/// core are coloured: by how bright they are.
pub fn colours_of(hues: Option<&FxHueTable>, anchor: &WeaponFxAnchor) -> Colours {
    let name = anchor.hue_name.as_deref().unwrap_or(&anchor.weapon_color);
    let curve = hues.and_then(|h| h.get(name).or_else(|| h.get(&anchor.weapon_color)));
    let at = |bright: f32| {
        let colour = curve.map(|c| Vec4::from_array(c.sample(bright)).truncate());
        colour
            .filter(|c| c.is_finite())
            .unwrap_or(Vec3::new(0.0, 0.1, 0.6).lerp(Vec3::ONE, bright))
    };
    Colours {
        core: at(1.0) * CORE,
        glow: std::array::from_fn(|i| at(i as f32 / 8.0) * GLOW),
    }
}

impl Colours {
    fn glow(&self, bright: f32) -> Vec3 {
        let at = bright.clamp(0.0, 1.0) * 8.0;
        let low = (at as usize).min(7);
        self.glow[low].lerp(self.glow[low + 1], at - low as f32)
    }

    /// The colour, and how solid it is, where two fades meet.
    fn shade(&self, a: Fade, b: Fade, solid: f32) -> [f32; 4] {
        let core = a.core * b.core;
        let glow = self.glow(a.bright.min(b.bright));
        let cover = (a.cover * b.cover).max(core);
        glow.lerp(self.core, core).extend(cover * solid).to_array()
    }
}

impl Blade {
    fn new(now: f64, colours: Colours) -> Self {
        Blade {
            since: now,
            colours,
            shape: None,
            poses: VecDeque::new(),
        }
    }

    /// Takes in where the blade is now.
    fn follow(&mut self, pose: Pose) {
        if self
            .poses
            .back()
            .is_some_and(|last| pose.at <= last.at || last.way.angle_between(pose.way) > JUMP)
        {
            self.poses.clear();
        }
        self.poses.push_back(pose);
        // One pose from before the fan is kept, to find where it starts.
        while self
            .poses
            .get(1)
            .is_some_and(|next| next.at <= pose.at - SHUTTER)
        {
            self.poses.pop_front();
        }
    }

    /// How fast the blade turned over the shutter window, in radians a second,
    /// or `None` if the blade has not been tracked long enough for a fan.
    fn turn_rate(&self) -> Option<f32> {
        let newest = *self.poses.back()?;
        let from = newest.at - SHUTTER;
        let mut turned = 0.0;
        let mut covered = 0.0;
        for (a, b) in self.poses.iter().zip(self.poses.iter().skip(1)) {
            let angle = a.way.angle_between(b.way);
            let start = ((from - a.at) / (b.at - a.at)).clamp(0.0, 1.0) as f32;
            turned += angle * (1.0 - start);
            covered += (b.at - a.at) as f32 * (1.0 - start);
        }
        // A blade that was only just lit or found has no fan yet.
        (covered > SHUTTER as f32 * 0.5).then(|| turned / covered)
    }

    /// Fills `edges` with the fan's edges from the oldest to the newest.
    fn fill_edges(&self, edges: &mut Vec<Pose>) {
        edges.clear();
        let Some(newest) = self.poses.back() else {
            return;
        };
        let from = newest.at - SHUTTER;
        for (a, b) in self.poses.iter().zip(self.poses.iter().skip(1)) {
            let angle = a.way.angle_between(b.way);
            let start = ((from - a.at) / (b.at - a.at)).clamp(0.0, 1.0) as f32;
            let slices = ((angle * (1.0 - start) / SLICE).ceil() as usize).clamp(1, MOST_SLICES);
            let turn = Quat::from_rotation_arc(a.way, b.way);
            let first = usize::from(!edges.is_empty());
            edges.extend((first..=slices).map(|i| {
                let t = start + (1.0 - start) * i as f32 / slices as f32;
                Pose {
                    at: a.at + (b.at - a.at) * f64::from(t),
                    hilt: a.hilt.lerp(b.hilt, t),
                    way: Quat::IDENTITY.slerp(turn, t) * a.way,
                }
            }));
        }
    }

    /// The fan's edges from the oldest to the newest, and how fast the blade
    /// turned over it, in radians a second.
    #[cfg(test)]
    fn edges(&self) -> Option<(Vec<Pose>, f32)> {
        let turn = self.turn_rate()?;
        let mut edges = Vec::new();
        self.fill_edges(&mut edges);
        Some((edges, turn))
    }
}

/// How much of its full width the glow behind the oldest edge has this far
/// along the blade.
fn flare(along: f32) -> f32 {
    FLARE.1 + (1.0 - FLARE.1) * ease(along, (0.0, FLARE.0))
}

/// Goes smoothly from 0 at the first end to 1 at the second.
fn ease(at: f32, ends: (f32, f32)) -> f32 {
    let t = ((at - ends.0) / (ends.1 - ends.0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How much of a fan shows for a blade that turns this fast.
fn strength(turn: f32) -> f32 {
    ease(turn, TURN)
}

impl Fans {
    /// Adds a fan. `body` is where the body that holds the blade stands, and
    /// `eye` where the camera is.
    fn add(
        &mut self,
        edges: &[Pose],
        body: Vec3,
        colours: &Colours,
        strength: f32,
        eye: Option<Vec3>,
    ) {
        let (Some(oldest), Some(newest)) = (edges.first(), edges.last()) else {
            return;
        };
        let shape = self.shape.unwrap_or(Shape::STANDARD);
        self.middle = body + newest.hilt + newest.way * shape.middle();
        // The oldest edge ends as the blade's own side does. The newest is
        // under the blade.
        let tip = |e: &Pose| e.hilt + e.way * BLADE_LENGTH;
        let back = edges
            .iter()
            .map(|e| tip(oldest) - tip(e))
            .find(|d| d.length() > 0.01)
            .map_or(Vec3::ZERO, |d| {
                d.reject_from(oldest.way).normalize_or_zero()
            });
        // The crossed planes come first, so the fan is drawn over them.
        if let Some(eye) = eye {
            let look = (self.middle - eye).normalize_or_zero();
            for edge in edges[..edges.len() - 1].iter().step_by(CROSS_EVERY) {
                self.cross(edge, back, look, body, colours, strength);
            }
        }
        let first = self.at.len() as u32;
        for side in SIDE.iter().skip(1).rev() {
            let solid = OLDEST * strength;
            self.column(oldest, back * side.at, *side, solid, body, colours);
        }
        let span = (newest.at - oldest.at).max(1e-4) as f32;
        for edge in edges {
            let solid = OLDEST + (1.0 - OLDEST) * (edge.at - oldest.at) as f32 / span;
            self.column(edge, Vec3::ZERO, SIDE[0], solid * strength, body, colours);
        }
        self.join(first);
    }

    /// Adds the planes that cross the fan along one of its edges. `back` is
    /// the way the fan trails, and `look` the way the camera looks at it.
    fn cross(
        &mut self,
        edge: &Pose,
        back: Vec3,
        look: Vec3,
        body: Vec3,
        colours: &Colours,
        strength: f32,
    ) {
        let along_fan = back.reject_from(edge.way).normalize_or_zero();
        let out_of_fan = edge.way.cross(along_fan);
        let across = look.reject_from(edge.way);
        let edge_on = ease(out_of_fan.dot(look).abs(), EDGE_ON) * ease(across.length(), ACROSS);
        let across = across.normalize_or_zero();
        if along_fan == Vec3::ZERO || edge_on < 0.01 {
            return;
        }
        for plane in 1..PLANES {
            let (sin, cos) = (std::f32::consts::PI * plane as f32 / PLANES as f32).sin_cos();
            let side = along_fan * cos + out_of_fan * sin;
            let turned = ease(edge.way.cross(side).dot(across).abs(), TURNED);
            let solid = strength * edge_on * turned;
            if solid < 0.01 {
                continue;
            }
            let first = self.at.len() as u32;
            for fade in SIDE.iter().skip(1).rev() {
                self.column(edge, side * -fade.at, *fade, solid, body, colours);
            }
            for fade in &SIDE {
                self.column(edge, side * fade.at, *fade, solid, body, colours);
            }
            self.join(first);
        }
    }

    /// Adds one line of corners along a blade, `off` to its side.
    fn column(
        &mut self,
        edge: &Pose,
        off: Vec3,
        side: Fade,
        solid: f32,
        body: Vec3,
        colours: &Colours,
    ) {
        let shape = self.shape.unwrap_or(Shape::STANDARD);
        for along in ALONG {
            let at = edge.hilt + edge.way * shape.along(along.at) + off * flare(along.at);
            self.at.push((body + at).to_array());
            self.colours.push(colours.shade(side, along, solid));
        }
    }

    /// Makes a surface of the columns from the corner `first` on.
    fn join(&mut self, first: u32) {
        let rows = ALONG.len() as u32;
        let columns = (self.at.len() as u32 - first) / rows;
        for c in 1..columns {
            for r in 1..rows {
                let d = first + c * rows + r;
                let (a, b, c) = (d - rows - 1, d - rows, d - 1);
                self.indices.extend([a, b, c, b, d, c]);
            }
        }
    }

    fn clear(&mut self) {
        self.at.clear();
        self.colours.clear();
        self.indices.clear();
    }

    /// The bounds Bevy sorts the mesh by. Only their middle is used, because
    /// the fans are never culled.
    fn bounds(&self) -> Option<Aabb3d> {
        Some(Aabb3d::new(self.middle, Vec3::splat(BLADE_LENGTH)))
    }

    fn to_mesh(&self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; self.at.len()])
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.at.clone())
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colours.clone())
        .with_inserted_indices(Indices::U32(self.indices.clone()));
        mesh.final_aabb = self.bounds();
        mesh
    }

    fn write_into(&self, mesh: &mut Mesh) {
        mesh.final_aabb = self.bounds();
        if let Some(VertexAttributeValues::Float32x3(dst)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        {
            dst.clear();
            dst.extend_from_slice(&self.at);
        } else {
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.at.clone());
        }
        if let Some(VertexAttributeValues::Float32x3(dst)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL)
        {
            dst.clear();
            dst.resize(self.at.len(), [0.0, 1.0, 0.0]);
        } else {
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; self.at.len()]);
        }
        if let Some(VertexAttributeValues::Float32x4(dst)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_COLOR)
        {
            dst.clear();
            dst.extend_from_slice(&self.colours);
        } else {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colours.clone());
        }
        if let Some(Indices::U32(dst)) = mesh.indices_mut() {
            dst.clear();
            dst.extend_from_slice(&self.indices);
        } else {
            mesh.insert_indices(Indices::U32(self.indices.clone()));
        }
    }
}

/// Follows every lit lightsaber and draws the fans of those that swing.
#[allow(clippy::too_many_arguments)]
pub fn smear_blades(
    mut commands: Commands,
    time: Res<Time>,
    game: Option<Res<viewer::Game>>,
    install: Option<Res<SharedInstall>>,
    mut state: ResMut<SaberSmears>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SmearMaterial>>,
    anchors: Query<(
        Entity,
        &WeaponFxAnchor,
        &GlobalTransform,
        Option<&InheritedVisibility>,
    )>,
    parents: Query<&ChildOf>,
    bodies: Query<(&GlobalTransform, Option<&FxId>), With<SkinnedBody>>,
    camera: Query<&GlobalTransform, With<MainCamera>>,
    effects: Query<&FxInstance>,
    systems: Query<&FxParticleSystem>,
    alive: Query<(), With<Mesh3d>>,
) {
    let state = &mut *state;
    let on = game.is_none_or(|g| g.menu.gameplay.graphics.saber_smear);
    state.holders.clear();
    if !on && state.blades.is_empty() && state.drawn.iter().all(|d| !d.shown) {
        return;
    }
    let now = time.elapsed_secs_f64();
    // Leaving an area takes the drawn entities away.
    state.drawn.retain(|d| alive.contains(d.entity));
    (state.fans, state.fastest) = (0, 0.0);
    state.lit.clear();
    if on {
        let eye = camera.iter().next().map(GlobalTransform::translation);
        for (entity, anchor, place, visible) in &anchors {
            let hilt = place.translation();
            if !anchor.lit
                || !anchor.saber
                || visible.is_some_and(|v| !v.get())
                || !place.affine().is_finite()
                || eye.is_some_and(|eye| eye.distance_squared(hilt) > RANGE * RANGE)
            {
                continue;
            }
            let Some(way) = place.affine().transform_vector3(Vec3::Y).try_normalize() else {
                continue;
            };
            let holder = parents
                .iter_ancestors(entity)
                .find_map(|up| bodies.get(up).ok());
            state
                .holders
                .extend(holder.and_then(|(_, id)| id).map(|id| id.0));
            let body = holder.map_or(Vec3::ZERO, |(place, _)| place.translation());
            state.lit.insert(entity);
            let blade = state.blades.entry(entity).or_insert_with(|| {
                let hues = install
                    .as_deref()
                    .map(|i| viewer_bodies::fx::hue_table(&i.0));
                Blade::new(now, colours_of(hues, anchor))
            });
            blade.follow(Pose {
                at: now,
                hilt: hilt - body,
                way,
            });
            if now - blade.since < IGNITE_SECS {
                continue;
            }
            let Some(turn) = blade.turn_rate() else {
                continue;
            };
            state.fastest = state.fastest.max(turn);
            let strength = strength(turn);
            if strength > 0.01 {
                // A guard or a hilt light has an effect and no blade.
                let found = match anchor.active_fx.and_then(|fx| effects.get(fx).ok()) {
                    Some(fx) => Shape::read(
                        systems
                            .iter_many(fx.owned_entities())
                            .filter_map(FxParticleSystem::blade_quad),
                    ),
                    None => Some(Shape::STANDARD),
                };
                blade.shape = found.or(blade.shape);
                let shape = blade.shape;
                if shape.is_none() {
                    continue;
                }
                blade.fill_edges(&mut state.edges_buf);
                state.fans_buf.clear();
                state.fans_buf.shape = shape;
                state
                    .fans_buf
                    .add(&state.edges_buf, body, &blade.colours, strength, eye);
                draw(
                    &state.fans_buf,
                    state.fans,
                    &mut state.drawn,
                    &mut state.materials,
                    &mut commands,
                    &mut meshes,
                    &mut materials,
                );
                state.fans += 1;
            }
        }
    }
    state.blades.retain(|entity, _| state.lit.contains(entity));

    for spare in state.drawn.iter_mut().skip(state.fans) {
        if std::mem::take(&mut spare.shown) {
            commands.entity(spare.entity).try_insert(Visibility::Hidden);
        }
    }
}

/// Shows a fan on the entity of this number, which is made if there is none.
fn draw(
    fan: &Fans,
    number: usize,
    drawn: &mut Vec<Drawn>,
    made: &mut HashMap<i32, Handle<SmearMaterial>>,
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<SmearMaterial>,
) {
    let order = fan.shape.unwrap_or(Shape::STANDARD).order;
    let material = made
        .entry(order)
        .or_insert_with(|| materials.add(look(order)))
        .clone();
    if let Some(old) = drawn.get_mut(number) {
        if let Some(mut mesh) = meshes.get_mut(&old.mesh) {
            fan.write_into(&mut mesh);
        }
        if !std::mem::replace(&mut old.shown, true) {
            commands.entity(old.entity).try_insert(Visibility::Visible);
        }
        if std::mem::replace(&mut old.order, order) != order {
            commands
                .entity(old.entity)
                .try_insert(MeshMaterial3d(material));
        }
        return;
    }
    let mesh = meshes.add(fan.to_mesh());
    let entity = commands
        .spawn((
            Name::new("lightsaber smear"),
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material),
            Transform::IDENTITY,
            Visibility::Visible,
            NotShadowCaster,
            NoFrustumCulling,
        ))
        .id();
    drawn.push(Drawn {
        entity,
        mesh,
        order,
        shown: true,
    });
}

/// The material of the fans of one draw order.
fn look(order: i32) -> SmearMaterial {
    SmearMaterial {
        base: StandardMaterial {
            unlit: true,
            fog_enabled: false,
            alpha_mode: AlphaMode::Blend,
            cull_mode: None,
            depth_bias: Shape::bias(order),
            ..default()
        },
        extension: SmearExt {},
    }
}

/// A fan without a size, with the look of one.
pub(crate) fn blank() -> (Mesh, SmearMaterial) {
    let fan = Fans {
        at: vec![[0.0; 3]; 3],
        colours: vec![[0.0; 4]; 3],
        indices: vec![0, 1, 2],
        ..default()
    };
    (fan.to_mesh(), look(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colours() -> Colours {
        Colours {
            core: Vec3::ONE,
            glow: [Vec3::Z; 9],
        }
    }

    /// A blade that turns at `speed` around its hilt, seen at `fps`.
    fn turning(speed: f32, fps: f32) -> Blade {
        let mut blade = Blade::new(36_000.0, colours());
        for i in 0..(fps * 0.5) as usize {
            let at = i as f32 / fps;
            // Ten hours into a session.
            let now = 36_000.0 + f64::from(i as u32) / f64::from(fps);
            blade.follow(Pose {
                at: now,
                hilt: Vec3::Y,
                way: Quat::from_rotation_y(speed * at) * Vec3::X,
            });
        }
        blade
    }

    #[test]
    fn a_fan_takes_its_place_and_length_from_its_own_blade() {
        let plane = |wide: f32, base: f32, tip: f32, x: f32| BladeQuad {
            base: Vec3::ZERO,
            tip: Vec3::Y,
            side: Vec3::X * wide,
            local_base: Vec3::new(x, base, 0.0),
            local_tip: Vec3::new(x, tip, 0.0),
            uv: [0.0; 4],
            colour: [1.0; 4],
        };
        let of = |parts: &[(BladeQuad, i32)]| Shape::read(parts.iter().copied());
        let (glow, core) = (plane(0.2, -0.1, 1.1, 0.0), plane(0.05, -0.1, 1.1, 0.0));
        // The standard order, the unstable one, and a glow over its core.
        for (glow_order, core_order, bias) in [(1, 0, -0.025), (0, -1, 0.025), (-1, 0, 0.075)] {
            let shape = of(&[(glow, glow_order), (core, core_order)]).unwrap();
            assert!((Shape::bias(shape.order) - bias).abs() < 1e-6, "{shape:?}");
        }
        // A light on the hilt and a plane beside the blade are no part of it.
        let light = plane(0.01, -0.02, 0.1, 0.0);
        let beside = plane(0.01, -0.1, 1.1, 0.4);
        let shape = of(&[(light, 5), (beside, 5), (glow, 1), (core, 0)]).unwrap();
        assert_eq!(shape.order, 1);
        assert_eq!(of(&[(beside, 0)]), None);
        // A blade half as long has a fan half as long.
        let short = of(&[(plane(0.05, -0.05, 0.5875, 0.0), 0)]).unwrap();
        let whole = Shape::STANDARD.along(1.0) - Shape::STANDARD.along(0.0);
        assert!((short.along(1.0) - short.along(0.0) - whole * 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_fan_covers_the_same_time_at_any_frame_rate() {
        for fps in [30.0, 60.0, 144.0, 240.0] {
            let (edges, turn) = turning(12.0, fps).edges().expect("a fan");
            assert!((turn - 12.0).abs() < 0.05, "{fps} fps: {turn}");
            let wide: f32 = edges
                .windows(2)
                .map(|e| e[0].way.angle_between(e[1].way))
                .sum();
            assert!(
                (wide - 12.0 * SHUTTER as f32).abs() < 0.01,
                "{fps} fps: {wide}"
            );
            // Round, and every edge as long as the blade.
            assert!(
                edges
                    .windows(2)
                    .all(|e| e[0].way.angle_between(e[1].way) <= SLICE + 0.001)
            );
            assert!(edges.iter().all(|e| (e.way.length() - 1.0).abs() < 1e-3));
        }
    }

    #[test]
    fn a_slow_blade_has_no_fan() {
        assert_eq!(strength(3.0), 0.0);
        assert_eq!(strength(TURN.1), 1.0);
        let (_, turn) = turning(0.0, 60.0).edges().expect("edges");
        assert_eq!(strength(turn), 0.0);
    }

    #[test]
    fn a_fan_is_narrow_at_the_hilt_and_sorts_from_its_blade() {
        let (edges, _) = turning(12.0, 60.0).edges().unwrap();
        let mut fan = Fans::default();
        fan.add(&edges, Vec3::splat(5.0), &colours(), 1.0, None);
        // The first column is the outermost of the glow behind the oldest edge.
        let oldest = edges[0];
        for (at, along) in fan.at.iter().zip(ALONG) {
            let on_blade = Vec3::splat(5.0) + oldest.hilt + oldest.way * along.at;
            let off = Vec3::from_array(*at).distance(on_blade);
            let want = if along.at <= 0.007 { 0.021 } else { 0.1001 };
            assert!(off < want, "{off} m wide at {}", along.at);
            if along.at >= FLARE.0 {
                assert!(off > 0.099, "{off} m wide at {}", along.at);
            }
        }
        let newest = edges.last().unwrap();
        let middle = Vec3::splat(5.0) + newest.hilt + newest.way * Shape::STANDARD.middle();
        let mut mesh = fan.to_mesh();
        let centre = |m: &Mesh| {
            Vec3::from(
                bevy::camera::primitives::MeshAabb::compute_aabb(m)
                    .unwrap()
                    .center,
            )
        };
        assert!(centre(&mesh).distance(middle) < 1e-4);
        // The same mesh moves its sort point with the next fan.
        fan.clear();
        fan.add(&edges, Vec3::ZERO, &colours(), 1.0, None);
        fan.write_into(&mut mesh);
        assert!(centre(&mesh).distance(middle - Vec3::splat(5.0)) < 1e-4);
    }

    #[test]
    fn crossed_planes_show_only_when_the_fan_is_seen_from_its_edge() {
        let (edges, _) = turning(17.0, 60.0).edges().unwrap();
        let fan_from = |eye: Option<Vec3>| {
            let mut fan = Fans::default();
            fan.add(&edges, Vec3::ZERO, &colours(), 1.0, eye);
            fan
        };
        let flat = fan_from(None);
        let middle = flat.middle;
        let way = edges.last().unwrap().way;
        // The blade turns around the world's Y, so the fan lies flat.
        let beside = way.cross(Vec3::Y);
        let above = fan_from(Some(middle + Vec3::Y * 4.0));
        assert_eq!(above.at.len(), flat.at.len());
        // Straight down the blade no plane is turned to the camera, so there
        // is no star.
        let down = fan_from(Some(middle + edges[edges.len() / 4].way * 400.0));
        assert_eq!(down.at.len(), flat.at.len());

        let edge = fan_from(Some(middle + beside * 4.0));
        assert!(edge.at.len() > flat.at.len());
        assert_eq!(edge.at.len(), edge.colours.len());
        assert!(edge.indices.iter().all(|i| (*i as usize) < edge.at.len()));
        assert!(edge.indices.len() / 3 < 5000, "{}", edge.indices.len() / 3);
        let height = |fan: &Fans, solid: f32| {
            fan.at
                .iter()
                .zip(&fan.colours)
                .filter(|(_, c)| c[3] > solid)
                .map(|(at, _)| (at[1] - middle.y).abs())
                .fold(0.0, f32::max)
        };
        assert!(height(&flat, 0.0) < 1e-3);
        assert!(height(&edge, 0.0) > 0.07, "{}", height(&edge, 0.0));
        assert!(height(&edge, 0.9) > 0.015, "{}", height(&edge, 0.9));
        // The fan itself is drawn last.
        let last = *edge.indices.last().unwrap() as usize;
        assert!(last >= edge.at.len() - ALONG.len());
        // Every camera beside the fan sees some plane in full.
        for i in 0..36 {
            let turn = std::f32::consts::PI * i as f32 / 36.0;
            let most = (0..PLANES)
                .map(|p| {
                    let plane = std::f32::consts::PI * p as f32 / PLANES as f32;
                    ease((plane - turn).cos().abs(), TURNED)
                })
                .fold(0.0, f32::max);
            assert!(most > 0.99, "{most} at {turn}");
        }
    }

    #[test]
    fn a_blade_that_jumps_starts_over() {
        let mut blade = turning(12.0, 60.0);
        let at = blade.poses.back().unwrap().at + 1.0 / 60.0;
        let way = -blade.poses.back().unwrap().way;
        blade.follow(Pose {
            at,
            hilt: Vec3::Y,
            way,
        });
        assert_eq!(blade.poses.len(), 1);
        assert!(blade.edges().is_none());
    }

    #[test]
    fn a_fan_is_a_sound_mesh_that_fades_out_at_its_rim() {
        let (edges, _) = turning(12.0, 60.0).edges().unwrap();
        let mut fans = Fans::default();
        fans.add(&edges, Vec3::splat(5.0), &colours(), 1.0, None);
        let one = fans.at.len();
        assert!(fans.indices.iter().all(|i| (*i as usize) < one));
        assert!(fans.indices.len() / 3 < 800, "{}", fans.indices.len() / 3);
        for (at, colour) in fans.at.iter().zip(&fans.colours) {
            assert!(at.iter().chain(colour).all(|v| v.is_finite()));
            let off = (Vec3::from_array(*at) - Vec3::splat(5.0) - Vec3::Y).length();
            // Solid white as far as the blade is, and gone past its glow.
            if (0.02..1.04).contains(&off) && colour[3] > 0.99 {
                assert!(colour[0] > 0.3);
            }
            if off > 1.12 {
                assert!(colour[3] < 0.1);
            }
        }
        // A second fan does not touch the first.
        fans.add(&edges, Vec3::ZERO, &colours(), 1.0, None);
        assert_eq!(fans.at.len(), one * 2);
        assert_eq!(
            *fans.indices[fans.indices.len() / 2..].iter().min().unwrap() as usize,
            one
        );
    }
}
