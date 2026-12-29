//! The occluder shapes that the game's level designers placed, and the test
//! that says an object is wholly behind them.
//!
//! Some models carry a mesh at level -3 of their levels of detail. It is
//! never drawn. It marks a volume that nothing can be seen through, such as
//! the inside of a cliff. Most of them are plain slabs that stand inside the
//! scenery. The viewer fills these shapes into a small grid of depths over
//! the frame, and leaves out every object that the grid covers.
//!
//! The answer errs only towards drawing. A shape fills a cell of the grid
//! only when it covers the whole cell, and the cell keeps the farthest depth
//! the shape has inside it. An object is hidden only when every cell it
//! touches holds something nearer than the object's nearest point.
//!
//! Nothing here needs a window or a GPU.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use fmt_swtor::gr2;
use fmt_swtor::math::{Quat, V3};

use crate::areas::Placed;
use crate::occlusion::View;
use crate::spawners::{GR2_TO_METRES, placement_turn};

/// How many cells the grid is wide. The rows follow from the window's shape,
/// so a cell is close to square.
pub const COLUMNS: usize = 160;

/// The most shapes filled into one frame's grid, the largest in view first.
pub const MAX_WALLS: usize = 96;

/// The most faces of shapes that are not simple solids in one frame.
const MAX_LOOSE_FACES: usize = 1500;

/// A shape whose radius is less than this share of its distance is left out.
const MIN_SIZE: f32 = 0.02;

/// A shape the eye is inside, or nearer to than this many metres, hides
/// nothing.
const TOUCH: f32 = 0.3;

/// How many metres an object is taken to be larger on every side than its
/// box, for foliage that sways and for rounding.
const SLACK: f32 = 0.25;

/// An object that comes nearer than this many metres to the eye's own plane
/// is always drawn.
const NEAR: f32 = 0.05;

/// How far a corner of a cell must be inside a shape's outline, in cells.
const EDGE: f32 = 1e-3;

/// One occluder mesh in its model's own space.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    points: Vec<V3>,
    /// Flat convex faces, as indices of `points`, counter-clockwise as seen
    /// from outside.
    faces: Vec<Vec<u32>>,
    /// For a closed convex shape, each edge once: its two ends as the first
    /// face runs through them, then the first and the second face. Empty for
    /// any other shape, whose faces then each stand alone.
    edges: Vec<[u32; 4]>,
}

impl Shape {
    /// The shape of a model's mesh, in metres before its placement.
    pub fn of_mesh(mesh: &gr2::Mesh) -> Option<Shape> {
        let points: Vec<[f32; 3]> = mesh
            .vertices
            .iter()
            .map(|v| v.position.map(|x| x * GR2_TO_METRES))
            .collect();
        Shape::new(&points, &mesh.indices)
    }

    /// The shape of a run of triangles. `None` when no triangle has an area.
    pub fn new(points: &[[f32; 3]], indices: &[u16]) -> Option<Shape> {
        let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for p in points {
            for axis in 0..3 {
                low[axis] = low[axis].min(p[axis]);
                high[axis] = high[axis].max(p[axis]);
            }
        }
        let size = (V3::from_array(high) - V3::from_array(low)).length();
        if !size.is_finite() || size <= 0.0 {
            return None;
        }
        let close = size * 1e-4;
        // Corners that a file stores once for each face become one point.
        let mut at: HashMap<[i64; 3], u32> = HashMap::new();
        let mut welded: Vec<V3> = Vec::new();
        let ids: Vec<u32> = points
            .iter()
            .map(|p| {
                let key = p.map(|x| (f64::from(x) / f64::from(size * 1e-5)).round() as i64);
                *at.entry(key).or_insert_with(|| {
                    welded.push(V3::from_array(*p));
                    welded.len() as u32 - 1
                })
            })
            .collect();
        let points = welded;
        let mut triangles: Vec<[u32; 3]> = Vec::new();
        for t in indices.as_chunks::<3>().0 {
            let mut corners = [0; 3];
            for (corner, &index) in corners.iter_mut().zip(t) {
                *corner = *ids.get(index as usize)?;
            }
            if normal(&points, &corners).is_some() {
                triangles.push(corners);
            }
        }
        if triangles.is_empty() {
            return None;
        }
        let mut closed = is_closed(&triangles);
        let volume: f32 = triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| points[i as usize] - points[0]);
                a.dot(b.cross(c))
            })
            .sum();
        // A closed mesh says by its volume which side is outside.
        if closed && volume < 0.0 {
            for t in &mut triangles {
                t.swap(1, 2);
            }
        }
        let faces = flat_faces(&points, &triangles, close);
        for face in &faces {
            if !closed {
                break;
            }
            let Some(n) = normal(&points, face) else {
                closed = false;
                break;
            };
            let offset = n.dot(points[face[0] as usize]);
            closed = points.iter().all(|p| n.dot(*p) - offset <= close);
        }
        let mut edges = Vec::new();
        if closed {
            let mut sides: HashMap<(u32, u32), u32> = HashMap::new();
            for (index, face) in faces.iter().enumerate() {
                for (a, b) in around(face) {
                    sides.insert((a, b), index as u32);
                }
            }
            for (&(a, b), &first) in &sides {
                if a < b {
                    let Some(&second) = sides.get(&(b, a)) else {
                        edges.clear();
                        break;
                    };
                    edges.push([a, b, first, second]);
                }
            }
            edges.sort_unstable();
        }
        Some(Shape {
            points,
            faces,
            edges,
        })
    }

    /// Whether the shape is closed and convex, and so hides as one solid.
    pub fn is_solid(&self) -> bool {
        !self.edges.is_empty()
    }

    /// How many flat faces the shape has.
    pub fn faces(&self) -> usize {
        self.faces.len()
    }
}

