//! Environment regions: placed volumes that change the fog and bloom.
//!
//! A room can place a region with its own fog, sky fog and bloom values. When
//! the camera is inside one, the game moves every room's values towards the
//! region's by a share that grows with the distance from the region's edges.
//! Only one region is active at a time, and nothing eases over time.
//!
//! Lengths are in game units of ten metres. The callers pass metres.

use fmt_swtor::area::{Instance, Prop};
use fmt_swtor::enviro_region::{Edge, Volume, read_edges, read_volume};
use fmt_swtor::math::{Quat, V3};

use crate::lighting::{Lighting, f32_prop, prop, text_prop};
use crate::spawners::GR2_TO_METRES;

/// The asset every environment region instance places.
pub const REGION_ASSET: &str = "\\engine\\enviroregion.env";

const VOLUME: u32 = 0xfda2_965d;
const EDGES: u32 = 0xb6f3_c3db;
const HEIGHT: u32 = 0x5d8d_2375;
const EDGE_TRANSITION: u32 = 0xdeaa_96f8;
const HEIGHT_TRANSITION: u32 = 0xb5b7_22c2;
const DEPTH_TRANSITION: u32 = 0xeca7_cb9e;
const FOG_NEAR: u32 = 0xdad5_6eac;
const FOG_FAR: u32 = 0xdad5_6ead;
const FOG_SKY: u32 = 0x609b_f2bc;
const FOG_MIN: u32 = 0x5055_7ad4;
const FOG_MAX: u32 = 0x1638_7c42;
const FOG_START: u32 = 0x04a9_cc22;
const FOG_RAMP: u32 = 0xc9e5_95d6;
const FOG_COLOURS_START: u32 = 0xc8d6_10d7;
const FOG_COLOURS_END: u32 = 0xf185_f8d0;
const SKY_FOG_SHARE: u32 = 0x4449_1491;
const BLOOM: u32 = 0x8808_fb10;
const EMISSIVE_BLOOM: u32 = 0x3e32_c747;
const SKY_BLOOM: u32 = 0x86f5_623a;
const SKY_CUTOFF: u32 = 0x0f94_8846;
const SPECULAR_CUTOFF: u32 = 0xea61_50ad;
const SPECULAR_BLOOM: u32 = 0x907c_9713;

/// The fog and bloom values of a room scheme that a region can change.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneAir {
    pub two_colour: bool,
    pub near: [f32; 3],
    pub far: [f32; 3],
    pub sky: [f32; 3],
    pub sky_boost: f32,
    pub min: f32,
    pub max: f32,
    /// Distances in game units.
    pub start: f32,
    pub ramp: f32,
    pub colours_start: f32,
    pub colours_end: f32,
    pub bloom: f32,
    pub emissive_bloom: f32,
    pub specular_bloom: f32,
    pub bloom_cutoff: f32,
    pub sky_bloom_cutoff: f32,
    pub sky_bloom_intensity: f32,
}

impl SceneAir {
    pub fn of(lighting: &Lighting) -> Self {
        Self {
            two_colour: lighting.is_two_color_fog,
            near: lighting.fog_colour_near,
            far: lighting.fog_colour_far,
            sky: lighting.fog_colour_sky,
            sky_boost: lighting.fog_sky_boost,
            min: lighting.fog_min,
            max: lighting.fog_max,
            start: lighting.fog_start,
            ramp: lighting.fog_ramp,
            colours_start: lighting.fog_colors_start,
            colours_end: lighting.fog_colors_end,
            bloom: lighting.bloom_intensity,
            emissive_bloom: lighting.emissive_bloom,
            specular_bloom: lighting.specular_bloom,
            bloom_cutoff: lighting.bloom_cutoff,
            sky_bloom_cutoff: lighting.sky_bloom_cutoff,
            sky_bloom_intensity: lighting.sky_bloom_intensity,
        }
    }

