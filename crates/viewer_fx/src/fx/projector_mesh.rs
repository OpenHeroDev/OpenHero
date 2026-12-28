//! The mesh a world projector is drawn on: the parts of the area's own
//! surfaces that its box can reach.
//!
//! The game draws each surface under a projector a second time with the
//! projector's material, and the material places the picture from the surface's
//! position in the box. Here the triangles are cut out of the area once, when
//! the projector starts. The mesh stays where the ground is, and only the box
//! in the material turns, grows or moves. When the box leaves the surfaces that
//! were cut, [`super::projector_follow`] cuts the ones under its new place.

use std::collections::HashSet;

use bevy::prelude::*;
use fmt_swtor::fxspec::Curve;
use viewer::collision::Collision;
use viewer::state::Walk;
use viewer::{area_to_bevy, bevy_to_area};

/// The most triangles taken from the area's models for one projector.
const MOST_TRIANGLES: usize = 4096;
/// The size of a terrain cell in metres. The game's height samples stand 2 m
/// apart, so a cell spans only part of one step between samples.
const TERRAIN_CELL: f32 = 0.5;
/// The most terrain cells along one side. Cells grow for a box wider than 24 m.
const MOST_CELLS: usize = 48;
/// The farthest the cut reaches from a box's middle along each world axis, in
/// metres.
const MOST_REACH: f32 = 40.0;
/// How far the mesh is lifted off the real surface, in metres, so that the two
/// do not flicker through each other.
const LIFT: f32 = 0.04;
/// A surface that stands almost along the projector's axis takes no picture. It
/// would be one line of texels smeared over the whole wall.
const LEAST_FACING: f32 = 0.05;
/// How far a box may stand outside its cut before the cut is made again, in
/// metres. It only covers rounding, so that a box at rest is never cut twice.
const REACH_SLACK: f32 = 0.01;
/// The cosine of the largest turn, 8 degrees, that keeps an old cut in use.
const SAME_DIRECTION: f32 = 0.99;

/// How a projector's box moves after it starts, in the box's own frame.
#[derive(Clone, Copy, Default)]
pub(super) struct Motion<'a> {
    pub position: Option<&'a Curve<[f32; 3]>>,
    pub scale: Option<&'a Curve<[f32; 3]>>,
    pub rotation: Option<&'a Curve<f32>>,
    pub full_rotation_deg: Option<&'a Curve<[f32; 3]>>,
}

impl Motion<'_> {
    pub fn moves(&self) -> bool {
        self.position.is_some()
            || self.scale.is_some()
            || self.rotation.is_some()
            || self.full_rotation_deg.is_some()
    }

    /// Where the box is `age` seconds after the projector starts. `base` is
    /// where the box would be without a motion of its own.
    pub fn at(&self, base: Transform, age: f32, duration: f32) -> Transform {
        let mut at = base;
        if let Some(c) = self.position {
            at.translation += base.rotation * Vec3::from_array(c.sample_at(age, duration));
        }
        if let Some(c) = self.scale {
            at.scale *= Vec3::from_array(c.sample_at(age, duration));
        }
        if let Some(c) = self.full_rotation_deg {
            at.rotation *= super::attach::rot_deg_yxz(c.sample_at(age, duration));
        } else if let Some(c) = self.rotation {
            at.rotation *= Quat::from_rotation_z(c.sample_at(age, duration));
        }
        // An empty box has no inverse.
        at.scale = at.scale.abs().max(Vec3::splat(0.01));
        at
    }
}

/// The part of the world a projector's box can reach during its life.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reach {
    low: Vec3,
    high: Vec3,
    /// The way the projector's picture is thrown from, when it keeps it.
    axis: Option<Vec3>,
}