/// The pairs of neighbours around a face, the last with the first too.
fn around(face: &[u32]) -> impl Iterator<Item = (u32, u32)> + '_ {
    (0..face.len()).map(|i| (face[i], face[(i + 1) % face.len()]))
}

/// The unit normal of a flat face, or `None` when it has no area.
fn normal(points: &[V3], face: &[u32]) -> Option<V3> {
    let first = points[face[0] as usize];
    let mut sum = V3::ZERO;
    for pair in face[1..].windows(2) {
        let (a, b) = (points[pair[0] as usize], points[pair[1] as usize]);
        sum = sum + (a - first).cross(b - first);
    }
    let length = sum.length();
    (length > 1e-12 && length.is_finite()).then(|| sum * (1.0 / length))
}

/// Whether every edge joins exactly two triangles that wind the same way.
fn is_closed(triangles: &[[u32; 3]]) -> bool {
    let mut seen = std::collections::HashSet::new();
    for t in triangles {
        for edge in around(t) {
            if !seen.insert(edge) {
                return false;
            }
        }
    }
    seen.iter().all(|&(a, b)| seen.contains(&(b, a)))
}

/// Joins neighbouring triangles that lie in one plane, where the result is a
/// convex face. Other triangles stay as they are.
fn flat_faces(points: &[V3], triangles: &[[u32; 3]], close: f32) -> Vec<Vec<u32>> {
    // Which triangle runs along an edge, or `None` when several do.
    let mut owner: HashMap<(u32, u32), Option<usize>> = HashMap::new();
    for (index, t) in triangles.iter().enumerate() {
        for edge in around(t) {
            owner
                .entry(edge)
                .and_modify(|o| *o = None)
                .or_insert(Some(index));
        }
    }
    let mut taken = vec![false; triangles.len()];
    let mut out = Vec::new();
    for start in 0..triangles.len() {
        if taken[start] {
            continue;
        }
        taken[start] = true;
        let Some(n) = normal(points, &triangles[start]) else {
            continue;
        };
        let offset = n.dot(points[triangles[start][0] as usize]);
        let mut group = vec![start];
        let mut next = 0;
        while next < group.len() {
            for (a, b) in around(&triangles[group[next]]) {
                let Some(&Some(other)) = owner.get(&(b, a)) else {
                    continue;
                };
                let t = &triangles[other];
                if !taken[other]
                    && normal(points, t).is_some_and(|m| m.dot(n) > 0.999)
                    && t.iter()
                        .all(|&i| (n.dot(points[i as usize]) - offset).abs() <= close)
                {
                    taken[other] = true;
                    group.push(other);
                }
            }
            next += 1;
        }
        match convex_outline(points, triangles, &group, n) {
            Some(face) => out.push(face),
            None => out.extend(group.iter().map(|&t| triangles[t].to_vec())),
        }
    }
    out
}

/// The outline of a group of triangles in one plane, when it is one convex
/// loop.
fn convex_outline(
    points: &[V3],
    triangles: &[[u32; 3]],
    group: &[usize],
    n: V3,
) -> Option<Vec<u32>> {
    let edges: std::collections::HashSet<(u32, u32)> =
        group.iter().flat_map(|&t| around(&triangles[t])).collect();
    let mut next: HashMap<u32, u32> = HashMap::new();
    for &(a, b) in &edges {
        if !edges.contains(&(b, a)) && next.insert(a, b).is_some() {
            return None;
        }
    }
    let start = *next.keys().min()?;
    let mut face = vec![start];
    let mut at = *next.get(&start)?;
    while at != start {
        if face.len() >= next.len() {
            return None;
        }
        face.push(at);
        at = *next.get(&at)?;
    }
    if face.len() != next.len() {
        return None;
    }
    // Every turn goes the same way, and they add up to one full turn.
    let mut turned = 0.0f32;
    for i in 0..face.len() {
        let [a, b, c] = [0, 1, 2].map(|k| points[face[(i + k) % face.len()] as usize]);
        let (before, after) = ((b - a).normalized()?, (c - b).normalized()?);
        let turn = n.dot(before.cross(after)).atan2(before.dot(after));
        if turn < -1e-4 {
            return None;
        }
        turned += turn;
    }
    ((turned - std::f32::consts::TAU).abs() < 0.01).then_some(face)
}

/// One flat face in the world. `normal · p = offset` on it, and the normal
/// points outwards.
#[derive(Debug, Clone)]
struct Face {
    normal: V3,
    offset: f32,
    points: Range<u32>,
}

/// One edge of a solid in the world, between two of [`Walls::faces`]. The
/// first face runs from `a` to `b`.
#[derive(Debug, Clone)]
struct Edge {
    a: V3,
    b: V3,
    first: u32,
    second: u32,
}

/// One placed shape.
#[derive(Debug, Clone)]
struct Wall {
    solid: bool,
    faces: Range<u32>,
    edges: Range<u32>,
    min: V3,
    max: V3,
    centre: V3,
    radius: f32,
    room: u32,
}

/// A room that holds shapes, and whether they count at the moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallRoom {
    /// The room's name in lower case.
    pub name: String,
    pub used: bool,
}

/// Every occluder shape of an area, placed in the world.
#[derive(Debug, Clone, Default)]
pub struct Walls {
    points: Vec<V3>,
    faces: Vec<Face>,
    edges: Vec<Edge>,
    walls: Vec<Wall>,
    pub rooms: Vec<WallRoom>,
}

