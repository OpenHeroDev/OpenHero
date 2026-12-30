//! Walking an area: what its placed models are solid with, a capsule that
//! climbs their steps and slides along their walls, and the camera's boom.
//!
//! Everything here is plain maths over triangles, in the space areas place
//! their models in: metres, x right, y up, -z forward (how the area data
//! reads; the viewer's axes are the same). No window is needed, so it is
//! tested on synthetic triangles. Whether it *feels* like SWTOR's own
//! movement is the owner's to judge.
//!
//! The numbers are a SWTOR character's, roughly: 0.35 m round, 1.8 m tall,
//! steps up to 0.45 m, stands on anything up to 45 degrees, gravity
//! 20 m/s². [verify] each against the game.
//!
//! Collision is read from the models an area places: every mesh with
//! triangles, the same geometry the viewer draws. SWTOR's own files may also
//! carry dedicated collision proxies; that the drawn geometry is enough to
//! walk on is [verify] on the ship.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use fmt_swtor::gr2;
use fmt_swtor::math::{Quat, Transform, V3};

use crate::areas::Placed;
use crate::platforms::PlatformPath;
use crate::spawners::{GR2_TO_METRES, placement_turn};

/// A triangle in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Triangle {
    pub a: V3,
    pub b: V3,
    pub c: V3,
}

impl Triangle {
    pub fn new(a: V3, b: V3, c: V3) -> Self {
        Triangle { a, b, c }
    }

    /// The way it faces, or zero when it has no area.
    pub fn normal(&self) -> V3 {
        (self.b - self.a)
            .cross(self.c - self.a)
            .normalized()
            .unwrap_or(V3::ZERO)
    }

    /// The nearest point of the triangle to `p`.
    pub fn closest(&self, p: V3) -> V3 {
        closest_on_triangle(p, self.a, self.b, self.c)
    }

    /// The surface over or under `p`: its height, and how far `p` is from it
    /// in the horizontal plane. `None` when the triangle is edge-on.
    pub fn over(&self, p: V3) -> Option<(f32, f32)> {
        let flat = |v: V3| V3::new(v.x, 0.0, v.z);
        let (a, b, c) = (flat(self.a), flat(self.b), flat(self.c));
        let q = closest_on_triangle(flat(p), a, b, c);
        let [wa, wb, wc] = barycentric(q, a, b, c)?;
        let y = wa * self.a.y + wb * self.b.y + wc * self.c.y;
        Some((y, ((q.x - p.x).powi(2) + (q.z - p.z).powi(2)).sqrt()))
    }

    /// Scaled, turned, then moved, as a placement puts a model.
    pub fn placed(&self, at: V3, turn: Quat, scale: V3) -> Triangle {
        let place = |v: V3| at + turn.rotate(scale_componentwise(v, scale));
        Triangle::new(place(self.a), place(self.b), place(self.c))
    }
}

/// A triangle of a model, and whether a shot strikes sparks from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Face {
    pub tri: Triangle,
    pub sparks: bool,
}

impl From<Triangle> for Face {
    fn from(tri: Triangle) -> Self {
        Face { tri, sparks: false }
    }
}

/// `v` with each axis multiplied by the matching `scale` axis.
fn scale_componentwise(v: V3, scale: V3) -> V3 {
    V3::new(v.x * scale.x, v.y * scale.y, v.z * scale.z)
}

/// A triangle with what the queries reject it by: its bounds and its facing.
#[derive(Debug, Clone, Copy)]
struct Solid {
    tri: Triangle,
    min: V3,
    max: V3,
    normal: V3,
    /// Whether a shot strikes sparks from it (see [`crate::sparks`]).
    sparks: bool,
}

impl Solid {
    fn new(tri: Triangle) -> Option<Solid> {
        let normal = tri.normal();
        if normal == V3::ZERO {
            return None;
        }
        Some(Solid {
            tri,
            min: least(tri.a, least(tri.b, tri.c)),
            max: greatest(tri.a, greatest(tri.b, tri.c)),
            normal,
            sparks: false,
        })
    }

    /// Whether a sphere of radius `r` at `p` is anywhere near the bounds.
    fn near(&self, p: V3, r: f32) -> bool {
        p.x >= self.min.x - r
            && p.x <= self.max.x + r
            && p.y >= self.min.y - r
            && p.y <= self.max.y + r
            && p.z >= self.min.z - r
            && p.z <= self.max.z + r
    }

    /// How much like ground it is: 1 flat, 0 a wall.
    fn upright(&self) -> f32 {
        self.normal.y.abs()
    }

    /// Low enough to step onto rather than be stopped by.
    fn steppable(&self, feet: f32, step: f32) -> bool {
        self.max.y <= feet + step
    }
}

fn least(a: V3, b: V3) -> V3 {
    V3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z))
}

fn greatest(a: V3, b: V3) -> V3 {
    V3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z))
}

/// A 3D axis-aligned bounding box in metres.
#[derive(Debug, Clone, Copy)]
struct Aabb3 {
    min: V3,
    max: V3,
}

impl Aabb3 {
    const EMPTY: Self = Self {
        min: V3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY),
        max: V3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY),
    };

    #[inline]
    fn from_min_max(min: V3, max: V3) -> Self {
        Self { min, max }
    }

    #[inline]
    fn from_triangle(tri: &Triangle) -> Self {
        Self {
            min: least(tri.a, least(tri.b, tri.c)),
            max: greatest(tri.a, greatest(tri.b, tri.c)),
        }
    }

    #[inline]
    fn union(&self, other: &Self) -> Self {
        Self {
            min: least(self.min, other.min),
            max: greatest(self.max, other.max),
        }
    }

    #[inline]
    fn overlaps(&self, other: &Self) -> bool {
        self.max.x >= other.min.x
            && self.min.x <= other.max.x
            && self.max.y >= other.min.y
            && self.min.y <= other.max.y
            && self.max.z >= other.min.z
            && self.min.z <= other.max.z
    }

    #[inline]
    fn intersect(&self, other: &Self) -> Self {
        Self {
            min: greatest(self.min, other.min),
            max: least(self.max, other.max),
        }
    }

    #[inline]
    fn centroid_axis(&self, axis: usize) -> f32 {
        match axis {
            0 => (self.min.x + self.max.x) * 0.5,
            1 => (self.min.y + self.max.y) * 0.5,
            _ => (self.min.z + self.max.z) * 0.5,
        }
    }

    #[inline]
    fn longest_axis(&self) -> usize {
        let dx = self.max.x - self.min.x;
        let dy = self.max.y - self.min.y;
        let dz = self.max.z - self.min.z;
        if dx >= dy && dx >= dz {
            0
        } else if dy >= dz {
            1
        } else {
            2
        }
    }

    /// Transforms a local-space AABB into world space.
    fn transform(&self, origin: V3, turn: Quat, scale: V3) -> Self {
        let xs = [self.min.x, self.max.x];
        let ys = [self.min.y, self.max.y];
        let zs = [self.min.z, self.max.z];
        let mut out = Self::EMPTY;
        for x in xs {
            for y in ys {
                for z in zs {
                    let p = origin + turn.rotate(V3::new(x * scale.x, y * scale.y, z * scale.z));
                    out.min = least(out.min, p);
                    out.max = greatest(out.max, p);
                }
            }
        }
        out
    }

    /// Transforms a finite world-space query AABB into an instance's local space.
    fn inverse_transform(&self, origin: V3, inv_turn: Quat, inv_scale: V3) -> Self {
        let xs = [self.min.x, self.max.x];
        let ys = [self.min.y, self.max.y];
        let zs = [self.min.z, self.max.z];
        let mut out = Self::EMPTY;
        for x in xs {
            for y in ys {
                for z in zs {
                    let rel = inv_turn.rotate(V3::new(x, y, z) - origin);
                    let local = V3::new(
                        rel.x * inv_scale.x,
                        rel.y * inv_scale.y,
                        rel.z * inv_scale.z,
                    );
                    out.min = least(out.min, local);
                    out.max = greatest(out.max, local);
                }
            }
        }
        out
    }
}

/// One flat node in an immutable 3D BVH.
#[derive(Debug, Clone, Copy)]
struct BvhNode {
    min: V3,
    max: V3,
    /// When `count > 0`, leaf starting at `left_or_first` with `count` items.
    /// When `count == 0`, internal node with left child `left_or_first` and
    /// right child `left_or_first + 1`.
    left_or_first: u32,
    count: u32,
}

impl BvhNode {
    #[inline]
    fn bounds(&self) -> Aabb3 {
        Aabb3 {
            min: self.min,
            max: self.max,
        }
    }
}

/// Immutable flat 3D BVH supporting zero-allocation stack traversal.
#[derive(Debug, Clone, Default)]
struct Bvh {
    nodes: Vec<BvhNode>,
}

impl Bvh {
    const LEAF_SIZE: usize = 4;

    fn build<T>(items: &mut [T], bounds_of: impl Fn(&T) -> Aabb3) -> Self {
        if items.is_empty() {
            return Self::default();
        }
        let mut nodes = Vec::with_capacity(items.len() * 2);
        nodes.push(BvhNode {
            min: V3::ZERO,
            max: V3::ZERO,
            left_or_first: 0,
            count: 0,
        });
        Self::build_node(&mut nodes, 0, items, 0, &bounds_of);
        Self { nodes }
    }

    fn build_node<T>(
        nodes: &mut Vec<BvhNode>,
        node_idx: usize,
        slice: &mut [T],
        offset: usize,
        bounds_of: &impl Fn(&T) -> Aabb3,
    ) {
        let mut bounds = Aabb3::EMPTY;
        for item in slice.iter() {
            bounds = bounds.union(&bounds_of(item));
        }
        if slice.len() <= Self::LEAF_SIZE {
            nodes[node_idx] = BvhNode {
                min: bounds.min,
                max: bounds.max,
                left_or_first: offset as u32,
                count: slice.len() as u32,
            };
            return;
        }
        let axis = bounds.longest_axis();
        let mid = slice.len() / 2;
        slice.select_nth_unstable_by(mid, |a, b| {
            bounds_of(a)
                .centroid_axis(axis)
                .total_cmp(&bounds_of(b).centroid_axis(axis))
        });
        let left_idx = nodes.len();
        nodes.push(BvhNode {
            min: V3::ZERO,
            max: V3::ZERO,
            left_or_first: 0,
            count: 0,
        });
        nodes.push(BvhNode {
            min: V3::ZERO,
            max: V3::ZERO,
            left_or_first: 0,
            count: 0,
        });
        nodes[node_idx] = BvhNode {
            min: bounds.min,
            max: bounds.max,
            left_or_first: left_idx as u32,
            count: 0,
        };
        let (left_slice, right_slice) = slice.split_at_mut(mid);
        Self::build_node(nodes, left_idx, left_slice, offset, bounds_of);
        Self::build_node(nodes, left_idx + 1, right_slice, offset + mid, bounds_of);
    }

    #[inline]
    fn root_bounds(&self) -> Option<Aabb3> {
        self.nodes.first().map(BvhNode::bounds)
    }

    /// Visits every item index whose leaf AABB overlaps `query`, using a fixed
    /// stack array with zero heap allocations. Returning `false` from `visit`
    /// stops traversal immediately.
    #[inline]
    fn visit_aabb(&self, query: &Aabb3, mut visit: impl FnMut(usize) -> bool) -> bool {
        if self.nodes.is_empty() {
            return true;
        }
        let mut stack = [0u32; 64];
        let mut sp = 1usize;
        stack[0] = 0;
        while sp > 0 {
            sp -= 1;
            let node = self.nodes[stack[sp] as usize];
            if !node.bounds().overlaps(query) {
                continue;
            }
            if node.count > 0 {
                let first = node.left_or_first as usize;
                let end = first + node.count as usize;
                for i in first..end {
                    if !visit(i) {
                        return false;
                    }
                }
            } else {
                let left = node.left_or_first;
                if sp + 2 <= stack.len() {
                    stack[sp] = left + 1;
                    stack[sp + 1] = left;
                    sp += 2;
                }
            }
        }
        true
    }
}

/// One unique model's local-space triangles indexed by an immutable 3D BVH.
#[derive(Clone, Debug)]
struct ModelBvh {
    faces: Vec<Face>,
    bvh: Bvh,
    bounds: Aabb3,
}

impl ModelBvh {
    fn build(mut faces: Vec<Face>) -> Option<Self> {
        if faces.is_empty() {
            return None;
        }
        let bvh = Bvh::build(&mut faces, |face| Aabb3::from_triangle(&face.tri));
        let bounds = bvh.root_bounds()?;
        Some(Self { faces, bvh, bounds })
    }
}

/// One placed model's transform and exact 3D world AABB, referencing its shared
/// local-space [`ModelBvh`] in `Collision::models`.
#[derive(Clone, Debug)]
struct PlacedCollider {
    bounds: Aabb3,
    model_idx: u32,
    source_idx: u32,
    origin: V3,
    turn: Quat,
    inv_turn: Quat,
    scale: V3,
    inv_scale: V3,
    active: bool,
    ignore_camera: bool,
}

impl PlacedCollider {
    /// Visits every triangle of `model`, placed as this places it, whose
    /// bounds overlap `query`. `false` when `visit` stopped it.
    fn visit(
        &self,
        model: &ModelBvh,
        query: &Aabb3,
        visit: &mut impl FnMut(Solid) -> bool,
    ) -> bool {
        if !self.bounds.overlaps(query) {
            return true;
        }
        // Clip query to the instance's finite world bounds before
        // inverse-transforming so queries with `-inf` Y stay finite,
        // and pad slightly so large world-space origins (e.g. 700..5000 m)
        // cannot round flat local triangles outside `local_query`.
        let clipped = query.intersect(&self.bounds);
        let mut local_query = clipped.inverse_transform(self.origin, self.inv_turn, self.inv_scale);
        let pad = V3::new(1e-3, 1e-3, 1e-3);
        local_query.min = local_query.min - pad;
        local_query.max = local_query.max + pad;
        model.bvh.visit_aabb(&local_query, |tri_idx| {
            let Face {
                tri: local_tri,
                sparks,
            } = model.faces[tri_idx];
            if !Aabb3::from_triangle(&local_tri).overlaps(&local_query) {
                return true;
            }
            let world_tri = local_tri.placed(self.origin, self.turn, self.scale);
            let Some(solid) = Solid::new(world_tri) else {
                return true;
            };
            let solid = Solid { sparks, ..solid };
            if Aabb3::from_min_max(solid.min, solid.max).overlaps(query) {
                visit(solid)
            } else {
                true
            }
        })
    }
}

/// A lift or moving platform. Its place comes from [`Collision`]'s platform
/// clock, so moving it changes nothing here and copies nothing.
#[derive(Clone, Debug)]
struct MovingCollider {
    model: Arc<ModelBvh>,
    path: Arc<PlatformPath>,
    /// Where the model sits on the platform.
    local: Transform,
    scale: V3,
    /// Everything the model can touch on its whole round.
    reach: Aabb3,
    active: bool,
}

impl MovingCollider {
    /// Whether the model may touch `query` at some moment of its round.
    fn may_touch(&self, query: &Aabb3) -> bool {
        self.active && self.reach.overlaps(query)
    }
}

impl MovingCollider {
    /// The model as a placed one, where the platform is at `secs`.
    fn placed(&self, secs: f64) -> PlacedCollider {
        let at = self.path.at(secs).then(self.local);
        let scale = self.scale;
        PlacedCollider {
            bounds: self
                .model
                .bounds
                .transform(at.translation, at.rotation, scale),
            model_idx: 0,
            source_idx: 0,
            origin: at.translation,
            turn: at.rotation,
            inv_turn: at.rotation.inverse(),
            scale,
            inv_scale: V3::new(1.0 / scale.x, 1.0 / scale.y, 1.0 / scale.z),
            active: true,
            ignore_camera: false,
        }
    }
}

/// The side of one cell of [`Collision`]'s 2D terrain tile grid, in metres.
const TERRAIN_CELL: f32 = 64.0;

fn terrain_cell_of(x: f32, z: f32) -> (i32, i32) {
    (
        (x / TERRAIN_CELL).floor() as i32,
        (z / TERRAIN_CELL).floor() as i32,
    )
}

/// One terrain heightmap tile stored as a compact 64x64 height grid for O(1)
/// ground and camera queries without inserting millions of terrain triangles
/// into the prop collision hash map.
#[derive(Clone, Debug)]
struct HeightTile {
    min_x: f32,
    max_x: f32,
    min_z: f32,
    max_z: f32,
    origin: V3,
    turn: Quat,
    inv_turn: Quat,
    scale: V3,
    /// The grid point that sits on the tile's position
    /// (`terrain::grid_centre`): tiles are centred on their instance.
    centre: (f32, f32),
    /// Row-major `j * 64 + i` heights in game units (`f32::NAN` when absent).
    heights: Vec<f32>,
}