impl Reach {
    /// `base` holds the box's middle, its rotation and its half extents.
    pub fn new(base: Transform, motion: Motion) -> Self {
        let mut half = base.scale.abs();
        if let Some(c) = motion.scale {
            let most = c.keys.iter().fold(Vec3::ZERO, |most, k| {
                most.max(Vec3::from_array(k.value).abs())
            });
            half *= most;
        }
        let mut axis = Some(base.rotation * Vec3::Z);
        let tilts = motion.full_rotation_deg.is_some_and(|c| {
            c.keys
                .iter()
                .any(|k| k.value[0] != 0.0 || k.value[1] != 0.0)
        });
        if tilts {
            half = Vec3::splat(half.length());
            axis = None;
        } else if motion.full_rotation_deg.is_some() || motion.rotation.is_some() {
            let round = half.truncate().length();
            half = Vec3::new(round, round, half.z);
        }
        let turn = Mat3::from_quat(base.rotation);
        let extent =
            (turn.x_axis.abs() * half.x + turn.y_axis.abs() * half.y + turn.z_axis.abs() * half.z)
                .min(Vec3::splat(MOST_REACH));
        let mut low = Vec3::INFINITY;
        let mut high = Vec3::NEG_INFINITY;
        let mut cover = |middle: Vec3| {
            low = low.min(middle - extent);
            high = high.max(middle + extent);
        };
        match motion.position {
            Some(c) if !c.keys.is_empty() => {
                for k in &c.keys {
                    let away = Vec3::from_array(k.value).clamp_length_max(MOST_REACH);
                    cover(base.translation + base.rotation * away);
                }
            }
            _ => cover(base.translation),
        }
        Reach { low, high, axis }
    }

    /// Both reaches together, for two layers that share a mesh.
    pub fn with(self, other: Reach) -> Self {
        Reach {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
            axis: self.axis.filter(|_| other.axis.is_some()),
        }
    }

    /// Paints every surface, whichever way it stands.
    pub fn from_every_side(self) -> Self {
        Reach { axis: None, ..self }
    }

    /// The same reach with `spare` metres more on every side.
    pub fn with_spare(self, spare: f32) -> Self {
        Reach {
            low: self.low - spare,
            high: self.high + spare,
            ..self
        }
    }

    /// Whether surfaces cut to this reach also serve a box that needs `other`.
    pub fn serves(&self, other: &Reach) -> bool {
        // The projector's direction decides which side of a surface is painted.
        let same_side = match (self.axis, other.axis) {
            (None, _) => true,
            (Some(was), Some(now)) => was.dot(now) > SAME_DIRECTION,
            (Some(_), None) => false,
        };
        same_side
            && self.low.cmple(other.low + REACH_SLACK).all()
            && self.high.cmpge(other.high - REACH_SLACK).all()
    }
}

/// Which of the area's surfaces a projector paints.
#[derive(Clone, Copy, Debug)]
pub(super) struct Surfaces {
    pub terrain: bool,
    pub objects: bool,
    /// Surfaces that face away from the projector are painted too.
    pub both_sides: bool,
}

/// A mesh around `origin`, before it becomes an asset.
struct Cut {
    origin: Vec3,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    indices: Vec<u32>,
}

impl Cut {
    fn new(origin: Vec3) -> Self {
        Cut {
            origin,
            positions: Vec::new(),
            normals: Vec::new(),
            indices: Vec::new(),
        }
    }

    fn vertex(&mut self, at: Vec3, normal: Vec3) {
        self.positions
            .push((at + normal * LIFT - self.origin).to_array());
        self.normals.push(normal.to_array());
    }

    fn polygon(&mut self, corners: &[Vec3], normal: Vec3) {
        let first = self.positions.len() as u32;
        for &p in corners {
            self.vertex(p, normal);
        }
        for i in 1..corners.len() as u32 - 1 {
            self.indices
                .extend_from_slice(&[first, first + i, first + i + 1]);
        }
    }

    fn mesh(self) -> Option<Mesh> {
        if self.indices.is_empty() {
            return None;
        }
        let mut mesh = Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
        // The shader finds the picture's place itself. The set only has to be
        // there for the material to sample its texture.
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_UV_0,
            vec![[0.5f32, 0.5]; self.positions.len()],
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_indices(bevy::mesh::Indices::U32(self.indices));
        Some(mesh)
    }
}

/// The mesh for a box at `origin`: the area's surfaces, or a level square in a
/// place that has none. `None` when there is nothing in reach.
pub(super) fn cut_mesh(
    origin: Vec3,
    reach: Reach,
    surfaces: Surfaces,
    walk: Option<&Walk>,
) -> Option<Mesh> {
    match walk.filter(|w| !w.collision.is_empty()) {
        Some(walk) => surface_mesh(origin, reach, surfaces, &walk.collision),
        None => level_mesh(origin, reach),
    }
}