impl Walls {
    /// The shapes of an area's placed models. `occluder` names the occluder
    /// mesh of a placed model by its place in the model, or answers `None`
    /// for a model that has none or that must not count.
    pub fn of_area(placed: &[Placed], occluder: impl Fn(&Placed) -> Option<usize>) -> Walls {
        let mut shapes: HashMap<*const gr2::Model, Option<Shape>> = HashMap::new();
        let mut out = Walls::default();
        for p in placed {
            let Some(mesh) = occluder(p) else {
                continue;
            };
            let shape = shapes
                .entry(Arc::as_ptr(&p.model))
                .or_insert_with(|| p.model.meshes.get(mesh).and_then(Shape::of_mesh));
            if let Some(shape) = shape {
                out.place(
                    shape,
                    p.position,
                    placement_turn(p.rotation),
                    p.scale,
                    &p.room,
                );
            }
        }
        out
    }

    /// Adds one shape. It is scaled, turned and then moved, as a drawn prop
    /// is. A shape that its scale flattens to nothing is left out.
    pub fn place(
        &mut self,
        shape: &Shape,
        position: [f32; 3],
        turn: Quat,
        scale: [f32; 3],
        room: &str,
    ) {
        let position = V3::from_array(position);
        let points: Vec<V3> = shape
            .points
            .iter()
            .map(|p| {
                position + turn.rotate(V3::new(p.x * scale[0], p.y * scale[1], p.z * scale[2]))
            })
            .collect();
        // A mirrored placement turns every face inside out.
        let mirrored = scale.iter().product::<f32>() < 0.0;
        let mut faces = Vec::with_capacity(shape.faces.len());
        let mut corners = Vec::new();
        for face in &shape.faces {
            let mut face = face.clone();
            if mirrored {
                face.reverse();
            }
            let Some(n) = normal(&points, &face) else {
                if shape.is_solid() {
                    return;
                }
                continue;
            };
            let first = (self.points.len() + corners.len()) as u32;
            corners.extend(face.iter().map(|&i| points[i as usize]));
            faces.push(Face {
                normal: n,
                offset: n.dot(points[face[0] as usize]),
                points: first..first + face.len() as u32,
            });
        }
        if faces.is_empty() {
            return;
        }
        let (mut min, mut max) = (points[0], points[0]);
        for p in &points {
            min = V3::new(min.x.min(p.x), min.y.min(p.y), min.z.min(p.z));
            max = V3::new(max.x.max(p.x), max.y.max(p.y), max.z.max(p.z));
        }
        let centre = (min + max) * 0.5;
        let radius = points
            .iter()
            .map(|p| (*p - centre).length())
            .fold(0.0, f32::max);
        if !radius.is_finite() {
            return;
        }
        let room = room.to_ascii_lowercase();
        let room = match self.rooms.iter().position(|r| r.name == room) {
            Some(at) => at,
            None => {
                self.rooms.push(WallRoom {
                    name: room,
                    used: true,
                });
                self.rooms.len() - 1
            }
        };
        let (face_base, edge_base) = (self.faces.len() as u32, self.edges.len() as u32);
        self.edges
            .extend(shape.edges.iter().map(|&[a, b, first, second]| {
                let (a, b) = if mirrored { (b, a) } else { (a, b) };
                Edge {
                    a: points[a as usize],
                    b: points[b as usize],
                    first: face_base + first,
                    second: face_base + second,
                }
            }));
        self.points.extend(corners);
        self.faces.extend(faces);
        self.walls.push(Wall {
            solid: shape.is_solid(),
            faces: face_base..self.faces.len() as u32,
            edges: edge_base..self.edges.len() as u32,
            min,
            max,
            centre,
            radius,
            room: room as u32,
        });
    }

    /// How many shapes are placed.
    pub fn len(&self) -> usize {
        self.walls.len()
    }

    pub fn is_empty(&self) -> bool {
        self.walls.is_empty()
    }

    /// The distance along a ray to the first shape it enters, for checking
    /// the grid's answers. `None` when it meets none. Shapes the eye is
    /// inside do not count.
    pub fn ray(&self, from: V3, along: V3) -> Option<f32> {
        let mut nearest: Option<f32> = None;
        for face in &self.faces {
            let height = face.normal.dot(from) - face.offset;
            let slope = face.normal.dot(along);
            if height <= 0.0 || slope >= 0.0 {
                continue;
            }
            let t = height / -slope;
            if nearest.is_some_and(|n| n <= t) {
                continue;
            }
            let at = from + along * t;
            let ring = &self.points[face.points.start as usize..face.points.end as usize];
            let inside = (0..ring.len()).all(|i| {
                let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                let side = b - a;
                face.normal.dot(side.cross(at - a)) >= -1e-3 * side.length()
            });
            if inside {
                nearest = Some(t);
            }
        }
        nearest
    }
}

/// A number that changes evenly over the grid: its value at the top left
/// corner, and what each column and each row adds.
#[derive(Debug, Clone, Copy)]
struct Slope {
    at: f32,
    column: f32,
    row: f32,
}

/// The eye, and the directions through the grid's corners.
#[derive(Debug, Clone, Copy)]
struct Eye {
    at: V3,
    right: V3,
    up: V3,
    forward: V3,
    tan_x: f32,
    tan_y: f32,
    /// The direction through the grid's top left corner. It is one metre
    /// long along `forward`.
    corner: V3,
    column: V3,
    row: V3,
}

impl Default for Eye {
    fn default() -> Eye {
        Eye {
            at: V3::ZERO,
            right: V3::X,
            up: V3::Y,
            forward: -V3::Z,
            tan_x: 1.0,
            tan_y: 1.0,
            corner: -V3::Z,
            column: V3::ZERO,
            row: V3::ZERO,
        }
    }
}

