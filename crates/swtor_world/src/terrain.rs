//! An area's terrain tiles, read from the install: every room instance whose
//! asset is `\engine\heightmap.hms`, its blob decoded by
//! [`fmt_swtor::hms`], and the placement its room gives it. No window, so
//! the `tor terrain` check and a future viewer walk the same tiles.

use fmt_swtor::area::{self, Area};
use fmt_swtor::hms::{self, Tile};
use fmt_swtor::math::{Quat, V3};

use crate::spawners::{GR2_TO_METRES, placement_turn};

/// One terrain tile where its room places it.
#[derive(Clone)]
pub struct PlacedTile {
    pub room: String,
    pub instance: u64,
    pub asset: String,
    /// In metres, the area's own space (y up, no axis change).
    pub position: [f32; 3],
    /// The instance's rotation as a turn, by [`placement_turn`].
    pub turn: Quat,
    pub scale: [f32; 3],
    pub tile: Tile,
}

/// Renderer-ready geometry for one placed terrain heightmap tile.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainMesh {
    pub room: String,
    pub instance: u64,
    /// Vertex positions in area metres (y up).
    pub positions: Vec<[f32; 3]>,
    /// Unit vertex normals in area space.
    pub normals: Vec<[f32; 3]>,
    /// Unit vertex tangents (`[x, y, z, 1.0]`) in area space.
    pub tangents: Vec<[f32; 4]>,
    /// Normalized tile-space texture coordinates in `[0, 1]`.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle index buffer (3 indices per triangle).
    pub indices: Vec<u32>,
    /// Texture layer count reported by the `.hms` tile header.
    pub layers: u32,
}

/// The grid point a tile of `width` x `depth` points centres on its
/// instance position: `(ceil((width - 1) / 2), ceil((depth - 1) / 2))`.
pub fn grid_centre(width: usize, depth: usize) -> (f32, f32) {
    (
        ((width.max(1) - 1) as f32 * 0.5).ceil(),
        ((depth.max(1) - 1) as f32 * 0.5).ceil(),
    )
}

/// Grid points between neighbouring vertices at the coarsest level.
const COARSEST_STEP: usize = 4;

/// How far a border wall reaches below the lowest line a neighbour can draw,
/// in game units (0.1 m).
const WALL_MARGIN: f32 = 0.01;

/// The vertices and triangles of one tile while it is built.
#[derive(Default)]
struct MeshParts {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    tangents: Vec<[f32; 4]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

impl MeshParts {
    fn vertex(&mut self, position: V3, normal: V3, tangent: V3, uv: [f32; 2]) -> u32 {
        self.positions.push(position.to_array());
        self.normals.push(normal.to_array());
        self.tangents.push([tangent.x, tangent.y, tangent.z, 1.0]);
        self.uvs.push(uv);
        self.positions.len() as u32 - 1
    }

    /// Adds a triangle whose front looks along `facing`.
    fn triangle(&mut self, [p, q, r]: [u32; 3], facing: V3) {
        let [pa, pb, pc] = [p, q, r].map(|v| V3::from_array(self.positions[v as usize]));
        if (pb - pa).cross(pc - pa).dot(facing) < 0.0 {
            self.indices.extend([p, r, q]);
        } else {
            self.indices.extend([p, q, r]);
        }
    }
}

/// A drawn triangle's edge on the tile's border, by its two grid points and
/// their vertices.
struct BorderEdge {
    points: [(usize, usize); 2],
    vertices: [u32; 2],
    /// One grid step out of the tile.
    out: (f32, f32),
}

impl PlacedTile {
    /// This tile's [`grid_centre`]: from its heightfield, or for a tile
    /// without one, from the trailing mesh's sample grid.
    pub fn grid_centre(&self) -> (f32, f32) {
        match &self.tile.field {
            Some(f) => grid_centre(f.width, f.depth),
            None => {
                let max_i = self.tile.samples.iter().map(|s| s.i).max().unwrap_or(0);
                let max_j = self.tile.samples.iter().map(|s| s.j).max().unwrap_or(0);
                grid_centre(usize::from(max_i) + 1, usize::from(max_j) + 1)
            }
        }
    }

    /// Builds renderer-ready positions, normals, tangents, UVs, and triangle
    /// indices for this placed terrain tile at the closest level of detail
    /// (LOD 0).
    pub fn to_mesh(&self) -> TerrainMesh {
        self.to_mesh_lod(0)
    }

    /// Builds renderer-ready geometry for this placed terrain tile at the
    /// requested LOD level (0 is finest; coarser levels fall back to LOD 0 if
    /// absent).
    ///
    /// `.hms` stores sample normals and tangents in Z-up tile space (level
    /// ground has normal `[0, 0, 1]`), while [`fmt_swtor::hms::Sample::local`]
    /// places height on the Y axis (`[x, height, z]`). This method swizzles
    /// both frame vectors to Y-up before rotating them into area space, and
    /// ensures every triangle winds counter-clockwise when viewed from above
    /// so back-face culling never drops the terrain surface.
    pub fn to_mesh_lod(&self, lod: usize) -> TerrainMesh {
        self.mesh_lod(lod, false)
    }

    /// [`Self::to_mesh_lod`] with walls that hang down from the tile's
    /// border, for drawing. A neighbour at another level joins the shared
    /// border's points with longer lines, which leaves gaps above and below
    /// it. The tile on the higher side of a gap closes it with its wall, so
    /// every level has walls. Collision and terrain bakes must not use this.
    pub fn to_draw_mesh(&self, lod: usize) -> TerrainMesh {
        self.mesh_lod(lod, true)
    }

    fn mesh_lod(&self, lod: usize, walls: bool) -> TerrainMesh {
        // The heightfield at the front of the tile is the terrain. The
        // trailing meshes repeat it, and are only for a tile without one.
        if let Some(field) = &self.tile.field {
            // LOD 0: step 1 (2 m cells); LOD 1: step 2 (4 m cells);
            // LOD 2+: step 4 (8 m cells).
            let step = match lod {
                0 => 1,
                1 => 2,
                _ => COARSEST_STEP,
            };
            return self.field_mesh(field, step, walls);
        }
        self.sample_mesh_lod(lod)
    }

