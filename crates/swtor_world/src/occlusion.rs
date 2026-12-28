//! What a frame cannot see: the boxes of the area's solid props rastered
//! into a low-resolution depth grid, and the test that says a prop is
//! wholly behind them.
//!
//! Bevy culls what is off screen and draws everything else, so a room the
//! player has not walked into still costs a draw for every prop standing in
//! it. This is the other half. The viewer fills the boxes of props solid
//! enough to hide something into a grid over the frame, then asks the grid
//! about each prop it places; a prop the grid covers whole is hidden, so it
//! draws nothing — and, because a prop's textures are decoded the first
//! time it comes into view, a hidden one costs no texels either.
//!
//! The test is conservative: a box is hidden only when the nearest depth of
//! every cell around it is nearer than the box itself, with a cell all round
//! and a hand's width to spare. Everywhere the grid cannot be sure it leaves
//! the prop visible, which costs a draw and never a wrong-looking frame.
//!
//! Two things it does not do, both on purpose. It reads boxes, not triangles:
//! a prop standing in a room-shaped hole in a big box shows through, because
//! the hole is not in the box. And a hidden prop casts no shadow either — the
//! one light draws from the same visibility — so [verify] a prop wholly
//! behind a bulkhead stops shadowing the room beyond it.
//!
//! Nothing here needs a window or a GPU: a test builds a view and a handful
//! of boxes and reads the answer.

use fmt_swtor::math::{Quat, V3};

/// The near plane the grid clips structures at, in metres in front of the
/// eye. A structure crossing it is clipped, not dropped: the wall you stand
/// beside is the one that hides the most.
const NEAR: f32 = 0.05;

/// How far past a prop's own outline the structures must cover, in cells.
/// One cell all round keeps a box grazing a silhouette's edge visible.
const MARGIN_CELLS: i32 = 1;

/// How much nearer than a prop a structure must start, in metres, before the
/// prop counts as behind it: slack for the boxes standing in for meshes.
const DEPTH_MARGIN: f32 = 0.1;

/// How wide the grid is, in cells: 64 by 36 at 16:9, detailed enough for
/// boxes and cheap enough to fill every frame. Shared, so `tor occlusion`
/// rasters the grid the viewer rasters.
pub const COLUMNS: u32 = 64;

/// How much of the frame a prop must cover before it is worth rastering as
/// something that hides others: a percent of it.
pub const OCCLUDER_MIN_AREA: f32 = 0.01;

/// The most structures rastered into one frame's grid, the biggest first, so
/// the pass stays a few tenths of a millisecond.
pub const MAX_OCCLUDERS: usize = 24;

/// What the frame makes of a prop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sight {
    /// The frame misses it; the renderer's own frustum culling has it.
    OutOfFrame,
    /// Wholly behind what the grid holds: it need not draw.
    Hidden,
    /// At least part of it can be seen.
    Visible,
}

/// An axis-aligned box in metres, on Bevy's axes (y up), as the viewer and
/// the models' placements share them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Box3 {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl Box3 {
    pub fn new(min: [f32; 3], max: [f32; 3]) -> Box3 {
        Box3 { min, max }
    }

    /// The box of a run of points, or `None` when there are none.
    pub fn of_points(points: impl IntoIterator<Item = [f32; 3]>) -> Option<Box3> {
        let mut out: Option<Box3> = None;
        for p in points {
            out = Some(match out {
                None => Box3 { min: p, max: p },
                Some(b) => Box3 {
                    min: [b.min[0].min(p[0]), b.min[1].min(p[1]), b.min[2].min(p[2])],
                    max: [b.max[0].max(p[0]), b.max[1].max(p[1]), b.max[2].max(p[2])],
                },
            });
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        (0..3).any(|i| self.min[i] > self.max[i])
    }

    pub fn centre(&self) -> [f32; 3] {
        let half = self.half();
        [
            self.min[0] + half[0],
            self.min[1] + half[1],
            self.min[2] + half[2],
        ]
    }

    /// The box's half-extents.
    pub fn half(&self) -> [f32; 3] {
        [
            (self.max[0] - self.min[0]) * 0.5,
            (self.max[1] - self.min[1]) * 0.5,
            (self.max[2] - self.min[2]) * 0.5,
        ]
    }

    pub fn contains(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| p[i] >= self.min[i] && p[i] <= self.max[i])
    }

    /// Squared distance in metres from `point` to the nearest point on or
    /// inside the box (`0.0` when `point` is inside).
    pub fn distance_sq(&self, point: [f32; 3]) -> f32 {
        let mut sum = 0.0;
        for (i, &p) in point.iter().enumerate() {
            let clamped = p.clamp(self.min[i], self.max[i]);
            let d = p - clamped;
            sum += d * d;
        }
        sum
    }

    /// The eight corners, ordered by bit 0 for x, bit 1 for y, bit 2 for z.
    pub fn corners(&self) -> [[f32; 3]; 8] {
        let mut out = [[0.0; 3]; 8];
        for (i, corner) in out.iter_mut().enumerate() {
            for (axis, at) in corner.iter_mut().enumerate() {
                *at = if (i >> axis) & 1 == 0 {
                    self.min[axis]
                } else {
                    self.max[axis]
                };
            }
        }
        out
    }

    /// `local` as a placement puts it: scaled, turned and moved, and the
    /// axis-aligned box around the result. A part's box is in the model's
    /// space, so it keeps its place in the model: the placement moves the
    /// model's origin, not each part's middle. The box is never smaller than
    /// the shape it holds, which is the safe way round for the test that
    /// reads it.
    pub fn placed(local: &Box3, position: [f32; 3], turn: Quat, scale: [f32; 3]) -> Box3 {
        let at = V3::from_array(position);
        Box3::of_points(local.corners().map(|corner| {
            let p = V3::from_array([
                corner[0] * scale[0],
                corner[1] * scale[1],
                corner[2] * scale[2],
            ]);
            (at + turn.rotate(p)).to_array()
        }))
        .unwrap_or(*local)
    }
}

/// Distance and prop-count limits for an area's placed props.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PropBudget {
    /// Base maximum distance in metres from the camera to the nearest point of
    /// a medium prop's bounding box. Small clutter culls closer (0.4x) and
    /// large structures stay visible further out (up to 4x) so outdoor
    /// landmarks do not pop out while tiny props do not consume the budget.
    /// Zero or negative disables distance culling.
    pub draw_distance: f32,
    /// Maximum number of props kept visible in one frame. Zero disables the cap.
    pub max_visible: usize,
}

impl PropBudget {
    /// Effective draw distance for one prop bounding box, scaled by its
    /// diagonal size so small clutter culls earlier and large outdoor
    /// structures stay visible further away.
    pub fn effective_distance(&self, b: &Box3) -> f32 {
        if self.draw_distance <= 0.0 {
            return 0.0;
        }
        let dx = (b.max[0] - b.min[0]).max(0.0);
        let dy = (b.max[1] - b.min[1]).max(0.0);
        let dz = (b.max[2] - b.min[2]).max(0.0);
        let diag = (dx * dx + dy * dy + dz * dz).sqrt();
        let factor = if diag < 2.0 {
            0.4
        } else if diag <= 15.0 {
            1.0
        } else {
            (diag / 15.0).clamp(1.0, 4.0)
        };
        self.draw_distance * factor
    }

    /// Effective squared draw distance from a precomputed bounding-box
    /// squared diagonal, avoiding `sqrt()` for clutter and medium props.
    fn effective_distance_sq(&self, diag_sq: f32) -> f32 {
        if self.draw_distance <= 0.0 {
            return 0.0;
        }
        let d = if diag_sq < 4.0 {
            self.draw_distance * 0.4
        } else if diag_sq <= 225.0 {
            self.draw_distance
        } else {
            let factor = (diag_sq.sqrt() / 15.0).clamp(1.0, 4.0);
            self.draw_distance * factor
        };
        d * d
    }

    /// Marks which of `boxes` stay within their size-scaled draw distance and
    /// `max_visible`. Large structural props (bounding-box diagonal >= 12 m,
    /// such as floors, walls, and buildings) are kept first so small nearby
    /// clutter never evicts rooms or floors when `max_visible` is tight; the
    /// rest are kept largest-looking first (diagonal over distance).
    pub fn select(&self, eye: [f32; 3], boxes: &[Box3], keep: &mut Vec<bool>) {
        let cap_hint = if self.max_visible > 0 {
            boxes.len().min(self.max_visible * 2)
        } else {
            0
        };
        let mut structures: Vec<(usize, f32)> = Vec::with_capacity(cap_hint / 4);
        let mut props: Vec<(usize, f32)> = Vec::with_capacity(cap_hint);
        self.select_with_scratch(eye, boxes, None, keep, &mut structures, &mut props);
    }