impl Eye {
    fn new(view: &View, rows: usize) -> Eye {
        let [right, up, forward] = [view.right, view.up, view.forward].map(V3::from_array);
        let tan_y = (view.fov_y.to_radians() * 0.5).tan();
        let tan_x = tan_y * view.aspect;
        Eye {
            at: V3::from_array(view.eye),
            right,
            up,
            forward,
            tan_x,
            tan_y,
            corner: forward - right * tan_x + up * tan_y,
            column: right * (2.0 * tan_x / COLUMNS as f32),
            row: up * (-2.0 * tan_y / rows as f32),
        }
    }

    /// `m · direction` over the grid.
    fn slope(&self, m: V3) -> Slope {
        Slope {
            at: m.dot(self.corner),
            column: m.dot(self.column),
            row: m.dot(self.row),
        }
    }
}

/// The grid over one frame. It keeps its memory between frames.
#[derive(Debug, Clone, Default)]
pub struct WallGrid {
    rows: usize,
    /// For each cell, one over the depth in metres of what covers it. Zero
    /// for an open cell.
    cells: Vec<f32>,
    eye: Eye,
    filled: usize,
    order: Vec<(f32, u32)>,
    front: Vec<bool>,
    outline: Vec<Slope>,
    depths: Vec<Slope>,
    line: Vec<f32>,
}

impl WallGrid {
    pub fn new() -> WallGrid {
        WallGrid::default()
    }

    /// How many shapes the last [`fill`](Self::fill) took in.
    pub fn filled(&self) -> usize {
        self.filled
    }

    /// Fills the grid for one frame. The answer is whether anything covers a
    /// cell. When it is false, nothing is hidden.
    pub fn fill(&mut self, walls: &Walls, view: &View) -> bool {
        self.filled = 0;
        self.order.clear();
        // Without rows, `hides` answers no.
        self.rows = 0;
        if walls.is_empty()
            || !(1.0..170.0).contains(&view.fov_y)
            || !(0.1..20.0).contains(&view.aspect)
        {
            return false;
        }
        let rows = ((COLUMNS as f32 / view.aspect).round() as usize).clamp(16, 320);
        let eye = Eye::new(view, rows);
        self.eye = eye;
        let edge_x = (1.0 + eye.tan_x * eye.tan_x).sqrt();
        let edge_y = (1.0 + eye.tan_y * eye.tan_y).sqrt();
        for (index, wall) in walls.walls.iter().enumerate() {
            if !walls.rooms[wall.room as usize].used {
                continue;
            }
            let to = wall.centre - eye.at;
            let depth = to.dot(eye.forward);
            let size = wall.radius / to.length().max(1e-3);
            if size < MIN_SIZE
                || depth < -wall.radius
                || to.dot(eye.right).abs() - depth * eye.tan_x > wall.radius * edge_x
                || to.dot(eye.up).abs() - depth * eye.tan_y > wall.radius * edge_y
            {
                continue;
            }
            self.order.push((size, index as u32));
        }
        if self.order.is_empty() {
            return false;
        }
        if self.order.len() > MAX_WALLS {
            self.order
                .select_nth_unstable_by(MAX_WALLS - 1, |a, b| b.0.total_cmp(&a.0));
            self.order.truncate(MAX_WALLS);
        }
        self.rows = rows;
        self.cells.clear();
        self.cells.resize(COLUMNS * rows, 0.0);
        self.line.resize(COLUMNS, 0.0);
        let mut loose = 0;
        let mut covered = false;
        for at in 0..self.order.len() {
            let wall = &walls.walls[self.order[at].1 as usize];
            let any = if wall.solid {
                self.fill_solid(walls, wall)
            } else {
                loose += wall.faces.len();
                loose <= MAX_LOOSE_FACES && self.fill_faces(walls, wall)
            };
            self.filled += usize::from(any);
            covered |= any;
        }
        covered
    }

    /// Adds the plane through the eye and an edge to the outline. The shape
    /// is on the positive side when its face runs from `a` to `b`.
    fn outline_edge(&mut self, a: V3, b: V3) {
        let m = (b - self.eye.at).cross(a - self.eye.at);
        // An edge that points straight at the eye bounds nothing.
        if let Some(m) = m.normalized() {
            self.outline.push(self.eye.slope(m));
        }
    }

    /// Fills a closed convex shape. Seen from outside, it covers exactly the
    /// directions inside the planes through the eye and the edges between a
    /// face turned to the eye and one turned away. That holds in front of
    /// the eye and beside it, so nothing has to be cut at a near plane.
    fn fill_solid(&mut self, walls: &Walls, wall: &Wall) -> bool {
        self.front.clear();
        self.outline.clear();
        self.depths.clear();
        let mut away = f32::NEG_INFINITY;
        for face in &walls.faces[wall.faces.start as usize..wall.faces.end as usize] {
            let height = face.normal.dot(self.eye.at) - face.offset;
            away = away.max(height);
            let front = height > 1e-5;
            self.front.push(front);
            if front {
                // One over the depth at which a direction meets the face.
                self.depths
                    .push(self.eye.slope(face.normal * (-1.0 / height)));
            }
        }
        if away < TOUCH {
            return false;
        }
        for edge in &walls.edges[wall.edges.start as usize..wall.edges.end as usize] {
            let first = self.front[(edge.first - wall.faces.start) as usize];
            let second = self.front[(edge.second - wall.faces.start) as usize];
            if first && !second {
                self.outline_edge(edge.a, edge.b);
            } else if second && !first {
                self.outline_edge(edge.b, edge.a);
            }
        }
        self.fill_outline()
    }