    /// One of the tile's own reduced levels, 1 to 3, as the game draws it.
    ///
    /// Each level is a list of triangles over the tile's stored samples. It
    /// keeps more points where the ground is rough, so it follows the ground
    /// far more closely than an even grid with as many triangles. Levels 2
    /// and 3 come with the walls that hide gaps beside another level.
    ///
    /// `None` when the tile has no heightfield or no such level, or when a
    /// sample stands above the heightfield. A wall's foot may be below it.
    pub fn own_level_mesh(&self, level: usize) -> Option<TerrainMesh> {
        const SAMPLE_TOLERANCE: f32 = 0.02;
        let f = self.tile.field.as_ref()?;
        let triangles = self.tile.lod_triangles.get(level.checked_sub(1)?)?;
        if triangles.is_empty() {
            return None;
        }
        // Every level draws from one sample list. Only the samples this one
        // uses are kept.
        let mut vertex_of = vec![u32::MAX; self.tile.samples.len()];
        let mut parts = MeshParts {
            positions: Vec::new(),
            normals: Vec::new(),
            tangents: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::with_capacity(triangles.len() * 3),
        };
        let mut turned = 0.0f32;
        for triangle in triangles {
            let mut drawn = [0u32; 3];
            for (corner, &index) in drawn.iter_mut().zip(triangle) {
                let index = usize::from(index);
                let sample = self.tile.samples.get(index)?;
                let (x, y) = (usize::from(sample.i), usize::from(sample.j));
                if x >= f.width || y >= f.depth || sample.height > f.height(x, y) + SAMPLE_TOLERANCE
                {
                    return None;
                }
                if vertex_of[index] == u32::MAX {
                    vertex_of[index] = parts.vertex(
                        self.place(x as f32, sample.height, y as f32),
                        self.field_normal(f, x, y),
                        self.field_tangent(f, x, y),
                        [
                            x as f32 / (f.width - 1) as f32,
                            y as f32 / (f.depth - 1) as f32,
                        ],
                    );
                }
                *corner = vertex_of[index];
            }
            let [a, b, c] = drawn.map(|v| V3::from_array(parts.positions[v as usize]));
            turned += (b - a).cross(c - a).y;
            parts.indices.extend(drawn);
        }
        // Every triangle of a tile winds the same way round, and the upright
        // walls add nothing to the sum.
        if turned < 0.0 {
            for triangle in parts.indices.chunks_exact_mut(3) {
                triangle.swap(1, 2);
            }
        }
        Some(TerrainMesh {
            room: self.room.clone(),
            instance: self.instance,
            positions: parts.positions,
            normals: parts.normals,
            tangents: parts.tangents,
            uvs: parts.uvs,
            indices: parts.indices,
            layers: self.tile.layers as u32,
        })
    }

    /// A tile's local grid point `(x, y)` at height `h` (game units), in the
    /// area's metres. The grid is centred on the instance's position: grid
    /// point `(c_x, c_y)` ([`grid_centre`]) sits on it. Placing grid point
    /// (0, 0) there instead, as OpenHero first did, puts a full tile 64 m off
    /// in x and z: then 12 of 289 creature spawners in Assault on Tython
    /// stand within 0.5 m of the ground, against 219 of 314 centred (55 of
    /// 2,062 against 1,522 of 2,094 on Tython). The convention is Jedipedia's
    /// viewer's (`x_min = -0.2 * ceil((w - 1) / 2)`), as SWTOR IO Tools
    /// ports it.
    /// [`Self::place`] for other modules: grid coordinates (fractional) and
    /// a height in game units, to the area's metres.
    pub fn place_point(&self, x: f32, h: f32, y: f32) -> V3 {
        self.place(x, h, y)
    }

    fn place(&self, x: f32, h: f32, y: f32) -> V3 {
        let (cx, cy) = self.grid_centre();
        let (x, y) = (x - cx, y - cy);
        let local = V3::new(x * hms::SAMPLE_SPACING, h, y * hms::SAMPLE_SPACING) * GR2_TO_METRES;
        let scale = V3::from_array(self.scale);
        let scaled = V3::new(local.x * scale.x, local.y * scale.y, local.z * scale.z);
        V3::from_array(self.position) + self.turn.rotate(scaled)
    }

    /// World-space terrain surface normal at integer heightfield grid point
    /// `(x, y)` using central differences, matching [`Self::field_mesh`].
    pub fn field_normal(&self, f: &hms::Field, x: usize, y: usize) -> V3 {
        let spacing = hms::SAMPLE_SPACING;
        let (x0, x1) = (x.saturating_sub(1), (x + 1).min(f.width - 1));
        let (y0, y1) = (y.saturating_sub(1), (y + 1).min(f.depth - 1));
        let dx = (f.height(x1, y) - f.height(x0, y)) / ((x1 - x0).max(1) as f32 * spacing);
        let dy = (f.height(x, y1) - f.height(x, y0)) / ((y1 - y0).max(1) as f32 * spacing);
        let scale = V3::from_array(self.scale);
        let n_local = V3::new(
            -dx * scale.y / scale.x.max(1e-6),
            1.0,
            -dy * scale.y / scale.z.max(1e-6),
        );
        self.turn
            .rotate(n_local)
            .normalized()
            .unwrap_or(V3::new(0.0, 1.0, 0.0))
    }

    /// The surface's tangent along the grid's `x` axis at a grid point.
    fn field_tangent(&self, f: &hms::Field, x: usize, y: usize) -> V3 {
        let (x0, x1) = (x.saturating_sub(1), (x + 1).min(f.width - 1));
        let run = (x1 - x0).max(1) as f32 * hms::SAMPLE_SPACING;
        let dx = (f.height(x1, y) - f.height(x0, y)) / run;
        let scale = V3::from_array(self.scale);
        self.turn
            .rotate(V3::new(1.0, dx * scale.y / scale.x.max(1e-6), 0.0))
            .normalized()
            .unwrap_or(V3::new(1.0, 0.0, 0.0))
    }