    fn select_with_scratch(
        &self,
        eye: [f32; 3],
        boxes: &[Box3],
        room_filter: Option<(&[u32], &[bool])>,
        keep: &mut Vec<bool>,
        structures: &mut Vec<(usize, f32)>,
        props: &mut Vec<(usize, f32)>,
    ) {
        keep.clear();
        keep.resize(boxes.len(), false);
        structures.clear();
        props.clear();
        let use_dist = self.draw_distance > 0.0;
        let room_ids = room_filter.map(|(ids, _)| ids).filter(|ids| ids.len() == boxes.len());
        let room_visible = room_filter.map(|(_, vis)| vis);
        for (i, b) in boxes.iter().enumerate() {
            if let (Some(ids), Some(vis)) = (room_ids, room_visible) {
                let rid = ids[i];
                if rid != u32::MAX && !vis.get(rid as usize).copied().unwrap_or(true) {
                    continue;
                }
            }
            let d2 = b.distance_sq(eye);
            let dx = (b.max[0] - b.min[0]).max(0.0);
            let dy = (b.max[1] - b.min[1]).max(0.0);
            let dz = (b.max[2] - b.min[2]).max(0.0);
            let diag_sq = dx * dx + dy * dy + dz * dz;
            if use_dist && d2 > self.effective_distance_sq(diag_sq) {
                continue;
            }
            keep[i] = true;
            if self.max_visible > 0 {
                if diag_sq >= 12.0 * 12.0 {
                    structures.push((i, d2));
                } else {
                    // Ranked by how large the prop looks, not how near it
                    // is: an 8 m wall 20 m off outranks a cup at 5 m. By
                    // distance alone, a dense outpost's thousand nearest
                    // parts were all clutter and its walls went missing.
                    props.push((i, d2 / diag_sq.max(0.25)));
                }
            }
        }
        if self.max_visible > 0 && structures.len() + props.len() > self.max_visible {
            if structures.len() >= self.max_visible {
                structures.select_nth_unstable_by(self.max_visible - 1, |a, b| a.1.total_cmp(&b.1));
                for &(idx, _) in &structures[self.max_visible..] {
                    keep[idx] = false;
                }
                for &(idx, _) in props.iter() {
                    keep[idx] = false;
                }
            } else {
                let remaining = self.max_visible - structures.len();
                if props.len() > remaining {
                    props.select_nth_unstable_by(remaining - 1, |a, b| a.1.total_cmp(&b.1));
                    for &(idx, _) in &props[remaining..] {
                        keep[idx] = false;
                    }
                }
            }
        }
    }
}

/// Reusable scratch buffers for [`PropBudget::select_supported_into`].
#[derive(Debug, Default)]
pub struct SelectScratch {
    structures: Vec<(usize, f32)>,
    props: Vec<(usize, f32)>,
    stack: Vec<u32>,
}

impl PropBudget {
    /// [`PropBudget::select`], then also keeps every prop that holds up a
    /// kept one (`supports`, from [`supports`]), however small or far it is,
    /// so a kept tree never stands on a planter the budget dropped.
    pub fn select_supported(
        &self,
        eye: [f32; 3],
        boxes: &[Box3],
        supports: &[Vec<u32>],
        keep: &mut Vec<bool>,
    ) {
        self.select(eye, boxes, keep);
        if supports.len() != boxes.len() {
            return;
        }
        let mut stack: Vec<u32> = (0..boxes.len() as u32)
            .filter(|&i| keep[i as usize])
            .collect();
        while let Some(i) = stack.pop() {
            for &s in &supports[i as usize] {
                if !keep[s as usize] {
                    keep[s as usize] = true;
                    stack.push(s);
                }
            }
        }
    }

    /// [`PropBudget::select`], then also keeps every prop that holds up a
    /// kept one (`graph`, from [`supports_into`]), reusing `keep` and `scratch`
    /// allocations across frames.
    pub fn select_supported_into(
        &self,
        eye: [f32; 3],
        boxes: &[Box3],
        graph: &SupportGraph,
        keep: &mut Vec<bool>,
        scratch: &mut SelectScratch,
    ) {
        self.select_with_scratch(
            eye,
            boxes,
            None,
            keep,
            &mut scratch.structures,
            &mut scratch.props,
        );
        self.propagate_supports(boxes, graph, keep, &mut scratch.stack);
    }

    /// Same as [`PropBudget::select_supported_into`], but skips props whose
    /// room ID is marked `false` in `room_visible` before applying `max_visible`.
    /// Props with room ID `u32::MAX` are treated as always visible.
    #[allow(clippy::too_many_arguments)]
    pub fn select_supported_in_rooms_into(
        &self,
        eye: [f32; 3],
        boxes: &[Box3],
        graph: &SupportGraph,
        room_ids: &[u32],
        room_visible: &[bool],
        keep: &mut Vec<bool>,
        scratch: &mut SelectScratch,
    ) {
        self.select_with_scratch(
            eye,
            boxes,
            Some((room_ids, room_visible)),
            keep,
            &mut scratch.structures,
            &mut scratch.props,
        );
        self.propagate_supports(boxes, graph, keep, &mut scratch.stack);
    }

    fn propagate_supports(
        &self,
        boxes: &[Box3],
        graph: &SupportGraph,
        keep: &mut [bool],
        stack: &mut Vec<u32>,
    ) {
        if graph.len() != boxes.len() {
            return;
        }
        stack.clear();
        for (i, &kept) in keep.iter().enumerate() {
            if kept {
                stack.push(i as u32);
            }
        }
        while let Some(i) = stack.pop() {
            for &s in graph.supports_of(i as usize) {
                if !keep[s as usize] {
                    keep[s as usize] = true;
                    stack.push(s);
                }
            }
        }
    }
}

/// How far below a prop's base, and how far above it, another prop's top may
/// end and still hold it up. A trunk is sunk into its planter's soil.
const SUPPORT_BELOW: f32 = 0.3;
const SUPPORT_ABOVE: f32 = 1.5;
/// XZ cell size of the grid [`supports`] searches, in metres.
const SUPPORT_CELL: f32 = 4.0;

/// Flat compressed-sparse-row (CSR) support graph produced by [`supports_into`].
#[derive(Debug, Default, Clone)]
pub struct SupportGraph {
    pub offsets: Vec<u32>,
    pub targets: Vec<u32>,
}

impl SupportGraph {
    /// Number of props in the graph.
    pub fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    /// Whether the graph holds no props.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Clears all edges without releasing the underlying allocations.
    pub fn clear(&mut self) {
        self.offsets.clear();
        self.targets.clear();
    }

    /// Indices of props that support prop `idx`.
    pub fn supports_of(&self, idx: usize) -> &[u32] {
        let Some(&start) = self.offsets.get(idx) else {
            return &[];
        };
        let Some(&end) = self.offsets.get(idx + 1) else {
            return &[];
        };
        &self.targets[start as usize..end as usize]
    }
}

/// Reusable scratch buffers for [`supports_into`], eliminating per-call
/// `HashMap` and per-cell `Vec` allocations.
#[derive(Debug, Default)]
pub struct SupportScratch {
    cells: Vec<((i32, i32), u32)>,
}

/// Builds the flat CSR [`SupportGraph`] for `boxes`, reusing `graph` and
/// `scratch` allocations across rebuilds.
pub fn supports_into(boxes: &[Box3], graph: &mut SupportGraph, scratch: &mut SupportScratch) {
    let cell = |v: f32| (v / SUPPORT_CELL).floor() as i32;
    scratch.cells.clear();
    for (i, b) in boxes.iter().enumerate() {
        let d = [
            b.max[0] - b.min[0],
            b.max[1] - b.min[1],
            b.max[2] - b.min[2],
        ];
        if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= 12.0 * 12.0
            || !d.iter().all(|v| v.is_finite())
        {
            continue;
        }
        for x in cell(b.min[0])..=cell(b.max[0]) {
            for z in cell(b.min[2])..=cell(b.max[2]) {
                scratch.cells.push(((x, z), i as u32));
            }
        }
    }
    scratch.cells.sort_unstable();

    graph.offsets.clear();
    graph.targets.clear();
    graph.offsets.reserve(boxes.len() + 1);
    graph.offsets.push(0);

    for (i, a) in boxes.iter().enumerate() {
        let (cx, cz) = ((a.min[0] + a.max[0]) * 0.5, (a.min[2] + a.max[2]) * 0.5);
        let key = (cell(cx), cell(cz));
        let start = scratch.cells.partition_point(|entry| entry.0 < key);
        for &(entry_cell, s) in &scratch.cells[start..] {
            if entry_cell != key {
                break;
            }
            let b = &boxes[s as usize];
            if s as usize != i
                && b.min[0] <= cx
                && cx <= b.max[0]
                && b.min[2] <= cz
                && cz <= b.max[2]
                && b.min[1] < a.min[1]
                && b.max[1] >= a.min[1] - SUPPORT_BELOW
                && b.max[1] <= a.min[1] + SUPPORT_ABOVE
            {
                graph.targets.push(s);
            }
        }
        graph.offsets.push(graph.targets.len() as u32);
    }
}

/// For each box, the boxes that hold it up: a prop smaller than a structure
/// (diagonal under 12 m, the ones a budget can drop) that lies under the
/// box's middle and whose top ends near the box's base. A tree's planter, a
/// lamp's plinth.
pub fn supports(boxes: &[Box3]) -> Vec<Vec<u32>> {
    let mut graph = SupportGraph::default();
    let mut scratch = SupportScratch::default();
    supports_into(boxes, &mut graph, &mut scratch);
    (0..boxes.len())
        .map(|i| graph.supports_of(i).to_vec())
        .collect()
}