    /// Fills the faces of any other shape that are turned to the eye, one by
    /// one. The shape hides nothing while the eye is inside its box.
    fn fill_faces(&mut self, walls: &Walls, wall: &Wall) -> bool {
        let eye = self.eye.at;
        let within = |at: f32, min: f32, max: f32| at > min - TOUCH && at < max + TOUCH;
        if within(eye.x, wall.min.x, wall.max.x)
            && within(eye.y, wall.min.y, wall.max.y)
            && within(eye.z, wall.min.z, wall.max.z)
        {
            return false;
        }
        let mut any = false;
        for face in &walls.faces[wall.faces.start as usize..wall.faces.end as usize] {
            let height = face.normal.dot(eye) - face.offset;
            if height < TOUCH {
                continue;
            }
            self.outline.clear();
            self.depths.clear();
            self.depths
                .push(self.eye.slope(face.normal * (-1.0 / height)));
            let ring = &walls.points[face.points.start as usize..face.points.end as usize];
            for (i, &a) in ring.iter().enumerate() {
                self.outline_edge(a, ring[(i + 1) % ring.len()]);
            }
            any |= self.fill_outline();
        }
        any
    }

    /// Fills every cell that lies whole inside the outline with the farthest
    /// depth the shape has in it.
    fn fill_outline(&mut self) -> bool {
        // Fewer than three planes cannot bound a shape seen from outside.
        if self.outline.len() < 3 {
            return false;
        }
        let mut any = false;
        let mut above = self.span(0);
        for row in 0..self.rows {
            let below = self.span(row + 1);
            let from = above.0.max(below.0) + EDGE;
            let to = above.1.min(below.1) - EDGE;
            above = below;
            if from >= to {
                continue;
            }
            let (from, to) = (from.ceil() as usize, (to.floor() as usize).min(COLUMNS));
            if from >= to {
                continue;
            }
            // The outline is convex, so a cell with four corners inside is
            // inside whole. One over the depth changes evenly over a face,
            // so its least value in a cell is at a corner.
            let line = &mut self.line[from..to];
            line.fill(f32::INFINITY);
            for slope in &self.depths {
                let start =
                    slope.at + slope.row * row as f32 + slope.row.min(0.0) + slope.column.min(0.0);
                for (i, least) in line.iter_mut().enumerate() {
                    let here = start + slope.column * (from + i) as f32;
                    *least = if here < *least { here } else { *least };
                }
            }
            let cells = &mut self.cells[row * COLUMNS + from..row * COLUMNS + to];
            for (cell, &here) in cells.iter_mut().zip(&*line) {
                *cell = if here > *cell { here } else { *cell };
            }
            any = true;
        }
        any
    }

    /// Between which columns a line of corners is inside the outline.
    fn span(&self, row: usize) -> (f32, f32) {
        let (mut from, mut to) = (0.0f32, COLUMNS as f32);
        for side in &self.outline {
            let start = side.at + side.row * row as f32;
            if side.column.abs() < 1e-8 {
                if start < 1e-6 {
                    return (1.0, 0.0);
                }
            } else {
                let cross = -start / side.column;
                if side.column > 0.0 {
                    from = from.max(cross);
                } else {
                    to = to.min(cross);
                }
            }
        }
        (from, to)
    }