    /// These values moved `share` of the way to `region`'s.
    ///
    /// A scheme with one fog colour is first written as the same fog in two
    /// colour form, so its look does not jump when the blend begins.
    pub fn toward(mut self, region: &SceneAir, share: f32) -> Self {
        if share <= 0.0 {
            return self;
        }
        let share = share.min(1.0);
        if !self.two_colour {
            self.far = self.near;
            self.sky = self.near;
            // The fog is multiplied by this towards the sky, so 1 changes nothing.
            self.sky_boost = 1.0;
            self.two_colour = true;
        }
        let one = |a: f32, b: f32| a + (b - a) * share;
        let three = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| one(a[i], b[i]));
        Self {
            two_colour: true,
            near: three(self.near, region.near),
            far: three(self.far, region.far),
            sky: three(self.sky, region.sky),
            sky_boost: one(self.sky_boost, region.sky_boost),
            min: one(self.min, region.min),
            max: one(self.max, region.max),
            start: one(self.start, region.start),
            ramp: one(self.ramp, region.ramp),
            colours_start: one(self.colours_start, region.colours_start),
            colours_end: one(self.colours_end, region.colours_end),
            bloom: one(self.bloom, region.bloom),
            emissive_bloom: one(self.emissive_bloom, region.emissive_bloom),
            specular_bloom: one(self.specular_bloom, region.specular_bloom),
            bloom_cutoff: one(self.bloom_cutoff, region.bloom_cutoff),
            sky_bloom_cutoff: one(self.sky_bloom_cutoff, region.sky_bloom_cutoff),
            sky_bloom_intensity: one(self.sky_bloom_intensity, region.sky_bloom_intensity),
        }
    }
}

/// One placed region.
#[derive(Debug, Clone)]
pub struct EnviroRegion {
    pub room: String,
    pub id: u64,
    pub air: SceneAir,
    /// How strongly the region's sky fog colour covers the sky.
    pub sky_fog_share: f32,
    pub height: f32,
    pub edge_transition: f32,
    pub height_transition: f32,
    pub depth_transition: f32,
    volume: Volume,
    edges: Vec<Edge>,
    at: V3,
    turn: Quat,
    scale: [f32; 3],
    local: Bounds,
    world: Bounds,
}

impl EnviroRegion {
    /// Reads a region, or `None` when its volume is empty.
    fn read(
        room: &str,
        instance: &Instance,
        objects: &std::collections::HashMap<u64, &Instance>,
    ) -> Result<Option<Self>, String> {
        let text = |id| match prop(instance, id) {
            Some(Prop::Str(text)) => text.as_str(),
            _ => "",
        };
        let volume = read_volume(text(VOLUME))?;
        if volume.vertices.is_empty() {
            return Ok(None);
        }
        let edges = read_edges(text(EDGES))?;
        let number = |id, otherwise| {
            f32_prop(instance, id)
                .filter(|value| value.is_finite())
                .unwrap_or(otherwise)
        };
        let min = number(FOG_MIN, 0.25);
        let start = number(FOG_COLOURS_START, 5.0).max(0.001);
        let near = colour4(instance, FOG_NEAR).unwrap_or([1.0; 4]);
        let far = colour4(instance, FOG_FAR).unwrap_or(near);
        let sky = colour4(instance, FOG_SKY).unwrap_or(far);
        let rgb = |c: [f32; 4]| [c[0], c[1], c[2]];
        let air = SceneAir {
            two_colour: true,
            near: rgb(near),
            far: rgb(far),
            sky: rgb(sky),
            sky_boost: sky[3],
            min,
            max: number(FOG_MAX, 1.0).max(min + 0.001),
            start: number(FOG_START, 2.0).max(0.001),
            ramp: number(FOG_RAMP, 40.0).max(0.002),
            colours_start: start,
            colours_end: number(FOG_COLOURS_END, 20.0),
            bloom: number(BLOOM, 1.0),
            emissive_bloom: number(EMISSIVE_BLOOM, 1.0),
            specular_bloom: number(SPECULAR_BLOOM, 1.0),
            bloom_cutoff: number(SPECULAR_CUTOFF, 1.0),
            sky_bloom_cutoff: number(SKY_CUTOFF, 1.0),
            sky_bloom_intensity: number(SKY_BLOOM, 1.0),
        };
        let (at, turn, scale) = crate::spawners::world_placement(objects, instance);
        let mut local = Bounds::EMPTY;
        for [x, y, z, height] in &volume.vertices {
            local.add([*x, *y, *z]);
            local.add([*x, *y + *height, *z]);
        }
        let mut world = Bounds::EMPTY;
        for corner in 0..8 {
            let pick = |axis: usize| {
                let end = if corner >> axis & 1 == 1 {
                    local.max
                } else {
                    local.min
                };
                end[axis] * scale[axis]
            };
            let turned = turn.rotate(V3::new(pick(0), pick(1), pick(2)));
            world.add((at + turned).to_array());
        }
        Ok(Some(Self {
            room: room.to_string(),
            id: instance.id,
            air,
            sky_fog_share: number(SKY_FOG_SHARE, 1.0).clamp(0.0, 1.0),
            height: number(HEIGHT, 0.0),
            edge_transition: number(EDGE_TRANSITION, 1.0),
            height_transition: number(HEIGHT_TRANSITION, 1.0),
            depth_transition: number(DEPTH_TRANSITION, 0.0),
            volume,
            edges,
            at,
            turn,
            scale,
            local,
            world,
        }))
    }