impl HeightTile {
    fn from_placed(placed: &crate::terrain::PlacedTile) -> Option<Self> {
        let (low, high) = placed.bounds()?;
        let side = usize::from(fmt_swtor::hms::GRID_SIDE);
        let mut heights = vec![f32::NAN; side * side];
        if let Some(f) = &placed.tile.field {
            // The heightfield is the terrain (see `terrain::PlacedTile`), so
            // walking follows the surface that is drawn. A hole stays absent.
            for y in 0..f.depth.min(side) {
                for x in 0..f.width.min(side) {
                    // A point is ground when any cell it is a corner of is
                    // drawn; a cell is named by its low corner.
                    let solid = [
                        (x, y),
                        (x.wrapping_sub(1), y),
                        (x, y.wrapping_sub(1)),
                        (x.wrapping_sub(1), y.wrapping_sub(1)),
                    ]
                    .iter()
                    .any(|&(cx, cy)| cx + 1 < f.width && cy + 1 < f.depth && f.is_solid(cx, cy));
                    if solid {
                        heights[y * side + x] = f.height(x, y);
                    }
                }
            }
        } else {
            for s in &placed.tile.samples {
                let (i, j) = (usize::from(s.i), usize::from(s.j));
                if i < side && j < side && s.height.is_finite() {
                    heights[j * side + i] = s.height;
                }
            }
        }
        Some(HeightTile {
            min_x: low.x,
            max_x: high.x,
            min_z: low.z,
            max_z: high.z,
            origin: V3::from_array(placed.position),
            turn: placed.turn,
            inv_turn: placed.turn.inverse(),
            scale: V3::from_array(placed.scale),
            centre: placed.grid_centre(),
            heights,
        })
    }

    /// Samples world height and surface uprightness (`normal.y.abs()`) under
    /// `(x, z)`, returning `None` outside this tile's populated cells.
    fn sample(&self, p: V3) -> Option<(f32, f32)> {
        if p.x < self.min_x || p.x > self.max_x || p.z < self.min_z || p.z > self.max_z {
            return None;
        }
        if self.scale.x.abs() < 1e-6 || self.scale.z.abs() < 1e-6 {
            return None;
        }
        let step_m = fmt_swtor::hms::SAMPLE_SPACING * GR2_TO_METRES;
        let rel = self.inv_turn.rotate(p - self.origin);
        let ux = rel.x / self.scale.x;
        let uz = rel.z / self.scale.z;
        let gi = ux / step_m + self.centre.0;
        let gj = uz / step_m + self.centre.1;
        let side = usize::from(fmt_swtor::hms::GRID_SIDE);
        let max_coord = (side - 1) as f32;
        if gi < 0.0 || gj < 0.0 || gi > max_coord || gj > max_coord {
            return None;
        }
        let i0 = (gi.floor() as usize).min(side - 2);
        let j0 = (gj.floor() as usize).min(side - 2);
        let fi = (gi - i0 as f32).clamp(0.0, 1.0);
        let fj = (gj - j0 as f32).clamp(0.0, 1.0);
        let h00 = self.heights[j0 * side + i0];
        let h10 = self.heights[j0 * side + (i0 + 1)];
        let h01 = self.heights[(j0 + 1) * side + i0];
        let h11 = self.heights[(j0 + 1) * side + (i0 + 1)];
        let (h, dh_di, dh_dj) = if fi + fj <= 1.0 {
            if !(h00.is_finite() && h10.is_finite() && h01.is_finite()) {
                return None;
            }
            let dh_i = h10 - h00;
            let dh_j = h01 - h00;
            (h00 + fi * dh_i + fj * dh_j, dh_i, dh_j)
        } else {
            if !(h11.is_finite() && h10.is_finite() && h01.is_finite()) {
                return None;
            }
            let dh_i = h11 - h01;
            let dh_j = h11 - h10;
            (
                h11 + (1.0 - fi) * (h01 - h11) + (1.0 - fj) * (h10 - h11),
                dh_i,
                dh_j,
            )
        };
        let local_m = V3::new(
            ux * self.scale.x,
            h * GR2_TO_METRES * self.scale.y,
            uz * self.scale.z,
        );
        let world = self.origin + self.turn.rotate(local_m);
        let dy_dx = (dh_di * GR2_TO_METRES * self.scale.y) / (step_m * self.scale.x);
        let dy_dz = (dh_dj * GR2_TO_METRES * self.scale.y) / (step_m * self.scale.z);
        let normal = self
            .turn
            .rotate(V3::new(-dy_dx, 1.0, -dy_dz))
            .normalized()
            .unwrap_or(V3::Y);
        Some((world.y, normal.y.abs()))
    }
}

/// What a [`SurfaceHit`] landed on. A `Placed` number is only good for the
/// [`Collision`] it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Terrain,
    /// A raw triangle that belongs to no placed model.
    Fixed,
    Placed(u32),
    /// A lift or moving platform, by its order in [`Collision::add_platform`].
    Moving(u32),
}

/// Where a line met a surface, from [`Collision::segment_hit`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceHit {
    pub point: V3,
    /// The way the surface faces, towards the side the line came from.
    pub normal: V3,
    /// Metres along the line.
    pub distance: f32,
    pub surface: Surface,
    /// Whether the surface is metal, going by its material's name. Terrain
    /// never is.
    pub sparks: bool,
}

/// Everything solid in an area: placed models indexed by a two-level immutable
/// 3D BVH (one top-level BVH over placed instances and one local-space BVH per
/// unique model), raw synthetic triangles indexed by a flat 3D BVH, and `.hms`
/// terrain heightmap tiles indexed by a 2D 64 m grid.
///
/// Queries traverse the BVH with fixed-size stack arrays and transform query
/// AABBs into each candidate instance's local space, requiring zero mutex locks
/// and zero heap allocations per query.
#[derive(Clone, Debug, Default)]
pub struct Collision {
    solids: Vec<Solid>,
    solid_bvh: Bvh,
    models: Vec<ModelBvh>,
    instances: Vec<PlacedCollider>,
    /// Maps original placement order to the BVH-reordered index in `instances`.
    instance_map: Vec<u32>,
    instance_bvh: Bvh,
    total_instance_tris: usize,
    terrain: Vec<HeightTile>,
    terrain_cells: HashMap<(i32, i32), Vec<u32>>,
    platforms: Vec<MovingCollider>,
    /// Seconds the platforms have run, as `f64` bits. It is shared by every
    /// copy of this collision and set without a lock or a copy.
    platform_clock: Arc<AtomicU64>,
}

impl Collision {
    pub fn is_empty(&self) -> bool {
        self.solids.is_empty()
            && self.instances.is_empty()
            && self.terrain.is_empty()
            && self.platforms.is_empty()
    }

    /// Returns the original `source_idx` (placement order before BVH
    /// reordering) for a [`Surface::Placed`] collider index.
    pub fn placed_source_index(&self, bvh_idx: u32) -> Option<usize> {
        self.instances
            .get(bvh_idx as usize)
            .map(|inst| inst.source_idx as usize)
    }

    /// Adds a lift or moving platform: a model's own triangles, where the
    /// model sits on the platform, and the way the platform goes. Returns
    /// its index for [`Self::set_instance_active`], after those of every
    /// placed model, or `None` where there is nothing to stand on.
    pub fn add_platform(
        &mut self,
        faces: Vec<impl Into<Face>>,
        path: Arc<PlatformPath>,
        local: Transform,
        scale: V3,
    ) -> Option<usize> {
        if scale.x.abs() < 1e-6 || scale.y.abs() < 1e-6 || scale.z.abs() < 1e-6 {
            return None;
        }
        let model = ModelBvh::build(faces.into_iter().map(Into::into).collect())?;
        // The platform may turn on its way, so a stop's box is as wide as
        // the model's farthest corner from the platform's middle.
        let on_platform = model
            .bounds
            .transform(local.translation, local.rotation, scale);
        let far = greatest(-on_platform.min, on_platform.max).length();
        let far = V3::new(far, far, far);
        let reach = path.stops().fold(Aabb3::EMPTY, |all, stop| {
            all.union(&Aabb3::from_min_max(
                stop.translation - far,
                stop.translation + far,
            ))
        });
        self.platforms.push(MovingCollider {
            model: Arc::new(model),
            path,
            local,
            scale,
            reach,
            active: true,
        });
        Some(self.instance_map.len() + self.platforms.len() - 1)
    }

    /// Whether anything here moves.
    pub fn has_platforms(&self) -> bool {
        !self.platforms.is_empty()
    }

    /// Seconds the platforms have run.
    pub fn platform_secs(&self) -> f64 {
        f64::from_bits(self.platform_clock.load(Ordering::Relaxed))
    }

    /// Puts every platform where it is after `secs`. What stands on one is
    /// moved by [`Self::ride_platform`].
    pub fn set_platform_secs(&self, secs: f64) {
        self.platform_clock.store(secs.to_bits(), Ordering::Relaxed);
    }

    /// The platform a grounded capsule stands on now. One that overlaps both
    /// a platform and a fixed floor stands on whichever is nearer under its
    /// middle, and on the platform where both are there.
    pub fn platform_under(&self, motion: &Motion) -> Option<u32> {
        if !motion.grounded || self.platforms.is_empty() {
            return None;
        }
        let feet = motion.feet;
        let near = V3::new(RIDE_REACH, RIDE_HEIGHT, RIDE_REACH);
        let query = Aabb3::from_min_max(feet - near, feet + near);
        if !self.platforms.iter().any(|p| p.may_touch(&query)) {
            return None;
        }
        let mut fixed = f32::INFINITY;
        let mut moving: Option<(f32, u32)> = None;
        self.visit_tagged_solids(&query, false, &mut |solid, surface| {
            if solid.upright() >= 0.45
                && let Some((y, across)) = solid.tri.over(feet)
                && across <= RIDE_REACH
                && (y - feet.y).abs() <= RIDE_HEIGHT
            {
                match surface {
                    Surface::Moving(i) => {
                        if moving.is_none_or(|(best, _)| across < best) {
                            moving = Some((across, i));
                        }
                    }
                    _ => fixed = fixed.min(across),
                }
            }
            true
        });
        if let Some((y, _)) = self.terrain_height_at(feet)
            && (y - feet.y).abs() <= RIDE_HEIGHT
        {
            fixed = 0.0;
        }
        moving
            .filter(|&(across, _)| across <= fixed + 1e-3)
            .map(|(_, i)| i)
    }

    /// Where platform `index` carries `point` between two times of the clock.
    pub fn ride_platform(&self, index: u32, point: V3, from_secs: f64, to_secs: f64) -> V3 {
        self.platforms
            .get(index as usize)
            .map_or(point, |p| p.path.carry(point, from_secs, to_secs))
    }

    /// How fast the platform under a grounded capsule moves it, in metres a
    /// second: what a jump off it starts with.
    pub fn platform_velocity(&self, motion: &Motion) -> V3 {
        const BACK: f64 = 0.02;
        let Some(index) = self.platform_under(motion) else {
            return V3::ZERO;
        };
        let now = self.platform_secs();
        let was = self.ride_platform(index, motion.feet, now, now - BACK);
        (motion.feet - was) * (1.0 / BACK as f32)
    }

    pub fn len(&self) -> usize {
        self.solids.len() + self.total_instance_tris
    }

    pub fn terrain_tile_count(&self) -> usize {
        self.terrain.len()
    }

    /// Toggles a placed collider instance active/inactive without rebuilding
    /// the top-level BVH (used by dynamic doors and phase gates). `index` is
    /// the placement's original index in the input slice, or what
    /// [`Self::add_platform`] returned.
    pub fn set_instance_active(&mut self, index: usize, active: bool) {
        if let Some(platform) = index
            .checked_sub(self.instance_map.len())
            .and_then(|i| self.platforms.get_mut(i))
        {
            platform.active = active;
            return;
        }
        if let Some(&bvh_idx) = self.instance_map.get(index)
            && let Some(inst) = self.instances.get_mut(bvh_idx as usize)
        {
            inst.active = active;
        }
    }

    /// Whether a placed collider is active, by the index that
    /// [`Self::set_instance_active`] takes.
    pub fn instance_active(&self, index: usize) -> Option<bool> {
        match index.checked_sub(self.instance_map.len()) {
            Some(i) => self.platforms.get(i).map(|p| p.active),
            None => {
                let at = *self.instance_map.get(index)?;
                self.instances.get(at as usize).map(|p| p.active)
            }
        }
    }

    /// Marks whether a placed collider blocks camera collision sweeps.
    pub fn set_instance_camera_collision(&mut self, index: usize, blocks_camera: bool) {
        if let Some(&bvh_idx) = self.instance_map.get(index)
            && let Some(inst) = self.instances.get_mut(bvh_idx as usize)
        {
            inst.ignore_camera = !blocks_camera;
        }
    }

    /// Adds decoded `.hms` terrain tiles as O(1) heightfield colliders.
    pub fn add_terrain_tiles(&mut self, tiles: &[crate::terrain::PlacedTile]) {
        for tile in tiles {
            if let Some(ht) = HeightTile::from_placed(tile) {
                let id = self.terrain.len() as u32;
                let (x0, z0) = terrain_cell_of(ht.min_x, ht.min_z);
                let (x1, z1) = terrain_cell_of(ht.max_x, ht.max_z);
                for cx in x0..=x1 {
                    for cz in z0..=z1 {
                        self.terrain_cells.entry((cx, cz)).or_default().push(id);
                    }
                }
                self.terrain.push(ht);
            }
        }
    }

    fn terrain_height_at(&self, p: V3) -> Option<(f32, f32)> {
        if self.terrain.is_empty() {
            return None;
        }
        let cell = terrain_cell_of(p.x, p.z);
        let list = self.terrain_cells.get(&cell)?;
        let mut best: Option<(f32, f32)> = None;
        for &id in list {
            if let Some((y, upright)) = self.terrain[id as usize].sample(p)
                && best.is_none_or(|(by, _)| y > by)
            {
                best = Some((y, upright));
            }
        }
        best
    }

    pub fn from_triangles(triangles: impl IntoIterator<Item = Triangle>) -> Self {
        let mut out = Collision::default();
        out.add_triangles(triangles);
        out
    }

    pub fn add_triangles(&mut self, triangles: impl IntoIterator<Item = Triangle>) {
        self.solids
            .extend(triangles.into_iter().filter_map(Solid::new));
        self.solid_bvh = Bvh::build(&mut self.solids, |s| Aabb3::from_min_max(s.min, s.max));
    }

    /// Visits every world-space `Solid` whose bounds overlap `query`, using
    /// zero heap allocations and zero locks. Returning `false` from `visit`
    /// stops traversal early.
    fn visit_solids_in_aabb(&self, query: &Aabb3, mut visit: impl FnMut(Solid) -> bool) -> bool {
        self.visit_solids_filtered(query, false, &mut visit)
    }

    fn visit_solids_filtered(
        &self,
        query: &Aabb3,
        for_camera: bool,
        visit: &mut impl FnMut(Solid) -> bool,
    ) -> bool {
        self.visit_tagged_solids(query, for_camera, &mut |s, _| visit(s))
    }

    /// [`Self::visit_solids_filtered`], also telling which surface each
    /// triangle belongs to.
    #[inline]
    fn visit_tagged_solids(
        &self,
        query: &Aabb3,
        for_camera: bool,
        visit: &mut impl FnMut(Solid, Surface) -> bool,
    ) -> bool {
        if !self.solids.is_empty()
            && !self.solid_bvh.visit_aabb(query, |i| {
                let s = self.solids[i];
                if Aabb3::from_min_max(s.min, s.max).overlaps(query) {
                    visit(s, Surface::Fixed)
                } else {
                    true
                }
            })
        {
            return false;
        }
        if !self.instances.is_empty()
            && !self.instance_bvh.visit_aabb(query, |inst_idx| {
                let inst = &self.instances[inst_idx];
                if !inst.active || (for_camera && inst.ignore_camera) {
                    return true;
                }
                let model = &self.models[inst.model_idx as usize];
                inst.visit(model, query, &mut |s| {
                    visit(s, Surface::Placed(inst_idx as u32))
                })
            })
        {
            return false;
        }
        if self.platforms.iter().any(|p| p.may_touch(query)) {
            let now = self.platform_secs();
            for (i, platform) in self.platforms.iter().enumerate() {
                if platform.may_touch(query)
                    && !platform
                        .placed(now)
                        .visit(&platform.model, query, &mut |s| {
                            visit(s, Surface::Moving(i as u32))
                        })
                {
                    return false;
                }
            }
        }
        true
    }

