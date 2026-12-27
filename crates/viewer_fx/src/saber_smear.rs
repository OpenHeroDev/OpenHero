//! The fan of light a lightsaber leaves when it is swung fast.
//!
//! In the films a blade moves a long way while one frame of film is exposed,
//! and shows as a solid white wedge with a coloured rim. SWTOR has no such
//! effect. The Lightsaber Smear option on the Graphics page turns it on.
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
//! - Every fan is in one mesh with one material, so all of them together are
//!   one draw. Nothing is built while no blade swings.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use swtor_combat_data::fx_hue::FxHueTable;
use viewer::{MainCamera, SharedInstall};
use viewer_bodies::SkinnedBody;
use viewer_bodies::driven::WeaponFxAnchor;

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
const ALONG: [Fade; 13] = [
    fade(-0.045, 0.0, 0.0, 0.0),
    fade(-0.023, 0.0, 0.03, 0.3),
    fade(-0.013, 0.05, 0.07, 0.54),
    fade(-0.003, 0.5, 0.15, 0.9),
    fade(0.007, 1.0, 0.5, 1.0),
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
const OLDEST: f32 = 0.75;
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

/// A lit blade that is followed.
struct Blade {
    since: f64,
    colours: Colours,
    /// The newest last. The first may be older than the fan.
    poses: VecDeque<Pose>,
}

/// The blades that are followed, and what is drawn.
#[derive(Resource, Default)]
pub struct SaberSmears {
    blades: HashMap<Entity, Blade>,
    drawn: Option<(Entity, Handle<Mesh>)>,
    shown: bool,
    fans_buf: Fans,
    edges_buf: Vec<Pose>,
    lit: HashSet<Entity>,
    /// How many fans the last frame drew, and the fastest turn it saw.
    pub fans: usize,
    pub fastest: f32,
}

/// The corners of the mesh so far.
#[derive(Default)]
struct Fans {
    at: Vec<[f32; 3]>,
    colours: Vec<[f32; 4]>,
    indices: Vec<u32>,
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

/// How much of a fan shows for a blade that turns this fast.
fn strength(turn: f32) -> f32 {
    let t = ((turn - TURN.0) / (TURN.1 - TURN.0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Fans {
    /// Adds a fan. `body` is where the body that holds the blade stands.
    fn add(&mut self, edges: &[Pose], body: Vec3, colours: &Colours, strength: f32) {
        let (Some(oldest), Some(newest)) = (edges.first(), edges.last()) else {
            return;
        };
        let first = self.at.len() as u32;
        let mut columns = 0;
        let mut column = |edge: &Pose, off: Vec3, side: Fade, solid: f32| {
            for along in ALONG {
                let at = edge.hilt + edge.way * along.at + off;
                self.at.push((body + at).to_array());
                self.colours.push(colours.shade(side, along, solid));
            }
            columns += 1;
        };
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
        for side in SIDE.iter().skip(1).rev() {
            column(oldest, back * side.at, *side, OLDEST * strength);
        }
        let span = (newest.at - oldest.at).max(1e-4) as f32;
        for edge in edges {
            let solid = OLDEST + (1.0 - OLDEST) * (edge.at - oldest.at) as f32 / span;
            column(edge, Vec3::ZERO, SIDE[0], solid * strength);
        }
        let rows = ALONG.len() as u32;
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

    fn to_mesh(&self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; self.at.len()])
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.at.clone())
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colours.clone())
        .with_inserted_indices(Indices::U32(self.indices.clone()))
    }

    fn write_into(&self, mesh: &mut Mesh) {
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
            mesh.insert_attribute(
                Mesh::ATTRIBUTE_NORMAL,
                vec![[0.0, 1.0, 0.0]; self.at.len()],
            );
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
    mut materials: ResMut<Assets<StandardMaterial>>,
    anchors: Query<(
        Entity,
        &WeaponFxAnchor,
        &GlobalTransform,
        Option<&InheritedVisibility>,
    )>,
    parents: Query<&ChildOf>,
    bodies: Query<&GlobalTransform, With<SkinnedBody>>,
    camera: Query<&GlobalTransform, With<MainCamera>>,
    alive: Query<(), With<Mesh3d>>,
) {
    let state = &mut *state;
    let on = game.is_none_or(|g| g.menu.gameplay.graphics.saber_smear);
    if !on && state.blades.is_empty() && !state.shown {
        return;
    }
    let now = time.elapsed_secs_f64();
    state.fans_buf.clear();
    (state.fans, state.fastest) = (0, 0.0);
    state.lit.clear();
    if on {
        let eye = camera.iter().next().map(GlobalTransform::translation);
        for (entity, anchor, place, visible) in &anchors {
            let hilt = place.translation();
            if !anchor.lit
                || !anchor.fx_spec.contains("lightsaber")
                || visible.is_some_and(|v| !v.get())
                || !place.affine().is_finite()
                || eye.is_some_and(|eye| eye.distance_squared(hilt) > RANGE * RANGE)
            {
                continue;
            }
            let Some(way) = place.affine().transform_vector3(Vec3::Y).try_normalize() else {
                continue;
            };
            let body = parents
                .iter_ancestors(entity)
                .find_map(|up| bodies.get(up).ok())
                .map_or(Vec3::ZERO, GlobalTransform::translation);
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
                blade.fill_edges(&mut state.edges_buf);
                state
                    .fans_buf
                    .add(&state.edges_buf, body, &blade.colours, strength);
                state.fans += 1;
            }
        }
    }
    state.blades.retain(|entity, _| state.lit.contains(entity));

    // Leaving an area takes the drawn entity away.
    if let Some((entity, _)) = &state.drawn
        && !alive.contains(*entity)
    {
        state.drawn = None;
        state.shown = false;
    }
    if state.fans_buf.indices.is_empty() {
        if std::mem::take(&mut state.shown)
            && let Some((entity, _)) = &state.drawn
        {
            commands.entity(*entity).try_insert(Visibility::Hidden);
        }
        return;
    }
    if let Some((entity, handle)) = &state.drawn {
        if let Some(mut slot) = meshes.get_mut(handle) {
            state.fans_buf.write_into(&mut slot);
        }
        if !state.shown {
            commands.entity(*entity).try_insert(Visibility::Visible);
        }
    } else {
        let handle = meshes.add(state.fans_buf.to_mesh());
        let material = materials.add(StandardMaterial {
            unlit: true,
            fog_enabled: false,
            alpha_mode: AlphaMode::Blend,
            cull_mode: None,
            ..default()
        });
        let entity = commands
            .spawn((
                Name::new("lightsaber smear"),
                Mesh3d(handle.clone()),
                MeshMaterial3d(material),
                Transform::IDENTITY,
                Visibility::Visible,
                NotShadowCaster,
                NoFrustumCulling,
            ))
            .id();
        state.drawn = Some((entity, handle));
    }
    state.shown = true;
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
        fans.add(&edges, Vec3::splat(5.0), &colours(), 1.0);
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
        fans.add(&edges, Vec3::ZERO, &colours(), 1.0);
        assert_eq!(fans.at.len(), one * 2);
        assert_eq!(
            *fans.indices[fans.indices.len() / 2..].iter().min().unwrap() as usize,
            one
        );
    }
}