/// A box a structure fills, in world space but turned as its placement turns
/// it: the shape the grid rasters. It is the mesh's own box, not the larger
/// axis-aligned one, so turning a prop never makes it hide more than it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Occluder {
    pub centre: [f32; 3],
    /// Half-extents in the box's own axes, already scaled.
    pub half: [f32; 3],
    pub turn: Quat,
}

impl Occluder {
    /// `local`, as a placement puts it.
    pub fn placed(local: &Box3, position: [f32; 3], turn: Quat, scale: [f32; 3]) -> Occluder {
        let centre = local.centre();
        let half = local.half();
        let offset = V3::from_array([
            centre[0] * scale[0],
            centre[1] * scale[1],
            centre[2] * scale[2],
        ]);
        Occluder {
            centre: (V3::from_array(position) + turn.rotate(offset)).to_array(),
            half: [
                half[0] * scale[0].abs(),
                half[1] * scale[1].abs(),
                half[2] * scale[2].abs(),
            ],
            turn,
        }
    }

    /// How far along a ray from `origin` in direction `dir` (a unit vector,
    /// in world space) the box starts, if the ray meets it at all. `Some(0)`
    /// when the origin is inside it.
    pub fn hit(&self, origin: [f32; 3], dir: [f32; 3]) -> Option<f32> {
        let inv = self.turn.inverse();
        let o = inv.rotate(V3::from_array(sub(origin, self.centre)));
        self.hit_local(inv, o, dir)
    }

    /// Same as [`Self::hit`] with precomputed `inv = self.turn.inverse()` and
    /// `o = inv.rotate(origin - self.centre)` hoisted out of per-cell loops.
    fn hit_local(&self, inv: Quat, o: V3, dir: [f32; 3]) -> Option<f32> {
        let d = inv.rotate(V3::from_array(dir));
        let mut enter = f32::NEG_INFINITY;
        let mut leave = f32::INFINITY;
        for (o, d, h) in [
            (o.x, d.x, self.half[0]),
            (o.y, d.y, self.half[1]),
            (o.z, d.z, self.half[2]),
        ] {
            if h <= 0.0 {
                return None;
            }
            let (near, far) = if d.abs() < 1e-9 {
                if o.abs() > h {
                    return None;
                }
                (f32::NEG_INFINITY, f32::INFINITY)
            } else {
                let a = (-h - o) / d;
                let b = (h - o) / d;
                (a.min(b), a.max(b))
            };
            enter = enter.max(near);
            leave = leave.min(far);
        }
        (leave >= enter.max(0.0)).then(|| enter.max(0.0))
    }
}

/// The camera a frame is drawn from: where its eye is and the axes it draws
/// along.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub eye: [f32; 3],
    /// The axes as the camera's own frame has them, each of length 1 and
    /// square to the others.
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
    /// Vertical field of view, degrees.
    pub fov_y: f32,
    /// Width over height.
    pub aspect: f32,
}

impl View {
    /// A point in the camera's own space: x right, y up, z forward.
    pub fn to_camera(&self, p: [f32; 3]) -> [f32; 3] {
        let d = sub(p, self.eye);
        [dot(d, self.right), dot(d, self.up), dot(d, self.forward)]
    }

    /// Where a point sits in the frame — x and y in 0..1 from the top left —
    /// and how far in front of the eye it is. `None` when it is behind it.
    pub fn project(&self, p: [f32; 3]) -> Option<([f32; 2], f32)> {
        let tan_y = self.tan_y();
        let tan_x = tan_y * self.aspect;
        self.project_with_tan(p, tan_x, tan_y)
    }

    #[inline]
    fn project_with_tan(&self, p: [f32; 3], tan_x: f32, tan_y: f32) -> Option<([f32; 2], f32)> {
        let c = self.to_camera(p);
        if c[2] <= 0.0 {
            return None;
        }
        Some((
            [
                0.5 + 0.5 * c[0] / (c[2] * tan_x),
                0.5 - 0.5 * c[1] / (c[2] * tan_y),
            ],
            c[2],
        ))
    }

    /// How much of the frame a box's outline covers, from 0 to 1: how much
    /// of the view a prop big enough to hide others would cover.
    pub fn frame_area(&self, b: &Box3) -> f32 {
        let (mut u0, mut u1, mut v0, mut v1) = (
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
        );
        let tan_y = self.tan_y();
        let tan_x = tan_y * self.aspect;
        let mut seen = false;
        for corner in b.corners() {
            let Some(([u, v], _)) = self.project_with_tan(corner, tan_x, tan_y) else {
                continue;
            };
            u0 = u0.min(u);
            u1 = u1.max(u);
            v0 = v0.min(v);
            v1 = v1.max(v);
            seen = true;
        }
        if !seen {
            return 0.0;
        }
        let width = (u1.min(1.0) - u0.max(0.0)).max(0.0);
        let height = (v1.min(1.0) - v0.max(0.0)).max(0.0);
        width * height
    }

    fn tan_y(&self) -> f32 {
        (self.fov_y.to_radians() * 0.5).tan()
    }
}

/// The cells a box covers in the grid, which may lie past its edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cells {
    first: i32,
    last: i32,
    top: i32,
    bottom: i32,
}

impl Cells {
    /// The box touches the grid at all.
    fn overlaps(&self, columns: u32, rows: u32) -> bool {
        self.first < columns as i32 && self.last >= 0 && self.top < rows as i32 && self.bottom >= 0
    }

    /// Every cell of it is on the grid, so it can be checked whole.
    fn inside(&self, columns: u32, rows: u32) -> bool {
        self.first >= 0 && self.top >= 0 && self.last < columns as i32 && self.bottom < rows as i32
    }

    /// It grown by `cells` all round; a negative count shrinks it.
    fn grown(&self, cells: i32) -> Cells {
        Cells {
            first: self.first - cells,
            last: self.last + cells,
            top: self.top - cells,
            bottom: self.bottom + cells,
        }
    }

    /// The same, kept on the grid.
    fn clamped(&self, columns: u32, rows: u32) -> Cells {
        Cells {
            first: self.first.max(0),
            last: self.last.min(columns as i32 - 1),
            top: self.top.max(0),
            bottom: self.bottom.min(rows as i32 - 1),
        }
    }

    fn empty(&self) -> bool {
        self.first > self.last || self.top > self.bottom
    }
}

/// A frame's depth grid: per cell, how deep the nearest structure rastered
/// into it starts, or 0 where nothing covers it.
///
/// Build a new one whenever the camera moves: the grid is a picture of one
/// view, and testing next frame's props against it would hide what that view
/// could not have covered.
pub struct Occlusion {
    view: View,
    tan_x: f32,
    tan_y: f32,
    columns: u32,
    rows: u32,
    depth: Vec<f32>,
    /// Which structure set each cell's depth, as its add order plus one (0
    /// where nothing covers it), so a hidden box can name what hid it.
    owner: Vec<u32>,
    /// Structures offered, in add order, and how many of those covered a
    /// cell.
    calls: usize,
    added: usize,
}

impl Occlusion {
    /// A grid `columns` cells wide, as many rows as the view's aspect makes.
    /// 64 by 36 is detailed enough for boxes and cheap enough to fill every
    /// frame.
    pub fn new(view: View, columns: u32) -> Occlusion {
        let columns = columns.max(1);
        let rows = ((columns as f32 / view.aspect.max(0.01)).round() as u32).max(1);
        let tan_y = view.tan_y();
        let tan_x = tan_y * view.aspect;
        Occlusion {
            view,
            tan_x,
            tan_y,
            columns,
            rows,
            depth: vec![0.0; (columns * rows) as usize],
            owner: vec![0; (columns * rows) as usize],
            calls: 0,
            added: 0,
        }
    }

    /// Resets the grid for a new frame view, reusing the existing depth and
    /// owner buffers when dimensions match.
    pub fn reset(&mut self, view: View, columns: u32) {
        let columns = columns.max(1);
        let rows = ((columns as f32 / view.aspect.max(0.01)).round() as u32).max(1);
        let len = (columns * rows) as usize;
        self.view = view;
        self.tan_y = view.tan_y();
        self.tan_x = self.tan_y * view.aspect;
        self.columns = columns;
        self.rows = rows;
        self.depth.clear();
        self.depth.resize(len, 0.0);
        self.owner.clear();
        self.owner.resize(len, 0);
        self.calls = 0;
        self.added = 0;
    }

    pub fn columns(&self) -> u32 {
        self.columns
    }

    pub fn rows(&self) -> u32 {
        self.rows
    }

    /// How many structures were rastered into the grid.
    pub fn occluders(&self) -> usize {
        self.added
    }

    /// How deep the structures in a cell start, or 0 for a cell nothing
    /// covers.
    pub fn depth_at(&self, column: u32, row: u32) -> f32 {
        if column >= self.columns || row >= self.rows {
            return 0.0;
        }
        self.depth[(row * self.columns + column) as usize]
    }