    /// The terrain as a regular grid from the tile's heightfield, every
    /// `step`th point (and the last), two triangles a cell, the tile's holes
    /// left open. Grid point `(x, y)` sits where the trailing mesh's sample
    /// `(i, j) = (x, y)` sits.
    ///
    /// A cell of a reduced level that touches a hole is drawn from the full
    /// grid instead, so the hole keeps its shape. The points on such a cell's
    /// own border lie on the straight lines between its corners, so no gap
    /// opens beside the next cell.
    fn field_mesh(&self, f: &hms::Field, step: usize, walls: bool) -> TerrainMesh {
        let step = step.max(1);
        let axis = |n: usize| {
            let mut v: Vec<usize> = (0..n).step_by(step).collect();
            if v.last() != Some(&(n - 1)) {
                v.push(n - 1);
            }
            v
        };
        let (xs, ys) = (axis(f.width), axis(f.depth));
        let uv = |x: usize, y: usize| {
            [
                x as f32 / (f.width - 1) as f32,
                y as f32 / (f.depth - 1) as f32,
            ]
        };
        let count = xs.len() * ys.len();
        let mut parts = MeshParts {
            positions: Vec::with_capacity(count),
            normals: Vec::with_capacity(count),
            tangents: Vec::with_capacity(count),
            uvs: Vec::with_capacity(count),
            indices: Vec::with_capacity((xs.len() - 1) * (ys.len() - 1) * 6),
        };
        for &y in &ys {
            for &x in &xs {
                parts.vertex(
                    self.place(x as f32, f.height(x, y), y as f32),
                    self.field_normal(f, x, y),
                    self.field_tangent(f, x, y),
                    uv(x, y),
                );
            }
        }
        let row = xs.len();
        // The vertices of the full grid's points between the reduced ones,
        // made as cells beside holes need them.
        let mut between: std::collections::HashMap<(usize, usize), u32> = Default::default();
        let mut edges: Vec<BorderEdge> = Vec::new();
        for (cy, ys_pair) in ys.windows(2).enumerate() {
            for (cx, xs_pair) in xs.windows(2).enumerate() {
                let (x, x2, y, y2) = (xs_pair[0], xs_pair[1], ys_pair[0], ys_pair[1]);
                let corners = [
                    (cy * row + cx) as u32,           // (x, y)
                    ((cy + 1) * row + cx) as u32,     // (x, y2)
                    (cy * row + cx + 1) as u32,       // (x2, y)
                    ((cy + 1) * row + cx + 1) as u32, // (x2, y2)
                ];
                let whole = step == 1
                    || f.holes.is_none()
                    || (y..=y2).all(|y| (x..=x2).all(|x| f.is_solid(x, y)));
                if whole {
                    self.cell(f, &mut parts, &mut edges, (x, y), (x2, y2), corners);
                    continue;
                }
                let block = ((x, y), (x2, y2));
                for fy in y..y2 {
                    for fx in x..x2 {
                        let points = [(fx, fy), (fx, fy + 1), (fx + 1, fy), (fx + 1, fy + 1)];
                        let vertices = points.map(|(px, py)| {
                            let corner = [(x, y), (x, y2), (x2, y), (x2, y2)]
                                .iter()
                                .position(|&at| at == (px, py));
                            if let Some(corner) = corner {
                                return corners[corner];
                            }
                            *between.entry((px, py)).or_insert_with(|| {
                                let (h, n, t) = self.point_in_block(f, block, (px, py));
                                parts.vertex(self.place(px as f32, h, py as f32), n, t, uv(px, py))
                            })
                        });
                        self.cell(
                            f,
                            &mut parts,
                            &mut edges,
                            (fx, fy),
                            (fx + 1, fy + 1),
                            vertices,
                        );
                    }
                }
            }
        }
        if walls {
            for edge in &edges {
                self.wall(f, &mut parts, edge);
            }
        }
        TerrainMesh {
            room: self.room.clone(),
            instance: self.instance,
            positions: parts.positions,
            normals: parts.normals,
            tangents: parts.tangents,
            uvs: parts.uvs,
            indices: parts.indices,
            layers: self.tile.layers as u32,
        }
    }

    /// The height, normal and tangent of a full grid point in a reduced
    /// level's cell. A point on the cell's border lies on the line between
    /// the two corners beside it.
    fn point_in_block(
        &self,
        f: &hms::Field,
        ((x, y), (x2, y2)): ((usize, usize), (usize, usize)),
        (px, py): (usize, usize),
    ) -> (f32, V3, V3) {
        let ends = if px == x || px == x2 {
            Some(((px, y), (px, y2), (py - y) as f32 / (y2 - y) as f32))
        } else if py == y || py == y2 {
            Some(((x, py), (x2, py), (px - x) as f32 / (x2 - x) as f32))
        } else {
            None
        };
        let at = |(x, y): (usize, usize)| {
            (
                f.height(x, y),
                self.field_normal(f, x, y),
                self.field_tangent(f, x, y),
            )
        };
        let Some((a, b, share)) = ends else {
            return at((px, py));
        };
        let ((ha, na, ta), (hb, nb, tb)) = (at(a), at(b));
        let mix = |a: V3, b: V3| (a * (1.0 - share) + b * share).normalized().unwrap_or(a);
        (ha + (hb - ha) * share, mix(na, nb), mix(ta, tb))
    }

    /// Draws one cell, whose vertices are those of `(x, y)`, `(x, y2)`,
    /// `(x2, y)` and `(x2, y2)`, and notes its edges on the tile's border.
    fn cell(
        &self,
        f: &hms::Field,
        parts: &mut MeshParts,
        edges: &mut Vec<BorderEdge>,
        (x, y): (usize, usize),
        (x2, y2): (usize, usize),
        [a, b, c, d]: [u32; 4],
    ) {
        // Holes as STE2 reads them: the cell needs its two cross corners,
        // then each triangle its own third.
        if !(f.is_solid(x2, y) && f.is_solid(x, y2)) {
            return;
        }
        // A heightfield never overhangs, so all of it looks up. The vertices'
        // smoothed normals can lean the other way on a jagged cliff, and
        // would turn its triangles over.
        let up = self.place(0.0, 1.0, 0.0) - self.place(0.0, 0.0, 0.0);
        let mut edge = |points, vertices, out| {
            edges.push(BorderEdge {
                points,
                vertices,
                out,
            });
        };
        if f.is_solid(x, y) {
            let triangle = [a, b, c];
            parts.triangle(triangle, up);
            if x == 0 {
                edge([(x, y), (x, y2)], [a, b], (-1.0, 0.0));
            }
            if y == 0 {
                edge([(x, y), (x2, y)], [a, c], (0.0, -1.0));
            }
        }
        if f.is_solid(x2, y2) {
            let triangle = [c, b, d];
            parts.triangle(triangle, up);
            if x2 == f.width - 1 {
                edge([(x2, y), (x2, y2)], [c, d], (1.0, 0.0));
            }
            if y2 == f.depth - 1 {
                edge([(x, y2), (x2, y2)], [b, d], (0.0, 1.0));
            }
        }
    }