    /// Returns whether a sphere of `radius` at `p` touches any solid triangle
    /// that blocks camera sweeps.
    fn sphere_blocked(&self, p: V3, radius: f32) -> bool {
        let query = Aabb3::from_min_max(
            V3::new(p.x - radius, p.y - radius, p.z - radius),
            V3::new(p.x + radius, p.y + radius, p.z + radius),
        );
        !self.visit_solids_filtered(&query, true, &mut |s| {
            !(s.near(p, radius) && (s.tri.closest(p) - p).length() < radius)
        })
    }

    /// Adds a model's own triangles as one placement puts them: scaled,
    /// turned, then moved.
    pub fn add_placed(&mut self, triangles: &[Triangle], at: V3, turn: Quat, scale: V3) {
        self.add_triangles(triangles.iter().map(|t| t.placed(at, turn, scale)));
    }

    /// An area's collision: every model it placed, read once however many
    /// times it is placed, each instance where the area puts it (see
    /// [`crate::areas::area_models`]). The viewer and `tor walk` both walk
    /// this, so they walk the same world.
    pub fn from_placed(placed: &[Placed]) -> Self {
        let refs: Vec<&Placed> = placed.iter().collect();
        Self::from_placed_refs(&refs)
    }

    /// Builds two-level BVH collision from placed model references without
    /// cloning `Placed` structs, building per-model local BVHs in parallel.
    pub fn from_placed_refs(placed: &[&Placed]) -> Self {
        Self::from_placed_refs_skipping(placed, &Default::default())
    }