    /// Rasters one structure: every cell its silhouette covers remembers
    /// where the box starts along that cell's ray, and which structure it
    /// was, when that is nearer than what the cell already holds.
    ///
    /// Structures are numbered in the order they are added, so
    /// [`Occlusion::covering`] answers in the caller's own indices.
    pub fn add(&mut self, occluder: &Occluder) {
        let id = self.calls as u32 + 1;
        self.calls += 1;
        let Some(cells) = self.occluder_cells(occluder) else {
            return;
        };
        // The box's own outline is used, so a cell it only grazes is not
        // counted: coverage is the thing that must never be generous.
        let cells = cells.grown(-1);
        if cells.empty() {
            return;
        }
        let cells = cells.clamped(self.columns, self.rows);
        let (tan_x, tan_y) = (self.tan_x, self.tan_y);
        let inv = occluder.turn.inverse();
        let local_origin = inv.rotate(V3::from_array(sub(self.view.eye, occluder.centre)));
        let forward = V3::from_array(self.view.forward);
        let right = V3::from_array(self.view.right);
        let up = V3::from_array(self.view.up);
        let mut added = false;
        for row in cells.top..=cells.bottom {
            let y = (1.0 - 2.0 * (row as f32 + 0.5) / self.rows as f32) * tan_y;
            let row_base = forward + up * y;
            for column in cells.first..=cells.last {
                let x = (2.0 * (column as f32 + 0.5) / self.columns as f32 - 1.0) * tan_x;
                let dir = row_base + right * x;
                let Some(dir) = dir.normalized() else {
                    continue;
                };
                let Some(near) = occluder.hit_local(inv, local_origin, dir.to_array()) else {
                    continue;
                };
                let at = (row * self.columns as i32 + column) as usize;
                if self.depth[at] == 0.0 || near < self.depth[at] {
                    self.depth[at] = near;
                    self.owner[at] = id;
                    added = true;
                }
            }
        }
        if added {
            self.added += 1;
        }
    }

    /// What this view makes of a box.
    pub fn sight(&self, b: &Box3) -> Sight {
        if b.is_empty() {
            return Sight::Visible;
        }
        // Standing in a box is never hidden by it.
        if b.contains(self.view.eye) {
            return Sight::Visible;
        }
        let (mut near, mut behind, mut in_front) = (f32::INFINITY, false, false);
        let (mut first, mut last, mut top, mut bottom) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        let cols_f = self.columns as f32;
        let rows_f = self.rows as f32;
        for corner in b.corners() {
            match self.view.project_with_tan(corner, self.tan_x, self.tan_y) {
                Some(([u, v], depth)) => {
                    in_front = true;
                    near = near.min(depth);
                    let column = (u * cols_f).floor() as i32;
                    let row = (v * rows_f).floor() as i32;
                    first = first.min(column);
                    last = last.max(column);
                    top = top.min(row);
                    bottom = bottom.max(row);
                }
                None => behind = true,
            }
        }
        if !in_front {
            return Sight::OutOfFrame;
        }
        // A corner behind the eye means part of the box is too: it can be
        // seen, and the frame only holds the part in front of the eye.
        if behind {
            return Sight::Visible;
        }
        if first > last {
            return Sight::OutOfFrame;
        }
        let cells = Cells {
            first,
            last,
            top,
            bottom,
        };
        if !cells.overlaps(self.columns, self.rows) {
            return Sight::OutOfFrame;
        }
        // Structures have to cover a cell all round the box, and the box has
        // to be wholly on the grid, before any of it is called hidden.
        let need = cells.grown(MARGIN_CELLS);
        if !need.inside(self.columns, self.rows) {
            return Sight::Visible;
        }
        for row in need.top..=need.bottom {
            for column in need.first..=need.last {
                let depth = self.depth_at(column as u32, row as u32);
                if depth <= 0.0 || near <= depth + DEPTH_MARGIN {
                    return Sight::Visible;
                }
            }
        }
        Sight::Hidden
    }

    /// The structures that keep this box out of the frame, by the indices
    /// their caller added them with: empty when any part of it can be seen.
    pub fn covering(&self, b: &Box3) -> Vec<usize> {
        let mut out = Vec::new();
        if self.sight(b) != Sight::Hidden {
            return out;
        }
        let Some(cells) = self.cells(b) else {
            return out;
        };
        let need = cells.grown(MARGIN_CELLS);
        for row in need.top..=need.bottom {
            for column in need.first..=need.last {
                let at = (row * self.columns as i32 + column) as usize;
                let id = self.owner[at];
                if id > 0 && !out.contains(&(id as usize - 1)) {
                    out.push(id as usize - 1);
                }
            }
        }
        out.sort_unstable();
        out
    }

    /// The cells a box's projected corners cover, unclipped, or `None` when
    /// none of them is in front of the eye.
    fn cells(&self, b: &Box3) -> Option<Cells> {
        let (mut first, mut last, mut top, mut bottom) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for corner in b.corners() {
            let Some(([u, v], _)) = self.view.project_with_tan(corner, self.tan_x, self.tan_y)
            else {
                continue;
            };
            let column = (u * self.columns as f32).floor() as i32;
            let row = (v * self.rows as f32).floor() as i32;
            first = first.min(column);
            last = last.max(column);
            top = top.min(row);
            bottom = bottom.max(row);
        }
        (first <= last).then_some(Cells {
            first,
            last,
            top,
            bottom,
        })
    }

    /// The cells an occluder's silhouette spans: its box clipped to the near
    /// plane, projected, and framed. Clipping keeps the wall you stand
    /// beside, whose other end is behind you, rather than dropping it.
    fn occluder_cells(&self, occluder: &Occluder) -> Option<Cells> {
        let c = V3::from_array(occluder.centre);
        let [hx, hy, hz] = occluder.half;
        let local_corners = [
            V3::new(-hx, -hy, -hz),
            V3::new(hx, -hy, -hz),
            V3::new(-hx, hy, -hz),
            V3::new(hx, hy, -hz),
            V3::new(-hx, -hy, hz),
            V3::new(hx, -hy, hz),
            V3::new(-hx, hy, hz),
            V3::new(hx, hy, hz),
        ];
        let mut camera = [[0.0f32; 3]; 8];
        for (i, lc) in local_corners.into_iter().enumerate() {
            let world = (c + occluder.turn.rotate(lc)).to_array();
            camera[i] = self.view.to_camera(world);
        }
        let mut first = f32::INFINITY;
        let mut last = f32::NEG_INFINITY;
        let mut top = f32::INFINITY;
        let mut bottom = f32::NEG_INFINITY;
        let mut seen = false;
        let (tan_x, tan_y) = (self.tan_x, self.tan_y);
        for (a, b) in EDGES {
            let Some(pts) = clip_edge(camera[a], camera[b]) else {
                continue;
            };
            for point in pts {
                let u = 0.5 + 0.5 * point[0] / (point[2] * tan_x);
                let v = 0.5 - 0.5 * point[1] / (point[2] * tan_y);
                first = first.min(u);
                last = last.max(u);
                top = top.min(v);
                bottom = bottom.max(v);
                seen = true;
            }
        }
        if !seen {
            return None;
        }
        Some(Cells {
            first: (first * self.columns as f32).floor() as i32,
            last: (last * self.columns as f32).ceil() as i32,
            top: (top * self.rows as f32).floor() as i32,
            bottom: (bottom * self.rows as f32).ceil() as i32,
        })
    }
}

/// The props a frame rasters as occluders, by index into `props`: those
/// whose box covers [`OCCLUDER_MIN_AREA`] of the frame, the biggest first, up
/// to [`MAX_OCCLUDERS`]. The viewer and `tor occlusion` both choose with
/// this, so a report names the same structures the run rasters.
pub fn occluders_in_frame(view: &View, props: &[(Box3, Option<Occluder>)]) -> Vec<usize> {
    let mut chosen: Vec<(f32, usize)> = props
        .iter()
        .enumerate()
        .filter_map(|(at, (bounds, occluder))| {
            occluder
                .map(|_| (view.frame_area(bounds), at))
                .filter(|(area, _)| *area >= OCCLUDER_MIN_AREA)
        })
        .collect();
    chosen.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    chosen
        .iter()
        .take(MAX_OCCLUDERS)
        .map(|(_, at)| *at)
        .collect()
}

/// Selects up to [`MAX_OCCLUDERS`] kept props that cover at least
/// [`OCCLUDER_MIN_AREA`] of the frame, biggest first, writing their indices
/// into `out` and reusing `chosen` and `out` buffers across frames.
pub fn occluders_in_frame_into(
    view: &View,
    occluders: &[(Box3, Option<Occluder>)],
    keep: &[bool],
    chosen: &mut Vec<(f32, usize)>,
    out: &mut Vec<usize>,
) {
    chosen.clear();
    out.clear();
    for (at, ((bounds, occluder), &kept)) in occluders.iter().zip(keep.iter()).enumerate() {
        if !kept || occluder.is_none() {
            continue;
        }
        let area = view.frame_area(bounds);
        if area >= OCCLUDER_MIN_AREA {
            chosen.push((area, at));
        }
    }
    chosen.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    out.extend(chosen.iter().take(MAX_OCCLUDERS).map(|(_, at)| *at));
}

