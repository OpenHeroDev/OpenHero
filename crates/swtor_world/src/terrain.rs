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
        // The heightfield at the front of the tile is the terrain; the
        // trailing mesh's heights disagree with it at a quarter of the
        // points, by up to 130 m on Tython, and drew those as spikes.
        if let Some(field) = &self.tile.field {
            // LOD 0: step 1 (2 m cells); LOD 1: step 2 (4 m cells);
            // LOD 2+: step 4 (8 m cells).
            let step = match lod {
                0 => 1,
                1 => 2,
                _ => 4,
            };
            return self.field_mesh(field, step);
        }
        self.sample_mesh_lod(lod)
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

    /// The terrain as a regular grid from the tile's heightfield, every
    /// `step`th point (and the last), two triangles a cell, the tile's holes
    /// left open. Grid point `(x, y)` sits where the trailing mesh's sample
    /// `(i, j) = (x, y)` sat.
    fn field_mesh(&self, f: &hms::Field, step: usize) -> TerrainMesh {
        let step = step.max(1);
        let axis = |n: usize| {
            let mut v: Vec<usize> = (0..n).step_by(step).collect();
            if v.last() != Some(&(n - 1)) {
                v.push(n - 1);
            }
            v
        };
        let (xs, ys) = (axis(f.width), axis(f.depth));
        let spacing = hms::SAMPLE_SPACING;
        let mut positions = Vec::with_capacity(xs.len() * ys.len());
        let mut normals = Vec::with_capacity(positions.capacity());
        let mut tangents = Vec::with_capacity(positions.capacity());
        let mut uvs = Vec::with_capacity(positions.capacity());
        for &y in &ys {
            for &x in &xs {
                let h = f.height(x, y);
                positions.push(self.place(x as f32, h, y as f32).to_array());
                let n = self.field_normal(f, x, y);
                normals.push(n.to_array());
                let (x0, x1) = (x.saturating_sub(1), (x + 1).min(f.width - 1));
                let dx = (f.height(x1, y) - f.height(x0, y)) / ((x1 - x0).max(1) as f32 * spacing);
                let scale = V3::from_array(self.scale);
                let t = self
                    .turn
                    .rotate(V3::new(1.0, dx * scale.y / scale.x.max(1e-6), 0.0))
                    .normalized()
                    .unwrap_or(V3::new(1.0, 0.0, 0.0));
                tangents.push([t.x, t.y, t.z, 1.0]);
                uvs.push([
                    x as f32 / (f.width - 1) as f32,
                    y as f32 / (f.depth - 1) as f32,
                ]);
            }
        }
        let row = xs.len();
        let mut indices = Vec::new();
        for (cy, ys_pair) in ys.windows(2).enumerate() {
            for (cx, xs_pair) in xs.windows(2).enumerate() {
                let (x, x2, y, y2) = (xs_pair[0], xs_pair[1], ys_pair[0], ys_pair[1]);
                let a = (cy * row + cx) as u32; // (x, y)
                let b = ((cy + 1) * row + cx) as u32; // (x, y2)
                let c = (cy * row + cx + 1) as u32; // (x2, y)
                let d = ((cy + 1) * row + cx + 1) as u32; // (x2, y2)
                // Holes as STE2 reads them: the cell needs its two cross
                // corners, then each triangle its own third.
                if !(f.is_solid(x2, y) && f.is_solid(x, y2)) {
                    continue;
                }
                let mut tri = |p: u32, q: u32, r: u32| {
                    let (pa, pb, pc) = (
                        V3::from_array(positions[p as usize]),
                        V3::from_array(positions[q as usize]),
                        V3::from_array(positions[r as usize]),
                    );
                    let up = V3::from_array(normals[p as usize])
                        + V3::from_array(normals[q as usize])
                        + V3::from_array(normals[r as usize]);
                    if (pb - pa).cross(pc - pa).dot(up) < 0.0 {
                        indices.extend([p, r, q]);
                    } else {
                        indices.extend([p, q, r]);
                    }
                };
                if f.is_solid(x, y) {
                    tri(a, b, c);
                }
                if f.is_solid(x2, y2) {
                    tri(c, b, d);
                }
            }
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
        let mut indices = Vec::with_capacity(tris.len() * 3);
        for &[a, b, c] in tris {
            let (ia, ib, ic) = (usize::from(a), usize::from(b), usize::from(c));
            let pa = V3::from_array(positions[ia]);
            let pb = V3::from_array(positions[ib]);
            let pc = V3::from_array(positions[ic]);
            let face = (pb - pa).cross(pc - pa);
            let avg_n = V3::from_array(normals[ia])
                + V3::from_array(normals[ib])
                + V3::from_array(normals[ic]);
            if face.dot(avg_n) < 0.0 {
                indices.extend([u32::from(a), u32::from(c), u32::from(b)]);
            } else {
                indices.extend([u32::from(a), u32::from(b), u32::from(c)]);
            }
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
            let (diffuse, normal, gloss, uv_scale) = match &mat {
                Some(m) => (
                    m.texture("DiffuseMap").map(texture_path),
                    m.texture("RotationMap1").map(texture_path),
                    m.texture("GlossMap").map(texture_path),
                    m.vector::<2>("UvScaling", 1.0).unwrap_or([1.0, 1.0]),
                ),
                None => (None, None, None, [1.0, 1.0]),
            };
            TerrainLayerMaterial {
                id,
                name,
                diffuse,
                normal,
                gloss,
                uv_scale,
            }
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
}