/// Cuts the area's surfaces to `reach`. The mesh's own zero is at `origin`, and
/// it stands level in the world. `None` when no surface is in reach.
fn surface_mesh(origin: Vec3, reach: Reach, surfaces: Surfaces, area: &Collision) -> Option<Mesh> {
    let mut cut = Cut::new(origin);
    if surfaces.objects {
        add_objects(&mut cut, reach, surfaces.both_sides, area);
    }
    if surfaces.terrain && area.terrain_tile_count() > 0 {
        add_terrain(&mut cut, reach, area);
    }
    cut.mesh()
}

/// A level square under a projector in a place that has no surfaces to cut,
/// such as the practice arena.
fn level_mesh(origin: Vec3, reach: Reach) -> Option<Mesh> {
    let mut cut = Cut::new(origin);
    let (low, high) = (reach.low, reach.high);
    let corners = [
        Vec3::new(low.x, origin.y, low.z),
        Vec3::new(low.x, origin.y, high.z),
        Vec3::new(high.x, origin.y, high.z),
        Vec3::new(high.x, origin.y, low.z),
    ];
    cut.polygon(&corners, Vec3::Y);
    cut.mesh()
}

/// The part of a convex polygon where `point[axis] * side <= limit`.
fn keep_inside(polygon: &[Vec3], axis: usize, side: f32, limit: f32, kept: &mut Vec<Vec3>) {
    kept.clear();
    for (i, &p) in polygon.iter().enumerate() {
        let q = polygon[(i + 1) % polygon.len()];
        let (dp, dq) = (limit - p[axis] * side, limit - q[axis] * side);
        if dp >= 0.0 {
            kept.push(p);
        }
        if (dp > 0.0 && dq < 0.0) || (dp < 0.0 && dq > 0.0) {
            kept.push(p.lerp(q, dp / (dp - dq)));
        }
    }
}

/// Adds the floors, stairs, walls and props.
fn add_objects(cut: &mut Cut, reach: Reach, both_sides: bool, area: &Collision) {
    let mut polygon: Vec<Vec3> = Vec::with_capacity(9);
    let mut spare: Vec<Vec3> = Vec::with_capacity(9);
    // A model can hold the same triangle twice, which would glow twice as
    // bright. The key is the whole triangle in millimetres.
    let mut seen = HashSet::new();
    let (low, high) = (bevy_to_area(reach.low), bevy_to_area(reach.high));
    area.visit_surfaces(low, high, |tri, surface| {
        if cut.indices.len() >= MOST_TRIANGLES * 3 || !area.surface_active(surface) {
            return;
        }
        let mut normal = area_to_bevy(tri.normal());
        if let Some(axis) = reach.axis {
            let facing = normal.dot(axis);
            if facing.abs() < LEAST_FACING {
                return;
            }
            // The order of a triangle's corners does not say which side of it
            // is open. The mesh is lifted toward the projector, so the back of
            // a floor's lower side stays inside the floor.
            if facing < 0.0 {
                normal = -normal;
            }
        }
        let corners = [tri.a, tri.b, tri.c].map(area_to_bevy);
        polygon.clear();
        polygon.extend(corners);
        for axis in 0..3 {
            for (side, limit) in [(-1.0, -reach.low[axis]), (1.0, reach.high[axis])] {
                keep_inside(&polygon, axis, side, limit, &mut spare);
                std::mem::swap(&mut polygon, &mut spare);
                if polygon.len() < 3 {
                    return;
                }
            }
        }
        let mut key = corners.map(|p| (p * 1000.0).round().as_ivec3().to_array());
        key.sort_unstable();
        if !seen.insert(key) {
            return;
        }
        cut.polygon(&polygon, normal);
        if both_sides || reach.axis.is_none() {
            cut.polygon(&polygon, -normal);
        }
    });
}