    /// A point given in area game units, in the region's own frame.
    fn to_local(&self, eye: [f32; 3]) -> [f32; 3] {
        let point = self
            .turn
            .inverse()
            .rotate(V3::from_array(eye) - self.at)
            .to_array();
        [0, 1, 2].map(|i| point[i] / self.scale[i])
    }

    fn holds_local(&self, p: [f32; 3]) -> bool {
        if !self.local.holds(p) {
            return false;
        }
        // The first floor triangle under the point decides, as in the game.
        self.volume
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| t.map(|i| self.volume.vertices[usize::from(i)]))
            .find(|[a, b, c]| over(p, xyz(*a), xyz(*b), xyz(*c)))
            .is_some_and(|[a, b, c]| over(p, top(a), top(c), top(b)))
    }

    /// Whether the region holds a point given in metres.
    pub fn holds(&self, eye_m: [f32; 3]) -> bool {
        self.holds_local(self.to_local(eye_m.map(|v| v / GR2_TO_METRES)))
    }

    /// How much of the region's values apply at a point given in metres, from
    /// 0 at the edge to 1 deep inside. The point must be inside the region.
    pub fn share(&self, eye_m: [f32; 3]) -> f32 {
        let p = self.to_local(eye_m.map(|v| v / GR2_TO_METRES));
        let mut rise = part(self.height - p[1], self.height_transition);
        if self.depth_transition > 0.0 {
            rise *= part(p[1], self.depth_transition);
        }
        let mut nearest: Option<f32> = None;
        for edge in &self.edges {
            let (x, z) = (p[0] - edge.origin[0], p[2] - edge.origin[2]);
            let along = x * edge.direction[0] + z * edge.direction[2];
            let inward = x * edge.normal[0] + z * edge.normal[2];
            if along > 0.0 && along < edge.length && inward >= 0.0 {
                nearest = Some(nearest.map_or(inward, |d| d.min(inward)));
            }
        }
        let out = 1.0 - part(rise * nearest.unwrap_or(0.0), self.edge_transition);
        1.0 - out * out
    }
}

/// `value / whole` held to 0..1. A `whole` of zero gives 1 for any value above
/// zero, because many regions leave their transition lengths at zero.
fn part(value: f32, whole: f32) -> f32 {
    if value <= 0.0 {
        0.0
    } else if whole <= 0.0 {
        1.0
    } else {
        (value / whole).min(1.0)
    }
}