    /// Hangs a wall from a border edge, down to below any line a neighbour
    /// can draw between the border's points. It looks out of the tile. It
    /// keeps the edge's normals, tangents and texture coordinates, so it
    /// shades as the ground above it.
    fn wall(&self, f: &hms::Field, parts: &mut MeshParts, edge: &BorderEdge) {
        let [(xa, ya), (xb, yb)] = edge.points;
        // A neighbour's line reaches at most one coarse cell past the edge.
        let lowest = if ya == yb {
            (xa.saturating_sub(COARSEST_STEP)..=(xb + COARSEST_STEP).min(f.width - 1))
                .map(|x| f.height(x, ya))
                .fold(f32::INFINITY, f32::min)
        } else {
            (ya.saturating_sub(COARSEST_STEP)..=(yb + COARSEST_STEP).min(f.depth - 1))
                .map(|y| f.height(xa, y))
                .fold(f32::INFINITY, f32::min)
        };
        let foot = lowest - WALL_MARGIN;
        let out = self.place(edge.out.0, 0.0, edge.out.1) - self.place(0.0, 0.0, 0.0);
        let mut copy = |vertex: u32, position: Option<V3>| {
            let v = vertex as usize;
            let [tx, ty, tz, _] = parts.tangents[v];
            parts.vertex(
                position.unwrap_or(V3::from_array(parts.positions[v])),
                V3::from_array(parts.normals[v]),
                V3::new(tx, ty, tz),
                parts.uvs[v],
            )
        };
        let [a, b] = edge.vertices;
        let top = [copy(a, None), copy(b, None)];
        let bottom = [
            copy(a, Some(self.place(xa as f32, foot, ya as f32))),
            copy(b, Some(self.place(xb as f32, foot, yb as f32))),
        ];
        parts.triangle([top[0], top[1], bottom[1]], out);
        parts.triangle([top[0], bottom[1], bottom[0]], out);
    }

    /// The trailing mesh's samples and triangles, for a tile whose
    /// heightfield did not read.
    fn sample_mesh_lod(&self, lod: usize) -> TerrainMesh {
        let max_i = self
            .tile
            .samples
            .iter()
            .map(|s| s.i)
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let max_j = self
            .tile
            .samples
            .iter()
            .map(|s| s.j)
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let mut positions = Vec::with_capacity(self.tile.samples.len());
        let mut normals = Vec::with_capacity(self.tile.samples.len());
        let mut tangents = Vec::with_capacity(self.tile.samples.len());
        let mut uvs = Vec::with_capacity(self.tile.samples.len());
        for sample in &self.tile.samples {
            positions.push(
                self.place(f32::from(sample.i), sample.height, f32::from(sample.j))
                    .to_array(),
            );

            // Swizzle Z-up tile normal [nx, ny, nz] -> Y-up [nx, nz, ny].
            let n_local = V3::new(sample.normal[0], sample.normal[2], sample.normal[1]);
            let n = self.turn.rotate(n_local);
            let n_len = n.length();
            let n_unit = if n_len > 1e-6 {
                n * (1.0 / n_len)
            } else {
                V3::new(0.0, 1.0, 0.0)
            };
            normals.push(n_unit.to_array());

            // Swizzle Z-up tile tangent [tx, ty, tz] -> Y-up [tx, tz, ty].
            let t_local = V3::new(sample.tangent[0], sample.tangent[2], sample.tangent[1]);
            let t = self.turn.rotate(t_local);
            let t_len = t.length();
            let t_unit = if t_len > 1e-6 {
                t * (1.0 / t_len)
            } else {
                V3::new(1.0, 0.0, 0.0)
            };
            tangents.push([t_unit.x, t_unit.y, t_unit.z, 1.0]);
            uvs.push([sample.i as f32 / max_i, sample.j as f32 / max_j]);
        }
        let tris = if lod == 0 {
            self.tile.triangles.as_slice()
        } else {
            self.tile
                .lod_triangles
                .get(lod - 1)
                .map(Vec::as_slice)
                .filter(|t| !t.is_empty())
                .unwrap_or(self.tile.triangles.as_slice())
        };
        // Every triangle of a tile winds the same way round. The border walls
        // stand upright, so only the whole tile says which way that is.
        let turned: f32 = tris
            .iter()
            .map(|t| {
                let [pa, pb, pc] = t.map(|v| V3::from_array(positions[usize::from(v)]));
                let [na, nb, nc] = t.map(|v| V3::from_array(normals[usize::from(v)]));
                (pb - pa).cross(pc - pa).dot(na + nb + nc)
            })
            .sum();
        let mut indices = Vec::with_capacity(tris.len() * 3);
        for &[a, b, c] in tris {
            let (a, b, c) = (u32::from(a), u32::from(b), u32::from(c));
            indices.extend(if turned < 0.0 { [a, c, b] } else { [a, b, c] });
        }
        TerrainMesh {
            room: self.room.clone(),
            instance: self.instance,
            positions,
            normals,
            tangents,
            uvs,
            indices,
            layers: self.tile.layers as u32,
        }
    }

    /// Every sample in the area's metres: the grid's own 0.2-unit steps and
    /// height, scaled, turned and moved as the room places the tile.
    pub fn world_points(&self) -> Vec<V3> {
        if let Some(f) = &self.tile.field {
            let mut out = Vec::with_capacity(f.width * f.depth);
            for y in 0..f.depth {
                for x in 0..f.width {
                    out.push(self.place(x as f32, f.height(x, y), y as f32));
                }
            }
            return out;
        }
        self.tile
            .samples
            .iter()
            .map(|sample| self.place(f32::from(sample.i), sample.height, f32::from(sample.j)))
            .collect()
    }

    /// The box the placed samples fill, in metres.
    pub fn bounds(&self) -> Option<(V3, V3)> {
        let mut acc: Option<(V3, V3)> = None;
        let mut feed = |p: V3| {
            acc = Some(match acc {
                None => (p, p),
                Some((low, high)) => (
                    V3::new(low.x.min(p.x), low.y.min(p.y), low.z.min(p.z)),
                    V3::new(high.x.max(p.x), high.y.max(p.y), high.z.max(p.z)),
                ),
            });
        };
        if let Some(f) = &self.tile.field {
            for y in 0..f.depth {
                for x in 0..f.width {
                    feed(self.place(x as f32, f.height(x, y), y as f32));
                }
            }
        } else {
            for sample in &self.tile.samples {
                feed(self.place(f32::from(sample.i), sample.height, f32::from(sample.j)));
            }
        }
        acc
    }
}

/// One entry of an area's terrain palette, resolved to what draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLayerMaterial {
    /// The id a tile's layer table names it by.
    pub id: u32,
    /// The palette's name, which is the material's file name.
    pub name: String,
    /// The diffuse texture, as an archive path (`/resources/....dds`).
    pub diffuse: Option<String>,
    /// The normal map (`RotationMap1`), as an archive path.
    pub normal: Option<String>,
    /// The gloss map (`GlossMap`), as an archive path: specular colour in
    /// RGB and the specular exponent in alpha.
    pub gloss: Option<String>,
    /// Whether the material derives from `TerrainAntiTile`. The others derive
    /// from `Uber`.
    pub anti_tile: bool,
    /// An anti-tiling material's `DiffuseMap2`, as an archive path: the colour
    /// it changes to with distance, and in alpha the pattern that chooses
    /// between its two texture scales.
    pub distant: Option<String>,
    /// `UseDistantAntiTile` of an anti-tiling material. Without it `distant`
    /// is not used as a colour, and the pattern comes from its green channel.
    pub distant_anti_tile: bool,
    /// The material's `UvScaling`: repeats per game unit (10 m) of ground
    /// ([verify] the unit).
    pub uv_scale: [f32; 2],
}