    /// Whether a box is wholly behind what fills the grid. `half` holds the
    /// box's three half sides as directions in the world. A box outside the
    /// frame is not hidden here.
    pub fn hides(&self, centre: V3, half: [V3; 3]) -> bool {
        let eye = &self.eye;
        let to = centre - eye.at;
        let depth = to.dot(eye.forward);
        let sides = half.map(|h| V3::new(h.dot(eye.right), h.dot(eye.up), h.dot(eye.forward)));
        let near = depth - sides.iter().map(|s| s.z.abs()).sum::<f32>() - SLACK;
        if self.rows == 0 || near.is_nan() || near <= NEAR {
            return false;
        }
        let least = 1.0 / near;
        let (scale_x, scale_y) = (
            0.5 * COLUMNS as f32 / eye.tan_x,
            0.5 * self.rows as f32 / eye.tan_y,
        );
        let (mid_x, mid_y) = (0.5 * COLUMNS as f32, 0.5 * self.rows as f32);
        let (x, y) = (to.dot(eye.right), to.dot(eye.up));
        // Most objects that can be seen are told apart by their middle.
        let (column, row) = (mid_x + scale_x * x / depth, mid_y - scale_y * y / depth);
        if column >= 0.0
            && row >= 0.0
            && (column as usize) < COLUMNS
            && (row as usize) < self.rows
            && self.cells[row as usize * COLUMNS + column as usize] <= least
        {
            return false;
        }
        let (mut low, mut high) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for corner in 0..8 {
            let mut at = V3::new(x, y, depth);
            for (axis, side) in sides.iter().enumerate() {
                at = if (corner >> axis) & 1 == 0 {
                    at - *side
                } else {
                    at + *side
                };
            }
            let on = [mid_x + scale_x * at.x / at.z, mid_y - scale_y * at.y / at.z];
            for axis in 0..2 {
                low[axis] = low[axis].min(on[axis]);
                high[axis] = high[axis].max(on[axis]);
            }
        }
        // How far the slack can move a point on screen, across the view and
        // towards the eye. A tenth of a cell covers the renderer's sub-pixel
        // jitter.
        let grow = [
            scale_x * SLACK * least * (1.0 + eye.tan_x) + 0.1,
            scale_y * SLACK * least * (1.0 + eye.tan_y) + 0.1,
        ];
        let size = [COLUMNS as f32, self.rows as f32];
        let from = [0, 1].map(|k| (low[k] - grow[k]).floor().max(0.0));
        let to = [0, 1].map(|k| (high[k] + grow[k]).ceil().min(size[k]));
        if !(from[0] < to[0] && from[1] < to[1]) {
            return false;
        }
        (from[1] as usize..to[1] as usize).all(|row| {
            self.cells[row * COLUMNS + from[0] as usize..row * COLUMNS + to[0] as usize]
                .iter()
                .all(|&cell| cell > least)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box with its corners stored once for each face, as the game's are.
    fn slab(min: [f32; 3], max: [f32; 3]) -> Shape {
        let corner = |i: usize| {
            [0, 1, 2].map(|axis: usize| {
                if (i >> axis) & 1 == 0 {
                    min[axis]
                } else {
                    max[axis]
                }
            })
        };
        let quads = [
            [0, 4, 6, 2],
            [1, 3, 7, 5],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 2, 3, 1],
            [4, 5, 7, 6],
        ];
        let (mut points, mut indices) = (Vec::new(), Vec::new());
        for quad in quads {
            let first = points.len() as u16;
            points.extend(quad.map(corner));
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
        Shape::new(&points, &indices).expect("a slab")
    }

    fn place(walls: &mut Walls, shape: &Shape, at: [f32; 3]) {
        walls.place(shape, at, Quat::IDENTITY, [1.0; 3], "room");
    }

    /// The game's wall: 1.2 m thick, 100 m wide and high, across the view.
    fn wall_ahead(distance: f32) -> Walls {
        let mut walls = Walls::default();
        let shape = slab([-50.0, -50.0, -0.6], [50.0, 50.0, 0.6]);
        place(&mut walls, &shape, [0.0, 0.0, -distance]);
        walls
    }

    fn view(eye: [f32; 3]) -> View {
        View {
            eye,
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            forward: [0.0, 0.0, -1.0],
            fov_y: 60.0,
            aspect: 16.0 / 9.0,
        }
    }

    fn cube(half: f32) -> [V3; 3] {
        [V3::X * half, V3::Y * half, V3::Z * half]
    }

    fn grid(walls: &Walls, view: &View) -> WallGrid {
        let mut grid = WallGrid::new();
        grid.fill(walls, view);
        grid
    }

    #[test]
    fn a_box_is_one_solid_of_six_faces() {
        let shape = slab([-0.6, 0.0, -50.0], [0.6, 100.0, 50.0]);
        assert!(shape.is_solid());
        assert_eq!(shape.faces(), 6);
        assert_eq!(shape.edges.len(), 12);
    }

    #[test]
    fn an_inside_out_box_is_turned_the_right_way() {
        let points = slab([-1.0; 3], [1.0; 3]).points;
        let points: Vec<[f32; 3]> = points.iter().map(|p| [-p.x, p.y, p.z]).collect();
        let solid = slab([-1.0; 3], [1.0; 3]);
        let mut indices = Vec::new();
        for face in &solid.faces {
            for i in 1..face.len() - 1 {
                indices.extend([face[0], face[i], face[i + 1]].map(|i| i as u16));
            }
        }
        let shape = Shape::new(&points, &indices).expect("a box");
        assert!(shape.is_solid());
        for face in &shape.faces {
            let n = normal(&shape.points, face).unwrap();
            assert!(n.dot(shape.points[face[0] as usize]) > 0.0);
        }
    }

    #[test]
    fn an_object_behind_a_wall_is_hidden_and_one_before_it_is_not() {
        let grid = grid(&wall_ahead(20.0), &view([0.0; 3]));
        assert!(grid.hides(V3::new(0.0, 0.0, -40.0), cube(2.0)));
        assert!(!grid.hides(V3::new(0.0, 0.0, -10.0), cube(2.0)));
        assert!(
            !grid.hides(V3::new(0.0, 0.0, -20.0), cube(2.0)),
            "one that sticks out of the wall towards the eye"
        );
        assert!(
            !grid.hides(V3::new(0.0, 0.0, 40.0), cube(2.0)),
            "behind the eye"
        );
    }

    #[test]
    fn a_wall_hides_from_both_sides() {
        let walls = wall_ahead(20.0);
        let mut from_behind = view([0.0, 0.0, -40.0]);
        from_behind.right = [-1.0, 0.0, 0.0];
        from_behind.forward = [0.0, 0.0, 1.0];
        assert!(grid(&walls, &from_behind).hides(V3::ZERO, cube(2.0)));
    }

    #[test]
    fn an_object_partly_beside_a_wall_is_kept() {
        let mut walls = Walls::default();
        place(
            &mut walls,
            &slab([-10.0, -10.0, -0.5], [0.0, 10.0, 0.5]),
            [0.0, 0.0, -10.0],
        );
        let grid = grid(&walls, &view([0.0; 3]));
        assert!(grid.hides(V3::new(-10.0, 0.0, -20.0), cube(2.0)));
        for x in [-1.9, -1.0, 0.0, 1.0, 5.0] {
            assert!(!grid.hides(V3::new(x, 0.0, -20.0), cube(2.0)), "at {x}");
        }
    }

    #[test]
    fn a_gap_between_two_walls_stays_open() {
        let mut walls = Walls::default();
        place(
            &mut walls,
            &slab([-40.0, -30.0, -0.5], [-0.75, 30.0, 0.5]),
            [0.0, 0.0, -10.0],
        );
        place(
            &mut walls,
            &slab([0.75, -30.0, -0.5], [40.0, 30.0, 0.5]),
            [0.0, 0.0, -10.0],
        );
        let grid = grid(&walls, &view([0.0; 3]));
        assert!(
            !grid.hides(V3::new(0.0, 0.0, -20.0), cube(0.3)),
            "in the doorway"
        );
        assert!(
            !grid.hides(V3::new(0.0, 0.0, -30.0), cube(8.0)),
            "wider than the doorway"
        );
        assert!(grid.hides(V3::new(-10.0, 0.0, -20.0), cube(1.0)));
        assert!(grid.hides(V3::new(10.0, 0.0, -20.0), cube(1.0)));
    }

    #[test]
    fn two_walls_that_overlap_hide_together() {
        let mut walls = Walls::default();
        place(
            &mut walls,
            &slab([-40.0, -30.0, -0.5], [1.0, 30.0, 0.5]),
            [0.0, 0.0, -10.0],
        );
        place(
            &mut walls,
            &slab([-1.0, -30.0, -0.5], [40.0, 30.0, 0.5]),
            [0.0, 0.0, -14.0],
        );
        let grid = grid(&walls, &view([0.0; 3]));
        assert!(grid.hides(V3::new(0.0, 0.0, -40.0), cube(6.0)));
    }

    #[test]
    fn a_wall_the_eye_is_in_or_touches_hides_nothing() {
        for distance in [0.0, 0.5, 0.7, 0.85] {
            let mut grid = WallGrid::new();
            assert!(
                !grid.fill(&wall_ahead(distance), &view([0.0; 3])),
                "{distance}"
            );
        }
        assert!(WallGrid::new().fill(&wall_ahead(1.0), &view([0.0; 3])));
    }

    #[test]
    fn a_wall_that_runs_past_the_eye_hides_on_its_own_side_only() {
        // It starts 60 m behind the eye and ends 60 m ahead, 1 m to the left.
        let mut walls = Walls::default();
        place(
            &mut walls,
            &slab([-2.0, -60.0, -60.0], [-1.0, 60.0, 60.0]),
            [0.0; 3],
        );
        let grid = grid(&walls, &view([0.0; 3]));
        assert!(grid.hides(V3::new(-20.0, 0.0, -30.0), cube(2.0)));
        assert!(!grid.hides(V3::new(5.0, 0.0, -30.0), cube(2.0)));
        assert!(!grid.hides(V3::new(0.0, 0.0, -30.0), cube(0.5)));
        assert!(
            !grid.hides(V3::new(-1.5, 0.0, -100.0), cube(1.0)),
            "past the far end, seen along the wall"
        );
    }

    #[test]
    fn a_room_that_does_not_count_hides_nothing() {
        let mut walls = wall_ahead(20.0);
        walls.rooms[0].used = false;
        assert!(!WallGrid::new().fill(&walls, &view([0.0; 3])));
    }

    #[test]
    fn an_open_sheet_hides_from_its_front_only() {
        let points = [
            [-50.0, -50.0, 0.0],
            [50.0, -50.0, 0.0],
            [50.0, 50.0, 0.0],
            [-50.0, 50.0, 0.0],
        ];
        let sheet = Shape::new(&points, &[0, 1, 2, 0, 2, 3]).unwrap();
        assert!(!sheet.is_solid());
        assert_eq!(sheet.faces(), 1, "its two triangles are one face");
        let mut walls = Walls::default();
        place(&mut walls, &sheet, [0.0, 0.0, -20.0]);
        let front = grid(&walls, &view([0.0; 3]));
        assert!(front.hides(V3::new(0.0, 0.0, -40.0), cube(2.0)));
        let mut mirrored = Walls::default();
        mirrored.place(
            &sheet,
            [0.0, 0.0, -20.0],
            Quat::IDENTITY,
            [1.0, 1.0, -1.0],
            "room",
        );
        assert!(!WallGrid::new().fill(&mirrored, &view([0.0; 3])));
    }

    #[test]
    fn a_hollow_corner_is_not_filled_in() {
        // An L seen from above, whose missing quarter must stay open.
        let outline = [
            [0.0, 0.0],
            [20.0, 0.0],
            [20.0, 10.0],
            [10.0, 10.0],
            [10.0, 20.0],
            [0.0, 20.0],
        ];
        let mut points: Vec<[f32; 3]> = outline.map(|[x, y]| [x, y, 0.0]).to_vec();
        points.extend(outline.map(|[x, y]| [x, y, -1.0]));
        let mut indices: Vec<u16> = Vec::new();
        for t in [[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5]] {
            indices.extend(t);
            indices.extend([t[0] + 6, t[2] + 6, t[1] + 6]);
        }
        for i in 0..6u16 {
            let j = (i + 1) % 6;
            indices.extend([i, i + 6, j + 6, i, j + 6, j]);
        }
        let shape = Shape::new(&points, &indices).unwrap();
        assert!(!shape.is_solid());
        let mut walls = Walls::default();
        place(&mut walls, &shape, [-10.0, -10.0, -20.0]);
        let grid = grid(&walls, &view([0.0; 3]));
        assert!(grid.hides(V3::new(9.0, -10.5, -30.0), cube(0.5)));
        assert!(!grid.hides(V3::new(7.5, 7.5, -30.0), cube(0.5)));
    }

    /// A small repeatable run of numbers from 0 to 1.
    fn numbers(seed: &mut u32) -> f32 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*seed >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Every point of every hidden box is behind a shape, by a ray.
    fn check_hidden(walls: &Walls, view: &View, steps: &[f32], centre: V3, half: [V3; 3]) {
        let eye = V3::from_array(view.eye);
        let tan_y = (view.fov_y.to_radians() * 0.5).tan();
        for &x in steps {
            for &y in steps {
                for &z in steps {
                    let to = centre + half[0] * x + half[1] * y + half[2] * z - eye;
                    let depth = to.dot(V3::from_array(view.forward));
                    let in_frame = to.dot(V3::from_array(view.right)).abs()
                        <= depth * tan_y * view.aspect
                        && to.dot(V3::from_array(view.up)).abs() <= depth * tan_y;
                    if in_frame {
                        let hit = walls.ray(eye, to);
                        assert!(
                            hit.is_some_and(|t| t <= 1.0),
                            "{centre:?} is hidden, but {to:?} from the eye is open ({hit:?})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn whatever_is_hidden_is_truly_behind_a_shape() {
        let mut seed = 7;
        let shape = slab([-0.6, 0.0, -50.0], [0.6, 100.0, 50.0]);
        let mut hidden = 0;
        for _ in 0..60 {
            let mut walls = Walls::default();
            for _ in 0..12 {
                let at = [0, 1, 2].map(|_| numbers(&mut seed) * 200.0 - 100.0);
                let turn = placement_turn([0, 1, 2].map(|_| numbers(&mut seed) * 360.0));
                let mut scale = [0, 1, 2].map(|_| 0.2 + numbers(&mut seed));
                if numbers(&mut seed) < 0.3 {
                    scale[0] = -scale[0];
                }
                walls.place(&shape, at, turn, scale, "room");
            }
            let view = view([0.0; 3]);
            let grid = grid(&walls, &view);
            for _ in 0..200 {
                let centre = V3::new(
                    numbers(&mut seed) * 200.0 - 100.0,
                    numbers(&mut seed) * 120.0 - 60.0,
                    -numbers(&mut seed) * 250.0,
                );
                let half = cube(0.2 + numbers(&mut seed) * 6.0);
                if grid.filled() > 0 && grid.hides(centre, half) {
                    hidden += 1;
                    check_hidden(&walls, &view, &[-1.0, -0.5, 0.0, 0.5, 1.0], centre, half);
                }
            }
        }
        assert!(hidden > 100, "only {hidden} boxes were hidden");
    }

    #[test]
    fn a_shape_stands_where_the_prop_it_belongs_to_is_drawn() {
        let shape = slab([-0.6, 0.0, -50.0], [0.6, 100.0, 50.0]);
        let (at, rotation, scale) = ([10.0, -3.0, 25.0], [20.0, 65.0, -10.0], [2.0, 0.5, 1.5]);
        let turn = placement_turn(rotation);
        let mut walls = Walls::default();
        walls.place(&shape, at, turn, scale, "Room");
        assert_eq!(walls.rooms[0].name, "room");
        let local = crate::occlusion::Box3::new([-0.6, 0.0, -50.0], [0.6, 100.0, 50.0]);
        let drawn = crate::occlusion::Box3::placed(&local, at, turn, scale);
        let (min, max) = (walls.walls[0].min.to_array(), walls.walls[0].max.to_array());
        for axis in 0..3 {
            assert!((min[axis] - drawn.min[axis]).abs() < 1e-3);
            assert!((max[axis] - drawn.max[axis]).abs() < 1e-3);
        }
    }

    /// The 187 walls of Tython, and what they hide from its arrival area.
    #[test]
    #[ignore = "needs a SWTOR install"]
    fn tython_hides_only_what_is_behind_its_walls() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let (_, placed, _) =
            crate::areas::area_models(&install, "4611686019869492753").expect("Tython");
        let schemas = crate::models::lod_schemas(&install);
        let mut meshes: HashMap<*const gr2::Model, Option<usize>> = HashMap::new();
        for p in &placed {
            meshes.entry(Arc::as_ptr(&p.model)).or_insert_with(|| {
                let detail = crate::models::read_detail(&install, &p.path);
                crate::models::ModelLevels::new(&p.model, detail.as_ref(), &schemas).occluder()
            });
        }
        let occluder = |p: &Placed| meshes[&Arc::as_ptr(&p.model)];
        let slabs = placed
            .iter()
            .filter(|p| {
                p.path
                    .to_ascii_lowercase()
                    .ends_with("all_arch_occluder_wall.gr2")
            })
            .filter(|p| occluder(p).is_some())
            .count();
        assert_eq!(slabs, 187);
        let walls = Walls::of_area(&placed, occluder);
        eprintln!("{} shapes in {} rooms", walls.len(), walls.rooms.len());
        assert!(walls.len() >= slabs);

        let mut grid = WallGrid::new();
        let mut hidden_in_all = 0;
        for step in 0..8 {
            let (sin, cos) = (step as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
            let mut view = view([-94.0, -30.0, -1002.0]);
            view.right = [cos, 0.0, sin];
            view.forward = [sin, 0.0, -cos];
            let started = std::time::Instant::now();
            let any = grid.fill(&walls, &view);
            let filled = started.elapsed();
            let mut hidden = Vec::new();
            let started = std::time::Instant::now();
            for p in &placed {
                let b = &p.model.bounds;
                let (min, max) = (V3::from_array(b.min), V3::from_array(b.max));
                let turn = placement_turn(p.rotation);
                let scaled = |v: V3| {
                    turn.rotate(V3::new(
                        v.x * p.scale[0],
                        v.y * p.scale[1],
                        v.z * p.scale[2],
                    )) * GR2_TO_METRES
                };
                let half = (max - min) * 0.5;
                let sides = [
                    scaled(V3::X * half.x),
                    scaled(V3::Y * half.y),
                    scaled(V3::Z * half.z),
                ];
                let centre = V3::from_array(p.position) + scaled((min + max) * 0.5);
                if any && grid.hides(centre, sides) {
                    hidden.push((centre, sides));
                }
            }
            eprintln!(
                "heading {}: {} shapes filled in {filled:?}, {} of {} models hidden in {:?}",
                step * 45,
                grid.filled(),
                hidden.len(),
                placed.len(),
                started.elapsed()
            );
            hidden_in_all += hidden.len();
            for (centre, half) in hidden {
                check_hidden(&walls, &view, &[-1.0, 0.0, 1.0], centre, half);
            }
        }
        assert!(hidden_in_all > 0, "the walls hide nothing");
    }
}