/// Adds the terrain as a grid of cells that follow its heights.
fn add_terrain(cut: &mut Cut, reach: Reach, area: &Collision) {
    let height = |x: f32, z: f32| area.terrain_y(bevy_to_area(Vec3::new(x, reach.high.y, z)));
    let size = reach.high - reach.low;
    let cells = |side: f32| ((side / TERRAIN_CELL).ceil() as usize).clamp(1, MOST_CELLS);
    let (nx, nz) = (cells(size.x), cells(size.z));
    let row = nx + 1;
    // The heights go first, because a normal needs the ones around it.
    let mut heights = Vec::with_capacity(row * (nz + 1));
    for iz in 0..=nz {
        for ix in 0..=nx {
            let x = reach.low.x + size.x * ix as f32 / nx as f32;
            let z = reach.low.z + size.z * iz as f32 / nz as f32;
            heights.push((x, z, height(x, z)));
        }
    }
    let first = cut.positions.len() as u32;
    let mut inside = Vec::with_capacity(heights.len());
    for iz in 0..=nz {
        for ix in 0..=nx {
            let (x, z, y) = heights[iz * row + ix];
            let y_at = |at: usize| heights[at].2.or(y).unwrap_or(0.0);
            let (west, east) = (ix.saturating_sub(1), (ix + 1).min(nx));
            let (north, south) = (iz.saturating_sub(1), (iz + 1).min(nz));
            let dx = y_at(iz * row + east) - y_at(iz * row + west);
            let dz = y_at(south * row + ix) - y_at(north * row + ix);
            let run_x = size.x * (east - west) as f32 / nx as f32;
            let run_z = size.z * (south - north) as f32 / nz as f32;
            let normal = Vec3::new(-dx / run_x.max(1e-3), 1.0, -dz / run_z.max(1e-3)).normalize();
            inside.push(y.is_some_and(|y| y >= reach.low.y && y <= reach.high.y));
            cut.vertex(Vec3::new(x, y.unwrap_or(0.0), z), normal);
        }
    }
    let before = cut.indices.len();
    for iz in 0..nz {
        for ix in 0..nx {
            let a = iz * row + ix;
            let (b, c, d) = (a + 1, a + row, a + row + 1);
            // A cell at the edge of the box stays when any corner is inside,
            // and a hole in the terrain stays a hole.
            let corners = [a, b, c, d];
            if corners.iter().any(|&at| inside[at])
                && corners.iter().all(|&at| heights[at].2.is_some())
            {
                cut.indices
                    .extend([a, c, b, b, c, d].map(|at| first + at as u32));
            }
        }
    }
    if cut.indices.len() == before {
        cut.positions.truncate(first as usize);
        cut.normals.truncate(first as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::fxspec::{CurveLoopMode, Interp, Keyframe};
    use swtor_world::collision::Triangle;

    const FLOOR: Surfaces = Surfaces {
        terrain: true,
        objects: true,
        both_sides: false,
    };

    /// A box on the ground, thrown from above as the game's effects turn it.
    fn frame(at: Vec3, half: Vec3) -> Transform {
        Transform::from_translation(at)
            .with_rotation(super::super::attach::rot_deg_yxz([-90.0, 0.0, 0.0]))
            .with_scale(half)
    }

    /// The four corners of a flat piece, as two triangles.
    fn quad(corners: [Vec3; 4]) -> [Triangle; 2] {
        let [a, b, c, d] = corners.map(bevy_to_area);
        [Triangle::new(a, b, c), Triangle::new(a, c, d)]
    }

    fn level(y: f32, x: [f32; 2], z: [f32; 2]) -> [Triangle; 2] {
        quad([
            Vec3::new(x[0], y, z[0]),
            Vec3::new(x[0], y, z[1]),
            Vec3::new(x[1], y, z[1]),
            Vec3::new(x[1], y, z[0]),
        ])
    }

    fn places(mesh: &Mesh, origin: Vec3) -> Vec<Vec3> {
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|a| a.as_float3())
            .unwrap()
            .iter()
            .map(|p| Vec3::from_array(*p) + origin)
            .collect()
    }

    fn full_turn() -> Curve<[f32; 3]> {
        let key = |t: f32, z: f32| Keyframe {
            t,
            value: [0.0, 0.0, z],
            interp: Interp::Linear,
        };
        Curve {
            keys: vec![key(0.0, 0.0), key(1.0, -360.0)],
            loop_mode: CurveLoopMode::Loop,
            cycle_duration: Some(10.0),
        }
    }

    #[test]
    fn a_step_keeps_its_two_heights_and_its_edge() {
        // A floor and a step 0.3 m high that starts at x = 0.
        let mut area = level(0.0, [-20.0, 0.0], [-20.0, 20.0]).to_vec();
        area.extend(level(0.3, [0.0, 20.0], [-20.0, 20.0]));
        let area = Collision::from_triangles(area);
        let at = Vec3::new(0.5, 0.0, 0.0);
        let reach = Reach::new(frame(at, Vec3::splat(2.0)), Motion::default());
        let mesh = surface_mesh(at, reach, FLOOR, &area).expect("the floor is in reach");
        let places = places(&mesh, at);
        for p in &places {
            let want = if p.x < -1e-3 {
                vec![LIFT]
            } else if p.x > 1e-3 {
                vec![0.3 + LIFT]
            } else {
                vec![LIFT, 0.3 + LIFT]
            };
            assert!(want.iter().any(|y| (p.y - y).abs() < 1e-3), "{p}");
            assert!(p.x >= -1.501 && p.x <= 2.501 && p.z.abs() <= 2.001, "{p}");
        }
        assert!(places.iter().any(|p| p.y < 0.1) && places.iter().any(|p| p.y > 0.3));
    }

    #[test]
    fn a_floor_is_painted_on_its_open_side_whatever_its_corner_order() {
        let mut floor = level(0.0, [-5.0, 5.0], [-5.0, 5.0]);
        let up = Collision::from_triangles(floor);
        for t in &mut floor {
            std::mem::swap(&mut t.b, &mut t.c);
        }
        let down = Collision::from_triangles(floor);
        let reach = Reach::new(frame(Vec3::ZERO, Vec3::ONE), Motion::default());
        for area in [up, down] {
            let mesh = surface_mesh(Vec3::ZERO, reach, FLOOR, &area).unwrap();
            assert!(places(&mesh, Vec3::ZERO).iter().all(|p| p.y > 0.0));
        }
    }

    #[test]
    fn walls_out_of_reach_floors_and_twins_are_left_out() {
        let reach = Reach::new(frame(Vec3::ZERO, Vec3::ONE), Motion::default());
        let wall = quad([
            Vec3::new(0.0, -1.0, -1.0),
            Vec3::new(0.0, -1.0, 1.0),
            Vec3::new(0.0, 1.0, 1.0),
            Vec3::new(0.0, 1.0, -1.0),
        ]);
        let area = Collision::from_triangles(wall);
        assert!(surface_mesh(Vec3::ZERO, reach, FLOOR, &area).is_none());
        let far = Collision::from_triangles(level(-3.0, [-5.0, 5.0], [-5.0, 5.0]));
        assert!(surface_mesh(Vec3::ZERO, reach, FLOOR, &far).is_none());

        let count = |area: &Collision| {
            surface_mesh(Vec3::ZERO, reach, FLOOR, area)
                .and_then(|m| m.indices().map(|i| i.len()))
                .unwrap()
        };
        let floor = level(0.0, [-5.0, 5.0], [-5.0, 5.0]);
        let once = count(&Collision::from_triangles(floor));
        let twice = count(&Collision::from_triangles([floor, floor].concat()));
        assert_eq!(once, twice);
        let none = Surfaces {
            objects: false,
            ..FLOOR
        };
        let floor = Collision::from_triangles(floor);
        assert!(surface_mesh(Vec3::ZERO, reach, none, &floor).is_none());
    }

    #[test]
    fn a_turning_and_growing_box_reaches_all_it_will_ever_cover() {
        let base = frame(Vec3::new(3.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 1.0));
        let turn = full_turn();
        let grow = Curve::constant([3.0, 3.0, 1.0]);
        let motion = Motion {
            full_rotation_deg: Some(&turn),
            scale: Some(&grow),
            ..default()
        };
        assert!(motion.moves() && !Motion::default().moves());
        let reach = Reach::new(base, motion);
        let round = 72.0f32.sqrt();
        assert!((reach.high.x - (3.0 + round)).abs() < 1e-3, "{reach:?}");
        assert!((reach.high.z - round).abs() < 1e-3, "{reach:?}");
        assert!((reach.high.y - 1.0).abs() < 1e-3, "{reach:?}");
        // The game's floor projectors look down from +Y.
        assert!(reach.axis.unwrap().dot(Vec3::Y) > 0.999);
    }
}