/// Same as [`occluders_in_frame_into`] for callers storing `bounds` and
/// `occluders` in separate parallel slices.
pub fn occluders_in_frame_split_into(
    view: &View,
    bounds: &[Box3],
    occluders: &[Option<Occluder>],
    keep: &[bool],
    chosen: &mut Vec<(f32, usize)>,
    out: &mut Vec<usize>,
) {
    chosen.clear();
    out.clear();
    for (at, ((bound, occluder), &kept)) in bounds
        .iter()
        .zip(occluders.iter())
        .zip(keep.iter())
        .enumerate()
    {
        if !kept || occluder.is_none() {
            continue;
        }
        let area = view.frame_area(bound);
        if area >= OCCLUDER_MIN_AREA {
            chosen.push((area, at));
        }
    }
    chosen.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    out.extend(chosen.iter().take(MAX_OCCLUDERS).map(|(_, at)| *at));
}

/// The box's edges, as pairs of corners.
const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

/// The part of an edge in front of the near plane, as two points in
/// camera space (one where the plane cuts it), or `None` when wholly behind.
fn clip_edge(a: [f32; 3], b: [f32; 3]) -> Option<[[f32; 3]; 2]> {
    match (a[2] >= NEAR, b[2] >= NEAR) {
        (false, false) => None,
        (true, true) => Some([a, b]),
        (true, false) => Some([a, cut(a, b)]),
        (false, true) => Some([cut(a, b), b]),
    }
}