    /// The same, leaving out every face whose material is named in
    /// `passable` (a `PolyType` of `Ignore`: portal cards, leaves).
    pub fn from_placed_refs_skipping(
        placed: &[&Placed],
        passable: &std::collections::HashSet<String>,
    ) -> Self {
        let mut unique: Vec<&gr2::Model> = Vec::new();
        let mut index_of: HashMap<*const gr2::Model, usize> = HashMap::default();
        for p in placed {
            let ptr = Arc::as_ptr(&p.model);
            index_of.entry(ptr).or_insert_with(|| {
                let idx = unique.len();
                unique.push(&*p.model);
                idx
            });
        }
        let n = unique.len();
        let workers = std::thread::available_parallelism()
            .map(|p| p.get())
            .unwrap_or(4)
            .min(n.max(1));
        let model_bvhs: Vec<Option<ModelBvh>> = if workers <= 1 || n <= 4 {
            unique
                .iter()
                .map(|m| ModelBvh::build(faces_of_model(m, passable)))
                .collect()
        } else {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let mut slots: Vec<Option<Option<ModelBvh>>> = (0..n).map(|_| None).collect();
            let prio = tor_vfs::priority::Inherit::here();
            let per_worker = std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(workers);
                for _ in 0..workers {
                    handles.push(scope.spawn(|| {
                        tor_vfs::priority::inherit(prio);
                        let mut out = Vec::new();
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if i >= n {
                                break;
                            }
                            out.push((i, ModelBvh::build(faces_of_model(unique[i], passable))));
                        }
                        out
                    }));
                }
                handles
                    .into_iter()
                    .flat_map(|h| h.join().unwrap_or_default())
                    .collect::<Vec<_>>()
            });
            for (i, bvh) in per_worker {
                slots[i] = Some(bvh);
            }
            slots.into_iter().map(|s| s.expect("model bvh")).collect()
        };

        let mut models = Vec::with_capacity(n);
        let mut compacted_idx: Vec<Option<u32>> = vec![None; n];
        for (i, bvh) in model_bvhs.into_iter().enumerate() {
            if let Some(m) = bvh {
                compacted_idx[i] = Some(models.len() as u32);
                models.push(m);
            }
        }

        let mut instances = Vec::with_capacity(placed.len());
        let mut total_instance_tris = 0usize;
        for p in placed {
            let orig_idx = index_of[&Arc::as_ptr(&p.model)];
            let Some(model_idx) = compacted_idx[orig_idx] else {
                continue;
            };
            let scale = V3::from_array(p.scale);
            if scale.x.abs() < 1e-6 || scale.y.abs() < 1e-6 || scale.z.abs() < 1e-6 {
                continue;
            }
            let origin = V3::from_array(p.position);
            let turn = placement_turn(p.rotation);
            let inv_turn = turn.inverse();
            let inv_scale = V3::new(1.0 / scale.x, 1.0 / scale.y, 1.0 / scale.z);
            let model = &models[model_idx as usize];
            let bounds = model.bounds.transform(origin, turn, scale);
            total_instance_tris += model.faces.len();
            let source_idx = instances.len() as u32;
            instances.push(PlacedCollider {
                bounds,
                model_idx,
                source_idx,
                origin,
                turn,
                inv_turn,
                scale,
                inv_scale,
                active: true,
                ignore_camera: false,
            });
        }
        let instance_bvh = Bvh::build(&mut instances, |inst| inst.bounds);
        let mut instance_map = vec![0u32; instances.len()];
        for (bvh_idx, inst) in instances.iter().enumerate() {
            instance_map[inst.source_idx as usize] = bvh_idx as u32;
        }
        Collision {
            solids: Vec::new(),
            solid_bvh: Bvh::default(),
            models,
            instances,
            instance_map,
            instance_bvh,
            total_instance_tris,
            terrain: Vec::new(),
            terrain_cells: HashMap::default(),
            platforms: Vec::new(),
            platform_clock: Default::default(),
        }
    }

    /// One tick for a standing capsule. `horizontal` is the step the body
    /// wanted in the plane, in metres; walls push it back, low ledges lift
    /// it, steep slopes slip downhill, and gravity holds it to the floor or
    /// integrates freefall with air control.
    pub fn step(&self, body: &Body, motion: &mut Motion, horizontal: V3, dt: f32) {
        self.step_with_cast_state(body, motion, horizontal, dt, false);
    }

    /// One tick for a capsule with explicit casting/channeling awareness for
    /// ground snapping, matching the native character movement pipeline.
    ///
    /// A tick that would carry the capsule further than it can check is taken
    /// in parts: a slow frame's fall went past the floor by more than the
    /// height the feet can step up, and the player fell out of the world.
    pub fn step_with_cast_state(
        &self,
        body: &Body,
        motion: &mut Motion,
        horizontal: V3,
        dt: f32,
        casting_or_channeling: bool,
    ) {
        const MOST_PARTS: f32 = 32.0;
        let dt = dt.clamp(0.0, 0.1);
        let [vx, vz] = motion.velocity_xz;
        let across = horizontal.x.hypot(horizontal.z).max(if motion.grounded {
            0.0
        } else {
            vx.hypot(vz) * dt
        });
        let down = if motion.grounded {
            0.0
        } else {
            ((-motion.velocity_y).max(0.0) + body.gravity * dt).min(TERMINAL) * dt
        };
        let parts = (across / (body.radius * 0.8).max(0.01))
            .max(down / (body.step * 0.8).max(0.01))
            .ceil()
            .clamp(1.0, MOST_PARTS);
        let (from, teleported) = (motion.feet, motion.teleport_delta);
        // As much air control over the whole tick, however many parts.
        let air_control = 1.0 - (1.0 - dt).powf(1.0 / parts);
        let mut unstuck = false;
        for _ in 0..parts as usize {
            self.step_part(
                body,
                motion,
                horizontal * (1.0 / parts),
                dt / parts,
                air_control,
                casting_or_channeling,
            );
            unstuck |= motion.unstuck_triggered;
        }
        if parts > 1.0 {
            motion.unstuck_triggered = unstuck;
            motion.prev_feet = from;
            motion.measured_velocity = if dt > 1e-6 {
                (motion.feet - from - teleported) * (1.0 / dt)
            } else {
                V3::ZERO
            };
        }
        if motion.grounded {
            motion.last_ground = Some(motion.feet);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn step_part(
        &self,
        body: &Body,
        motion: &mut Motion,
        horizontal: V3,
        dt: f32,
        air_control: f32,
        casting_or_channeling: bool,
    ) {
        let prev_feet = motion.feet;
        motion.prev_feet = prev_feet;
        motion.unstuck_triggered = false;

        if self.is_empty() {
            motion.feet.x += horizontal.x;
            motion.feet.z += horizontal.z;
            motion.grounded = false;
            motion.slipping = false;
            motion.falling = false;
            motion.measured_velocity = if dt > 1e-6 {
                (motion.feet - prev_feet - motion.teleport_delta) * (1.0 / dt)
            } else {
                V3::ZERO
            };
            motion.teleport_delta = V3::ZERO;
            return;
        }

        let desired_vel_xz = if dt > 1e-6 {
            [horizontal.x / dt, horizontal.z / dt]
        } else {
            [0.0, 0.0]
        };

        if motion.grounded && !motion.slipping {
            // Grounded horizontal integration.
            motion.feet.x += horizontal.x;
            motion.feet.z += horizontal.z;
            motion.velocity_xz = desired_vel_xz;
            self.push_out(body, &mut motion.feet);

            // Check walkable floor and steep slip surfaces beneath the capsule.
            let floor = self.floor_under(motion.feet, body);
            let snap_limit = if casting_or_channeling {
                body.step + LIP
            } else {
                body.step.max(GROUND_SNAP_TOLERANCE) + LIP
            };
            if let Some(y) = floor
                && motion.feet.y - y <= snap_limit
            {
                motion.feet.y = y;
                motion.velocity_y = 0.0;
                motion.fall_distance = 0.0;
                motion.falling = false;
                motion.slipping = false;
                motion.stuck_timer = 0.0;
            } else if let Some((sy, normal)) = self.steep_surface_under(motion.feet, body)
                && (motion.feet.y - sy).abs() <= snap_limit
            {
                // Stepped onto a slope steeper than the standable angle: enter
                // downhill slip and project velocity along the slope.
                motion.slipping = true;
                motion.grounded = false;
                let slide_in = V3::new(
                    motion.velocity_xz[0],
                    -body.gravity * dt,
                    motion.velocity_xz[1],
                );
                let (out_vel, out_delta) = project_slope_slip(slide_in, normal, dt);
                motion.velocity_xz = [out_vel.x, out_vel.z];
                motion.velocity_y = out_vel.y;
                motion.feet = motion.feet + out_delta;
                self.push_out(body, &mut motion.feet);
            } else {
                // Walked off a ledge or jumped: enter airborne freefall.
                motion.grounded = false;
                motion.slipping = false;
                motion.velocity_y = (motion.velocity_y - body.gravity * dt).max(-TERMINAL);
                motion.feet.y += motion.velocity_y * dt;
                if motion.velocity_y < 0.0 {
                    motion.fall_distance += -motion.velocity_y * dt;
                }
                motion.falling = motion.velocity_y <= FALL_VELOCITY_THRESHOLD
                    || motion.fall_distance >= FALL_DISTANCE_THRESHOLD;
                if let Some(y) = floor
                    && motion.feet.y <= y + LIP
                {
                    motion.feet.y = y;
                    motion.velocity_y = 0.0;
                    motion.grounded = true;
                    motion.falling = false;
                    motion.fall_distance = 0.0;
                }
            }
        } else if motion.slipping {
            // Active slope slipping: project gravity + momentum downhill so
            // the character slides down without climbing the steep surface.
            if let Some((sy, normal)) = self.steep_surface_under(motion.feet, body)
                && (motion.feet.y - sy).abs() <= GROUND_SNAP_PROBE
            {
                let v = V3::new(
                    motion.velocity_xz[0],
                    (motion.velocity_y - body.gravity * dt).max(-TERMINAL),
                    motion.velocity_xz[1],
                );
                let (out_vel, out_delta) = project_slope_slip(v, normal, dt);
                motion.velocity_xz = [out_vel.x, out_vel.z];
                motion.velocity_y = out_vel.y;
                motion.feet = motion.feet + out_delta;
                self.push_out(body, &mut motion.feet);
                if let Some(y) = self.floor_under(motion.feet, body)
                    && motion.feet.y <= y + LIP
                {
                    motion.feet.y = y;
                    motion.velocity_y = 0.0;
                    motion.velocity_xz = [0.0, 0.0];
                    motion.grounded = true;
                    motion.slipping = false;
                    motion.falling = false;
                    motion.fall_distance = 0.0;
                }
            } else {
                motion.slipping = false;
            }
        } else {
            // Airborne freefall integrator matching the native solver:
            //   vy = max(vy - gravity * dt, -TERMINAL)
            //   alpha = min(dt, 1.0), over the whole tick
            //   vx += (desired_vx - vx) * alpha; vz += (desired_vz - vz) * alpha
            //   snap |v| < AIR_VEL_SNAP to 0.0
            let alpha = air_control;
            let mut vx =
                motion.velocity_xz[0] + (desired_vel_xz[0] - motion.velocity_xz[0]) * alpha;
            let mut vz =
                motion.velocity_xz[1] + (desired_vel_xz[1] - motion.velocity_xz[1]) * alpha;
            if vx.abs() < AIR_VEL_SNAP {
                vx = 0.0;
            }
            if vz.abs() < AIR_VEL_SNAP {
                vz = 0.0;
            }
            motion.velocity_xz = [vx, vz];
            motion.velocity_y = (motion.velocity_y - body.gravity * dt).max(-TERMINAL);
            motion.feet.x += vx * dt;
            motion.feet.z += vz * dt;
            self.push_out(body, &mut motion.feet);
            motion.feet.y += motion.velocity_y * dt;
            if motion.velocity_y < 0.0 {
                motion.fall_distance += -motion.velocity_y * dt;
            }
            motion.falling = motion.velocity_y <= FALL_VELOCITY_THRESHOLD
                || motion.fall_distance >= FALL_DISTANCE_THRESHOLD;

            let floor = self.floor_under(motion.feet, body);
            if let Some(y) = floor
                && motion.feet.y <= y + LIP
            {
                motion.feet.y = y;
                motion.velocity_y = 0.0;
                motion.grounded = true;
                motion.falling = false;
                motion.slipping = false;
                motion.fall_distance = 0.0;
            }
        }

        self.keep_above_terrain(body, motion, prev_feet);

        // Horizontal boundary leashing: if enabled and XZ moves outside
        // max_radius^2 by more than 1e-8 m^2, restore XZ to prev_feet while
        // preserving vertical height.
        if let Some(leash) = motion.leash
            && leash.enabled
            && leash.max_radius > 0.0
        {
            let dx = motion.feet.x - leash.center_xz[0];
            let dz = motion.feet.z - leash.center_xz[1];
            let move_sq =
                (motion.feet.x - prev_feet.x).powi(2) + (motion.feet.z - prev_feet.z).powi(2);
            if dx * dx + dz * dz > leash.max_radius * leash.max_radius
                && move_sq > UNSTUCK_EPSILON_SQ
            {
                motion.feet.x = prev_feet.x;
                motion.feet.z = prev_feet.z;
                motion.velocity_xz = [0.0, 0.0];
            }
        }

        // Unstuck recovery: while falling or slipping with negligible
        // displacement (< 1e-8 m^2), accumulate stuck_timer; trigger at 1.0 s.
        if motion.falling || motion.slipping {
            let delta = motion.feet - prev_feet;
            let dist_sq = delta.x * delta.x + delta.y * delta.y + delta.z * delta.z;
            if dist_sq < UNSTUCK_EPSILON_SQ {
                motion.stuck_timer += dt;
                if motion.stuck_timer >= UNSTUCK_THRESHOLD_SECS {
                    motion.unstuck_triggered = true;
                }
            } else {
                motion.stuck_timer = 0.0;
            }
        } else {
            motion.stuck_timer = 0.0;
        }

        // Measured world velocity with pending teleport delta subtracted.
        motion.measured_velocity = if dt > 1e-6 {
            (motion.feet - prev_feet - motion.teleport_delta) * (1.0 / dt)
        } else {
            V3::ZERO
        };
        motion.teleport_delta = V3::ZERO;
    }

    /// Finds the highest non-walkable steep slope directly under `feet`
    /// (steeper than `body.stand` but shallower than a sheer wall).
    fn steep_surface_under(&self, feet: V3, body: &Body) -> Option<(f32, V3)> {
        let mut best: Option<(f32, V3)> = None;
        let query = Aabb3::from_min_max(
            V3::new(
                feet.x - body.radius,
                feet.y - GROUND_SNAP_PROBE,
                feet.z - body.radius,
            ),
            V3::new(
                feet.x + body.radius,
                feet.y + body.step + LIP,
                feet.z + body.radius,
            ),
        );
        self.visit_solids_in_aabb(&query, |solid| {
            let ny = solid.normal.y;
            if ny > 0.15
                && ny < body.stand
                && let Some((y, across)) = solid.tri.over(feet)
                && across <= body.radius
                && y <= feet.y + body.step + LIP
                && best.is_none_or(|(by, _)| y > by)
            {
                best = Some((y, solid.normal));
            }
            true
        });
        if let Some((y, upright)) = self.terrain_height_at(feet)
            && upright < body.stand
            && y >= feet.y - GROUND_SNAP_PROBE
            && y <= feet.y + body.step + LIP
            && best.is_none_or(|(by, _)| y > by)
        {
            let normal = self.terrain_normal(feet);
            if normal.y > 0.15 {
                best = Some((y, normal));
            }
        }
        best
    }

    /// Keeps a capsule that was above the terrain from going into it. Ground
    /// too steep to stand on is no floor, so without this a hillside was
    /// walked into like air, and what is under it is the void. A shallow way
    /// in slides back down the slope; a deep one (a cliff) is stopped as by a
    /// wall, keeping the part of the move that runs along it.
    ///
    /// A cave's or a tomb's floor carries on under the terrain it is dug
    /// into: over one, the way in is left open.
    fn keep_above_terrain(&self, body: &Body, motion: &mut Motion, from: V3) {
        /// How far below the feet a cave's floor counts, as for a jump into
        /// its mouth.
        const CAVE_FLOOR_BELOW: f32 = 4.0;
        if motion.grounded || self.terrain.is_empty() {
            return;
        }
        let under = |p: V3| {
            self.terrain_height_at(p)
                .map(|(y, _)| y - p.y)
                .filter(|depth| *depth > LIP)
        };
        if self.under_terrain(from) || under(motion.feet).is_none() {
            return;
        }
        if self
            .solid_floor_under(motion.feet, body)
            .is_some_and(|y| y >= motion.feet.y - CAVE_FLOOR_BELOW)
        {
            return;
        }
        if under(motion.feet).is_some_and(|depth| depth > body.step) {
            let normal = self.terrain_normal(motion.feet);
            let (dx, dz) = (motion.feet.x - from.x, motion.feet.z - from.z);
            let level = normal.x.hypot(normal.z).max(1e-6);
            let (nx, nz) = (normal.x / level, normal.z / level);
            let into = (dx * nx + dz * nz).min(0.0);
            let along = V3::new(
                from.x + dx - nx * into,
                motion.feet.y,
                from.z + dz - nz * into,
            );
            motion.feet = if under(along).is_none_or(|depth| depth <= body.step) {
                along
            } else {
                V3::new(from.x, motion.feet.y, from.z)
            };
            let [vx, vz] = motion.velocity_xz;
            let into = (vx * nx + vz * nz).min(0.0);
            motion.velocity_xz = [vx - nx * into, vz - nz * into];
        }
        let Some((y, upright)) = self.terrain_height_at(motion.feet) else {
            return;
        };
        if motion.feet.y >= y - LIP {
            return;
        }
        motion.feet.y = y;
        motion.fall_distance = 0.0;
        motion.falling = false;
        if upright >= body.stand {
            motion.velocity_y = 0.0;
            motion.grounded = true;
            motion.slipping = false;
            return;
        }
        let [vx, vz] = motion.velocity_xz;
        let (slide, _) = project_slope_slip(
            V3::new(vx, motion.velocity_y.min(0.0), vz),
            self.terrain_normal(motion.feet),
            0.0,
        );
        motion.velocity_xz = [slide.x, slide.z];
        motion.velocity_y = slide.y;
        motion.slipping = true;
    }

    /// Whether geometry that stops the camera, or the ground, lies between
    /// `from` and `to`: what decides that one point can see another, as a
    /// nameplate over a character behind a wall cannot be seen.
    pub fn segment_blocked(&self, from: V3, to: V3) -> bool {
        let span = to - from;
        let length = span.length();
        if length < 1e-4 {
            return false;
        }
        let dir = span * (1.0 / length);
        // The terrain is one skin over the ground, and a cave or a tomb lies
        // below it. When either end is under the skin, the walls of that
        // place decide what is hidden, and the terrain above does not.
        let under_terrain = self.under_terrain(from) || self.under_terrain(to);
        // A box a piece, so a long line does not gather the whole area.
        const PIECE: f32 = 2.0;
        let pieces = (length / PIECE).ceil().max(1.0) as usize;
        for i in 0..pieces {
            let t0 = i as f32 * PIECE;
            let t1 = ((i + 1) as f32 * PIECE).min(length);
            let (p0, p1) = (from + dir * t0, from + dir * t1);
            let query = Aabb3::from_min_max(
                V3::new(p0.x.min(p1.x), p0.y.min(p1.y), p0.z.min(p1.z)),
                V3::new(p0.x.max(p1.x), p0.y.max(p1.y), p0.z.max(p1.z)),
            );
            let clear = self.visit_solids_filtered(&query, true, &mut |s| {
                ray_triangle(from, dir, &s.tri).is_none_or(|t| t <= t0 || t > t1)
            });
            if !clear {
                return true;
            }
            let mid = from + dir * ((t0 + t1) * 0.5);
            if !under_terrain && self.terrain_height_at(mid).is_some_and(|(y, _)| mid.y < y) {
                return true;
            }
        }
        false
    }

    /// Whether there is nothing at all under `feet` to land on, as for one who
    /// has got out of the area's geometry.
    pub fn nothing_below(&self, body: &Body, feet: V3) -> bool {
        let query = Aabb3::from_min_max(
            V3::new(
                feet.x - body.radius,
                f32::NEG_INFINITY,
                feet.z - body.radius,
            ),
            V3::new(
                feet.x + body.radius,
                feet.y + body.step,
                feet.z + body.radius,
            ),
        );
        let clear = self.visit_solids_filtered(&query, false, &mut |solid| {
            solid
                .tri
                .over(feet)
                .is_none_or(|(y, across)| across > body.radius || y > feet.y + body.step)
        });
        clear
            && self
                .terrain_height_at(feet)
                .is_none_or(|(y, _)| y > feet.y + body.step)
    }

    /// Whether `p` is below the terrain's surface, as inside a cave.
    pub fn under_terrain(&self, p: V3) -> bool {
        self.terrain_height_at(p)
            .is_some_and(|(y, _)| p.y < y - UNDER_TERRAIN)
    }

    /// The first surface a short line from `from` to `to` meets, such as a
    /// lightsaber blade from its hilt to its tip. The normal faces the side
    /// `from` is on, whichever way the model's triangle is wound.
    pub fn segment_hit(&self, from: V3, to: V3) -> Option<SurfaceHit> {
        self.first_hit(from, to, false)
    }

    /// The first surface that stops a shot from `from` to `to`. A shot passes
    /// what the camera passes, such as some fences, as in
    /// [`Self::segment_blocked`].
    pub fn shot_hit(&self, from: V3, to: V3) -> Option<SurfaceHit> {
        self.first_hit(from, to, true)
    }

    fn first_hit(&self, from: V3, to: V3, for_camera: bool) -> Option<SurfaceHit> {
        let span = to - from;
        let length = span.length();
        if !length.is_finite() || length < 1e-4 {
            return None;
        }
        let dir = span * (1.0 / length);
        let query = Aabb3::from_min_max(least(from, to), greatest(from, to));
        let mut best: Option<SurfaceHit> = None;
        self.visit_tagged_solids(&query, for_camera, &mut |s, surface| {
            if let Some(t) = ray_triangle(from, dir, &s.tri)
                && t <= length
                && best.is_none_or(|b| t < b.distance)
            {
                let normal = s.tri.normal();
                best = Some(SurfaceHit {
                    point: from + dir * t,
                    normal: if normal.dot(dir) > 0.0 {
                        -normal
                    } else {
                        normal
                    },
                    distance: t,
                    surface,
                    sparks: s.sparks,
                });
            }
            true
        });
        if let Some(hit) = self.terrain_segment_hit(from, dir, length)
            && best.is_none_or(|b| hit.distance < b.distance)
        {
            best = Some(hit);
        }
        best
    }

    /// Where a line that starts above the terrain first goes under it.
    fn terrain_segment_hit(&self, from: V3, dir: V3, length: f32) -> Option<SurfaceHit> {
        // Terrain samples stand 2 m apart, so steps of a quarter metre do
        // not jump over a fold of the ground.
        const STEP: f32 = 0.25;
        let above = |t: f32| {
            let p = from + dir * t;
            self.terrain_height_at(p).map(|(y, _)| p.y - y)
        };
        if above(0.0)? <= 0.0 {
            return None;
        }
        let steps = (length / STEP).ceil().max(1.0) as usize;
        let mut low = 0.0;
        for i in 1..=steps {
            let high = (i as f32 * STEP).min(length);
            if above(high)? > 0.0 {
                low = high;
                continue;
            }
            let mut high = high;
            for _ in 0..12 {
                let middle = (low + high) * 0.5;
                if above(middle)? > 0.0 {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            let point = from + dir * high;
            return Some(SurfaceHit {
                point,
                normal: self.terrain_normal(point),
                distance: high,
                surface: Surface::Terrain,
                sparks: false,
            });
        }
        None
    }

    /// The way the terrain faces at `p`, from its height a little to each
    /// side. A side with no terrain counts as level.
    fn terrain_normal(&self, p: V3) -> V3 {
        const REACH: f32 = 0.05;
        let height = |x: f32, z: f32| {
            self.terrain_height_at(V3::new(p.x + x, p.y, p.z + z))
                .map_or(p.y, |(y, _)| y)
        };
        let dx = height(REACH, 0.0) - height(-REACH, 0.0);
        let dz = height(0.0, REACH) - height(0.0, -REACH);
        V3::new(-dx, 2.0 * REACH, -dz).normalized().unwrap_or(V3::Y)
    }

    /// The height of the terrain under or over `p`, when there is any.
    pub fn terrain_y(&self, p: V3) -> Option<f32> {
        self.terrain_height_at(p).map(|(y, _)| y)
    }

    /// Visits every solid triangle whose bounds overlap the box from `low`
    /// to `high`, with the surface it belongs to. Terrain is not visited, nor
    /// are moving platforms: a mark laid on one would stay behind.
    pub fn visit_surfaces(&self, low: V3, high: V3, mut visit: impl FnMut(Triangle, Surface)) {
        let query = Aabb3::from_min_max(low, high);
        self.visit_tagged_solids(&query, false, &mut |s, surface| {
            if !matches!(surface, Surface::Moving(_)) {
                visit(s.tri, surface);
            }
            true
        });
    }

    /// Whether `surface` is still there: an opened door is not.
    pub fn surface_active(&self, surface: Surface) -> bool {
        match surface {
            Surface::Terrain | Surface::Fixed => true,
            Surface::Placed(i) => self.instances.get(i as usize).is_some_and(|p| p.active),
            Surface::Moving(i) => self.platforms.get(i as usize).is_some_and(|p| p.active),
        }
    }

    /// Where a camera looking along `forward` can stand: the boom from
    /// `focus` backwards, pulled in to the first geometry in its way. With
    /// no room left it stands in the character's head instead.
    pub fn camera(&self, focus: V3, forward: V3, wanted: f32, radius: f32) -> Shot {
        let back = -forward;
        let stride = (radius * 0.5).max(0.05);
        let mut free = wanted;
        let mut t = 0.0;
        // A heightfield is one skin over the ground. A character inside a
        // cave or under an overhang the terrain covers stands below it, and
        // the boom there is stopped by the cave's own walls: the terrain
        // above must not stop it, or every such view is first person.
        let focus_under_terrain = self.under_terrain(focus);
        while t <= wanted {
            let probe = focus + back * t;
            let hit_terrain = !focus_under_terrain
                && self
                    .terrain_height_at(probe)
                    .is_some_and(|(y, _)| probe.y < y + radius);
            if hit_terrain || self.sphere_blocked(probe, radius) {
                free = (t - stride).max(0.0);
                break;
            }
            t += stride;
        }
        if free < FIRST_PERSON {
            Shot {
                eye: focus,
                look: focus + forward,
                first_person: true,
            }
        } else {
            let eye = focus + back * free;
            Shot {
                eye,
                look: eye + forward,
                first_person: false,
            }
        }
    }

    /// Finds a walkable 3D path from `start` to `goal` over this area's
    /// collision geometry using A* over a `(1.5 m, 0.75 m, 1.5 m)` grid.
    ///
    /// Every candidate edge is validated with the same [`Self::step`] capsule
    /// sweep the player uses, so the returned waypoints stay grounded, climb
    /// stairs and ramps, route around walls, and never step off ledges.
    pub fn find_path(
        &self,
        body: &Body,
        start: V3,
        goal: V3,
        max_expansions: usize,
    ) -> Option<Vec<V3>> {
        use std::cmp::Ordering;
        use std::collections::BinaryHeap;

        if self.solids.is_empty() && self.instances.is_empty() {
            return Some(vec![goal]);
        }

        const STEP: f32 = 1.5;
        const Y_STEP: f32 = 0.75;
        const GOAL_XY: f32 = 2.2;
        const GOAL_Y: f32 = 1.8;

        #[derive(Clone, Copy, PartialEq)]
        struct Node {
            f: f32,
            g: f32,
            key: (i32, i32, i32),
            pos: V3,
        }
        impl Eq for Node {}
        impl Ord for Node {
            fn cmp(&self, other: &Self) -> Ordering {
                other
                    .f
                    .total_cmp(&self.f)
                    .then_with(|| other.g.total_cmp(&self.g))
            }
        }
        impl PartialOrd for Node {
            fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
                Some(self.cmp(other))
            }
        }

        let key_of = |p: V3| -> (i32, i32, i32) {
            (
                (p.x / STEP).round() as i32,
                (p.y / Y_STEP).round() as i32,
                (p.z / STEP).round() as i32,
            )
        };
        let heuristic = |p: V3| -> f32 {
            let dx = goal.x - p.x;
            let dy = goal.y - p.y;
            let dz = goal.z - p.z;
            (dx * dx + dy * dy + dz * dz).sqrt() * 1.15
        };

        let start_y = self.floor_under(start, body).unwrap_or(start.y);
        let start_pos = V3::new(start.x, start_y, start.z);
        let start_key = key_of(start_pos);

        let mut open = BinaryHeap::new();
        let mut best_g: HashMap<(i32, i32, i32), f32> = HashMap::new();
        let mut parent: HashMap<(i32, i32, i32), (i32, i32, i32)> = HashMap::new();
        let mut pos_of: HashMap<(i32, i32, i32), V3> = HashMap::new();

        best_g.insert(start_key, 0.0);
        pos_of.insert(start_key, start_pos);
        open.push(Node {
            f: heuristic(start_pos),
            g: 0.0,
            key: start_key,
            pos: start_pos,
        });

        let dirs: [(i32, i32); 8] = [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ];

        let mut expansions = 0usize;
        let mut reached: Option<(i32, i32, i32)> = None;

        while let Some(cur) = open.pop() {
            if cur.g > *best_g.get(&cur.key).unwrap_or(&f32::INFINITY) + 1e-4 {
                continue;
            }
            let hxy = ((goal.x - cur.pos.x).powi(2) + (goal.z - cur.pos.z).powi(2)).sqrt();
            if hxy <= GOAL_XY && (goal.y - cur.pos.y).abs() <= GOAL_Y {
                reached = Some(cur.key);
                break;
            }
            expansions += 1;
            if expansions > max_expansions {
                break;
            }

            for (dx, dz) in dirs {
                let target_x = (cur.key.0 + dx) as f32 * STEP;
                let target_z = (cur.key.2 + dz) as f32 * STEP;
                let step_vec = V3::new(target_x - cur.pos.x, 0.0, target_z - cur.pos.z);
                let mut probe = Motion {
                    feet: cur.pos,
                    velocity_y: 0.0,
                    grounded: true,
                    ..Motion::default()
                };
                let sub = 8;
                let micro = V3::new(step_vec.x / sub as f32, 0.0, step_vec.z / sub as f32);
                let mut stayed_grounded = true;
                for _ in 0..sub {
                    self.step(body, &mut probe, micro, 0.05);
                    if !probe.grounded {
                        stayed_grounded = false;
                        break;
                    }
                }
                if !stayed_grounded {
                    continue;
                }
                let err_xy =
                    ((probe.feet.x - target_x).powi(2) + (probe.feet.z - target_z).powi(2)).sqrt();
                if err_xy > 0.55 || (probe.feet.y - cur.pos.y).abs() > 1.3 {
                    continue;
                }
                let next_key = key_of(probe.feet);
                if next_key == cur.key {
                    continue;
                }
                let cost = (probe.feet - cur.pos).length();
                let next_g = cur.g + cost;
                if next_g + 1e-4 < *best_g.get(&next_key).unwrap_or(&f32::INFINITY) {
                    best_g.insert(next_key, next_g);
                    parent.insert(next_key, cur.key);
                    pos_of.insert(next_key, probe.feet);
                    open.push(Node {
                        f: next_g + heuristic(probe.feet),
                        g: next_g,
                        key: next_key,
                        pos: probe.feet,
                    });
                }
            }
        }

        let end_key = reached?;
        let mut raw = Vec::new();
        let mut k = end_key;
        while k != start_key {
            if let Some(&p) = pos_of.get(&k) {
                raw.push(p);
            }
            k = *parent.get(&k)?;
        }
        raw.reverse();
        if raw
            .last()
            .is_none_or(|last| ((last.x - goal.x).powi(2) + (last.z - goal.z).powi(2)).sqrt() > 0.5)
        {
            raw.push(goal);
        }

        // Simplify collinear horizontal waypoints on the same deck.
        let mut smooth: Vec<V3> = Vec::with_capacity(raw.len());
        for pt in raw {
            if smooth.len() >= 2 {
                let a = smooth[smooth.len() - 2];
                let b = smooth[smooth.len() - 1];
                let d1 = V3::new(b.x - a.x, 0.0, b.z - a.z);
                let d2 = V3::new(pt.x - b.x, 0.0, pt.z - b.z);
                let l1 = d1.length();
                let l2 = d2.length();
                if l1 > 1e-3 && l2 > 1e-3 {
                    let dot = (d1.x * d2.x + d1.z * d2.z) / (l1 * l2);
                    if dot > 0.995 && (b.y - a.y).abs() < 0.2 && (pt.y - b.y).abs() < 0.2 {
                        smooth.pop();
                    }
                }
            }
            smooth.push(pt);
        }
        Some(smooth)
    }

    /// Where a spawn point's feet should stand. A spawn point need not sit
    /// exactly on the ground, and the step's floor search only looks a step
    /// above the feet, so one a little under a floor would drop through the
    /// world. (The 4.5 m drop first seen at `story_flashpoint_tython`'s
    /// arrival was terrain placed from its tile corner; centred, the arrival
    /// stands 1.6 m above the ground.) A point with a floor
    /// at or a little below it stays where it is (most areas, and every
    /// interior checked). Otherwise the feet go up onto the nearest floor
    /// above, up to [`SPAWN_SEARCH_UP`]; with none there either, the point is
    /// left alone.
    pub fn spawn_feet(&self, body: &Body, at: V3) -> V3 {
        if self
            .floor_under(at, body)
            .is_some_and(|y| y >= at.y - SPAWN_FLOOR_BELOW)
        {
            return at;
        }
        let steps = (SPAWN_SEARCH_UP / SPAWN_SEARCH_STEP).ceil() as usize;
        for k in 1..=steps {
            let probe = V3::new(at.x, at.y + k as f32 * SPAWN_SEARCH_STEP, at.z);
            if let Some(y) = self.floor_under(probe, body)
                && y > at.y
            {
                return V3::new(at.x, y, at.z);
            }
        }
        at
    }

    /// Returns the highest walkable surface Y at `(at.x, at.z)` no higher than
    /// `at.y + max_above`, used to drape ground VFX projectors onto slopes and stairs.
    pub fn floor_y_near(&self, at: V3, max_above: f32) -> Option<f32> {
        if self.is_empty() {
            return None;
        }
        let mut best: Option<f32> = None;
        let query = Aabb3::from_min_max(
            V3::new(at.x - 0.15, at.y - 6.0, at.z - 0.15),
            V3::new(at.x + 0.15, at.y + max_above, at.z + 0.15),
        );
        self.visit_solids_in_aabb(&query, |solid| {
            if solid.upright() >= 0.45
                && let Some((y, across)) = solid.tri.over(at)
                && across <= 0.15
                && y <= at.y + max_above
                && y >= at.y - 6.0
                && best.is_none_or(|b| y > b)
            {
                best = Some(y);
            }
            true
        });
        if let Some((y, upright)) = self.terrain_height_at(at)
            && upright >= 0.45
            && y <= at.y + max_above
            && y >= at.y - 6.0
            && best.is_none_or(|b| y > b)
        {
            best = Some(y);
        }
        best
    }

    /// The highest floor under the capsule's footprint, as high as the feet
    /// could step onto it.
    fn floor_under(&self, feet: V3, body: &Body) -> Option<f32> {
        let mut best = self.solid_floor_under(feet, body);
        if let Some((y, upright)) = self.terrain_height_at(feet)
            && upright >= body.stand
            && y <= feet.y + body.step + LIP
            && best.is_none_or(|b| y > b)
        {
            best = Some(y);
        }
        best
    }

    /// [`Self::floor_under`] without the terrain: the floors of models.
    fn solid_floor_under(&self, feet: V3, body: &Body) -> Option<f32> {
        let mut best: Option<f32> = None;
        let query = Aabb3::from_min_max(
            V3::new(
                feet.x - body.radius,
                f32::NEG_INFINITY,
                feet.z - body.radius,
            ),
            V3::new(
                feet.x + body.radius,
                feet.y + body.step + LIP,
                feet.z + body.radius,
            ),
        );
        self.visit_solids_in_aabb(&query, |solid| {
            if solid.upright() >= body.stand
                && let Some((y, across)) = solid.tri.over(feet)
                && across <= body.radius
                && y <= feet.y + body.step + LIP
                && best.is_none_or(|b| y > b)
            {
                best = Some(y);
            }
            true
        });
        best
    }

    /// Pushes the capsule out of every wall it overlaps, sideways: walls
    /// that are ground underfoot, or low enough to step onto, are left to
    /// [`Self::step`]'s floor.
    fn push_out(&self, body: &Body, feet: &mut V3) {
        let radius = body.radius.max(0.01);
        let axis = (body.height - 2.0 * radius).max(0.0);
        let spheres = ((axis / radius).ceil() as usize).max(1) + 1;
        for _ in 0..PUSHES {
            let mut moved = false;
            let low = feet.y + radius;
            let reach = radius * 2.0;
            let query = Aabb3::from_min_max(
                V3::new(feet.x - reach, feet.y, feet.z - reach),
                V3::new(feet.x + reach, feet.y + body.height, feet.z + reach),
            );
            self.visit_solids_in_aabb(&query, |solid| {
                if solid.upright() >= body.stand || solid.steppable(feet.y, body.step) {
                    return true;
                }
                // The sphere that is in deepest decides how far out to go.
                let mut deepest: Option<(f32, V3)> = None;
                for i in 0..spheres {
                    let y = low + axis * i as f32 / (spheres - 1) as f32;
                    let centre = V3::new(feet.x, y, feet.z);
                    if !solid.near(centre, radius) {
                        continue;
                    }
                    let away = centre - solid.tri.closest(centre);
                    let d = away.length();
                    if d >= radius || deepest.is_some_and(|(best, _)| d >= best) {
                        continue;
                    }
                    let push = if d > 1e-4 {
                        away * ((radius - d) / d)
                    } else {
                        solid.normal * radius
                    };
                    deepest = Some((d, push));
                }
                let Some((_, mut push)) = deepest else {
                    return true;
                };
                // Only sideways: the floor decides the height.
                push.y = 0.0;
                if push.length() < 1e-6 {
                    return true;
                }
                feet.x += push.x;
                feet.z += push.z;
                moved = true;
                true
            });
            if !moved {
                return;
            }
        }
    }
}

/// A capsule: how wide, how tall, what it can step over and stand on.
#[derive(Debug, Clone, Copy)]
pub struct Body {
    pub radius: f32,
    /// Feet to the crown.
    pub height: f32,
    /// The highest ledge to step onto, and how far down the feet follow the
    /// floor.
    pub step: f32,
    /// The steepest standable surface, as the cosine of its angle from level
    /// (0.7 is about 45 degrees).
    pub stand: f32,
    pub gravity: f32,
    /// Upward speed a jump leaves the feet with.
    pub jump: f32,
}

impl Default for Body {
    fn default() -> Self {
        Body {
            radius: 0.35,
            height: 1.8,
            step: 0.45,
            stand: 0.7,
            gravity: SWTOR_GRAVITY,
            jump: DEFAULT_JUMP_SPEED,
        }
    }
}

/// Optional horizontal boundary leash restoring XZ coordinates when a player
/// attempts to move beyond `max_radius` from `center_xz`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MovementLeash {
    pub enabled: bool,
    pub center_xz: [f32; 2],
    pub max_radius: f32,
}

/// Where a capsule is and how it is moving.
#[derive(Debug, Clone, Copy, Default)]
pub struct Motion {
    /// The bottom of the capsule.
    pub feet: V3,
    /// Upward speed, in metres a second; negative falling.
    pub velocity_y: f32,
    pub grounded: bool,
    /// Horizontal velocity (metres per second) preserved across airborne ticks.
    pub velocity_xz: [f32; 2],
    /// Accumulated downward drop distance since leaving ground (metres).
    pub fall_distance: f32,
    /// True once airborne downward velocity or drop distance crosses the freefall threshold.
    pub falling: bool,
    /// True while sliding down a non-walkable steep slope.
    pub slipping: bool,
    /// Elapsed seconds spent falling or slipping with negligible displacement.
    pub stuck_timer: f32,
    /// Set to true on the tick `stuck_timer` reaches `UNSTUCK_THRESHOLD_SECS`.
    pub unstuck_triggered: bool,
    /// Previous frame foot position, used for velocity measurement and leashing.
    pub prev_feet: V3,
    /// Measured world velocity `(feet - prev_feet - teleport_delta) / dt`.
    pub measured_velocity: V3,
    /// Pending teleport displacement subtracted from `measured_velocity` once.
    pub teleport_delta: V3,
    /// Optional horizontal movement leash.
    pub leash: Option<MovementLeash>,
    /// Where the feet last stood on the ground since the capsule was put
    /// where it is.
    pub last_ground: Option<V3>,
}

/// Computes the unit downhill vector on a slope with unit `normal`:
/// `normalize(cross(cross(normal, (0, -1, 0)), normal))`.
pub fn slope_slip_vector(normal: V3) -> Option<V3> {
    let down = V3::new(0.0, -1.0, 0.0);
    normal.cross(down).cross(normal).normalized()
}

/// Projects velocity `v` onto the downhill vector of `normal` so the character
/// slides down the slope without climbing it, returning `(out_vel, out_delta)`.
pub fn project_slope_slip(mut v: V3, normal: V3, dt: f32) -> (V3, V3) {
    if v.x.abs() < AIR_VEL_SNAP {
        v.x = 0.0;
    }
    if v.z.abs() < AIR_VEL_SNAP {
        v.z = 0.0;
    }
    let Some(downhill) = slope_slip_vector(normal) else {
        return (V3::ZERO, V3::ZERO);
    };
    let speed = v.dot(downhill).max(0.0);
    let out_vel = downhill * speed;
    let out_delta = out_vel * dt;
    (out_vel, out_delta)
}

/// Gravity acceleration in metres per second squared (`-2.5` world units/s^2).
pub const SWTOR_GRAVITY: f32 = 25.0;
/// Default upward jump launch speed in metres per second for `25.0 m/s^2` gravity.
pub const DEFAULT_JUMP_SPEED: f32 = 10.5;
/// Downward velocity threshold for entering freefall (`-0.6` world units/s).
pub const FALL_VELOCITY_THRESHOLD: f32 = -6.0;
/// Vertical drop distance threshold for entering freefall (`0.25` world units).
pub const FALL_DISTANCE_THRESHOLD: f32 = 2.5;
/// Reference slope slip threshold angle in degrees (`30.0` degrees).
pub const SLIP_ANGLE_DEGREES: f32 = 30.0;
/// Downward ground-snap probe length in metres (`0.2` world units).
pub const GROUND_SNAP_PROBE: f32 = 2.0;
/// Default ground-snap tolerance in metres (`0.05` world units).
pub const GROUND_SNAP_TOLERANCE: f32 = 0.5;
/// Universal character collision margin in metres (`0.008` world units).
pub const COLLISION_MARGIN: f32 = 0.08;
/// Eye height above feet in metres (`0.17` world units).
pub const EYE_HEIGHT_METRES: f32 = 1.7;
/// Vertical midpoint clearance offset in metres (`0.1` world units).
pub const MIDPOINT_OFFSET_METRES: f32 = 1.0;
/// Minimum squared displacement (m^2) considered non-zero for unstuck/leashing (`1e-10` wu^2).
pub const UNSTUCK_EPSILON_SQ: f32 = 1e-8;
/// Duration (seconds) stuck while falling/slipping before triggering unstuck recovery.
pub const UNSTUCK_THRESHOLD_SECS: f32 = 1.0;
/// Horizontal air-velocity deadzone snap (m/s, `0.0001` wu/s).
pub const AIR_VEL_SNAP: f32 = 0.001;
/// Camera collision sphere radius in metres (`0.01` world units).
pub const CAMERA_COLLISION_RADIUS: f32 = 0.1;
/// Camera forward pullback margin from hit geometry in metres (`0.05` world units).
pub const CAMERA_PULLBACK_MARGIN: f32 = 0.5;

/// Where a ray from `origin` along unit `dir` meets `tri`, as a distance
/// along it (Möller–Trumbore); either face counts.
fn ray_triangle(origin: V3, dir: V3, tri: &Triangle) -> Option<f32> {
    let e1 = tri.b - tri.a;
    let e2 = tri.c - tri.a;
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-8 {
        return None;
    }
    let inv = 1.0 / det;
    let s = origin - tri.a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = dir.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 0.0).then_some(t)
}