/// A `.mat` texture reference (`art\...\name_d`) as an archive path.
pub(crate) fn texture_path(reference: &str) -> String {
    let p = reference.replace('\\', "/").to_ascii_lowercase();
    let p = p.trim_start_matches('/');
    let p = p.strip_prefix("resources/").unwrap_or(p);
    let p = p.strip_suffix(".dds").unwrap_or(p);
    let p = p.strip_suffix(".tex").unwrap_or(p);
    format!("/resources/{p}.dds")
}

/// One palette entry with what its material names, or with nothing to draw
/// when it has no material.
fn layer_material(
    id: u32,
    name: String,
    mat: Option<&fmt_swtor::mat::Material>,
) -> TerrainLayerMaterial {
    let texture = |semantic: &str| mat.and_then(|m| m.texture(semantic)).map(texture_path);
    let anti_tile = mat.is_some_and(|m| m.derived.eq_ignore_ascii_case("TerrainAntiTile"));
    TerrainLayerMaterial {
        id,
        name,
        diffuse: texture("DiffuseMap"),
        normal: texture("RotationMap1"),
        gloss: texture("GlossMap"),
        anti_tile,
        distant: texture("DiffuseMap2").filter(|_| anti_tile),
        distant_anti_tile: anti_tile
            && mat.and_then(|m| m.flag("UseDistantAntiTile")) == Some(true),
        uv_scale: mat
            .and_then(|m| m.vector::<2>("UvScaling", 1.0))
            .unwrap_or([1.0, 1.0]),
    }
}

/// An area's terrain palette (`area.dat` section 4), each name resolved to
/// its material (`/resources/art/shaders/materials/<name>.mat`). A name with
/// no material, or a material with no diffuse, is kept with `diffuse` empty,
/// so the ids still line up.
pub fn area_terrain_materials(
    install: &tor_vfs::Install,
    area_id: &str,
) -> Vec<TerrainLayerMaterial> {
    let Some(Ok(dat)) = install.read(&format!("/resources/world/areas/{area_id}/area.dat")) else {
        return vec![];
    };
    let Ok(palette) = area::terrain_palette(&dat) else {
        return vec![];
    };
    palette
        .into_iter()
        .map(|(id, name)| {
            let mat = install
                .read(&format!("/resources/art/shaders/materials/{name}.mat"))
                .and_then(Result::ok)
                .and_then(|bytes| fmt_swtor::mat::decode_text(&bytes).ok())
                .and_then(|text| fmt_swtor::mat::Material::read(&text).ok());
            layer_material(id, name, mat.as_ref())
        })
        .collect()
}

/// An area's terrain tiles, read from the install. Rooms that do not parse
/// and tiles that do not decode are named in the problems rather than
/// silently skipped.
pub fn area_tiles(
    install: &tor_vfs::Install,
    area_id: &str,
) -> Result<(Area, Vec<PlacedTile>, Vec<String>), String> {
    let parsed = crate::areas::ParsedArea::read(install, area_id)?;
    area_tiles_from(&parsed)
}

/// Decodes an area's terrain tiles from an already-parsed area in parallel
/// across worker threads, avoiding duplicate `.dat` reads and linear asset
/// lookups.
pub fn area_tiles_from(
    parsed: &crate::areas::ParsedArea,
) -> Result<(Area, Vec<PlacedTile>, Vec<String>), String> {
    let area = &parsed.area;
    let assets = area.asset_map();
    let mut jobs: Vec<(&str, &area::Instance, &str)> = Vec::new();
    let mut problems = Vec::new();
    for (room, instances) in &parsed.rooms {
        let Some(instances) = instances else {
            continue;
        };
        let instances = match instances {
            Ok(i) => i,
            Err(e) => {
                problems.push(format!("{room}: {e}"));
                continue;
            }
        };
        for inst in instances {
            let Some(&path) = assets.get(&inst.asset) else {
                continue;
            };
            if !path.to_ascii_lowercase().ends_with(".hms") {
                continue;
            }
            jobs.push((room.as_str(), inst, path));
        }
    }
    let n = jobs.len();
    let decode_job =
        |(room, inst, path): (&str, &area::Instance, &str)| -> Result<PlacedTile, String> {
            let Some(blob) = inst.blob(hms::HEIGHT_BLOB) else {
                return Err(format!("{room}: instance {} has no height blob", inst.id));
            };
            let tile = hms::read(blob).map_err(|e| format!("{room}: instance {}: {e}", inst.id))?;
            Ok(PlacedTile {
                room: room.to_string(),
                instance: inst.id,
                asset: path.to_string(),
                position: inst
                    .position()
                    .unwrap_or([0.0; 3])
                    .map(|x| x * GR2_TO_METRES),
                turn: placement_turn(inst.rotation().unwrap_or([0.0; 3])),
                scale: inst.scale().unwrap_or([1.0; 3]),
                tile,
            })
        };
    let workers = std::thread::available_parallelism()
        .map(|p| p.get())
        .unwrap_or(4)
        .min(n.max(1));
    let mut tiles = Vec::with_capacity(n);
    if workers <= 1 || n <= 4 {
        for job in jobs {
            match decode_job(job) {
                Ok(t) => tiles.push(t),
                Err(e) => problems.push(e),
            }
        }
    } else {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let mut slots: Vec<Option<Result<PlacedTile, String>>> = (0..n).map(|_| None).collect();
        let prio = tor_vfs::priority::Inherit::here();
        let results = std::thread::scope(|scope| {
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
                        out.push((i, decode_job(jobs[i])));
                    }
                    out
                }));
            }
            handles
                .into_iter()
                .flat_map(|h| h.join().unwrap_or_default())
                .collect::<Vec<_>>()
        });
        for (i, res) in results {
            slots[i] = Some(res);
        }
        for res in slots.into_iter().flatten() {
            match res {
                Ok(t) => tiles.push(t),
                Err(e) => problems.push(e),
            }
        }
    }
    problems.sort();
    problems.dedup();
    Ok((area.clone(), tiles, problems))
}