/// Where the edge from `a` (behind the near plane) to `b` (in front) crosses
/// it.
fn cut(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let t = (NEAR - a[2]) / (b[2] - a[2]);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, NEAR]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_kept_tree_keeps_the_planter_it_stands_on() {
        // A tree (a structure, kept first) stands in a planter 30 m off; a
        // budget of two is filled by the tree and a nearer crate.
        let tree = Box3::new([26.0, 0.6, -4.0], [34.0, 14.0, 4.0]);
        let planter = Box3::new([29.0, 0.0, -1.0], [31.0, 0.8, 1.0]);
        let crate_ = Box3::new([4.0, 0.0, -1.0], [6.0, 2.0, 1.0]);
        let elsewhere = Box3::new([60.0, 0.0, 60.0], [62.0, 0.8, 62.0]);
        let boxes = [tree, planter, crate_, elsewhere];
        let held = supports(&boxes);
        assert_eq!(held[0], vec![1]);
        assert!(held[1].is_empty() && held[2].is_empty());
        let budget = PropBudget {
            draw_distance: 0.0,
            max_visible: 2,
        };
        let mut keep = Vec::new();
        budget.select([0.0, 1.7, 0.0], &boxes, &mut keep);
        assert_eq!(keep, vec![true, false, true, false]);
        budget.select_supported([0.0, 1.7, 0.0], &boxes, &held, &mut keep);
        assert_eq!(keep, vec![true, true, true, false]);
    }

    use super::*;

    /// Looking down Bevy's -z from the origin, a 60 degree lens at 16:9.
    fn looking() -> View {
        View {
            eye: [0.0, 0.0, 0.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            forward: [0.0, 0.0, -1.0],
            fov_y: 60.0,
            aspect: 16.0 / 9.0,
        }
    }

    /// A box from `centre` reaching `half` along each axis.
    fn boxed(centre: [f32; 3], half: [f32; 3]) -> Box3 {
        Box3::new(
            [
                centre[0] - half[0],
                centre[1] - half[1],
                centre[2] - half[2],
            ],
            [
                centre[0] + half[0],
                centre[1] + half[1],
                centre[2] + half[2],
            ],
        )
    }

    /// A grid holding one wall: 4 m wide, 3 m tall, half a metre thick, five
    /// metres ahead.
    fn behind_a_wall() -> Occlusion {
        let wall = Box3::new([-2.0, -1.5, -5.25], [2.0, 1.5, -4.75]);
        let occluder = Occluder::placed(&wall, [0.0; 3], Quat::IDENTITY, [1.0; 3]);
        let mut grid = Occlusion::new(looking(), 64);
        grid.add(&occluder);
        grid
    }

    #[test]
    fn a_prop_filling_the_frame_covers_it() {
        let view = looking();
        // A wall two metres away, wide enough to fill the view: the frame's
        // full height at 2 m is 2 tan(30°) ≈ 1.15 m either side.
        let wall = boxed([0.0, 0.0, -2.0], [20.0, 20.0, 0.1]);
        assert!(view.frame_area(&wall) > 0.99, "{}", view.frame_area(&wall));
        let small = boxed([0.0, 0.0, -20.0], [0.5; 3]);
        assert!(
            view.frame_area(&small) < 0.01,
            "{}",
            view.frame_area(&small)
        );
        assert_eq!(view.frame_area(&boxed([0.0, 0.0, 5.0], [1.0; 3])), 0.0);
    }

    #[test]
    fn a_hidden_prop_names_the_structure_that_hid_it() {
        let grid = behind_a_wall();
        let behind = boxed([0.0, 0.0, -9.0], [0.5; 3]);
        assert_eq!(grid.sight(&behind), Sight::Hidden);
        assert_eq!(grid.covering(&behind), vec![0], "the wall, added first");

        // Nothing to name when the prop can be seen.
        let beside = boxed([6.0, 0.0, -9.0], [0.5; 3]);
        assert!(grid.covering(&beside).is_empty());
    }

    #[test]
    fn the_nearer_of_two_structures_is_named() {
        let mut grid = Occlusion::new(looking(), 64);
        let far = boxed([0.0, 0.0, -9.0], [6.0, 4.0, 0.25]);
        let near = boxed([0.0, 0.0, -5.0], [6.0, 4.0, 0.25]);
        for wall in [&far, &near] {
            grid.add(&Occluder::placed(wall, [0.0; 3], Quat::IDENTITY, [1.0; 3]));
        }
        // The nearer wall sets every cell it covers, so it is what hides a
        // prop behind both.
        assert_eq!(grid.covering(&boxed([0.0, 0.0, -12.0], [0.5; 3])), vec![1]);
    }

    #[test]
    fn only_the_biggest_solid_props_are_rastered() {
        let view = looking();
        let wall = boxed([0.0, 0.0, -3.0], [8.0, 8.0, 0.2]);
        let speck = boxed([0.0, 0.0, -3.0], [0.05; 3]);
        let unknown = boxed([0.0, 0.0, -3.0], [8.0, 8.0, 0.2]);
        let props = [
            (
                wall,
                Some(Occluder::placed(&wall, [0.0; 3], Quat::IDENTITY, [1.0; 3])),
            ),
            (
                speck,
                Some(Occluder::placed(&speck, [0.0; 3], Quat::IDENTITY, [1.0; 3])),
            ),
            (unknown, None),
        ];
        assert_eq!(occluders_in_frame(&view, &props), vec![0]);

        // Of two big ones, the one covering more of the frame comes first.
        let small = boxed([0.0, 0.0, -6.0], [1.0, 1.0, 0.2]);
        let props = [
            (
                small,
                Some(Occluder::placed(&small, [0.0; 3], Quat::IDENTITY, [1.0; 3])),
            ),
            (
                wall,
                Some(Occluder::placed(&wall, [0.0; 3], Quat::IDENTITY, [1.0; 3])),
            ),
        ];
        assert_eq!(occluders_in_frame(&view, &props), vec![1, 0]);
    }

    #[test]
    fn a_prop_well_behind_the_wall_is_hidden() {
        let grid = behind_a_wall();
        assert_eq!(
            grid.sight(&boxed([0.0, 0.0, -9.0], [0.5; 3])),
            Sight::Hidden
        );
    }

    #[test]
    fn a_prop_beside_the_wall_is_visible() {
        let grid = behind_a_wall();
        // The wall's edge is 22 degrees off the middle of the view; a prop
        // further out at the same depth shows beside it.
        assert_eq!(
            grid.sight(&boxed([6.0, 0.0, -9.0], [0.5; 3])),
            Sight::Visible
        );
    }

    #[test]
    fn a_prop_between_the_eye_and_the_wall_is_visible() {
        let grid = behind_a_wall();
        assert_eq!(
            grid.sight(&boxed([0.0, 0.0, -2.0], [0.5; 3])),
            Sight::Visible
        );
    }

    #[test]
    fn a_prop_half_in_the_wall_is_visible() {
        let grid = behind_a_wall();
        // Sticking out of the wall's own depth, so part of it shows.
        assert_eq!(
            grid.sight(&boxed([0.0, 0.0, -5.0], [0.5, 0.5, 1.0])),
            Sight::Visible
        );
    }

    #[test]
    fn a_prop_past_the_walls_edge_is_visible() {
        let wall = Box3::new([-1.0, -1.0, -5.25], [1.0, 1.0, -4.75]);
        let mut grid = Occlusion::new(looking(), 64);
        grid.add(&Occluder::placed(&wall, [0.0; 3], Quat::IDENTITY, [1.0; 3]));
        // Beyond the wall's silhouette, behind its depth.
        assert_eq!(
            grid.sight(&boxed([1.6, 0.0, -9.0], [0.2; 3])),
            Sight::Visible
        );
        assert_eq!(
            grid.sight(&boxed([0.0, 0.0, -9.0], [0.2; 3])),
            Sight::Hidden
        );
    }

    #[test]
    fn the_wall_beside_you_still_hides() {
        // A wall running from behind the eye to well in front of it: its
        // corners past the camera must not throw it away.
        let wall = Box3::new([-2.2, -2.0, -10.0], [-1.2, 2.0, 10.0]);
        let mut grid = Occlusion::new(looking(), 64);
        grid.add(&Occluder::placed(&wall, [0.0; 3], Quat::IDENTITY, [1.0; 3]));
        assert!(grid.occluders() > 0, "the wall was rastered");
        assert_eq!(
            grid.sight(&boxed([-6.0, 0.0, -9.0], [0.2; 3])),
            Sight::Hidden,
            "behind the wall, though the wall reaches past the eye"
        );
        assert_eq!(
            grid.sight(&boxed([6.0, 0.0, -9.0], [0.2; 3])),
            Sight::Visible,
            "the far side of the view is not behind it"
        );
    }

    #[test]
    fn standing_inside_a_box_is_visible() {
        let grid = behind_a_wall();
        let room = boxed([0.0; 3], [20.0; 3]);
        assert_eq!(grid.sight(&room), Sight::Visible);
    }

    #[test]
    fn an_empty_grid_hides_nothing() {
        let grid = Occlusion::new(looking(), 64);
        assert_eq!(grid.occluders(), 0);
        assert_eq!(
            grid.sight(&boxed([0.0, 0.0, -20.0], [1.0; 3])),
            Sight::Visible
        );
    }

    #[test]
    fn what_is_behind_the_eye_is_out_of_frame() {
        let grid = behind_a_wall();
        assert_eq!(
            grid.sight(&boxed([0.0, 0.0, 12.0], [0.5; 3])),
            Sight::OutOfFrame
        );
    }

    #[test]
    fn the_nearer_structure_is_the_one_a_cell_holds() {
        let mut grid = Occlusion::new(looking(), 64);
        for depth in [9.0f32, 4.0] {
            let wall = boxed([0.0, 0.0, -depth], [4.0, 3.0, 0.25]);
            grid.add(&Occluder::placed(&wall, [0.0; 3], Quat::IDENTITY, [1.0; 3]));
        }
        let middle = grid.depth_at(grid.columns() / 2, grid.rows() / 2);
        assert!(middle > 3.0 && middle < 4.5, "{middle}");
    }

    #[test]
    fn a_structure_covers_the_cells_its_outline_does() {
        // A box off to one side covers its own part of the frame and not the
        // opposite one.
        let mut grid = Occlusion::new(looking(), 64);
        let side = boxed([-3.0, 0.0, -5.0], [0.2, 0.2, 0.2]);
        grid.add(&Occluder::placed(&side, [0.0; 3], Quat::IDENTITY, [1.0; 3]));
        let (middle, row) = (grid.columns() / 2, grid.rows() / 2);
        assert_eq!(grid.depth_at(middle, row), 0.0);
        let covered: Vec<u32> = (0..grid.columns())
            .filter(|c| grid.depth_at(*c, row) > 4.0)
            .collect();
        assert!(!covered.is_empty(), "the box covers some of the row");
        assert!(
            covered.iter().all(|c| *c < middle),
            "and only its own side of it: {covered:?}"
        );
    }

    #[test]
    fn a_turned_placement_keeps_its_own_box() {
        // A long box turned a quarter turn lies across the view, and its
        // axis-aligned box is wider still; the occluder keeps the first.
        let local = Box3::new([-3.0, -0.1, -0.1], [3.0, 0.1, 0.1]);
        let turn = Quat::from_axis_degrees(V3::Y, 90.0);
        let world = Box3::placed(&local, [0.0; 3], turn, [1.0; 3]);
        let (x, z) = (world.half()[0], world.half()[2]);
        assert!(
            (x - 0.1).abs() < 1e-4 && (z - 3.0).abs() < 1e-4,
            "{world:?}"
        );
        let occluder = Occluder::placed(&local, [0.0; 3], turn, [1.0; 3]);
        assert!((occluder.half[0] - 3.0).abs() < 1e-4, "{occluder:?}");
        assert!((occluder.half[2] - 0.1).abs() < 1e-4, "{occluder:?}");
    }

    #[test]
    fn a_placement_keeps_a_part_where_the_model_puts_it() {
        // A part two metres out from its model's origin stays two metres out
        // when the model is placed: the placement moves the origin, not the
        // part's middle.
        let local = Box3::new([2.0, 0.0, 0.0], [3.0, 1.0, 1.0]);
        let world = Box3::placed(&local, [10.0, 0.0, 0.0], Quat::IDENTITY, [1.0; 3]);
        assert_eq!(world.min, [12.0, 0.0, 0.0]);
        assert_eq!(world.max, [13.0, 1.0, 1.0]);
        // And its occluder agrees with it.
        let occluder = Occluder::placed(&local, [10.0, 0.0, 0.0], Quat::IDENTITY, [1.0; 3]);
        assert_eq!(occluder.centre, [12.5, 0.5, 0.5]);
        assert_eq!(occluder.half, [0.5, 0.5, 0.5]);
    }

    #[test]
    fn a_scaled_placement_grows_its_box() {
        let local = Box3::new([-1.0, -1.0, -1.0], [1.0, 1.0, 1.0]);
        let world = Box3::placed(&local, [10.0, 0.0, 0.0], Quat::IDENTITY, [2.0; 3]);
        assert_eq!(world.min, [8.0, -2.0, -2.0]);
        assert_eq!(world.max, [12.0, 2.0, 2.0]);
    }

    #[test]
    fn a_ray_meets_its_box() {
        let occluder = Occluder::placed(
            &boxed([0.0, 0.0, -5.0], [1.0; 3]),
            [0.0; 3],
            Quat::IDENTITY,
            [1.0; 3],
        );
        let hit = occluder.hit([0.0; 3], [0.0, 0.0, -1.0]);
        assert!(hit.is_some_and(|t| (t - 4.0).abs() < 1e-4), "{hit:?}");
        assert_eq!(occluder.hit([0.0; 3], [0.0, 0.0, 1.0]), None);
        assert_eq!(occluder.hit([9.0; 3], [0.0, 0.0, -1.0]), None);
    }

    #[test]
    fn box_distance_sq_is_zero_inside_and_nearest_point_outside() {
        let b = Box3::new([-1.0, 0.0, -2.0], [3.0, 4.0, 2.0]);
        assert_eq!(b.distance_sq([0.0, 2.0, 0.0]), 0.0);
        assert_eq!(b.distance_sq([6.0, 2.0, 0.0]), 9.0);
        assert_eq!(b.distance_sq([-4.0, 8.0, 2.0]), 9.0 + 16.0);
    }

    #[test]
    fn prop_budget_culls_beyond_draw_distance_and_caps_closest() {
        let boxes = [
            boxed([0.0, 0.0, -10.0], [1.0; 3]),  // dist 9
            boxed([0.0, 0.0, -50.0], [1.0; 3]),  // dist 49
            boxed([0.0, 0.0, -20.0], [1.0; 3]),  // dist 19
            boxed([0.0, 0.0, -120.0], [1.0; 3]), // dist 119 (beyond 100 m)
        ];
        let mut keep = Vec::new();
        PropBudget {
            draw_distance: 100.0,
            max_visible: 2,
        }
        .select([0.0; 3], &boxes, &mut keep);
        assert_eq!(keep, vec![true, false, true, false]);

        // Disabling the cap keeps everything inside draw_distance.
        PropBudget {
            draw_distance: 100.0,
            max_visible: 0,
        }
        .select([0.0; 3], &boxes, &mut keep);
        assert_eq!(keep, vec![true, true, true, false]);
    }

    #[test]
    fn prop_budget_scales_draw_distance_for_small_clutter_and_large_landmarks() {
        let boxes = [
            boxed([0.0, 0.0, -60.0], [0.2; 3]), // small clutter (diag ~0.69 m): 40 m limit
            boxed([0.0, 0.0, -250.0], [20.0; 3]), // large landmark (diag ~69 m): 400 m limit
        ];
        let mut keep = Vec::new();
        PropBudget {
            draw_distance: 100.0,
            max_visible: 0,
        }
        .select([0.0; 3], &boxes, &mut keep);
        assert_eq!(keep, vec![false, true]);
    }

    fn legacy_supports(boxes: &[Box3]) -> Vec<Vec<u32>> {
        let cell = |v: f32| (v / SUPPORT_CELL).floor() as i32;
        let mut grid: std::collections::HashMap<(i32, i32), Vec<u32>> =
            std::collections::HashMap::new();
        for (i, b) in boxes.iter().enumerate() {
            let d = [
                b.max[0] - b.min[0],
                b.max[1] - b.min[1],
                b.max[2] - b.min[2],
            ];
            if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] >= 12.0 * 12.0
                || !d.iter().all(|v| v.is_finite())
            {
                continue;
            }
            for x in cell(b.min[0])..=cell(b.max[0]) {
                for z in cell(b.min[2])..=cell(b.max[2]) {
                    grid.entry((x, z)).or_default().push(i as u32);
                }
            }
        }
        boxes
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let (cx, cz) = ((a.min[0] + a.max[0]) * 0.5, (a.min[2] + a.max[2]) * 0.5);
                let Some(near) = grid.get(&(cell(cx), cell(cz))) else {
                    return Vec::new();
                };
                near.iter()
                    .copied()
                    .filter(|&s| {
                        let b = &boxes[s as usize];
                        s as usize != i
                            && b.min[0] <= cx
                            && cx <= b.max[0]
                            && b.min[2] <= cz
                            && cz <= b.max[2]
                            && b.min[1] < a.min[1]
                            && b.max[1] >= a.min[1] - SUPPORT_BELOW
                            && b.max[1] <= a.min[1] + SUPPORT_ABOVE
                    })
                    .collect()
            })
            .collect()
    }

    fn synthetic_multi_tier_scene(count: usize) -> (Vec<Box3>, Vec<(Box3, Option<Occluder>)>) {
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

        let mut boxes = Vec::with_capacity(count);
        let mut props = Vec::with_capacity(count);
        // Build stacked tiers (plinth -> planter -> tree/column) plus scattered props.
        let stacks = count / 3;
        for s in 0..stacks {
            let x = ((s % 50) as f32 - 25.0) * 6.0 + next_f32(-0.5, 0.5);
            let z = ((s / 50) as f32 - 25.0) * 6.0 + next_f32(-0.5, 0.5);
            let plinth = Box3::new([x - 1.2, 0.0, z - 1.2], [x + 1.2, 1.0, z + 1.2]);
            let planter = Box3::new([x - 0.8, 0.85, z - 0.8], [x + 0.8, 2.2, z + 0.8]);
            let tree = Box3::new([x - 3.5, 2.0, z - 3.5], [x + 3.5, 16.0, z + 3.5]);
            for (tier_idx, b) in [plinth, planter, tree].into_iter().enumerate() {
                let occ = if tier_idx == 2 || (s % 7 == 0 && tier_idx == 0) {
                    Some(Occluder::placed(&b, [0.0; 3], Quat::IDENTITY, [1.0; 3]))
                } else {
                    None
                };
                boxes.push(b);
                props.push((b, occ));
            }
        }
        while boxes.len() < count {
            let x = next_f32(-180.0, 180.0);
            let y = next_f32(0.0, 12.0);
            let z = next_f32(-180.0, 180.0);
            let hx = next_f32(0.3, 8.0);
            let hy = next_f32(0.3, 8.0);
            let hz = next_f32(0.3, 8.0);
            let b = boxed([x, y, z], [hx, hy, hz]);
            let occ = if hx * hy * hz > 12.0 {
                Some(Occluder::placed(&b, [0.0; 3], Quat::IDENTITY, [1.0; 3]))
            } else {
                None
            };
            boxes.push(b);
            props.push((b, occ));
        }
        (boxes, props)
    }

    #[test]
    fn zero_alloc_occlusion_matches_legacy_bit_for_bit() {
        let (boxes, props) = synthetic_multi_tier_scene(1500);
        let legacy_held = legacy_supports(&boxes);
        let mut graph = SupportGraph::default();
        let mut support_scratch = SupportScratch::default();
        supports_into(&boxes, &mut graph, &mut support_scratch);
        assert_eq!(graph.len(), boxes.len());
        for (i, expected) in legacy_held.iter().enumerate() {
            assert_eq!(graph.supports_of(i), expected.as_slice(), "prop {i}");
        }

        let eyes = [[0.0, 2.0, 0.0], [45.0, 5.0, -35.0], [-80.0, 12.0, 60.0]];
        let budgets = [
            PropBudget {
                draw_distance: 100.0,
                max_visible: 350,
            },
            PropBudget {
                draw_distance: 60.0,
                max_visible: 120,
            },
            PropBudget {
                draw_distance: 0.0,
                max_visible: 400,
            },
        ];

        let mut select_scratch = SelectScratch::default();
        let mut legacy_keep = Vec::new();
        let mut fast_keep = Vec::new();
        let mut chosen = Vec::new();
        let mut fast_occluders = Vec::new();
        let mut split_occluders = Vec::new();
        let split_bounds: Vec<Box3> = props.iter().map(|(b, _)| *b).collect();
        let split_occ: Vec<Option<Occluder>> = props.iter().map(|(_, o)| *o).collect();

        for &eye in &eyes {
            let view = View {
                eye,
                right: [1.0, 0.0, 0.0],
                up: [0.0, 1.0, 0.0],
                forward: [0.0, 0.0, -1.0],
                fov_y: 60.0,
                aspect: 16.0 / 9.0,
            };
            for &budget in &budgets {
                budget.select_supported(eye, &boxes, &legacy_held, &mut legacy_keep);
                budget.select_supported_into(
                    eye,
                    &boxes,
                    &graph,
                    &mut fast_keep,
                    &mut select_scratch,
                );
                assert_eq!(fast_keep, legacy_keep);

                let filtered: Vec<(Box3, Option<Occluder>)> = props
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| legacy_keep[*i])
                    .map(|(_, p)| *p)
                    .collect();
                let kept_indices: Vec<usize> =
                    (0..boxes.len()).filter(|&i| legacy_keep[i]).collect();
                let legacy_occluders: Vec<usize> = occluders_in_frame(&view, &filtered)
                    .into_iter()
                    .map(|filtered_idx| kept_indices[filtered_idx])
                    .collect();

                occluders_in_frame_into(
                    &view,
                    &props,
                    &fast_keep,
                    &mut chosen,
                    &mut fast_occluders,
                );
                occluders_in_frame_split_into(
                    &view,
                    &split_bounds,
                    &split_occ,
                    &fast_keep,
                    &mut chosen,
                    &mut split_occluders,
                );
                assert_eq!(fast_occluders, legacy_occluders);
                assert_eq!(split_occluders, legacy_occluders);
            }
        }
    }

    #[test]
    fn support_graph_and_selection_benchmark_15000_props() {
        let (boxes, props) = synthetic_multi_tier_scene(15_000);
        let eye = [12.0, 3.0, -18.0];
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

        let t_legacy_sup = std::time::Instant::now();
        let legacy_held = legacy_supports(&boxes);
        let legacy_sup_ms = t_legacy_sup.elapsed().as_secs_f64() * 1000.0;

        let mut graph = SupportGraph::default();
        let mut support_scratch = SupportScratch::default();
        // Warm scratch once, then measure steady-state rebuild.
        supports_into(&boxes, &mut graph, &mut support_scratch);
        let t_fast_sup = std::time::Instant::now();
        supports_into(&boxes, &mut graph, &mut support_scratch);
        let fast_sup_ms = t_fast_sup.elapsed().as_secs_f64() * 1000.0;

        let mut legacy_keep = Vec::new();
        let t_legacy_sel = std::time::Instant::now();
        budget.select_supported(eye, &boxes, &legacy_held, &mut legacy_keep);
        let legacy_sel_ms = t_legacy_sel.elapsed().as_secs_f64() * 1000.0;

        let mut fast_keep = Vec::new();
        let mut select_scratch = SelectScratch::default();
        let mut chosen = Vec::new();
        let mut occ_out = Vec::new();
        budget.select_supported_into(eye, &boxes, &graph, &mut fast_keep, &mut select_scratch);
        occluders_in_frame_into(&view, &props, &fast_keep, &mut chosen, &mut occ_out);

        let t_fast_sel = std::time::Instant::now();
        budget.select_supported_into(eye, &boxes, &graph, &mut fast_keep, &mut select_scratch);
        occluders_in_frame_into(&view, &props, &fast_keep, &mut chosen, &mut occ_out);
        let fast_sel_ms = t_fast_sel.elapsed().as_secs_f64() * 1000.0;

        assert_eq!(fast_keep, legacy_keep);
        assert!(graph.len() == 15_000);
        eprintln!(
            "occlusion 15k props: legacy_supports={legacy_sup_ms:.3} ms, fast_supports={fast_sup_ms:.3} ms, legacy_select={legacy_sel_ms:.3} ms, fast_select+occluders={fast_sel_ms:.3} ms"
        );
    }

    #[test]
    fn support_graph_and_selection_boundary_differential_fuzz() {
        let view = looking();

        // 1. Empty slice
        let mut graph = SupportGraph::default();
        let mut sup_scratch = SupportScratch::default();
        supports_into(&[], &mut graph, &mut sup_scratch);
        assert!(graph.is_empty());
        let mut keep = Vec::new();
        let mut sel_scratch = SelectScratch::default();
        PropBudget {
            draw_distance: 100.0,
            max_visible: 10,
        }
        .select_supported_into([0.0; 3], &[], &graph, &mut keep, &mut sel_scratch);
        assert!(keep.is_empty());

        // 2. Boundary boxes: NaN, Inf, inverted/degenerate, exact 12m threshold,
        //    exact SUPPORT_CELL=4.0 boundaries, negative coordinates, duplicates,
        //    and exact SUPPORT_BELOW=0.3 / SUPPORT_ABOVE=1.5 boundaries.
        let boundary_boxes = vec![
            // Base planter at exact negative cell boundary [-4.0, 0.0, -4.0]..[0.0, 1.0, 0.0] (diag < 12)
            Box3::new([-4.0, 0.0, -4.0], [0.0, 1.0, 0.0]),
            // Duplicate of planter 0
            Box3::new([-4.0, 0.0, -4.0], [0.0, 1.0, 0.0]),
            // Supported at exact SUPPORT_BELOW (min_y = 1.0 + 0.3 = 1.3; planter max_y = 1.0 >= 1.3 - 0.3)
            Box3::new([-2.5, 1.29, -2.5], [-1.5, 3.0, -1.5]),
            // Supported at exact SUPPORT_ABOVE (min_y = 0.05; planter max_y = 1.0 <= 0.05 + 1.5)
            Box3::new([-2.5, 0.05, -2.5], [-1.5, 2.0, -1.5]),
            // Too high above planter (min_y = 1.35 > 1.0 + 0.3)
            Box3::new([-2.5, 1.35, -2.5], [-1.5, 3.0, -1.5]),
            // Diagonal just below 12m (11.9, 0, 0) -> can act as supporter
            Box3::new([4.0, 0.0, 4.0], [15.9, 1.0, 4.5]),
            // Diagonal exactly 12m (12.0, 0, 0) -> structure, cannot act as supporter
            Box3::new([4.0, 0.0, 8.0], [16.0, 0.0, 8.0]),
            // Prop resting on the 12m structure (must NOT be supported by it)
            Box3::new([9.0, 0.5, 7.5], [11.0, 2.5, 8.5]),
            // Prop resting on the 11.9m prop (MUST be supported by it)
            Box3::new([9.0, 1.1, 4.0], [11.0, 3.0, 4.5]),
            // Inverted / degenerate box (min > max)
            Box3::new([2.0, 2.0, 2.0], [1.0, 1.0, 1.0]),
            // Inverted huge box (diag^2 >= 144)
            Box3::new([0.0, 0.0, 0.0], [-20.0, 0.0, 0.0]),
            // NaN and Inf boxes
            Box3::new([f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]),
            Box3::new([f32::NEG_INFINITY, 0.0, 0.0], [1.0, 1.0, 1.0]),
            Box3::new([0.0, 0.0, 0.0], [f32::INFINITY, 1.0, 1.0]),
        ];

        let legacy_boundary = legacy_supports(&boundary_boxes);
        supports_into(&boundary_boxes, &mut graph, &mut sup_scratch);
        for (i, expected) in legacy_boundary.iter().enumerate() {
            assert_eq!(
                graph.supports_of(i),
                expected.as_slice(),
                "boundary prop {i}"
            );
        }
        assert!(
            graph.supports_of(7).is_empty(),
            "exact 12m box must not support"
        );
        assert_eq!(graph.supports_of(8), &[5], "11.9m box must support");

        // Verify select_supported_into matches select_supported across valid non-NaN/non-inverted
        // boundary boxes (including Inf, negative coords, exact 12m threshold, and max_visible=1).
        let valid_boundary_boxes: Vec<Box3> = boundary_boxes
            .iter()
            .copied()
            .filter(|b| !b.is_empty() && b.min.iter().chain(&b.max).all(|v| !v.is_nan()))
            .collect();
        let legacy_valid_boundary = legacy_supports(&valid_boundary_boxes);
        supports_into(&valid_boundary_boxes, &mut graph, &mut sup_scratch);
        let mut leg_keep = Vec::new();
        for budget in [
            PropBudget {
                draw_distance: 50.0,
                max_visible: 1,
            },
            PropBudget {
                draw_distance: 0.0,
                max_visible: 3,
            },
            PropBudget {
                draw_distance: 20.0,
                max_visible: 0,
            },
        ] {
            budget.select_supported(
                [0.0, 1.0, 0.0],
                &valid_boundary_boxes,
                &legacy_valid_boundary,
                &mut leg_keep,
            );
            budget.select_supported_into(
                [0.0, 1.0, 0.0],
                &valid_boundary_boxes,
                &graph,
                &mut keep,
                &mut sel_scratch,
            );
            assert_eq!(keep, leg_keep, "boundary budget mismatch {budget:?}");
        }

        // 3. Deterministic 500-box fuzz across cell boundaries and negative coords
        let mut seed: u64 = 0x517c_c1b7_2722_0a95;
        let mut next_u64 = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut next_f32 = |lo: f32, hi: f32| -> f32 {
            let t = ((next_u64() >> 40) as f32) / ((1u64 << 24) as f32);
            lo + (hi - lo) * t
        };

        let mut fuzz_boxes = Vec::with_capacity(500);
        let mut fuzz_occ = Vec::with_capacity(500);
        for i in 0..500 {
            let x = if i % 5 == 0 {
                // Snap near SUPPORT_CELL boundaries (-8, -4, 0, 4, 8)
                ((i % 5) as f32 - 2.0) * 4.0 + next_f32(-0.05, 0.05)
            } else {
                next_f32(-40.0, 40.0)
            };
            let y = next_f32(-2.0, 8.0);
            let z = next_f32(-40.0, 40.0);
            let hx = next_f32(0.1, 7.5);
            let hy = next_f32(0.1, 6.0);
            let hz = next_f32(0.1, 7.5);
            let b = boxed([x, y, z], [hx, hy, hz]);
            fuzz_boxes.push(b);
            fuzz_occ.push(
                (i % 4 == 0).then(|| Occluder::placed(&b, [0.0; 3], Quat::IDENTITY, [1.0; 3])),
            );
        }

        let leg_fuzz = legacy_supports(&fuzz_boxes);
        supports_into(&fuzz_boxes, &mut graph, &mut sup_scratch);
        for (i, expected) in leg_fuzz.iter().enumerate() {
            assert_eq!(graph.supports_of(i), expected.as_slice(), "fuzz prop {i}");
        }

        // Verify warmed buffers incur zero reallocations on repeated identical-size runs.
        let mut chosen = Vec::new();
        let mut occ_out = Vec::new();
        let cap_offsets = graph.offsets.capacity();
        let cap_targets = graph.targets.capacity();
        let cap_cells = sup_scratch.cells.capacity();
        supports_into(&fuzz_boxes, &mut graph, &mut sup_scratch);
        assert_eq!(graph.offsets.capacity(), cap_offsets);
        assert_eq!(graph.targets.capacity(), cap_targets);
        assert_eq!(sup_scratch.cells.capacity(), cap_cells);

        let fuzz_props: Vec<(Box3, Option<Occluder>)> = fuzz_boxes
            .iter()
            .copied()
            .zip(fuzz_occ.iter().copied())
            .collect();
        for max_visible in [1usize, 2, 10, 50, 200, 0] {
            let budget = PropBudget {
                draw_distance: 35.0,
                max_visible,
            };
            budget.select_supported([0.0, 1.5, 0.0], &fuzz_boxes, &leg_fuzz, &mut leg_keep);
            budget.select_supported_into(
                [0.0, 1.5, 0.0],
                &fuzz_boxes,
                &graph,
                &mut keep,
                &mut sel_scratch,
            );
            assert_eq!(keep, leg_keep);

            let filtered: Vec<(Box3, Option<Occluder>)> = fuzz_props
                .iter()
                .enumerate()
                .filter(|(i, _)| leg_keep[*i])
                .map(|(_, p)| *p)
                .collect();
            let kept_indices: Vec<usize> = (0..fuzz_boxes.len()).filter(|&i| leg_keep[i]).collect();
            let leg_occluders: Vec<usize> = occluders_in_frame(&view, &filtered)
                .into_iter()
                .map(|fi| kept_indices[fi])
                .collect();
            occluders_in_frame_split_into(
                &view,
                &fuzz_boxes,
                &fuzz_occ,
                &keep,
                &mut chosen,
                &mut occ_out,
            );
            assert_eq!(occ_out, leg_occluders);
        }
    }

    #[test]
    fn select_supported_in_rooms_excludes_hidden_rooms_from_budget() {
        let boxes = vec![
            Box3::new([-1.0, 0.0, -1.0], [1.0, 2.0, 1.0]), // room 0 (hidden), closest
            Box3::new([10.0, 0.0, -1.0], [12.0, 2.0, 1.0]), // room 1 (visible)
            Box3::new([20.0, 0.0, -1.0], [22.0, 2.0, 1.0]), // u32::MAX (global)
        ];
        let mut graph = SupportGraph::default();
        let mut sup_scratch = SupportScratch::default();
        supports_into(&boxes, &mut graph, &mut sup_scratch);
        let room_ids = [0, 1, u32::MAX];
        let room_visible = [false, true];
        let budget = PropBudget {
            draw_distance: 100.0,
            max_visible: 2,
        };
        let mut keep = Vec::new();
        let mut scratch = SelectScratch::default();
        budget.select_supported_in_rooms_into(
            [0.0, 1.0, 0.0],
            &boxes,
            &graph,
            &room_ids,
            &room_visible,
            &mut keep,
            &mut scratch,
        );
        assert_eq!(keep, vec![false, true, true]);
    }
}