/// Where the camera ended up, and whether it is first person.
#[derive(Debug, Clone, Copy)]
pub struct Shot {
    pub eye: V3,
    pub look: V3,
    pub first_person: bool,
}

/// How close the camera has to be before it moves into the character's head.
pub const FIRST_PERSON: f32 = 0.7;

/// How far below the terrain's surface a point must be to count as under it
/// (inside a cave), in metres.
const UNDER_TERRAIN: f32 = 0.5;

/// Clearance under the feet still counted as standing on the floor.
const LIP: f32 = 0.01;
/// How near a platform's surface the feet must be to ride it, in metres.
const RIDE_HEIGHT: f32 = 0.05;
/// How far from the feet's middle, across, a platform still carries.
const RIDE_REACH: f32 = 0.35;
/// A spawn point with a floor this far below it, or less, stands as it is.
const SPAWN_FLOOR_BELOW: f32 = 3.0;
/// How far above a spawn point with no floor under it the nearest floor is
/// looked for, and in what steps.
const SPAWN_SEARCH_UP: f32 = 10.0;
const SPAWN_SEARCH_STEP: f32 = 0.25;

/// Terminal fall speed in metres per second (`-7.0` world units/s).
const TERMINAL: f32 = 70.0;

/// How many times walls are pushed out of in one tick.
const PUSHES: usize = 4;

/// A model's own collision geometry in metres, in its own space: every mesh
/// with triangles, whether or not it has normals (positions are all this
/// needs).
pub fn from_model(model: &gr2::Model) -> Vec<Triangle> {
    from_model_skipping(model, &Default::default())
}

/// [`from_model`] without the faces whose material is in `passable`.
pub fn from_model_skipping(
    model: &gr2::Model,
    passable: &std::collections::HashSet<String>,
) -> Vec<Triangle> {
    faces_of_model(model, passable)
        .into_iter()
        .map(|face| face.tri)
        .collect()
}

/// [`from_model_skipping`], with whether each face is metal.
pub fn faces_of_model(
    model: &gr2::Model,
    passable: &std::collections::HashSet<String>,
) -> Vec<Face> {
    let sparks: Vec<bool> = model
        .materials
        .iter()
        .map(|name| crate::sparks::can_spark(name))
        .collect();
    let mut out = Vec::new();
    for mesh in &model.meshes {
        if mesh.indices.is_empty() || mesh.vertices.is_empty() {
            continue;
        }
        let vertex = |i: u16| {
            mesh.vertices
                .get(i as usize)
                .map(|v| V3::from_array(v.position) * GR2_TO_METRES)
        };
        let mut add = |indices: &[u16], sparks: bool| {
            for face in indices.as_chunks::<3>().0 {
                let (Some(a), Some(b), Some(c)) =
                    (vertex(face[0]), vertex(face[1]), vertex(face[2]))
                else {
                    continue;
                };
                let tri = Triangle::new(a, b, c);
                out.push(Face { tri, sparks });
            }
        };
        let alike = sparks.iter().all(|s| *s == sparks[0]);
        if passable.is_empty() && alike {
            add(&mesh.indices, sparks.first().copied().unwrap_or(false));
            continue;
        }
        for part in mesh.submeshes() {
            let at = part.material.map(|at| at as usize);
            let name = at.and_then(|at| model.materials.get(at));
            if !name.is_some_and(|name| passable.contains(name)) {
                let sparks = at.and_then(|at| sparks.get(at).copied());
                add(&part.indices, sparks.unwrap_or(false));
            }
        }
    }
    out
}