fn xyz(v: [f32; 4]) -> [f32; 3] {
    [v[0], v[1], v[2]]
}

fn top(v: [f32; 4]) -> [f32; 3] {
    [v[0], v[1] + v[3], v[2]]
}

/// Whether `p` lies on the front side of the triangle and, looking straight
/// up or down, within its outline.
fn over(p: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> bool {
    let sub = |u: [f32; 3], v: [f32; 3]| V3::new(u[0] - v[0], u[1] - v[1], u[2] - v[2]);
    let normal = sub(b, a).cross(sub(c, b));
    if normal.y == 0.0 || normal.dot(sub(p, a)) < 0.0 {
        return false;
    }
    [(a, b), (b, c), (c, a)].into_iter().all(|(from, to)| {
        let side = sub(to, from);
        let q = sub(p, from);
        (side.z * q.x - side.x * q.z) * normal.y >= 0.0
    })
}

fn colour4(instance: &Instance, id: u32) -> Option<[f32; 4]> {
    match prop(instance, id) {
        Some(Prop::Vec4(colour)) => Some(*colour),
        Some(Prop::Vec3(c)) => Some([c[0], c[1], c[2], 1.0]),
        Some(Prop::Str(_)) => {
            // An older region stores its colours as text, for example
            // ".573,.58,.796,1".
            let text = text_prop(instance, id)?;
            let mut out = [1.0; 4];
            let mut count = 0;
            for (slot, value) in out.iter_mut().zip(text.trim_matches('\0').split(',')) {
                *slot = value.trim().parse().ok()?;
                count += 1;
            }
            (count >= 3).then_some(out)
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    min: [f32; 3],
    max: [f32; 3],
}

impl Bounds {
    const EMPTY: Bounds = Bounds {
        min: [f32::INFINITY; 3],
        max: [f32::NEG_INFINITY; 3],
    };

    fn add(&mut self, p: [f32; 3]) {
        for (axis, value) in p.into_iter().enumerate() {
            self.min[axis] = self.min[axis].min(value);
            self.max[axis] = self.max[axis].max(value);
        }
    }

    fn holds(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| self.min[i] <= p[i] && p[i] <= self.max[i])
    }

    /// Like [`Self::holds`], with the box's own faces left out.
    fn holds_inside(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| self.min[i] < p[i] && p[i] < self.max[i])
    }

    fn centre(&self) -> [f32; 3] {
        [0, 1, 2].map(|i| (self.min[i] + self.max[i]) * 0.5)
    }
}

/// The size the smallest tree cells do not go below, in game units.
const CELL: f32 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Child {
    None,
    /// The cell holds one region, which its parent lists.
    Region(usize),
    Cell(usize),
}

#[derive(Debug, Clone)]
struct Cell {
    centre: [f32; 3],
    /// Half the width of the loose box, which is twice as wide as the cell.
    reach: f32,
    children: [Child; 8],
    /// The regions listed here, oldest first.
    listed: Vec<usize>,
}

impl Cell {
    fn new(centre: [f32; 3], reach: f32) -> Self {
        Self {
            centre,
            reach,
            children: [Child::None; 8],
            listed: Vec::new(),
        }
    }

    fn fits(&self, b: &Bounds) -> bool {
        (0..3).all(|i| {
            self.centre[i] - self.reach <= b.min[i] && b.max[i] <= self.centre[i] + self.reach
        })
    }

    fn holds(&self, p: [f32; 3]) -> bool {
        (0..3).all(|i| (p[i] - self.centre[i]).abs() <= self.reach)
    }

    /// The child cell whose loose box holds `b`, when there is one.
    fn child_for(&self, b: &Bounds) -> Option<usize> {
        let centre = b.centre();
        let mut child = 0;
        for (axis, middle) in centre.into_iter().enumerate() {
            let high = middle >= self.centre[axis];
            let (below, above) = if high { (0.25, 0.75) } else { (0.75, 0.25) };
            if b.min[axis] < self.centre[axis] - self.reach * below
                || b.max[axis] > self.centre[axis] + self.reach * above
            {
                return None;
            }
            child |= usize::from(high) << axis;
        }
        Some(child)
    }
}

/// The game's search tree over the regions' boxes.
///
/// Its walk order decides which of two overlapping regions the game takes
/// when a point enters both at once, so the tree is built the same way.
#[derive(Debug, Clone, Default)]
struct Tree {
    cells: Vec<Cell>,
    root: usize,
}

impl Tree {
    fn insert(&mut self, region: usize, boxes: &[Bounds]) {
        let b = boxes[region];
        let centre = b.centre();
        if self.cells.is_empty() {
            let extent = (0..3).fold(0.0f32, |most, i| most.max(b.max[i] - b.min[i]));
            let mut size = if extent < 0.0625 {
                0.0625
            } else {
                CELL * extent.log2().floor().exp2()
            };
            // The first root sits on a grid of its own size and doubles until
            // the region fits.
            loop {
                let cell = Cell::new(centre.map(|v| (v / size + 0.5).floor() * size), size);
                if cell.fits(&b) || !size.is_finite() {
                    self.cells.push(cell);
                    break;
                }
                size *= 2.0;
            }
        }
        // The root doubles towards the region until it holds it. A sound box
        // needs far fewer steps than this limit.
        for _ in 0..64 {
            let root = &self.cells[self.root];
            let half = root.reach * 0.5;
            if root.fits(&b)
                && (0..3).all(|i| {
                    root.centre[i] - half <= centre[i] && centre[i] < root.centre[i] + half
                })
            {
                break;
            }
            let mut old_child = 0;
            let mut middle = root.centre;
            for axis in 0..3 {
                if root.centre[axis] <= centre[axis] {
                    middle[axis] += half;
                } else {
                    middle[axis] -= half;
                    old_child |= 1 << axis;
                }
            }
            let mut grown = Cell::new(middle, root.reach * 2.0);
            grown.children[old_child] = Child::Cell(self.root);
            self.root = self.cells.len();
            self.cells.push(grown);
        }
        self.place(region, self.root, boxes);
    }

    fn place(&mut self, region: usize, mut cell: usize, boxes: &[Bounds]) {
        while CELL <= self.cells[cell].reach {
            let Some(child) = self.cells[cell].child_for(&boxes[region]) else {
                break;
            };
            match self.cells[cell].children[child] {
                Child::None => {
                    self.cells[cell].children[child] = Child::Region(region);
                    break;
                }
                Child::Cell(next) => cell = next,
                Child::Region(other) => {
                    // A second region splits the cell. The first one moves
                    // down before the new one follows it.
                    let parent = &mut self.cells[cell];
                    parent.listed.retain(|listed| *listed != other);
                    let step = parent.reach * 0.25;
                    let mut centre = parent.centre;
                    for (axis, value) in centre.iter_mut().enumerate() {
                        *value += if child >> axis & 1 == 1 { step } else { -step };
                    }
                    let made = Cell::new(centre, parent.reach * 0.5);
                    let next = self.cells.len();
                    self.cells[cell].children[child] = Child::Cell(next);
                    self.cells.push(made);
                    self.place(other, next, boxes);
                    cell = next;
                }
            }
        }
        self.cells[cell].listed.push(region);
    }

    /// Lists in `found` the regions whose box holds `p`, in the order the
    /// game's walk meets them.
    fn walk(&self, p: [f32; 3], boxes: &[Bounds], stack: &mut Vec<usize>, found: &mut Vec<usize>) {
        stack.clear();
        found.clear();
        if self.cells.get(self.root).is_some_and(|root| root.holds(p)) {
            stack.push(self.root);
        }
        while let Some(cell) = stack.pop() {
            let cell = &self.cells[cell];
            found.extend(
                cell.listed
                    .iter()
                    .copied()
                    .filter(|region| boxes[*region].holds_inside(p)),
            );
            for child in cell.children {
                if let Child::Cell(next) = child
                    && self.cells[next].holds(p)
                {
                    stack.push(next);
                }
            }
        }
    }
}

/// Every usable region of an area, in room order.
#[derive(Debug, Clone, Default)]
pub struct EnviroRegions {
    pub regions: Vec<EnviroRegion>,
    boxes: Vec<Bounds>,
    tree: Tree,
}

/// Lists [`EnviroRegions::at`] reuses from call to call.
#[derive(Debug, Default)]
pub struct RegionSearch {
    stack: Vec<usize>,
    found: Vec<usize>,
}

impl EnviroRegions {
    pub fn read(parsed: &crate::areas::ParsedArea) -> Self {
        let assets = parsed.area.asset_map();
        let mut regions = Vec::new();
        for (room, instances) in &parsed.rooms {
            let Some(Ok(instances)) = instances else {
                continue;
            };
            let is_region = |instance: &&Instance| {
                assets
                    .get(&instance.asset)
                    .is_some_and(|asset| asset.eq_ignore_ascii_case(REGION_ASSET))
            };
            let mut placed = instances.iter().filter(is_region).peekable();
            if placed.peek().is_none() {
                continue;
            }
            let objects = instances.iter().map(|i| (i.id, i)).collect();
            for instance in placed {
                match EnviroRegion::read(room, instance, &objects) {
                    Ok(Some(region)) => regions.push(region),
                    Ok(None) => {}
                    Err(error) => eprintln!(
                        "environment region {:016x} in {room} was left out: {error}",
                        instance.id
                    ),
                }
            }
        }
        Self::new(regions)
    }

    fn new(regions: Vec<EnviroRegion>) -> Self {
        let boxes: Vec<Bounds> = regions.iter().map(|region| region.world).collect();
        let mut tree = Tree::default();
        for region in 0..regions.len() {
            tree.insert(region, &boxes);
        }
        Self {
            regions,
            boxes,
            tree,
        }
    }

    /// The region active at a point given in metres.
    ///
    /// `current` stays active while it holds the point. Otherwise the region
    /// the tree walk meets last is tried first. That is the game's own order
    /// for a point in one or two regions' boxes. With three or more boxes the
    /// game's order follows memory addresses, which differ from run to run,
    /// so this keeps the same fixed order there.
    pub fn at(
        &self,
        eye_m: [f32; 3],
        current: Option<usize>,
        search: &mut RegionSearch,
    ) -> Option<usize> {
        if let Some(region) = current
            && self.regions.get(region).is_some_and(|r| r.holds(eye_m))
        {
            return current;
        }
        let eye = eye_m.map(|v| v / GR2_TO_METRES);
        let RegionSearch { stack, found } = search;
        self.tree.walk(eye, &self.boxes, stack, found);
        found
            .iter()
            .rev()
            .copied()
            .find(|region| self.regions[*region].holds(eye_m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn air(value: f32) -> SceneAir {
        SceneAir {
            two_colour: true,
            near: [value; 3],
            far: [value; 3],
            sky: [value; 3],
            sky_boost: value,
            min: value,
            max: value,
            start: value,
            ramp: value,
            colours_start: value,
            colours_end: value,
            bloom: value,
            emissive_bloom: value,
            specular_bloom: value,
            bloom_cutoff: value,
            sky_bloom_cutoff: value,
            sky_bloom_intensity: value,
        }
    }

    /// A square region `side` units wide and 4 units high, whose low corner
    /// is at `at`.
    fn square(at: [f32; 3], side: f32) -> EnviroRegion {
        let volume = Volume {
            vertices: vec![
                [0.0, 0.0, 0.0, 4.0],
                [0.0, 0.0, side, 4.0],
                [side, 0.0, side, 4.0],
                [side, 0.0, 0.0, 4.0],
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
        };
        let edge = |origin, direction, normal| Edge {
            origin,
            direction,
            normal,
            length: side,
        };
        let edges = vec![
            edge([0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            edge([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            edge([side, 0.0, side], [-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
            edge([side, 0.0, side], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0]),
        ];
        let max = [side, 4.0, side];
        EnviroRegion {
            room: "room".into(),
            id: 0,
            air: air(1.0),
            sky_fog_share: 1.0,
            height: 4.0,
            edge_transition: 2.0,
            height_transition: 1.0,
            depth_transition: 0.0,
            volume,
            edges,
            at: V3::from_array(at),
            turn: Quat::from_axis_degrees(V3::Y, 0.0),
            scale: [1.0; 3],
            local: Bounds { min: [0.0; 3], max },
            world: Bounds {
                min: at,
                max: [0, 1, 2].map(|i| at[i] + max[i]),
            },
        }
    }

    #[test]
    fn the_share_rises_from_the_edge_and_falls_near_the_top() {
        let region = square([0.0; 3], 10.0);
        let share = |x: f32, y: f32| region.share([x * 10.0, y * 10.0, 50.0]);
        assert!(region.holds([50.0, 5.0, 50.0]));
        assert!(!region.holds([50.0, 41.0, 50.0]));
        assert!(!region.holds([-1.0, 5.0, 50.0]));
        // Half way through the 2 unit edge band the share is 1 - 0.5^2.
        assert!((share(1.0, 1.0) - 0.75).abs() < 1e-4);
        assert!((share(5.0, 1.0) - 1.0).abs() < 1e-4);
        // Half a unit under the top the height factor is one half, and the
        // nearest edge is 5 units away, so the share is still full.
        assert!((share(5.0, 3.5) - 1.0).abs() < 1e-4);
        assert!((share(1.0, 3.5) - (1.0 - 0.75f32 * 0.75)).abs() < 1e-4);
    }

    #[test]
    fn zero_transition_lengths_switch_at_once() {
        let mut region = square([0.0; 3], 10.0);
        region.edge_transition = 0.0;
        region.height_transition = 0.0;
        assert_eq!(region.share([1.0, 1.0, 50.0]), 1.0);
        assert_eq!(part(0.0, 0.0), 0.0);
    }

    #[test]
    fn a_blend_reaches_the_region_and_starts_without_a_jump() {
        let mut scheme = air(0.0);
        scheme.two_colour = false;
        scheme.near = [0.5; 3];
        scheme.far = [0.75; 3];
        assert_eq!(scheme.toward(&air(1.0), 0.0), scheme);
        assert_eq!(scheme.toward(&air(1.0), 1.0), air(1.0));
        let little = scheme.toward(&air(1.0), 0.001);
        assert!((little.far[0] - 0.5).abs() < 0.01, "{little:?}");
    }

    #[test]
    fn the_active_region_stays_until_the_point_leaves_it() {
        let regions =
            EnviroRegions::new(vec![square([0.0; 3], 10.0), square([5.0, 0.0, 0.0], 10.0)]);
        let mut search = RegionSearch::default();
        let both = [70.0, 5.0, 50.0];
        assert_eq!(regions.at(both, Some(0), &mut search), Some(0));
        assert_eq!(regions.at(both, Some(1), &mut search), Some(1));
        assert_eq!(regions.at([20.0, 5.0, 50.0], Some(1), &mut search), Some(0));
        assert_eq!(regions.at([170.0, 5.0, 50.0], Some(1), &mut search), None);
    }

    #[test]
    fn the_walk_finds_every_box_and_visits_high_cells_first() {
        let mut regions = Vec::new();
        for x in 0..6 {
            for z in 0..6 {
                regions.push(square([x as f32 * 7.0 - 20.0, 0.0, z as f32 * 7.0], 9.0));
            }
        }
        let regions = EnviroRegions::new(regions);
        let (mut stack, mut found) = (Vec::new(), Vec::new());
        for step in 0..400 {
            let p = [
                (step % 20) as f32 * 2.3 - 21.0,
                1.0,
                (step / 20) as f32 * 2.3 - 1.0,
            ];
            regions.tree.walk(p, &regions.boxes, &mut stack, &mut found);
            let mut got = found.clone();
            got.sort_unstable();
            let want: Vec<usize> = (0..regions.boxes.len())
                .filter(|i| regions.boxes[*i].holds_inside(p))
                .collect();
            assert_eq!(got, want, "at {p:?}");
        }

        // The two regions share a cell, so the newer one is met last and wins.
        let pair = EnviroRegions::new(vec![square([0.0; 3], 10.0), square([5.0, 0.0, 0.0], 10.0)]);
        let mut search = RegionSearch::default();
        assert_eq!(pair.at([70.0, 5.0, 50.0], None, &mut search), Some(1));

        // Here the small region comes later and makes the tree grow. It is
        // then listed in the new outer cell, so the walk meets the large
        // region last, although it is the older one.
        let nested = EnviroRegions::new(vec![square([0.0; 3], 30.0), square([1.0, 0.0, 1.0], 1.0)]);
        assert_eq!(nested.at([15.0, 5.0, 15.0], None, &mut search), Some(0));
    }

    #[test]
    fn real_areas_give_their_authored_regions() -> Result<(), String> {
        let Some(root) = tor_vfs::Install::find() else {
            return Ok(());
        };
        let install = tor_vfs::Install::open(&root).map_err(|error| error.to_string())?;
        for (area, usable, room, height, sky, near) in [
            (
                "4611686019869492753",
                1,
                "fleshraider_caves_high",
                14.09,
                0.75,
                [0.755, 0.823, 0.678],
            ),
            (
                "4611686018427650020",
                1,
                "area_dunesea",
                8.267,
                0.5,
                [0.592, 0.414, 0.248],
            ),
            (
                "4611686351101817002",
                9,
                "int_temple_underground",
                3.4,
                0.5,
                [0.576, 0.495, 0.384],
            ),
        ] {
            let parsed = crate::areas::ParsedArea::read(&install, area)?;
            let regions = EnviroRegions::read(&parsed);
            assert_eq!(regions.regions.len(), usable, "area {area}");
            let region = regions
                .regions
                .iter()
                .find(|r| {
                    r.room.eq_ignore_ascii_case(room) && (r.air.near[0] - near[0]).abs() < 0.002
                })
                .ok_or(format!("no region in {room}"))?;
            assert!((region.height - height).abs() < 0.01, "{}", region.height);
            assert!((region.sky_fog_share - sky).abs() < 0.01);
            for axis in 0..3 {
                assert!((region.air.near[axis] - near[axis]).abs() < 0.002);
            }
            // Walk over the region's floor. Some point deep inside must take
            // the region fully, and every point's share must be in range.
            let mut most = 0.0f32;
            for [a, b, c] in region.volume.indices.as_chunks::<3>().0 {
                let [a, b, c] = [a, b, c].map(|i| region.volume.vertices[usize::from(*i)]);
                let mid = [0, 1, 2].map(|i| (a[i] + b[i] + c[i]) / 3.0);
                let y = mid[1] + region.height * 0.4;
                let turned = region.turn.rotate(V3::new(
                    mid[0] * region.scale[0],
                    y * region.scale[1],
                    mid[2] * region.scale[2],
                ));
                let eye = (region.at + turned).to_array().map(|v| v * GR2_TO_METRES);
                assert!(region.holds(eye), "{room} does not hold {eye:?}");
                let share = region.share(eye);
                assert!((0.0..=1.0).contains(&share));
                most = most.max(share);
                assert!(
                    regions
                        .at(eye, None, &mut RegionSearch::default())
                        .is_some()
                );
            }
            assert!(most > 0.5, "{room} only reaches {most}");
        }
        Ok(())
    }
}