/// Reads an area's terrain tiles and builds renderer-ready meshes for each one.
pub fn area_terrain_meshes(
    install: &tor_vfs::Install,
    area_id: &str,
) -> Result<(Area, Vec<TerrainMesh>, Vec<String>), String> {
    let (area, tiles, problems) = area_tiles(install, area_id)?;
    let meshes = tiles.iter().map(PlacedTile::to_mesh).collect();
    Ok((area, meshes, problems))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::hms::Sample;

    fn tile() -> Tile {
        Tile {
            samples: vec![
                Sample {
                    i: 0,
                    j: 0,
                    height: 1.0,
                    tangent: [1.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                },
                Sample {
                    i: 1,
                    j: 0,
                    height: 2.0,
                    tangent: [1.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                },
                Sample {
                    i: 0,
                    j: 1,
                    height: 3.0,
                    tangent: [1.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                },
            ],
            triangles: vec![[0, 1, 2]],
            lod_triangles: vec![],
            layers: 1,
            lowest: 0.0,
            unknown: 0,
            field: None,
        }
    }

    fn placed(position: [f32; 3], scale: [f32; 3], turn: Quat) -> PlacedTile {
        PlacedTile {
            room: "room".into(),
            instance: 1,
            asset: r"\engine\heightmap.hms".into(),
            position,
            turn,
            scale,
            tile: tile(),
        }
    }

    #[test]
    fn a_palette_entry_takes_its_anti_tiling_inputs() {
        let read = |derived: &str| {
            let text = format!(
                r"<Material><Derived>{derived}</Derived>
                <input><semantic>DiffuseMap</semantic><type>texture</type><value>art\a_d</value></input>
                <input><semantic>DiffuseMap2</semantic><type>texture</type><value>art\far_d</value></input>
                <input><semantic>UseDistantAntiTile</semantic><type>bool</type><value>True</value></input>
                <input><semantic>UvScaling</semantic><type>vector2</type><value>3,3</value></input>
                </Material>"
            );
            let mat = fmt_swtor::mat::Material::read(&text).expect("a material");
            layer_material(18, "dirt".into(), Some(&mat))
        };
        let anti = read("TerrainAntiTile");
        assert!(anti.anti_tile && anti.distant_anti_tile);
        assert_eq!(anti.diffuse.as_deref(), Some("/resources/art/a_d.dds"));
        assert_eq!(anti.distant.as_deref(), Some("/resources/art/far_d.dds"));
        assert_eq!(anti.uv_scale, [3.0, 3.0]);
        // The other shader never reads these inputs.
        let uber = read("Uber");
        assert!(!uber.anti_tile && !uber.distant_anti_tile);
        assert_eq!(uber.distant, None);
        // A name without a material keeps its id and draws nothing.
        let none = layer_material(4, "gone".into(), None);
        assert_eq!((none.id, none.diffuse, none.anti_tile), (4, None, false));
    }

    #[test]
    fn a_sample_is_placed_in_metres() {
        let p = placed([10.0, 0.0, -4.0], [1.0; 3], Quat::IDENTITY);
        let points = p.world_points();
        // (i, j) 1,0 at height 2 units. The 2 x 2 grid centres on point
        // (1, 1), so this sample sits on the position in x, 2 m back in z.
        assert_eq!(points[1], V3::new(10.0, 20.0, -6.0));
        assert_eq!(
            p.bounds(),
            Some((V3::new(8.0, 10.0, -6.0), V3::new(10.0, 30.0, -4.0)))
        );
    }

    #[test]
    fn scale_applies_before_the_move() {
        let p = placed([0.0; 3], [2.0; 3], Quat::IDENTITY);
        assert_eq!(p.world_points()[1], V3::new(0.0, 40.0, -4.0));
    }

    #[test]
    fn a_turn_rotates_the_grid() {
        let p = placed([0.0; 3], [1.0; 3], Quat::from_axis_degrees(V3::Y, 90.0));
        let at = p.world_points()[1];
        assert!((at - V3::new(-2.0, 20.0, 0.0)).length() < 1e-5, "{at:?}");
    }

    #[test]
    fn builds_a_renderer_ready_terrain_mesh() {
        let p = placed([10.0, 0.0, -4.0], [1.0; 3], Quat::IDENTITY);
        let mesh = p.to_mesh();
        assert_eq!(mesh.positions.len(), 3);
        assert_eq!(mesh.normals.len(), 3);
        assert_eq!(mesh.tangents.len(), 3);
        // Level ground Z-up normal [0, 0, 1] swizzles to Y-up [0, 1, 0].
        assert_eq!(mesh.normals[0], [0.0, 1.0, 0.0]);
        assert_eq!(mesh.uvs, vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        // Winding is flipped to counter-clockwise when viewed from +Y.
        assert_eq!(mesh.indices, vec![0, 2, 1]);
        assert_eq!(mesh.layers, 1);
        assert_eq!(mesh.positions[1], [10.0, 20.0, -6.0]);
    }

    /// A tile with a heightfield of `side` points a side, at grid origin
    /// `from` of the shared ground `ground`.
    fn field_tile(
        side: usize,
        from: (usize, usize),
        ground: impl Fn(usize, usize) -> f32,
        hole: impl Fn(usize, usize) -> bool,
    ) -> PlacedTile {
        let mut heights = Vec::new();
        let mut holes = vec![0u8; (side * side).div_ceil(8)];
        let mut any = false;
        for y in 0..side {
            for x in 0..side {
                heights.push(ground(from.0 + x, from.1 + y));
                let bit = x * side + y;
                if hole(x, y) {
                    any = true;
                } else {
                    holes[bit >> 3] |= 1 << (7 - (bit & 7));
                }
            }
        }
        let step = hms::SAMPLE_SPACING * GR2_TO_METRES;
        let mut tile = tile();
        tile.field = Some(hms::Field {
            flags: 0,
            width: side,
            depth: side,
            holes: any.then_some(holes),
            heights,
            layers: vec![0],
            weights: vec![255; (2 * side - 1) * (2 * side - 1)],
            colours: None,
            detail: vec![],
        });
        let mut placed = placed([0.0; 3], [1.0; 3], Quat::IDENTITY);
        placed.position = [from.0 as f32 * step, 0.0, from.1 as f32 * step];
        placed.tile = tile;
        placed
    }

    /// Ground with steps, so the levels' borders disagree by metres.
    fn rough(x: usize, y: usize) -> f32 {
        ((x * 7 + y * 13) % 11) as f32 * 0.3 + (y as f32 * 0.9).sin()
    }

    /// The heights the triangles that stand in the plane `x = plane` cover at
    /// `z`: the border walls of a tile.
    fn wall_span(mesh: &TerrainMesh, plane: f32, z: f32) -> Option<(f32, f32)> {
        let mut span: Option<(f32, f32)> = None;
        for t in mesh.indices.chunks_exact(3) {
            let p = [0, 1, 2].map(|k| mesh.positions[t[k] as usize]);
            if p.iter().any(|p| (p[0] - plane).abs() > 1e-3) {
                continue;
            }
            for k in 0..3 {
                let (a, b) = (p[k], p[(k + 1) % 3]);
                let (low, high) = if a[2] < b[2] { (a, b) } else { (b, a) };
                if low[2] <= z && z <= high[2] && high[2] - low[2] > 1e-4 {
                    let share = (z - low[2]) / (high[2] - low[2]);
                    let h = low[1] + (high[1] - low[1]) * share;
                    let (min, max) = span.unwrap_or((h, h));
                    span = Some((min.min(h), max.max(h)));
                }
            }
        }
        span
    }

    #[test]
    fn walls_close_the_gap_between_any_two_levels() {
        // 18 points a side: the last cell of a reduced level is shorter.
        let left = field_tile(18, (0, 0), rough, |_, _| false);
        let right = field_tile(18, (17, 0), rough, |_, _| false);
        let step = hms::SAMPLE_SPACING * GR2_TO_METRES;
        let (cx, cy) = right.grid_centre();
        let plane = (17.0 - cx) * step;
        let mut gaps_without = 0;
        for a in 0..3 {
            for b in 0..3 {
                let (left, right) = (left.to_draw_mesh(a), right.to_draw_mesh(b));
                for k in 0..170 {
                    let z = (0.05 + k as f32 * 0.1 - cy) * step;
                    let (la, ha) = wall_span(&left, plane, z).expect("a wall");
                    let (lb, hb) = wall_span(&right, plane, z).expect("a wall");
                    assert!(la <= hb && lb <= ha, "levels {a} and {b} at {z}");
                    gaps_without += usize::from((ha - hb).abs() > 0.01);
                }
            }
        }
        assert!(gaps_without > 100, "the borders disagree: {gaps_without}");
    }

    #[test]
    fn walls_look_out_and_keep_the_borders_shading() {
        let tile = field_tile(9, (0, 0), rough, |_, _| false);
        for lod in 0..3 {
            let (bare, drawn) = (tile.to_mesh_lod(lod), tile.to_draw_mesh(lod));
            // Only the drawn mesh has walls; the rest of it is the same.
            assert_eq!(drawn.indices[..bare.indices.len()], bare.indices[..]);
            assert_eq!(drawn.positions[..bare.positions.len()], bare.positions[..]);
            let segments = 4 * (8 >> lod);
            assert_eq!(drawn.indices.len() - bare.indices.len(), segments * 6);
            assert_eq!(drawn.positions.len() - bare.positions.len(), segments * 4);
            for t in drawn.indices[bare.indices.len()..].chunks_exact(3) {
                let [a, b, c] = [0, 1, 2].map(|k| V3::from_array(drawn.positions[t[k] as usize]));
                let face = (b - a).cross(c - a);
                let mut middle = (a + b + c) * (1.0 / 3.0);
                middle.y = 0.0;
                assert!(face.dot(middle) > 0.0, "a wall looks into the tile");
                assert!(face.y.abs() < 1e-3);
            }
            for v in bare.positions.len()..drawn.positions.len() {
                let p = drawn.positions[v];
                let top = (0..bare.positions.len())
                    .find(|&k| bare.positions[k][0] == p[0] && bare.positions[k][2] == p[2])
                    .expect("the border point above");
                assert_eq!(drawn.normals[v], bare.normals[top]);
                assert_eq!(drawn.tangents[v], bare.tangents[top]);
                assert_eq!(drawn.uvs[v], bare.uvs[top]);
            }
        }
    }

    /// The area seen from above that a mesh's level triangles cover.
    fn covered(mesh: &TerrainMesh) -> f32 {
        mesh.indices
            .chunks_exact(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|k| V3::from_array(mesh.positions[t[k] as usize]));
                (b - a).cross(c - a).y * 0.5
            })
            .sum()
    }

    #[test]
    fn holes_keep_their_shape_at_every_level_and_get_no_wall() {
        // A hole over the middle of the border at x = 0 and one inside.
        let hole = |x: usize, y: usize| (x < 3 && (6..10).contains(&y)) || (x, y) == (10, 11);
        let tile = field_tile(17, (0, 0), rough, hole);
        let full = covered(&tile.to_mesh_lod(0));
        let step = hms::SAMPLE_SPACING * GR2_TO_METRES;
        let (cx, cy) = tile.grid_centre();
        for lod in 0..3 {
            let ground = covered(&tile.to_mesh_lod(lod));
            assert!(
                (ground - full).abs() < 0.05,
                "level {lod}: {ground} against {full}"
            );
            let drawn = tile.to_draw_mesh(lod);
            let at = |y: f32| wall_span(&drawn, -cx * step, (y - cy) * step);
            assert!(at(4.5).is_some() && at(12.5).is_some());
            assert!(at(7.5).is_none(), "a wall across a hole at level {lod}");
        }
        // The points a hole's cell adds on its border lie on the lines of
        // the cells beside it, so the inside of the tile has no gap either.
        let mesh = tile.to_mesh_lod(2);
        for p in &mesh.positions[25..] {
            let (x, y) = (p[0] / step + cx, p[2] / step + cy);
            let (x, y) = (x.round() as usize, y.round() as usize);
            if x % 4 == 0 && y % 4 != 0 {
                let (low, share) = (y / 4 * 4, (y % 4) as f32 / 4.0);
                let line = rough(x, low) * (1.0 - share) + rough(x, low + 4) * share;
                assert!((p[1] - line * GR2_TO_METRES).abs() < 1e-2);
            }
        }
    }

    #[test]
    fn the_trailing_mesh_keeps_its_upright_walls_the_same_way_round() {
        // A level triangle and an upright one that wind alike in the file.
        let mut p = placed([0.0; 3], [1.0; 3], Quat::IDENTITY);
        p.tile.samples[1].height = 1.0;
        p.tile.samples[2].height = 1.0;
        let mut foot = p.tile.samples[0];
        foot.height = 0.0;
        p.tile.samples.push(foot);
        p.tile.triangles = vec![[0, 1, 2], [1, 0, 3]];
        assert_eq!(p.to_mesh().indices, [0, 2, 1, 1, 3, 0]);
    }

    #[test]
    fn own_levels_lie_on_the_ground_and_face_up() {
        let mut tile = field_tile(5, (0, 0), rough, |_, _| false);
        let corner = |i: u16, j: u16, drop: f32| hms::Sample {
            i,
            j,
            height: rough(usize::from(i), usize::from(j)) - drop,
            tangent: [1.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
        };
        // Two triangles over the whole tile and a wall's foot. The first
        // sample is used by no triangle.
        tile.tile.samples = vec![
            corner(2, 2, 0.0),
            corner(0, 0, 0.0),
            corner(4, 0, 0.0),
            corner(4, 4, 0.0),
            corner(0, 4, 0.0),
            corner(0, 0, 3.0),
        ];
        tile.tile.lod_triangles = vec![vec![[1, 2, 3], [1, 3, 4], [1, 4, 5]], vec![]];
        let mesh = tile.own_level_mesh(1).expect("a level");
        assert_eq!(mesh.positions.len(), 5, "only the samples it draws");
        let full = covered(&tile.to_mesh_lod(0));
        let own = covered(&mesh);
        assert!((own - full).abs() < 0.05, "{own} against {full}");
        assert!(tile.own_level_mesh(0).is_none());
        assert!(tile.own_level_mesh(2).is_none(), "an empty level");
        assert!(tile.own_level_mesh(3).is_none(), "a missing level");
        tile.tile.samples[3].height += 1.0;
        assert!(tile.own_level_mesh(1).is_none(), "a sample in the air");
    }

    /// The game's own reduced levels fit the heights of real tiles, and cover
    /// as much ground as the full grid.
    #[test]
    fn real_tiles_have_their_own_levels() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        for (name, area) in [
            ("korriban", "4611686022825732973"),
            ("ossus", "4611686358907337000"),
        ] {
            let (_, tiles, _) = area_tiles(&install, area).unwrap();
            let mut own = 0usize;
            // The corners drawn at full detail and at each reduced level.
            let (mut whole_area, mut drawn) = (0usize, [0usize; 3]);
            for t in &tiles {
                let levels: Vec<_> = (1..=3).filter_map(|l| t.own_level_mesh(l)).collect();
                if levels.len() < 3 {
                    continue;
                }
                own += 1;
                let full = t.to_mesh_lod(0);
                whole_area += full.indices.len();
                let ground = covered(&full).abs();
                // The game's reduced levels draw a hole a little smaller.
                let field = t.tile.field.as_ref().expect("a heightfield");
                let cell = hms::SAMPLE_SPACING * GR2_TO_METRES;
                let whole = ((field.width - 1) * (field.depth - 1)) as f32
                    * cell
                    * cell
                    * (t.scale[0] * t.scale[2]).abs();
                let most = if field.holes.is_some() {
                    whole / ground
                } else {
                    1.0
                };
                for (k, mesh) in levels.iter().enumerate() {
                    let share = covered(mesh) / ground;
                    assert!(
                        (0.97..most + 0.03).contains(&share),
                        "{name} tile {} level {}: {share}",
                        t.instance,
                        k + 1
                    );
                    // The border walls count too, so a small tile may save
                    // nothing.
                    drawn[k] += mesh.indices.len();
                    if mesh.indices.len() >= full.indices.len() {
                        println!(
                            "{name} tile {} level {}: {} by {} points, {} triangles against {}",
                            t.instance,
                            k + 1,
                            field.width,
                            field.depth,
                            mesh.indices.len() / 3,
                            full.indices.len() / 3
                        );
                    }
                }
            }
            println!("{name}: {whole_area} corners at full detail, {drawn:?} at the levels");
            assert!(drawn[0] < whole_area && drawn[1] < drawn[0] && drawn[2] < drawn[1]);
            println!(
                "{name}: {own} of {} tiles use their own levels",
                tiles.len()
            );
            assert!(
                own * 10 >= tiles.len() * 9,
                "{name}: {own} of {}",
                tiles.len()
            );
        }
    }

    /// Real neighbouring tiles, whose trailing meshes lie on their
    /// heightfields and whose walls close every pair of levels.
    #[test]
    fn real_tiles_read_and_join() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let (_, tiles, problems) = area_tiles(&install, "4611686358907337000").unwrap();
        assert!(tiles.len() > 100, "{} tiles, {problems:?}", tiles.len());
        let mut on_field = 0usize;
        let mut samples = 0usize;
        for t in &tiles {
            let f = t.tile.field.as_ref().expect("a heightfield");
            assert_eq!(t.tile.lod_triangles.len(), 3, "{}", t.instance);
            assert!(!t.tile.triangles.is_empty(), "{}", t.instance);
            for s in &t.tile.samples {
                let (x, y) = (usize::from(s.i), usize::from(s.j));
                assert!(x < f.width && y < f.depth);
                samples += 1;
                on_field += usize::from((s.height - f.height(x, y)).abs() < 0.01);
            }
        }
        // The others are the feet of the border walls.
        assert!(on_field * 100 > samples * 95, "{on_field} of {samples}");

        let step = hms::SAMPLE_SPACING * GR2_TO_METRES;
        let level =
            |t: &&PlacedTile| t.scale == [1.0; 3] && (t.turn.rotate(V3::X) - V3::X).length() < 1e-4;
        let mut checked = 0usize;
        'pairs: for a in tiles.iter().filter(level) {
            for b in tiles.iter().filter(level) {
                let (fa, fb) = (
                    a.tile.field.as_ref().unwrap(),
                    b.tile.field.as_ref().unwrap(),
                );
                let right = a.place((fa.width - 1) as f32, 0.0, 0.0);
                let left = b.place(0.0, 0.0, 0.0);
                if fa.depth != fb.depth || (right - left).length() > 1e-2 {
                    continue;
                }
                // The points where both tiles store the same border.
                let same = |y: usize| (fa.height(fa.width - 1, y) - fb.height(0, y)).abs() < 1e-3;
                for (la, lb) in [(0, 1), (1, 2), (0, 2), (2, 1)] {
                    let (ma, mb) = (a.to_draw_mesh(la), b.to_draw_mesh(lb));
                    for y in (4..fa.depth.saturating_sub(5)).step_by(3) {
                        if !(y - 4..=y + 5).all(same) {
                            continue;
                        }
                        let z = right.z + (y as f32 + 0.5) * step;
                        let spans = (wall_span(&ma, right.x, z), wall_span(&mb, left.x, z));
                        if let (Some((low_a, high_a)), Some((low_b, high_b))) = spans {
                            assert!(
                                low_a <= high_b && low_b <= high_a,
                                "{} and {} at {y}",
                                a.instance,
                                b.instance
                            );
                            checked += 1;
                        }
                    }
                }
                if checked > 1000 {
                    break 'pairs;
                }
            }
        }
        assert!(checked > 100, "{checked} border points");
    }
}