/// [`from_model`] for a compact [`gr2::StaticModel`].
pub fn from_static_model(model: &gr2::StaticModel) -> Vec<Triangle> {
    from_static_model_skipping(model, &Default::default())
}

/// [`from_model_skipping`] for a compact [`gr2::StaticModel`].
pub fn from_static_model_skipping(
    model: &gr2::StaticModel,
    passable: &std::collections::HashSet<String>,
) -> Vec<Triangle> {
    let mut out = Vec::new();
    for mesh in &model.meshes {
        if mesh.indices.is_empty() || mesh.vertices.is_empty() {
            continue;
        }
        let skipped: Vec<Vec<u16>>;
        let indices: Vec<&[u16]> = if passable.is_empty() {
            vec![&mesh.indices]
        } else {
            skipped = mesh
                .submeshes()
                .into_iter()
                .filter(|part| {
                    !part
                        .material
                        .and_then(|at| model.materials.get(at as usize))
                        .is_some_and(|name| passable.contains(name))
                })
                .map(|part| part.indices)
                .collect();
            skipped.iter().map(|v| v.as_slice()).collect()
        };
        let vertex = |i: u16| {
            mesh.vertices
                .get(i as usize)
                .map(|v| V3::from_array(v.position) * GR2_TO_METRES)
        };
        for list in indices {
            for face in list.as_chunks::<3>().0 {
                let (Some(a), Some(b), Some(c)) =
                    (vertex(face[0]), vertex(face[1]), vertex(face[2]))
                else {
                    continue;
                };
                out.push(Triangle::new(a, b, c));
            }
        }
    }
    out
}

/// The nearest point to `p` on the triangle `a b c`.
fn closest_on_triangle(p: V3, a: V3, b: V3, c: V3) -> V3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

/// A point's three weights in the triangle `a b c`, or `None` for a triangle
/// with no area.
fn barycentric(p: V3, a: V3, b: V3, c: V3) -> Option<[f32; 3]> {
    let (v0, v1, v2) = (b - a, c - a, p - a);
    let d00 = v0.dot(v0);
    let d01 = v0.dot(v1);
    let d11 = v1.dot(v1);
    let d20 = v2.dot(v0);
    let d21 = v2.dot(v1);
    let denom = d00 * d11 - d01 * d01;
    if denom.abs() < 1e-9 {
        return None;
    }
    let v = (d11 * d20 - d01 * d21) / denom;
    let w = (d00 * d21 - d01 * d20) / denom;
    Some([1.0 - v - w, v, w])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platforms::Round;

    /// A floor of two triangles at `y`, `half` metres each way.
    fn floor(y: f32, half: f32) -> Vec<Triangle> {
        let v = |x: f32, z: f32| V3::new(x, y, z);
        vec![
            Triangle::new(v(-half, -half), v(-half, half), v(half, half)),
            Triangle::new(v(-half, -half), v(half, half), v(half, -half)),
        ]
    }

    /// A wall across x at `z`, from `bottom` to `top`.
    fn wall(z: f32, bottom: f32, top: f32, half: f32) -> Vec<Triangle> {
        let v = |x: f32, y: f32| V3::new(x, y, z);
        vec![
            Triangle::new(v(-half, bottom), v(half, bottom), v(half, top)),
            Triangle::new(v(-half, bottom), v(half, top), v(-half, top)),
        ]
    }

    #[test]
    fn passable_materials_leave_no_collision() {
        let mut model = floor_model();
        model.materials = vec!["solid".into(), "portal".into()];
        model.meshes[0].pieces = vec![
            gr2::Piece {
                first_face: 0,
                faces: 1,
                material: Some(0),
                bounds: Default::default(),
            },
            gr2::Piece {
                first_face: 1,
                faces: 1,
                material: Some(1),
                bounds: Default::default(),
            },
        ];
        assert_eq!(from_model(&model).len(), 2);
        let passable: std::collections::HashSet<String> = ["portal".to_string()].into();
        assert_eq!(from_model_skipping(&model, &passable).len(), 1);
        // Each face knows whether its own material is metal.
        model.materials = vec!["all_item_pipe".into(), "all_item_rug".into()];
        let sparks: Vec<bool> = faces_of_model(&model, &Default::default())
            .iter()
            .map(|face| face.sparks)
            .collect();
        assert_eq!(sparks, [true, false]);
    }

    /// A 4 m square lift that waits 3 s at y = 0 and 3 s at y = 10, at 2 m/s,
    /// over a fixed floor at 0 with a landing at z > 2, y = 10.
    fn lift_shaft() -> Collision {
        use crate::platforms::Stop;
        let stop = |y: f32| Stop {
            at: Transform::new(V3::new(0.0, y, 0.0), Quat::IDENTITY),
            hold_secs: 3.0,
            speed: 2.0,
        };
        let path = PlatformPath::new(&[stop(0.0), stop(10.0)], Round::BackAndForth).unwrap();
        let mut c = Collision::from_triangles(floor(0.0, 20.0));
        c.add_placed(
            &floor(0.0, 2.0),
            V3::new(0.0, 10.0, 4.0),
            Quat::IDENTITY,
            V3::new(1.0, 1.0, 1.0),
        );
        c.add_platform(
            floor(0.0, 2.0),
            Arc::new(path),
            Transform::IDENTITY,
            V3::new(1.0, 1.0, 1.0),
        );
        c
    }

    /// One frame: the lift moves with what stands on it, then the body steps.
    fn ride(c: &Collision, m: &mut Motion, step: V3) {
        let dt = 1.0 / 60.0;
        let (was, now) = (c.platform_secs(), c.platform_secs() + f64::from(dt));
        if let Some(i) = c.platform_under(m) {
            m.feet = c.ride_platform(i, m.feet, was, now);
        }
        c.set_platform_secs(now);
        c.step(&Body::default(), m, step, dt);
    }

    #[test]
    fn a_lift_carries_whoever_stands_on_it_up_and_down() {
        let c = lift_shaft();
        let mut m = Motion {
            grounded: true,
            ..Motion::default()
        };
        let mut beside = Motion {
            feet: V3::new(6.0, 0.0, 0.0),
            grounded: true,
            ..Motion::default()
        };
        // Up (3 to 8 s), the wait (to 11 s), and down (to 16 s).
        while c.platform_secs() < 20.0 {
            ride(&c, &mut m, V3::ZERO);
            let lift = c.platforms[0].path.at(c.platform_secs()).translation.y;
            assert!(m.grounded, "fell at {} s", c.platform_secs());
            assert!(
                (m.feet.y - lift).abs() < 0.02,
                "{} on {lift} at {} s",
                m.feet.y,
                c.platform_secs()
            );
            c.step(&Body::default(), &mut beside, V3::ZERO, 1.0 / 60.0);
            assert_eq!(beside.feet.y, 0.0);
        }
    }

    #[test]
    fn a_hidden_platform_holds_nobody_and_leaves_placed_models_alone() {
        let model = Arc::new(floor_model());
        let placed = Placed {
            room: "room".into(),
            path: "/art/floor.gr2".into(),
            position: [0.0, 5.0, 0.0],
            scale: [1.0; 3],
            rotation: [0.0; 3],
            model,
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
        };
        let mut c = Collision::from_placed(std::slice::from_ref(&placed));
        let lift = lift_shaft().platforms.remove(0);
        let index = c.add_platform(
            floor(0.0, 2.0),
            lift.path,
            Transform::IDENTITY,
            V3::new(1.0, 1.0, 1.0),
        );
        assert_eq!(index, Some(1));
        let on_lift = Motion {
            grounded: true,
            ..Motion::default()
        };
        assert_eq!(c.platform_under(&on_lift), Some(0));
        assert_eq!(c.instance_active(1), Some(true));
        c.set_instance_active(1, false);
        assert_eq!(c.instance_active(0), Some(true));
        assert_eq!(c.instance_active(1), Some(false));
        assert_eq!(c.instance_active(2), None);
        assert_eq!(c.platform_under(&on_lift), None);
        assert!(!c.surface_active(Surface::Moving(0)));
        assert!(c.instances[0].active);
        c.set_instance_active(0, false);
        c.set_instance_active(1, true);
        assert_eq!(c.platform_under(&on_lift), Some(0));
        assert!(!c.instances[0].active);
    }

    #[test]
    fn a_rider_walks_off_at_the_top() {
        let c = lift_shaft();
        let mut m = Motion {
            grounded: true,
            ..Motion::default()
        };
        while c.platform_secs() < 8.5 {
            ride(&c, &mut m, V3::ZERO);
        }
        for _ in 0..60 {
            ride(&c, &mut m, V3::new(0.0, 0.0, 0.06));
        }
        // The lift leaves without them.
        while c.platform_secs() < 13.0 {
            ride(&c, &mut m, V3::ZERO);
        }
        assert!((m.feet.y - 10.0).abs() < 0.02, "at {}", m.feet.y);
        assert_eq!(c.platform_under(&m), None);
    }

    #[test]
    fn a_jump_on_a_lift_lands_on_it() {
        for start in [4.0, 12.0] {
            let c = lift_shaft();
            c.set_platform_secs(start);
            let mut m = Motion {
                feet: c.platforms[0].path.at(start).translation,
                grounded: true,
                ..Motion::default()
            };
            assert!((c.platform_velocity(&m).y.abs() - 2.0).abs() < 0.05);
            m.velocity_y = Body::default().jump;
            m.grounded = false;
            let mut left = false;
            for _ in 0..90 {
                ride(&c, &mut m, V3::ZERO);
                left |= !m.grounded;
            }
            let lift = c.platforms[0].path.at(c.platform_secs()).translation.y;
            assert!(left && m.grounded, "jumped at {start} s");
            assert!((m.feet.y - lift).abs() < 0.02, "{} on {lift}", m.feet.y);
        }
    }

    #[test]
    fn moving_a_platform_copies_nothing_and_moves_it_in_every_copy() {
        let c = Arc::new(lift_shaft());
        let weak = Arc::downgrade(&c);
        let copy = Collision::clone(&c);
        c.set_platform_secs(8.0);
        assert!(weak.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &c)));
        assert_eq!(copy.platform_secs(), 8.0);
        assert!(Arc::ptr_eq(&copy.platforms[0].model, &c.platforms[0].model));
        // The lift is up in both: a line down the shaft meets it at the top.
        for c in [&*c, &copy] {
            let hit = c
                .segment_hit(V3::new(0.5, 12.0, 0.0), V3::new(0.5, 8.0, 0.0))
                .unwrap();
            assert_eq!(hit.surface, Surface::Moving(0));
            assert!((hit.point.y - 10.0).abs() < 1e-3);
        }
    }

    #[test]
    fn a_wall_between_two_points_blocks_the_line_and_nothing_else_does() {
        // A wall 3 m high across z = 5, the floor at 0.
        let mut tris = floor(0.0, 20.0);
        tris.extend(wall(5.0, 0.0, 3.0, 4.0));
        let c = Collision::from_triangles(tris);
        let eye = V3::new(0.0, 2.0, 0.0);
        // Through the wall, from either side.
        assert!(c.segment_blocked(eye, V3::new(0.0, 2.0, 12.0)));
        assert!(c.segment_blocked(V3::new(0.0, 2.0, 12.0), eye));
        // Over it, beside it, short of it.
        assert!(!c.segment_blocked(eye, V3::new(0.0, 6.0, 12.0)));
        assert!(!c.segment_blocked(eye, V3::new(14.0, 2.0, 12.0)));
        assert!(!c.segment_blocked(eye, V3::new(0.0, 2.0, 4.5)));
        // Into the floor.
        assert!(c.segment_blocked(eye, V3::new(0.0, -1.0, 3.0)));
    }

    /// A raised block: its top at `top`, its near face at `front` and its
    /// far side at `back` (both in z).
    fn block(top: f32, front: f32, back: f32, half: f32) -> Vec<Triangle> {
        let v = |x: f32, y: f32, z: f32| V3::new(x, y, z);
        vec![
            Triangle::new(
                v(-half, top, back),
                v(-half, top, front),
                v(half, top, front),
            ),
            Triangle::new(v(-half, top, back), v(half, top, front), v(half, top, back)),
            Triangle::new(
                v(-half, 0.0, front),
                v(half, 0.0, front),
                v(half, top, front),
            ),
            Triangle::new(
                v(-half, 0.0, front),
                v(half, top, front),
                v(-half, top, front),
            ),
        ]
    }

    /// A ramp rising towards -z, `rise` metres up for every metre forward.
    fn ramp(rise: f32, back: f32, half: f32) -> Vec<Triangle> {
        let v = |x: f32, z: f32| V3::new(x, -z * rise, z);
        vec![
            Triangle::new(v(-half, 0.0), v(-half, back), v(half, back)),
            Triangle::new(v(-half, 0.0), v(half, back), v(half, 0.0)),
        ]
    }

    fn walk(world: &Collision, motion: &mut Motion, step: V3, ticks: usize) {
        for _ in 0..ticks {
            world.step(&Body::default(), motion, step, 0.025);
        }
    }

    /// A 2 m square floor in a model's own units (1/10 m each).
    fn floor_model() -> gr2::Model {
        let corner = |x: f32, z: f32| gr2::Vertex {
            position: [x, 0.0, z],
            ..Default::default()
        };
        gr2::Model {
            kind: gr2::Kind::Model,
            bounds: Default::default(),
            meshes: vec![gr2::Mesh {
                name: "floor".into(),
                vertex_size: 0,
                vertices: vec![
                    corner(-0.1, -0.1),
                    corner(0.1, -0.1),
                    corner(0.1, 0.1),
                    corner(-0.1, 0.1),
                ],
                indices: vec![0, 1, 2, 0, 2, 3],
                pieces: vec![],
                bones: vec![],
            }],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        }
    }

    #[test]
    fn an_areas_models_are_read_once_and_placed_where_the_area_puts_them() {
        let model = Arc::new(floor_model());
        let placed = |x: f32| Placed {
            room: "main".into(),
            path: "floor.gr2".into(),
            position: [x, 5.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            rotation: [0.0, 0.0, 0.0],
            model: model.clone(),
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
        };
        // One model, placed twice: two floors, not one read twice.
        let collision = Collision::from_placed(&[placed(0.0), placed(20.0)]);
        assert_eq!(collision.len(), 4);
        for x in [0.0_f32, 20.0] {
            let mut motion = Motion {
                feet: V3::new(x, 9.0, 0.0),
                ..Default::default()
            };
            for _ in 0..120 {
                collision.step(&Body::default(), &mut motion, V3::ZERO, 0.025);
            }
            assert!(motion.grounded, "landed at x={x}: {motion:?}");
            assert!(
                (motion.feet.y - 5.0).abs() < 0.01,
                "on its own floor at x={x}: {motion:?}"
            );
        }
    }

    #[test]
    fn the_grid_finds_ground_in_far_cells_and_under_wide_triangles() {
        // A wide floor reaches many cells, and a small one sits 101 m away,
        // across the line between negative and positive cells.
        let mut triangles = floor(0.0, 40.0);
        triangles.extend(floor(3.0, 1.0).into_iter().map(|t| {
            let shift = |p: V3| V3::new(p.x - 101.0, p.y, p.z + 55.0);
            Triangle::new(shift(t.a), shift(t.b), shift(t.c))
        }));
        let world = Collision::from_triangles(triangles);
        for (x, z, ground) in [
            (0.0, 0.0, 0.0),
            (19.0, -19.0, 0.0),
            (-19.5, 19.5, 0.0),
            (-101.0, 55.0, 3.0),
        ] {
            let mut m = Motion {
                feet: V3::new(x, ground + 2.0, z),
                ..Motion::default()
            };
            walk(&world, &mut m, V3::ZERO, 200);
            assert!(m.grounded, "landed at ({x}, {z}): {m:?}");
            assert!((m.feet.y - ground).abs() < 1e-3, "at ({x}, {z}): {m:?}");
        }
    }

    #[test]
    fn the_cameras_boom_meets_a_wall_several_cells_away() {
        let mut triangles = floor(0.0, 20.0);
        triangles.extend(wall(7.0, 0.0, 4.0, 4.0));
        let world = Collision::from_triangles(triangles);
        let focus = V3::new(0.0, 1.6, 0.0);
        // Looking along -z, the boom runs back along +z and meets the wall
        // at z = 7, three cells from the focus.
        let shot = world.camera(focus, V3::new(0.0, 0.0, -1.0), 10.0, 0.2);
        assert!(!shot.first_person);
        assert!(shot.eye.z > 6.0 && shot.eye.z < 7.0, "{shot:?}");
    }

    #[test]
    fn a_capsule_falls_and_lands() {
        let world = Collision::from_triangles(floor(0.0, 8.0));
        let mut m = Motion {
            feet: V3::new(0.0, 3.0, 0.0),
            ..Motion::default()
        };
        walk(&world, &mut m, V3::ZERO, 200);
        assert!(m.grounded, "landed: {m:?}");
        assert!(m.feet.y.abs() < 1e-3, "on the floor: {m:?}");
    }

    #[test]
    fn a_wall_stops_you_and_you_slide_along_it() {
        let mut triangles = floor(0.0, 8.0);
        triangles.extend(wall(-1.0, 0.0, 2.0, 4.0));
        let world = Collision::from_triangles(triangles);
        let mut m = Motion::default();
        // Straight at it: the capsule's own radius keeps it off the wall.
        walk(&world, &mut m, V3::new(0.0, 0.0, -0.1), 60);
        assert!(
            (m.feet.z + 0.65).abs() < 0.02,
            "stopped a radius short: {m:?}"
        );
        assert!(m.feet.x.abs() < 1e-3);
        // At an angle: held back by the wall, free to slide along it.
        let mut m = Motion::default();
        walk(&world, &mut m, V3::new(0.05, 0.0, -0.1), 60);
        assert!(m.feet.z > -0.7, "still off the wall: {m:?}");
        assert!(m.feet.x > 1.5, "slid along it: {m:?}");
    }

    #[test]
    fn a_low_step_is_walked_onto() {
        let mut triangles = floor(0.0, 8.0);
        triangles.extend(block(0.3, -0.5, -3.0, 4.0));
        let world = Collision::from_triangles(triangles);
        let mut m = Motion::default();
        // Two metres: onto the step and along it, not yet off its far side.
        walk(&world, &mut m, V3::new(0.0, 0.0, -0.1), 20);
        assert!(m.grounded, "{m:?}");
        assert!((m.feet.y - 0.3).abs() < 0.02, "on the step: {m:?}");
        assert!(m.feet.z < -1.0, "walking on past it: {m:?}");
        // And down off its far side, rather than floating.
        walk(&world, &mut m, V3::new(0.0, 0.0, -0.1), 20);
        assert!(m.feet.z < -3.0, "past it: {m:?}");
        assert!(m.feet.y.abs() < 0.02, "back on the floor: {m:?}");
    }

    #[test]
    fn a_tall_ledge_stops_you() {
        let mut triangles = floor(0.0, 8.0);
        triangles.extend(block(1.2, -0.5, -3.0, 4.0));
        let world = Collision::from_triangles(triangles);
        let mut m = Motion::default();
        walk(&world, &mut m, V3::new(0.0, 0.0, -0.1), 60);
        assert!(m.feet.y.abs() < 0.02, "still on the floor: {m:?}");
        assert!((m.feet.z + 0.15).abs() < 0.05, "held off its face: {m:?}");
    }

    #[test]
    fn a_gentle_slope_is_walked_up_and_a_steep_one_is_not_stood_on() {
        // About 30 degrees: stood on, and the feet follow it up.
        let world = Collision::from_triangles(ramp(0.577, -4.0, 4.0));
        let mut m = Motion::default();
        walk(&world, &mut m, V3::new(0.0, 0.0, -0.1), 10);
        assert!(m.grounded, "{m:?}");
        assert!((m.feet.y - 0.577).abs() < 0.1, "up the slope: {m:?}");

        // About 60 degrees: too steep to stand on, so the capsule falls.
        let world = Collision::from_triangles(ramp(1.732, -4.0, 4.0));
        let mut m = Motion {
            feet: V3::new(0.0, 1.0, 0.0),
            ..Motion::default()
        };
        walk(&world, &mut m, V3::ZERO, 40);
        assert!(!m.grounded, "{m:?}");
        assert!(m.feet.y < -1.0, "slid off it: {m:?}");
    }

    #[test]
    fn a_spawn_under_the_ground_stands_on_it_and_one_on_a_floor_stays() {
        let body = Body::default();
        let world = Collision::from_triangles(floor(0.0, 8.0));
        // 4 m under the floor (as story_flashpoint_tython's arrival is under
        // its terrain): up onto it.
        let up = world.spawn_feet(&body, V3::new(1.0, -4.0, 1.0));
        assert!(
            (up.y - 0.0).abs() < 1e-4 && up.x == 1.0 && up.z == 1.0,
            "{up:?}"
        );
        // Already standing, or a little above the floor: unchanged.
        for y in [0.0, 0.2, 2.5] {
            let at = V3::new(1.0, y, 1.0);
            assert_eq!(world.spawn_feet(&body, at), at);
        }
        // An upper floor 5 m over a floor that is under the feet is not
        // taken: the point already has ground.
        let mut two = floor(0.0, 8.0);
        two.extend(floor(5.0, 8.0));
        let world = Collision::from_triangles(two);
        let at = V3::new(1.0, 0.1, 1.0);
        assert_eq!(world.spawn_feet(&body, at), at);
        // Nothing anywhere: left alone.
        let empty = Collision::default();
        let at = V3::new(0.0, -50.0, 0.0);
        assert_eq!(empty.spawn_feet(&body, at), at);
    }

    #[test]
    fn a_jump_leaves_the_floor_and_comes_back() {
        let world = Collision::from_triangles(floor(0.0, 8.0));
        let body = Body::default();
        let mut m = Motion::default();
        world.step(&body, &mut m, V3::ZERO, 0.025);
        assert!(m.grounded);
        m.velocity_y = body.jump;
        m.grounded = false;
        let mut top = 0.0f32;
        for _ in 0..80 {
            world.step(&body, &mut m, V3::ZERO, 0.025);
            top = top.max(m.feet.y);
        }
        assert!(top > 0.4, "left the floor: {top}");
        assert!(m.grounded, "came back: {m:?}");
    }

    #[test]
    fn the_camera_pulls_in_to_the_first_wall_behind_the_character() {
        let world = Collision::from_triangles(wall(1.0, 0.0, 4.0, 4.0));
        let focus = V3::new(0.0, 1.6, 0.0);
        let forward = V3::new(0.0, 0.0, -1.0);
        let shot = world.camera(focus, forward, 6.5, 0.25);
        assert!(!shot.first_person);
        assert!(
            (shot.eye.z - 0.75).abs() < 0.15,
            "held a radius off the wall: {shot:?}"
        );
        assert!((shot.look - shot.eye - forward).length() < 1e-5);
        // Open ground: the whole boom.
        let open = Collision::default().camera(focus, forward, 6.5, 0.25);
        assert!((open.eye.z - 6.5).abs() < 1e-5, "{open:?}");
    }

    #[test]
    fn the_camera_stands_in_the_head_when_the_boom_has_no_room() {
        let world = Collision::from_triangles(wall(0.4, 0.0, 4.0, 4.0));
        let focus = V3::new(0.0, 1.6, 0.0);
        let forward = V3::new(0.0, 0.0, -1.0);
        let shot = world.camera(focus, forward, 6.5, 0.25);
        assert!(shot.first_person, "{shot:?}");
        assert!((shot.eye - focus).length() < 1e-5);
    }

    #[test]
    fn a_placement_scales_turns_and_moves_a_models_triangles() {
        use fmt_swtor::gr2::{Kind, Mesh as GMesh, Model, Vertex};
        let v = |x: f32, z: f32| Vertex {
            position: [x, 0.0, z],
            ..Default::default()
        };
        let mesh = GMesh {
            name: "floor".into(),
            vertex_size: 12,
            vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(0.0, -1.0)],
            indices: vec![0, 1, 2],
            pieces: vec![],
            bones: vec![],
        };
        let model = Model {
            kind: Kind::Model,
            bounds: Default::default(),
            meshes: vec![mesh],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };
        let triangles = from_model(&model);
        assert_eq!(triangles.len(), 1);
        // A .gr2 unit is 10 m.
        assert!((triangles[0].b - V3::new(10.0, 0.0, 0.0)).length() < 1e-4);

        let mut world = Collision::default();
        world.add_placed(
            &triangles,
            V3::new(0.0, 5.0, 0.0),
            Quat::from_axis_degrees(V3::Y, 90.0),
            V3::new(0.5, 0.5, 0.5),
        );
        let t = world.solids[0].tri;
        // A quarter turn about y: +x comes to -z, and -z to -x.
        assert!((t.a - V3::new(0.0, 5.0, 0.0)).length() < 1e-4, "{t:?}");
        assert!((t.b - V3::new(0.0, 5.0, -5.0)).length() < 1e-4, "{t:?}");
        assert!((t.c - V3::new(-5.0, 5.0, 0.0)).length() < 1e-4, "{t:?}");
    }

    #[test]
    fn geometry_with_no_area_is_not_walked_on() {
        let line = Triangle::new(V3::ZERO, V3::new(1.0, 0.0, 0.0), V3::new(2.0, 0.0, 0.0));
        assert_eq!(Collision::from_triangles([line]).len(), 0);
    }

    #[test]
    fn a_mesh_with_positions_only_is_collision_geometry() {
        use fmt_swtor::gr2::{Kind, Mesh as GMesh, Model, Vertex};
        let v = |x: f32, y: f32| Vertex {
            position: [x, y, 0.0],
            ..Default::default()
        };
        let model = Model {
            kind: Kind::Model,
            bounds: Default::default(),
            meshes: vec![
                GMesh {
                    name: "proxy".into(),
                    vertex_size: 12,
                    vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(0.0, 1.0)],
                    indices: vec![0, 1, 2],
                    pieces: vec![],
                    bones: vec![],
                },
                GMesh {
                    name: "empty".into(),
                    vertex_size: 12,
                    vertices: vec![],
                    indices: vec![],
                    pieces: vec![],
                    bones: vec![],
                },
            ],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };
        assert_eq!(from_model(&model).len(), 1, "the mesh with no triangles");
    }

    #[test]
    fn find_path_routes_around_a_wall() {
        let mut world = Collision::default();
        // Flat floor from x=-10..10, z=-10..10 at y=0.
        world.add_triangles([
            Triangle::new(
                V3::new(-10.0, 0.0, -10.0),
                V3::new(10.0, 0.0, -10.0),
                V3::new(10.0, 0.0, 10.0),
            ),
            Triangle::new(
                V3::new(-10.0, 0.0, -10.0),
                V3::new(10.0, 0.0, 10.0),
                V3::new(-10.0, 0.0, 10.0),
            ),
            // Solid wall at z=0 blocking x=-10..3, leaving a doorway at x>3.
            Triangle::new(
                V3::new(-10.0, 0.0, 0.0),
                V3::new(3.0, 0.0, 0.0),
                V3::new(3.0, 3.0, 0.0),
            ),
            Triangle::new(
                V3::new(-10.0, 0.0, 0.0),
                V3::new(3.0, 3.0, 0.0),
                V3::new(-10.0, 3.0, 0.0),
            ),
        ]);
        let body = Body::default();
        let path = world
            .find_path(
                &body,
                V3::new(-2.0, 0.0, -4.0),
                V3::new(-2.0, 0.0, 4.0),
                1000,
            )
            .expect("path around wall");
        assert!(
            path.iter().any(|p| p.x > 3.0),
            "path must route through the opening at x > 3: {path:?}"
        );
    }

    #[test]
    fn find_path_climbs_ramp_to_upper_deck() {
        let mut world = Collision::default();
        // Lower deck: x=-4..4, z=-6..0 at y=0.
        world.add_triangles([
            Triangle::new(
                V3::new(-4.0, 0.0, -6.0),
                V3::new(4.0, 0.0, -6.0),
                V3::new(4.0, 0.0, 0.0),
            ),
            Triangle::new(
                V3::new(-4.0, 0.0, -6.0),
                V3::new(4.0, 0.0, 0.0),
                V3::new(-4.0, 0.0, 0.0),
            ),
            // Ramp: x=-2..2, z=0..6 rising from y=0 to y=3.
            Triangle::new(
                V3::new(-2.0, 0.0, 0.0),
                V3::new(2.0, 0.0, 0.0),
                V3::new(2.0, 3.0, 6.0),
            ),
            Triangle::new(
                V3::new(-2.0, 0.0, 0.0),
                V3::new(2.0, 3.0, 6.0),
                V3::new(-2.0, 3.0, 6.0),
            ),
            // Upper deck: x=-4..4, z=6..12 at y=3.
            Triangle::new(
                V3::new(-4.0, 3.0, 6.0),
                V3::new(4.0, 3.0, 6.0),
                V3::new(4.0, 3.0, 12.0),
            ),
            Triangle::new(
                V3::new(-4.0, 3.0, 6.0),
                V3::new(4.0, 3.0, 12.0),
                V3::new(-4.0, 3.0, 12.0),
            ),
        ]);
        let body = Body::default();
        let path = world
            .find_path(
                &body,
                V3::new(0.0, 0.0, -4.0),
                V3::new(0.0, 3.0, 10.0),
                1000,
            )
            .expect("path up ramp");
        assert!(
            path.last().unwrap().y >= 2.5,
            "should reach upper deck: {path:?}"
        );
    }

    #[test]
    fn capsule_lands_and_walks_on_heightfield_terrain_tile() {
        use fmt_swtor::hms::{Sample, Tile};
        let mut samples = Vec::new();
        // Flat 4x4 grid at height 0.5 game units (5.0 metres).
        for j in 0..4u16 {
            for i in 0..4u16 {
                samples.push(Sample {
                    i,
                    j,
                    height: 0.5,
                    tangent: [1.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                });
            }
        }
        let placed = crate::terrain::PlacedTile {
            room: "outdoor".into(),
            instance: 1,
            asset: r"\engine\heightmap.hms".into(),
            position: [0.0, 0.0, 0.0],
            turn: Quat::IDENTITY,
            scale: [1.0, 1.0, 1.0],
            tile: Tile {
                samples,
                triangles: vec![],
                lod_triangles: vec![],
                layers: 1,
                lowest: 0.5,
                unknown: 0,
                field: None,
            },
        };
        let mut world = Collision::default();
        world.add_terrain_tiles(&[placed]);
        assert!(!world.is_empty());
        assert_eq!(world.terrain_tile_count(), 1);
        let mut m = Motion {
            // The grid centres on point (2, 2): it covers -4..2 m in x and z.
            feet: V3::new(-1.0, 8.0, -1.0),
            ..Motion::default()
        };
        walk(&world, &mut m, V3::ZERO, 120);
        assert!(m.grounded, "landed on terrain: {m:?}");
        assert!((m.feet.y - 5.0).abs() < 0.02, "at terrain height: {m:?}");
    }

    #[test]
    fn two_level_bvh_toggles_instance_active_without_rebuild() {
        let model = Arc::new(floor_model());
        let placed = Placed {
            room: "corridor".into(),
            path: "door.gr2".into(),
            position: [0.0, 2.0, -3.0],
            rotation: [90.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            model,
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
        };
        let mut world = Collision::from_placed(&[placed]);
        world.add_triangles(floor(0.0, 10.0));
        let mut m = Motion {
            feet: V3::new(0.0, 0.0, 0.0),
            grounded: true,
            ..Motion::default()
        };
        walk(&world, &mut m, V3::new(0.0, 0.0, -0.1), 60);
        assert!(m.feet.z > -3.0, "closed door stops walking: {m:?}");
        // Open the door without rebuilding the BVH.
        world.set_instance_active(0, false);
        walk(&world, &mut m, V3::new(0.0, 0.0, -0.1), 60);
        assert!(m.feet.z < -4.0, "open door lets capsule pass: {m:?}");
    }

    #[test]
    fn vertical_3d_bvh_ignores_upper_floor_wall() {
        let mut world = Collision::from_triangles(floor(0.0, 10.0));
        // A wall on the second deck (y = 6..10 m) directly above the player.
        world.add_triangles(wall(-2.0, 6.0, 10.0, 5.0));
        let mut m = Motion {
            feet: V3::new(0.0, 0.0, 0.0),
            grounded: true,
            ..Motion::default()
        };
        walk(&world, &mut m, V3::new(0.0, 0.0, -0.1), 60);
        assert!(
            m.feet.z < -4.0,
            "upper-floor wall does not block ground deck: {m:?}"
        );
    }

    /// Tython's shrine is a valley between hillsides too steep to stand on.
    #[test]
    fn a_hillside_too_steep_to_stand_on_is_no_way_into_the_ground() {
        let body = Body::default();
        for slope in [1.2, 2.0, 6.0] {
            let hill = move |x: f32, _: f32| ((x - 5.0).max(0.0) * slope).min(16.0);
            let mut world = Collision::from_triangles(floor(-500.0, 1.0));
            world.add_terrain_tiles(&[terrain_tile(hill)]);
            for (jump, dt, speed) in [
                (false, 0.016, 7.0),
                (true, 0.016, 7.0),
                (true, 0.05, 12.0),
                (true, 0.1, 14.0),
            ] {
                let mut m = Motion {
                    feet: V3::new(0.0, 0.5, 0.0),
                    ..Motion::default()
                };
                for i in 0..400 {
                    if jump && m.grounded && i % 9 == 0 {
                        m.velocity_y = body.jump;
                        m.grounded = false;
                    }
                    let go = V3::new(speed * dt, 0.0, speed * dt * 0.1);
                    world.step(&body, &mut m, go, dt);
                    if m.feet.z > 20.0 {
                        break;
                    }
                    let ground = world.terrain_y(m.feet).expect("terrain");
                    assert!(
                        m.feet.y > ground - 0.6,
                        "slope {slope} jump {jump} dt {dt}: {m:?}, ground {ground}"
                    );
                }
            }
            // A tunnel's own floor runs on under the hill.
            let mut dug = Collision::from_triangles(floor(0.05, 25.0));
            dug.add_terrain_tiles(&[terrain_tile(hill)]);
            let mut m = Motion {
                feet: V3::new(0.0, 0.05, 0.0),
                grounded: true,
                ..Motion::default()
            };
            for _ in 0..150 {
                dug.step(&body, &mut m, V3::new(0.112, 0.0, 0.0), 0.016);
            }
            assert!(m.grounded && m.feet.x > 14.0, "slope {slope}: {m:?}");
        }
    }

    /// At 10 frames a second a jump's landing moves 1 m a frame, and a dash
    /// more than the capsule is wide.
    #[test]
    fn a_slow_frame_does_not_carry_the_player_through_a_floor_or_a_wall() {
        let mut world = Collision::from_triangles(floor(0.0, 50.0));
        world.add_triangles(wall(-8.0, 0.0, 6.0, 20.0));
        let body = Body::default();
        for dt in [0.016, 0.05, 0.1] {
            for drop in [2.0, 7.3, 40.0] {
                let mut m = Motion {
                    feet: V3::new(0.0, drop, 0.0),
                    ..Motion::default()
                };
                for _ in 0..200 {
                    world.step(&body, &mut m, V3::new(0.0, 0.0, 0.0), dt);
                }
                assert!(m.grounded && m.feet.y.abs() < 0.05, "{dt} {drop}: {m:?}");
                assert_eq!(m.last_ground, Some(m.feet));
                for _ in 0..60 {
                    world.step(&body, &mut m, V3::new(0.0, 0.0, -14.0 * dt), dt);
                }
                assert!(m.feet.z > -8.0, "through the wall at {dt}: {m:?}");
            }
        }
        assert!(!world.nothing_below(&body, V3::new(0.0, 3.0, 0.0)));
        assert!(world.nothing_below(&body, V3::new(0.0, -3.0, 0.0)));
        assert!(world.nothing_below(&body, V3::new(80.0, 3.0, 0.0)));
    }

    #[test]
    fn slope_slip_projects_strictly_downhill() {
        // 45-degree slope facing +X and +Y.
        let n = V3::new(1.0, 1.0, 0.0).normalized().unwrap();
        let down = slope_slip_vector(n).expect("downhill vector");
        assert!(
            down.x > 0.7 && down.y < -0.7 && down.z.abs() < 1e-5,
            "{down:?}"
        );
        // Attempting to move uphill (-X, +Y) produces zero slip velocity.
        let (up_vel, _) = project_slope_slip(V3::new(-3.0, 3.0, 0.0), n, 0.05);
        assert!(up_vel.length() < 1e-5, "must not climb slope: {up_vel:?}");
        // Moving downward under gravity projects cleanly along downhill.
        let (dn_vel, dn_delta) = project_slope_slip(V3::new(0.0, -10.0, 0.0), n, 0.1);
        assert!(dn_vel.x > 4.9 && dn_vel.y < -4.9, "{dn_vel:?}");
        assert!((dn_delta.x - dn_vel.x * 0.1).abs() < 1e-5);
    }

    #[test]
    fn freefall_integrator_gravity_terminal_and_air_control() {
        let world = Collision::from_triangles(floor(-500.0, 50.0));
        let body = Body::default();
        let mut m = Motion {
            feet: V3::new(0.0, 0.0, 0.0),
            velocity_y: 0.0,
            grounded: false,
            velocity_xz: [6.0, 0.0],
            ..Motion::default()
        };
        // Step 0.1 s with zero desired input: air control steers vx by alpha=0.1 -> 5.4 m/s.
        world.step(&body, &mut m, V3::ZERO, 0.1);
        assert!((m.velocity_y - (-2.5)).abs() < 1e-4, "vy={}", m.velocity_y);
        assert!(
            (m.velocity_xz[0] - 5.4).abs() < 1e-4,
            "vx={}",
            m.velocity_xz[0]
        );
        assert!(!m.falling, "below -6 m/s and 2.5 m drop");
        // After 5 seconds of freefall, velocity clamps at -70 m/s terminal.
        for _ in 0..50 {
            world.step(&body, &mut m, V3::ZERO, 0.1);
        }
        assert!(
            (m.velocity_y - (-TERMINAL)).abs() < 1e-4,
            "vy={}",
            m.velocity_y
        );
        assert!(m.falling && m.fall_distance >= FALL_DISTANCE_THRESHOLD);
    }

    #[test]
    fn movement_leash_restores_xz_and_preserves_y() {
        let world = Collision::from_triangles(floor(0.0, 50.0));
        let body = Body::default();
        let mut m = Motion {
            feet: V3::new(9.9, 0.0, 0.0),
            grounded: true,
            leash: Some(MovementLeash {
                enabled: true,
                center_xz: [0.0, 0.0],
                max_radius: 10.0,
            }),
            ..Motion::default()
        };
        world.step(&body, &mut m, V3::new(0.5, 0.0, 0.0), 0.05);
        assert!(
            (m.feet.x - 9.9).abs() < 1e-4,
            "leashed back to prev x: {}",
            m.feet.x
        );
    }

    #[test]
    fn unstuck_triggers_after_one_second_stuck_while_falling() {
        let world = Collision::from_triangles(floor(-500.0, 10.0));
        let body = Body {
            gravity: 0.0,
            ..Body::default()
        };
        let mut m = Motion {
            feet: V3::new(0.0, 5.0, 0.0),
            grounded: false,
            falling: true,
            fall_distance: 3.0,
            ..Motion::default()
        };
        for _ in 0..9 {
            world.step(&body, &mut m, V3::ZERO, 0.1);
            assert!(!m.unstuck_triggered);
        }
        world.step(&body, &mut m, V3::ZERO, 0.15);
        assert!(m.unstuck_triggered, "unstuck should fire at >= 1.0 s");
    }

    #[test]
    fn ignore_camera_collision_flag_lets_camera_boom_pass_through() {
        let model = Arc::new(floor_model());
        let placed = Placed {
            room: "corridor".into(),
            path: "banner.gr2".into(),
            position: [0.0, 2.0, 2.0],
            rotation: [90.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
            model,
        };
        let mut world = Collision::from_placed(&[placed]);
        let blocked = world.camera(
            V3::new(0.0, 1.7, 0.0),
            V3::new(0.0, 0.0, -1.0),
            6.0,
            CAMERA_COLLISION_RADIUS,
        );
        assert!(
            blocked.eye.z < 2.2,
            "solid banner pulls camera in: {blocked:?}"
        );
        let (near, far) = (V3::new(0.0, 1.7, 0.0), V3::new(0.0, 1.7, 6.0));
        assert!(world.shot_hit(near, far).is_some());
        world.set_instance_camera_collision(0, false);
        // A shot passes it too, and a blade still meets it.
        assert!(world.shot_hit(near, far).is_none());
        assert!(world.segment_hit(near, far).is_some());
        let clear = world.camera(
            V3::new(0.0, 1.7, 0.0),
            V3::new(0.0, 0.0, -1.0),
            6.0,
            CAMERA_COLLISION_RADIUS,
        );
        assert!(
            (clear.eye.z - 6.0).abs() < 0.05,
            "ignored banner lets boom extend: {clear:?}"
        );
    }

    /// A terrain tile over -30..30 m whose ground is `height(x, z)` metres up.
    fn terrain_tile(height: impl Fn(f32, f32) -> f32) -> crate::terrain::PlacedTile {
        use fmt_swtor::hms::{GRID_SIDE, SAMPLE_SPACING, Sample, Tile};
        let step = SAMPLE_SPACING * GR2_TO_METRES;
        let side = GRID_SIDE;
        let half = f32::from(side - 1) * 0.5;
        let mut samples = Vec::new();
        for j in 0..side {
            for i in 0..side {
                let (x, z) = ((f32::from(i) - half) * step, (f32::from(j) - half) * step);
                samples.push(Sample {
                    i,
                    j,
                    height: height(x, z) / GR2_TO_METRES,
                    tangent: [1.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                });
            }
        }
        crate::terrain::PlacedTile {
            room: "outdoor".into(),
            instance: 1,
            asset: r"\engine\heightmap.hms".into(),
            position: [0.0, 0.0, 0.0],
            turn: Quat::IDENTITY,
            scale: [1.0, 1.0, 1.0],
            tile: Tile {
                samples,
                triangles: vec![],
                lod_triangles: vec![],
                layers: 1,
                lowest: 0.0,
                unknown: 0,
                field: None,
            },
        }
    }

    #[test]
    fn terrain_over_a_cave_does_not_block_sight_inside_it() {
        // The ground is 20 m up and the cave's floor is at 0, with a wall
        // across z = 5.
        let mut world = Collision::default();
        world.add_terrain_tiles(&[terrain_tile(|_, _| 20.0)]);
        let mut tris = floor(0.0, 20.0);
        tris.extend(wall(5.0, 0.0, 3.0, 4.0));
        world.add_triangles(tris);
        let eye = V3::new(0.0, 1.5, 0.0);
        assert!(!world.segment_blocked(eye, V3::new(0.0, 1.5, 4.0)));
        assert!(!world.segment_blocked(eye, V3::new(10.0, 1.5, 0.0)));
        // The cave's own wall still does.
        assert!(world.segment_blocked(eye, V3::new(0.0, 1.5, 12.0)));
    }

    #[test]
    fn a_hill_blocks_sight_and_a_cave_mouth_in_it_does_not() {
        // Flat ground at 0 with a hill 10 m high from x = 5 to x = 15.
        let mut world = Collision::default();
        world.add_terrain_tiles(&[terrain_tile(|x, _| {
            if (5.0..=15.0).contains(&x) { 10.0 } else { 0.0 }
        })]);
        let outside = V3::new(0.0, 1.5, 0.0);
        assert!(world.segment_blocked(outside, V3::new(20.0, 1.5, 0.0)));
        // Into a cave under the hill, and back out of it.
        let inside = V3::new(10.0, 1.5, 0.0);
        assert!(!world.segment_blocked(outside, inside));
        assert!(!world.segment_blocked(inside, outside));
    }

    #[test]
    fn camera_boom_in_a_cave_under_the_terrain_is_not_first_person() {
        use fmt_swtor::hms::{Sample, Tile};
        let mut samples = Vec::new();
        for j in 0..4u16 {
            for i in 0..4u16 {
                samples.push(Sample {
                    i,
                    j,
                    height: 0.5,
                    tangent: [1.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                });
            }
        }
        let placed = crate::terrain::PlacedTile {
            room: "outdoor".into(),
            instance: 1,
            asset: r"\engine\heightmap.hms".into(),
            position: [0.0, 0.0, 0.0],
            turn: Quat::IDENTITY,
            scale: [1.0, 1.0, 1.0],
            tile: Tile {
                samples,
                triangles: vec![],
                lod_triangles: vec![],
                layers: 1,
                lowest: 0.5,
                unknown: 0,
                field: None,
            },
        };
        let mut world = Collision::default();
        // The terrain is 5 m up (covering -4..2 m); the cave's floor is at 0.
        world.add_terrain_tiles(&[placed]);
        world.add_triangles(floor(0.0, 10.0));
        let under = world.camera(
            V3::new(-1.0, 1.7, -1.0),
            V3::new(0.0, 0.0, 1.0),
            2.0,
            CAMERA_COLLISION_RADIUS,
        );
        assert!(
            !under.first_person,
            "terrain above a cave is no wall: {under:?}"
        );
        assert!(
            (under.eye.z + 3.0).abs() < 0.3,
            "the boom is whole: {under:?}"
        );
        // Above the terrain, with a hill behind, it still stops at the ground.
        let above = world.camera(
            V3::new(-1.0, 6.7, -1.0),
            V3::new(0.0, 0.6, 0.8),
            4.0,
            CAMERA_COLLISION_RADIUS,
        );
        assert!(
            above.eye.y > 4.9,
            "terrain stops a camera above it: {above:?}"
        );
    }

    #[test]
    fn flat_floor_at_large_world_origin_stays_solid() {
        use fmt_swtor::gr2::{Bounds, Kind, Mesh, Model, Vertex};

        let v = |x: f32, y: f32, z: f32| Vertex {
            position: [x * 0.1, y * 0.1, z * 0.1],
            normal: [0.0, 1.0, 0.0],
            uv: [[0.0, 0.0]; 3],
            tangent: [0.0; 4],
            bones: [0; 4],
            weights: [0.0; 4],
            colour: [0; 4],
        };
        let model = Arc::new(Model {
            kind: Kind::Model,
            meshes: vec![Mesh {
                name: "floor".into(),
                vertices: vec![
                    v(-16.0, -3e-7, -16.0),
                    v(-16.0, -3e-7, 16.0),
                    v(16.0, -3e-7, 16.0),
                    v(16.0, -3e-7, -16.0),
                ],
                indices: vec![0, 1, 2, 0, 2, 3],
                vertex_size: 24,
                pieces: Vec::new(),
                bones: Vec::new(),
            }],
            skeleton: Vec::new(),
            attachments: Vec::new(),
            materials: Vec::new(),
            bounds: Bounds {
                min: [-1.6, -3e-8, -1.6],
                max: [1.6, 5.3, 1.6],
            },
        });
        let placed = crate::areas::Placed {
            room: "station_east_hall".into(),
            path: "floor.gr2".into(),
            position: [-4588.0, 702.0, -4700.0],
            rotation: [0.0, 90.00001, 0.0],
            scale: [1.0, 1.0, 1.0],
            model,
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
        };
        let col = Collision::from_placed(&[placed]);
        let body = Body::default();
        let mut motion = Motion {
            feet: V3::new(-4588.0, 702.05, -4700.0),
            grounded: true,
            ..Default::default()
        };
        col.step(&body, &mut motion, V3::ZERO, 0.016);
        assert!(motion.grounded, "player should stay grounded on the floor");
        assert!(
            (motion.feet.y - 702.0).abs() < 0.01,
            "expected y ~ 702.0, got {}",
            motion.feet.y
        );
        assert!(
            col.floor_y_near(V3::new(-4588.0, 702.05, -4700.0), 0.5)
                .is_some()
        );
    }

    #[test]
    fn a_segment_meets_the_nearest_surface_and_its_normal_faces_the_start() {
        let wall = |x: f32, flip: bool| {
            let (a, b, c) = (
                V3::new(x, -5.0, -5.0),
                V3::new(x, 5.0, -5.0),
                V3::new(x, 0.0, 5.0),
            );
            if flip {
                Triangle::new(a, c, b)
            } else {
                Triangle::new(a, b, c)
            }
        };
        for flip in [false, true] {
            let col = Collision::from_triangles([wall(2.0, flip), wall(1.0, flip)]);
            let hit = col
                .segment_hit(V3::ZERO, V3::new(3.0, 0.0, 0.0))
                .expect("the wall is in the way");
            assert!((hit.distance - 1.0).abs() < 1e-4);
            assert!(hit.normal.x < -0.999, "{:?}", hit.normal);
            assert_eq!(hit.surface, Surface::Fixed);
            assert!(col.segment_hit(V3::ZERO, V3::new(0.9, 0.0, 0.0)).is_none());
        }
    }
}
