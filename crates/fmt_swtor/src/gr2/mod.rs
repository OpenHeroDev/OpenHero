//! `.gr2` models and skeletons, SWTOR's own geometry container (magic
//! `GAWB`, "BioWare Austin Geometry"; not the Granny SDK's format of the
//! same extension). Two versions are read.
//!
//! **Version 5.3** is what the live game ships: every one of the 133,111
//! `.gr2` files in a 2026 install is 5.3. It is version 4.3 (below) with
//! eight-byte offsets, and was worked out from real files:
//!
//! ```text
//! 0x00 "GAWB" | u32 5 | u32 3 | u32 offset of the BNRY section
//! 0x10 u32 cached offset count | u32 kind | u16 meshes | u16 materials
//!      u16 bones | u16 attachments
//! 0x20 bounding box minimum (4 floats) | 0x30 maximum (4 floats)
//! 0x40 u64 offset of the name of the model's level of detail schema, or 0
//! 0x50 u64 offsets: cached offsets | meshes | material names | bones | attachments
//! ```
//!
//! - **Mesh** (64 bytes): u64 name offset, i16 level of detail at 0x08 (0
//!   to 3, or a negative number for a mesh that is never drawn: -1 for
//!   collision, -2 for a portal, -3 for an occluder), u16 pieces at 0x0C,
//!   u16 used bones, u16 flags, u16 unknown, u16 vertex size, u32
//!   vertices at 0x18, u32 indices, then u64 offsets of its vertices,
//!   pieces, indices and bone list from 0x20.
//! - **Vertex**: the mesh's flags say which parts it holds (see [`flags`]),
//!   so two meshes with 32-byte vertices can be laid out differently: one
//!   skinned, one static with three UV sets.
//! - **Material names**, **bone-list rows** (32 bytes), **skeleton bones**
//!   (144 bytes: name, parent, four bytes of padding, the two matrices) and
//!   **attachments** (80 bytes) all hold u64 name offsets.
//!
//! Checked on real 5.3 files, sampled from every archive: props, collision
//! meshes, creatures, armour, waving banners and skeletons. On skinned
//! vertices the weights sum to 255 and the bone indices stay inside the
//! mesh's bone list; normals are unit length; the bone matrices give back
//! the stored inverse bind matrices. Where a mesh has both a second and a
//! third UV set, the two hold the same values in the hundreds, so they are
//! likely a projected coordinate rather than a texture UV ([verify]).
//!
//! **Version 4.3** is what the SWTOR Slicers wiki's "GR2 File Structure"
//! notes describe, written here in our own words. No real file of it is
//! left in the game, so it is kept for the tests and for older copies.
//!
//! All offsets are from the start of the file; strings are zero-terminated.
//!
//! ```text
//! 0x00 "GAWB" | u32 4 | u32 3 | u32 offset of the BNRY (collision) section
//! 0x10 u32 cached offset count | u32 kind (0 model, 1 model with cloth, 2 skeleton)
//!      u16 meshes | u16 materials | u16 bones | u16 attachments | 16 zero bytes
//! 0x30 bounding box (2 x 4 floats)
//! 0x50 u32 offsets: cached offsets | meshes | material names | bones | attachments
//! ```
//!
//! - **Mesh** (40 bytes): name, a float, u16 pieces, u16 used bones, u16
//!   flags, u16 vertex size, u32 vertices, u32 indices, then offsets of its
//!   vertices, pieces, indices and bone list.
//! - **Piece** (48 bytes): first face, face count, material index (-1 for
//!   none), an index, bounding box.
//! - **Vertex**: position (3 floats), then by size: 24 adds 8 bytes of
//!   packed normal/tangent and a half-float UV; 32 adds four bone weights,
//!   four bone indices, normal and tangent (4 bytes each), a UV; 36 and 40
//!   add a second and third UV.
//! - **Indices**: u16, three to a triangle.
//! - **Skeleton bone** (136 bytes): name, parent index (-1 for the root),
//!   two 4x4 matrices, row-major, for row vectors (translation in the last
//!   row): the bone relative to its parent, then the inverse bind matrix.
//!   The bone's world transform is its matrix times its parent's world,
//!   down from the root, and the stored inverse is the inverse of (world x
//!   a half turn about y): `diag(-1, 1, -1)`. Checked on every bone of 24
//!   real skeletons (128 bones) to within 0.001.
//! - **Attachment**: object name, bone name, a 4x4 matrix.
//! - **Mesh bone list**: name and 6 floats per bone the mesh uses.
//!
//! [verify] on real files: how the packed normals and tangents decode (read
//! here as bytes mapped to -1..1), and the bone list's floats.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    BadMagic,
    Version(u32, u32),
    Short { at: usize },
    VertexSize(u16),
    Name { at: usize },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Model,
    /// A model with cloth (a `.clo` file goes with it).
    Cloth,
    Skeleton,
    Other(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Bounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SkinnedVertex {
    pub position: [f32; 3],
    /// Up to three UV sets; unused ones are zero.
    pub uv: [[f32; 2]; 3],
    /// -1..1; zero where the vertex size has none.
    pub normal: [f32; 3],
    pub tangent: [f32; 4],
    /// Indices into the mesh's bone list, and weights summing to ~1.
    pub bones: [u8; 4],
    pub weights: [f32; 4],
    /// The vertex's four colour bytes, in the order the file stores them,
    /// or zero where the vertex has none. A vegetation model's green byte
    /// says how far the vertex sways in the wind.
    pub colour: [u8; 4],
}

/// Full skinned vertex layout (88 bytes). Alias preserved so existing callers
/// and character/rig code continue using `gr2::Vertex` without changes.
pub type Vertex = SkinnedVertex;

/// Compact vertex layout for unskinned static environment meshes (52 bytes
/// vs. 88 bytes for [`SkinnedVertex`]): omits bone indices, blend weights,
/// and secondary/tertiary UV sets.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StaticVertex {
    pub position: [f32; 3],
    /// Primary UV set; zero where the vertex size has none.
    pub uv: [f32; 2],
    /// -1..1; zero where the vertex size has none.
    pub normal: [f32; 3],
    pub tangent: [f32; 4],
    /// The vertex's four colour bytes, in the order the file stores them,
    /// or zero where the vertex has none. A vegetation model's green byte
    /// says how far the vertex sways in the wind.
    pub colour: [u8; 4],
}

impl From<&SkinnedVertex> for StaticVertex {
    fn from(v: &SkinnedVertex) -> Self {
        Self {
            position: v.position,
            uv: v.uv[0],
            normal: v.normal,
            tangent: v.tangent,
            colour: v.colour,
        }
    }
}

impl From<&StaticVertex> for SkinnedVertex {
    fn from(v: &StaticVertex) -> Self {
        Self {
            position: v.position,
            uv: [v.uv, [0.0; 2], [0.0; 2]],
            normal: v.normal,
            tangent: v.tangent,
            bones: [0; 4],
            weights: [0.0; 4],
            colour: v.colour,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub first_face: u32,
    pub faces: u32,
    /// Into `Model::materials`.
    pub material: Option<u32>,
    pub bounds: Bounds,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub name: String,
    pub vertex_size: u16,
    pub vertices: Vec<Vertex>,
    /// Three to a triangle.
    pub indices: Vec<u16>,
    pub pieces: Vec<Piece>,
    /// Bones this mesh is skinned to, by name (`Vertex::bones` index these).
    pub bones: Vec<String>,
}

/// Compact unskinned mesh storing [`StaticVertex`] rows instead of full
/// [`SkinnedVertex`] rows. Secondary and tertiary UV sets are stored only when
/// present in the source mesh (zero heap overhead for single-UV static props).
#[derive(Debug, Clone, PartialEq)]
pub struct StaticMesh {
    pub name: String,
    pub vertex_size: u16,
    pub vertices: Vec<StaticVertex>,
    pub uv1: Vec<[f32; 2]>,
    pub uv2: Vec<[f32; 2]>,
    /// Three to a triangle.
    pub indices: Vec<u16>,
    pub pieces: Vec<Piece>,
}

/// Compact unskinned model loaded with [`read_static`].
#[derive(Debug, Clone, PartialEq)]
pub struct StaticModel {
    pub kind: Kind,
    pub bounds: Bounds,
    pub meshes: Vec<StaticMesh>,
    /// Material names, as `.mat` files name them.
    pub materials: Vec<String>,
    pub attachments: Vec<Attachment>,
}

/// A mesh's faces that share one material, ready to be drawn on its own:
/// SWTOR splits a model's parts by material, so a floor plate and its lit
/// strip are two pieces of one mesh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submesh {
    /// Into `Model::materials`, where the face's piece names one.
    pub material: Option<u32>,
    /// Triangles: three vertex indices each.
    pub indices: Vec<u16>,
}

fn build_submeshes(indices: &[u16], pieces: &[Piece]) -> Vec<Submesh> {
    let faces = indices.len() / 3;
    if faces == 0 {
        return Vec::new();
    }
    let mut material: Vec<Option<u32>> = vec![None; faces];
    // A model whose file binds no materials still draws its pieces as
    // its groups, in order: an NPC's head (`head_nautolan_bfa_non_a01`)
    // keeps its eyeballs in its second piece, which its index gives the
    // eye material.
    let unbound = pieces.len() > 1 && pieces.iter().all(|p| p.material.is_none());
    for (at, piece) in pieces.iter().enumerate() {
        let start = (piece.first_face as usize).min(faces);
        let end = start.saturating_add(piece.faces as usize).min(faces);
        let group = if unbound {
            Some(at as u32)
        } else {
            piece.material
        };
        for slot in &mut material[start..end] {
            *slot = group;
        }
    }
    let mut out: Vec<Submesh> = Vec::new();
    for (face, at) in material.into_iter().enumerate() {
        let tri = &indices[face * 3..face * 3 + 3];
        match out.last_mut() {
            Some(last) if last.material == at => last.indices.extend_from_slice(tri),
            _ => out.push(Submesh {
                material: at,
                indices: tri.to_vec(),
            }),
        }
    }
    out
}

impl Mesh {
    /// The mesh's faces grouped by the material their piece names, in face
    /// order: consecutive faces of one material become one [`Submesh`]. A
    /// face no piece covers keeps no material, and pieces that are missing,
    /// short or overlapping still draw every face once, in order, so a bad
    /// file loses nothing and draws nothing twice.
    pub fn submeshes(&self) -> Vec<Submesh> {
        build_submeshes(&self.indices, &self.pieces)
    }
}

impl StaticMesh {
    /// The mesh's faces grouped by the material their piece names, matching
    /// [`Mesh::submeshes`] identically.
    pub fn submeshes(&self) -> Vec<Submesh> {
        build_submeshes(&self.indices, &self.pieces)
    }

    /// Converts a full [`Mesh`] into a compact [`StaticMesh`], dropping bone
    /// indices/weights and keeping `uv1`/`uv2` only when non-zero.
    pub fn from_mesh(mesh: &Mesh) -> Self {
        let has_uv1 = mesh.vertices.iter().any(|v| v.uv[1] != [0.0, 0.0]);
        let has_uv2 = mesh.vertices.iter().any(|v| v.uv[2] != [0.0, 0.0]);
        let vertices = mesh.vertices.iter().map(StaticVertex::from).collect();
        let uv1 = if has_uv1 {
            mesh.vertices.iter().map(|v| v.uv[1]).collect()
        } else {
            Vec::new()
        };
        let uv2 = if has_uv2 {
            mesh.vertices.iter().map(|v| v.uv[2]).collect()
        } else {
            Vec::new()
        };
        Self {
            name: mesh.name.clone(),
            vertex_size: mesh.vertex_size,
            vertices,
            uv1,
            uv2,
            indices: mesh.indices.clone(),
            pieces: mesh.pieces.clone(),
        }
    }

    /// Expands this [`StaticMesh`] back into a full unskinned [`Mesh`].
    pub fn to_mesh(&self) -> Mesh {
        let vertices = self
            .vertices
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let mut out = SkinnedVertex::from(v);
                if let Some(&u1) = self.uv1.get(i) {
                    out.uv[1] = u1;
                }
                if let Some(&u2) = self.uv2.get(i) {
                    out.uv[2] = u2;
                }
                out
            })
            .collect();
        Mesh {
            name: self.name.clone(),
            vertex_size: self.vertex_size,
            vertices,
            indices: self.indices.clone(),
            pieces: self.pieces.clone(),
            bones: Vec::new(),
        }
    }
}

impl StaticModel {
    /// Converts a full [`Model`] into a compact [`StaticModel`].
    pub fn from_model(model: &Model) -> Self {
        Self {
            kind: model.kind,
            bounds: model.bounds,
            meshes: model.meshes.iter().map(StaticMesh::from_mesh).collect(),
            materials: model.materials.clone(),
            attachments: model.attachments.clone(),
        }
    }

    /// Expands this [`StaticModel`] back into a full unskinned [`Model`].
    pub fn to_model(&self) -> Model {
        Model {
            kind: self.kind,
            bounds: self.bounds,
            meshes: self.meshes.iter().map(StaticMesh::to_mesh).collect(),
            materials: self.materials.clone(),
            skeleton: Vec::new(),
            attachments: self.attachments.clone(),
        }
    }
}

/// A 4x4 matrix, row-major, for row vectors (`v * m`).
pub type Mat4 = [[f32; 4]; 4];

#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    pub name: String,
    pub parent: Option<u32>,
    /// The bone relative to its parent.
    pub local: Mat4,
    /// The inverse bind matrix, as stored (see the module notes).
    pub inverse_bind: Mat4,
}

/// The half turn about y that stored inverse bind matrices include.
pub const HALF_TURN_Y: Mat4 = [
    [-1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, -1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            out[i][j] = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

/// A general 4x4 inverse (Gauss-Jordan with pivoting); `None` if singular.
pub fn inverse(m: &Mat4) -> Option<Mat4> {
    let mut a = [[0.0f32; 8]; 4];
    for i in 0..4 {
        a[i][..4].copy_from_slice(&m[i]);
        a[i][4 + i] = 1.0;
    }
    for c in 0..4 {
        let p = (c..4).max_by(|&x, &y| a[x][c].abs().total_cmp(&a[y][c].abs()))?;
        a.swap(c, p);
        let pv = a[c][c];
        if pv.abs() < 1e-12 {
            return None;
        }
        a[c].iter_mut().for_each(|x| *x /= pv);
        for r in 0..4 {
            if r != c {
                let f = a[r][c];
                let row = a[c];
                a[r].iter_mut().zip(row).for_each(|(x, y)| *x -= f * y);
            }
        }
    }
    let mut out = [[0.0; 4]; 4];
    for i in 0..4 {
        out[i].copy_from_slice(&a[i][4..]);
    }
    Some(out)
}

impl Model {
    /// Each bone's world transform: its matrix times its parent's world.
    /// Bones are listed parents first, as the files keep them.
    pub fn world_transforms(&self) -> Vec<Mat4> {
        let mut out: Vec<Mat4> = Vec::with_capacity(self.skeleton.len());
        for b in &self.skeleton {
            let w = match b.parent.and_then(|p| out.get(p as usize)) {
                Some(parent) => mul(&b.local, parent),
                None => b.local,
            };
            out.push(w);
        }
        out
    }

    /// Every bone's world transform with some bones posed: `key` gives a
    /// bone's local turn and offset from its parent (in the skeleton's own
    /// space and unit, as [`crate::jba::Jba::skeleton_pose_at`] gives
    /// them), and bones it has none for keep their rest pose.
    pub fn posed(
        &self,
        key: &dyn Fn(&str) -> Option<(crate::math::Quat, crate::math::V3)>,
    ) -> Vec<Mat4> {
        use crate::math::V3;
        let mut out: Vec<Mat4> = Vec::with_capacity(self.skeleton.len());
        for b in &self.skeleton {
            let local = match key(&b.name) {
                // For row vectors each row is the turned axis.
                Some((q, t)) => {
                    let row = |v: V3, w: f32| [v.x, v.y, v.z, w];
                    [
                        row(q.rotate(V3::X), 0.0),
                        row(q.rotate(V3::Y), 0.0),
                        row(q.rotate(V3::Z), 0.0),
                        row(t, 1.0),
                    ]
                }
                None => b.local,
            };
            let w = match b.parent.and_then(|p| out.get(p as usize)) {
                Some(parent) => mul(&local, parent),
                None => local,
            };
            out.push(w);
        }
        out
    }

    /// The largest difference between a stored inverse bind matrix and the
    /// one the bones' own matrices give: near zero for a well-read skeleton.
    pub fn skeleton_mismatch(&self) -> f32 {
        self.world_transforms()
            .iter()
            .zip(&self.skeleton)
            .filter_map(|(w, b)| {
                let expected = inverse(&mul(w, &HALF_TURN_Y))?;
                Some(
                    expected
                        .iter()
                        .flatten()
                        .zip(b.inverse_bind.iter().flatten())
                        .map(|(x, y)| (x - y).abs())
                        .fold(0.0, f32::max),
                )
            })
            .fold(0.0, f32::max)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub bone: String,
    pub matrix: [f32; 16],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub kind: Kind,
    pub bounds: Bounds,
    pub meshes: Vec<Mesh>,
    /// Material names, as `.mat` files name them.
    pub materials: Vec<String>,
    /// Filled for a skeleton file.
    pub skeleton: Vec<Bone>,
    pub attachments: Vec<Attachment>,
}

struct R<'a>(&'a [u8]);

impl R<'_> {
    fn bytes(&self, at: usize, n: usize) -> Result<&[u8], Error> {
        self.0.get(at..at + n).ok_or(Error::Short { at })
    }
    fn u16(&self, at: usize) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.bytes(at, 2)?.try_into().unwrap()))
    }
    fn u32(&self, at: usize) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.bytes(at, 4)?.try_into().unwrap()))
    }
    fn i32(&self, at: usize) -> Result<i32, Error> {
        Ok(self.u32(at)? as i32)
    }
    fn u64(&self, at: usize) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.bytes(at, 8)?.try_into().unwrap()))
    }
    /// A file offset: four bytes in version 4.3, eight in version 5.3.
    fn offset(&self, at: usize, wide: bool) -> Result<usize, Error> {
        if wide {
            usize::try_from(self.u64(at)?).map_err(|_| Error::Short { at })
        } else {
            Ok(self.u32(at)? as usize)
        }
    }
    fn f32(&self, at: usize) -> Result<f32, Error> {
        Ok(f32::from_bits(self.u32(at)?))
    }
    fn f16(&self, at: usize) -> Result<f32, Error> {
        Ok(half(self.u16(at)?))
    }
    fn string(&self, at: usize) -> Result<String, Error> {
        let rest = self.0.get(at..).ok_or(Error::Short { at })?;
        let end = rest
            .iter()
            .position(|b| *b == 0)
            .ok_or(Error::Name { at })?;
        String::from_utf8(rest[..end].to_vec()).map_err(|_| Error::Name { at })
    }
    fn bounds(&self, at: usize) -> Result<Bounds, Error> {
        let f = |i: usize| self.f32(at + i * 4);
        Ok(Bounds {
            min: [f(0)?, f(1)?, f(2)?],
            max: [f(4)?, f(5)?, f(6)?],
        })
    }
}

/// An IEEE half float, decoded via IEEE-754 bit manipulation.
#[inline]
pub fn half(h: u16) -> f32 {
    let sign = ((h & 0x8000) as u32) << 16;
    let exp = ((h >> 10) & 0x1F) as u32;
    let frac = (h & 0x3FF) as u32;
    let bits = match exp {
        0 => {
            if frac == 0 {
                sign
            } else {
                // Subnormal half -> normal f32.
                let mut f = frac;
                let mut e: u32 = 127 - 14;
                while (f & 0x400) == 0 {
                    f <<= 1;
                    e -= 1;
                }
                sign | (e << 23) | ((f & 0x3FF) << 13)
            }
        }
        31 => sign | 0x7F80_0000 | (frac << 13),
        e => sign | ((e + 112) << 23) | (frac << 13),
    };
    f32::from_bits(bits)
}

/// A packed byte, 0..255, as -1..1.
fn unorm_signed(b: u8) -> f32 {
    b as f32 / 127.5 - 1.0
}

impl Model {
    /// Checks that would catch a misread layout: indices that point past
    /// the vertices, vertices outside the model's own bounds, normals that
    /// aren't about unit length, pieces that don't add up to the mesh.
    /// Empty means it all hangs together.
    pub fn problems(&self) -> Vec<String> {
        let mut out = vec![];
        let slack = 0.01
            + (0..3)
                .map(|i| self.bounds.max[i] - self.bounds.min[i])
                .fold(0.0f32, f32::max)
                * 0.01;
        for m in &self.meshes {
            if let Some(i) = m.indices.iter().find(|i| **i as usize >= m.vertices.len()) {
                out.push(format!(
                    "{}: index {i} past {} vertices",
                    m.name,
                    m.vertices.len()
                ));
            }
            let outside = m
                .vertices
                .iter()
                .filter(|v| {
                    (0..3).any(|i| {
                        v.position[i] < self.bounds.min[i] - slack
                            || v.position[i] > self.bounds.max[i] + slack
                    })
                })
                .count();
            if outside > 0 {
                out.push(format!("{}: {outside} vertices outside the bounds", m.name));
            }
            if m.vertex_size >= 24 {
                let off = m
                    .vertices
                    .iter()
                    .filter(|v| {
                        let l = v.normal.iter().map(|x| x * x).sum::<f32>().sqrt();
                        !(0.9..=1.1).contains(&l)
                    })
                    .count();
                if off * 20 > m.vertices.len() {
                    out.push(format!(
                        "{}: {off} of {} normals not unit length",
                        m.name,
                        m.vertices.len()
                    ));
                }
            }
            let faces: u32 = m.pieces.iter().map(|p| p.faces).sum();
            if faces as usize != m.indices.len() / 3 {
                out.push(format!(
                    "{}: pieces hold {faces} faces, the mesh {}",
                    m.name,
                    m.indices.len() / 3
                ));
            }
            if let Some(p) = m.pieces.iter().find(|p| {
                p.material
                    .is_some_and(|i| i as usize >= self.materials.len())
            }) {
                out.push(format!(
                    "{}: piece material {:?} of {}",
                    m.name,
                    p.material,
                    self.materials.len()
                ));
            }
        }
        out
    }
}

/// The parts of a `.gr2`'s header both readers need.
struct Header {
    /// Version 5.3: every offset in the file is eight bytes, and the
    /// records that hold offsets are laid out for that (see the module
    /// notes). Version 4.3 uses four-byte offsets.
    wide: bool,
    kind: Kind,
    meshes: usize,
    materials: usize,
    bones: usize,
    attachments: usize,
    bounds: Bounds,
    mesh_at: usize,
    material_at: usize,
    bones_at: usize,
    attach_at: usize,
}

fn header(r: &R) -> Result<Header, Error> {
    if r.bytes(0, 4)? != b"GAWB" {
        return Err(Error::BadMagic);
    }
    let (major, minor) = (r.u32(4)?, r.u32(8)?);
    let wide = match (major, minor) {
        (4, 3) => false,
        (5, 3) => true,
        _ => return Err(Error::Version(major, minor)),
    };
    // Version 5.3 moved the bounding box up to 0x20 and made the five
    // table offsets eight bytes each, starting at 0x50.
    let (bounds_at, offsets_at, step) = if wide {
        (0x20, 0x58, 8)
    } else {
        (0x30, 0x54, 4)
    };
    Ok(Header {
        wide,
        kind: match r.u32(0x14)? {
            0 => Kind::Model,
            1 => Kind::Cloth,
            2 => Kind::Skeleton,
            n => Kind::Other(n),
        },
        meshes: r.u16(0x18)? as usize,
        materials: r.u16(0x1A)? as usize,
        bones: r.u16(0x1C)? as usize,
        attachments: r.u16(0x1E)? as usize,
        bounds: r.bounds(bounds_at)?,
        mesh_at: r.offset(offsets_at, wide)?,
        material_at: r.offset(offsets_at + step, wide)?,
        bones_at: r.offset(offsets_at + 2 * step, wide)?,
        attach_at: r.offset(offsets_at + 3 * step, wide)?,
    })
}

/// The material names a `.gr2` gives its meshes, read on their own: the
/// count in the header and the name table it points at, and nothing else.
/// A sweep over every area the game names needs these names, and reading
/// [`read`]'s way to them would parse every vertex the areas place.
pub fn materials(file: &[u8]) -> Result<Vec<String>, Error> {
    let r = R(file);
    let header = header(&r)?;
    let mut names = Vec::with_capacity(header.materials.min(64));
    for i in 0..header.materials {
        if header.material_at == 0 {
            break;
        }
        let step = if header.wide { 8 } else { 4 };
        names.push(r.string(r.offset(header.material_at + i * step, header.wide)?)?);
    }
    Ok(names)
}

/// What a `.gr2` says about its levels of detail.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Detail {
    /// The schema the model names (see [`crate::lod_schema`]), as stored.
    pub schema: Option<String>,
    /// Each mesh's level, in the order of [`Model::meshes`]: 0 to 3, or a
    /// negative number for a mesh the game never draws.
    pub levels: Vec<i16>,
}

/// Reads a `.gr2`'s levels of detail on their own, from the header and the
/// mesh records. The start of the file is enough for nearly every model. When
/// `file` stops before something this needs, it fails, and the caller can try
/// again with more of the file. Version 4.3 files get level 0 for every mesh.
pub fn detail(file: &[u8]) -> Result<Detail, Error> {
    let r = R(file);
    let header = header(&r)?;
    if !header.wide || header.mesh_at == 0 {
        return Ok(Detail {
            schema: None,
            levels: vec![0; header.meshes],
        });
    }
    let schema = match r.offset(0x40, true)? {
        0 => None,
        at => {
            let rest = file.get(at..).ok_or(Error::Short { at })?;
            let end = rest
                .iter()
                .position(|b| *b == 0)
                .ok_or(Error::Name { at })?;
            Some(String::from_utf8_lossy(&rest[..end]).into_owned())
        }
    };
    let levels = (0..header.meshes)
        .map(|m| r.u16(header.mesh_at + m * 0x40 + 8).map(|l| l as i16))
        .collect::<Result<Vec<i16>, Error>>()?;
    Ok(Detail { schema, levels })
}

pub fn read(file: &[u8]) -> Result<Model, Error> {
    let r = R(file);
    let header = header(&r)?;
    let materials = materials(file)?;

    let wide = header.wide;
    let mut skeleton = vec![];
    if header.bones_at != 0 {
        // A bone record is 136 bytes in version 4.3 (a four-byte name
        // offset, the parent, two matrices) and 144 in version 5.3 (an
        // eight-byte name offset, the parent, four bytes of padding, the
        // same two matrices).
        let (size, parent_at, matrices_at) = if wide { (144, 8, 16) } else { (136, 4, 8) };
        for i in 0..header.bones {
            let at = header.bones_at + i * size;
            let parent = r.i32(at + parent_at)?;
            let matrix = |base: usize| -> Result<Mat4, Error> {
                let mut m = [[0f32; 4]; 4];
                for (k, v) in m.iter_mut().flatten().enumerate() {
                    *v = r.f32(base + k * 4)?;
                }
                Ok(m)
            };
            skeleton.push(Bone {
                name: r.string(r.offset(at, wide)?)?,
                parent: (parent >= 0).then_some(parent as u32),
                local: matrix(at + matrices_at)?,
                inverse_bind: matrix(at + matrices_at + 64)?,
            });
        }
    }

    let mut attachments = vec![];
    if header.attach_at != 0 {
        // An attachment is two name offsets and a matrix: 72 bytes in
        // version 4.3 and 80 in version 5.3.
        let step = if wide { 8 } else { 4 };
        for i in 0..header.attachments {
            let at = header.attach_at + i * (2 * step + 64);
            let mut matrix = [0f32; 16];
            for (k, v) in matrix.iter_mut().enumerate() {
                *v = r.f32(at + 2 * step + k * 4)?;
            }
            attachments.push(Attachment {
                name: r.string(r.offset(at, wide)?)?,
                bone: r.string(r.offset(at + step, wide)?)?,
                matrix,
            });
        }
    }

    let mut meshes = Vec::with_capacity(header.meshes);
    if header.mesh_at != 0 {
        for m in 0..header.meshes {
            let size = if wide { 0x40 } else { 40 };
            meshes.push(read_mesh(&r, header.mesh_at + m * size, wide)?);
        }
    }
    Ok(Model {
        kind: header.kind,
        bounds: header.bounds,
        meshes,
        materials,
        skeleton,
        attachments,
    })
}

/// Reads a `.gr2` file directly into a compact [`StaticModel`] using
/// [`StaticVertex`] rows, skipping skeleton/bone tables and avoiding the
/// 88-byte [`SkinnedVertex`] allocation for static environment props.
pub fn read_static(file: &[u8]) -> Result<StaticModel, Error> {
    let r = R(file);
    let header = header(&r)?;
    let materials = materials(file)?;

    let wide = header.wide;
    let mut attachments = vec![];
    if header.attach_at != 0 {
        let step = if wide { 8 } else { 4 };
        for i in 0..header.attachments {
            let at = header.attach_at + i * (2 * step + 64);
            let mut matrix = [0f32; 16];
            for (k, v) in matrix.iter_mut().enumerate() {
                *v = r.f32(at + 2 * step + k * 4)?;
            }
            attachments.push(Attachment {
                name: r.string(r.offset(at, wide)?)?,
                bone: r.string(r.offset(at + step, wide)?)?,
                matrix,
            });
        }
    }

    let mut meshes = Vec::with_capacity(header.meshes);
    if header.mesh_at != 0 {
        let size = if wide { 0x40 } else { 40 };
        for m in 0..header.meshes {
            meshes.push(read_static_mesh(&r, header.mesh_at + m * size, wide)?);
        }
    }
    Ok(StaticModel {
        kind: header.kind,
        bounds: header.bounds,
        meshes,
        materials,
        attachments,
    })
}

/// Where each part of a vertex sits, in bytes from the vertex's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct VertexLayout {
    /// Four weight bytes, then four bone index bytes.
    skin: Option<usize>,
    normal: Option<usize>,
    tangent: Option<usize>,
    /// Up to three UV sets, each two half floats.
    uv: [Option<usize>; 3],
    /// Where its four colour bytes start, when it has them.
    colour: Option<usize>,
    /// The bytes these parts add up to, position included.
    size: usize,
}

/// Mesh flag bits in version 5.3. Each bit says the vertex carries one
/// part, and the parts follow the position in this order: skin, normal,
/// tangent, colour, first UV, second UV, third UV. Bit 0x8 is set with the
/// normal and tangent and adds no bytes of its own. The colour is four
/// bytes, kept as stored in [`Vertex::colour`].
pub mod flags {
    pub const POSITION: u16 = 0x1;
    pub const NORMAL: u16 = 0x2;
    pub const TANGENT: u16 = 0x4;
    pub const COLOUR: u16 = 0x10;
    pub const UV0: u16 = 0x20;
    pub const UV1: u16 = 0x40;
    pub const UV2: u16 = 0x80;
    pub const SKIN: u16 = 0x100;
}

impl VertexLayout {
    /// A version 5.3 vertex, from its mesh's flags. Checked against
    /// 12,000 real meshes: the flags' parts always add up to the stored
    /// vertex size, which is 12, 24, 28, 32, 36 or 40 bytes.
    fn from_flags(bits: u16) -> VertexLayout {
        let mut layout = VertexLayout::default();
        let mut at = 12;
        let mut take = |bit: u16, bytes: usize| {
            (bits & bit != 0).then(|| {
                let here = at;
                at += bytes;
                here
            })
        };
        layout.skin = take(flags::SKIN, 8);
        layout.normal = take(flags::NORMAL, 4);
        layout.tangent = take(flags::TANGENT, 4);
        layout.colour = take(flags::COLOUR, 4);
        layout.uv = [
            take(flags::UV0, 4),
            take(flags::UV1, 4),
            take(flags::UV2, 4),
        ];
        layout.size = at;
        layout
    }

    /// A version 4.3 vertex, from its size alone.
    fn from_size(size: u16) -> Option<VertexLayout> {
        let size_bytes = size as usize;
        Some(match size {
            12 => VertexLayout {
                size: 12,
                ..Default::default()
            },
            24 => VertexLayout {
                normal: Some(12),
                tangent: Some(16),
                uv: [Some(20), None, None],
                size: 24,
                ..Default::default()
            },
            32 | 36 | 40 => {
                let mut uv = [None; 3];
                for (s, slot) in uv.iter_mut().enumerate().take((size_bytes - 28) / 4) {
                    *slot = Some(28 + s * 4);
                }
                VertexLayout {
                    skin: Some(12),
                    normal: Some(20),
                    tangent: Some(24),
                    uv,
                    colour: None,
                    size: size_bytes,
                }
            }
            _ => return None,
        })
    }
}

fn read_mesh(r: &R, at: usize, wide: bool) -> Result<Mesh, Error> {
    // Version 4.3's mesh record is 40 bytes of four-byte offsets. Version
    // 5.3's is 64 bytes: an eight-byte name offset, the level of detail
    // (which `detail` reads), the counts and flags from 0x0C, the vertex
    // and index counts at 0x18, then four eight-byte offsets from 0x20.
    let (counts_at, sizes_at, offsets_at, step) = if wide {
        (0x0C, 0x18, 0x20, 8)
    } else {
        (8, 16, 24, 4)
    };
    let name = r.string(r.offset(at, wide)?)?;
    let n_pieces = r.u16(at + counts_at)? as usize;
    let n_used_bones = r.u16(at + counts_at + 2)? as usize;
    let mesh_flags = r.u16(at + counts_at + 4)?;
    let vertex_size = r.u16(at + counts_at + if wide { 8 } else { 6 })?;
    let n_vertices = r.u32(at + sizes_at)? as usize;
    let n_indices = r.u32(at + sizes_at + 4)? as usize;
    let vertices_at = r.offset(at + offsets_at, wide)?;
    let pieces_at = r.offset(at + offsets_at + step, wide)?;
    let indices_at = r.offset(at + offsets_at + 2 * step, wide)?;
    let bones_at = r.offset(at + offsets_at + 3 * step, wide)?;
    let layout = if wide {
        Some(VertexLayout::from_flags(mesh_flags)).filter(|l| l.size == vertex_size as usize)
    } else {
        VertexLayout::from_size(vertex_size)
    };
    let Some(layout) = layout else {
        return Err(Error::VertexSize(vertex_size));
    };
    let mut vertices = Vec::with_capacity(n_vertices.min(1 << 20));
    for i in 0..n_vertices {
        let v = vertices_at + i * vertex_size as usize;
        let mut out = Vertex {
            position: [r.f32(v)?, r.f32(v + 4)?, r.f32(v + 8)?],
            ..Default::default()
        };
        if let Some(s) = layout.skin {
            let w = r.bytes(v + s, 4)?;
            out.weights = [w[0], w[1], w[2], w[3]].map(|x| x as f32 / 255.0);
            out.bones.copy_from_slice(r.bytes(v + s + 4, 4)?);
        }
        if let Some(n) = layout.normal {
            let n = r.bytes(v + n, 4)?;
            out.normal = [unorm_signed(n[0]), unorm_signed(n[1]), unorm_signed(n[2])];
        }
        if let Some(t) = layout.tangent {
            let t = r.bytes(v + t, 4)?;
            out.tangent = [
                unorm_signed(t[0]),
                unorm_signed(t[1]),
                unorm_signed(t[2]),
                unorm_signed(t[3]),
            ];
        }
        if let Some(c) = layout.colour {
            out.colour.copy_from_slice(r.bytes(v + c, 4)?);
        }
        for (set, uv_at) in layout.uv.iter().enumerate() {
            if let Some(u) = uv_at {
                out.uv[set] = [r.f16(v + u)?, r.f16(v + u + 2)?];
            }
        }
        vertices.push(out);
    }
    let mut indices = Vec::with_capacity(n_indices);
    for i in 0..n_indices {
        indices.push(r.u16(indices_at + i * 2)?);
    }
    let mut pieces = Vec::with_capacity(n_pieces);
    for p in 0..n_pieces {
        let at = pieces_at + p * 48;
        let material = r.i32(at + 8)?;
        pieces.push(Piece {
            first_face: r.u32(at)?,
            faces: r.u32(at + 4)?,
            material: (material >= 0).then_some(material as u32),
            bounds: r.bounds(at + 16)?,
        });
    }
    // A bone-list row is a name offset and six floats: 28 bytes in
    // version 4.3 and 32 in version 5.3.
    let mut bones = Vec::with_capacity(n_used_bones);
    if bones_at != 0 {
        for b in 0..n_used_bones {
            bones.push(r.string(r.offset(bones_at + b * (step + 24), wide)?)?);
        }
    }
    Ok(Mesh {
        name,
        vertex_size,
        vertices,
        indices,
        pieces,
        bones,
    })
}

fn read_static_mesh(r: &R, at: usize, wide: bool) -> Result<StaticMesh, Error> {
    let (counts_at, sizes_at, offsets_at, step) = if wide {
        (0x0C, 0x18, 0x20, 8)
    } else {
        (8, 16, 24, 4)
    };
    let name = r.string(r.offset(at, wide)?)?;
    let n_pieces = r.u16(at + counts_at)? as usize;
    let mesh_flags = r.u16(at + counts_at + 4)?;
    let vertex_size = r.u16(at + counts_at + if wide { 8 } else { 6 })?;
    let n_vertices = r.u32(at + sizes_at)? as usize;
    let n_indices = r.u32(at + sizes_at + 4)? as usize;
    let vertices_at = r.offset(at + offsets_at, wide)?;
    let pieces_at = r.offset(at + offsets_at + step, wide)?;
    let indices_at = r.offset(at + offsets_at + 2 * step, wide)?;
    let layout = if wide {
        Some(VertexLayout::from_flags(mesh_flags)).filter(|l| l.size == vertex_size as usize)
    } else {
        VertexLayout::from_size(vertex_size)
    };
    let Some(layout) = layout else {
        return Err(Error::VertexSize(vertex_size));
    };
    let cap = n_vertices.min(1 << 20);
    let mut vertices = Vec::with_capacity(cap);
    let mut uv1 = if layout.uv[1].is_some() {
        Vec::with_capacity(cap)
    } else {
        Vec::new()
    };
    let mut uv2 = if layout.uv[2].is_some() {
        Vec::with_capacity(cap)
    } else {
        Vec::new()
    };
    for i in 0..n_vertices {
        let v = vertices_at + i * vertex_size as usize;
        let mut out = StaticVertex {
            position: [r.f32(v)?, r.f32(v + 4)?, r.f32(v + 8)?],
            ..Default::default()
        };
        if let Some(n) = layout.normal {
            let n = r.bytes(v + n, 4)?;
            out.normal = [unorm_signed(n[0]), unorm_signed(n[1]), unorm_signed(n[2])];
        }
        if let Some(t) = layout.tangent {
            let t = r.bytes(v + t, 4)?;
            out.tangent = [
                unorm_signed(t[0]),
                unorm_signed(t[1]),
                unorm_signed(t[2]),
                unorm_signed(t[3]),
            ];
        }
        if let Some(c) = layout.colour {
            out.colour.copy_from_slice(r.bytes(v + c, 4)?);
        }
        if let Some(u) = layout.uv[0] {
            out.uv = [r.f16(v + u)?, r.f16(v + u + 2)?];
        }
        if let Some(u) = layout.uv[1] {
            uv1.push([r.f16(v + u)?, r.f16(v + u + 2)?]);
        }
        if let Some(u) = layout.uv[2] {
            uv2.push([r.f16(v + u)?, r.f16(v + u + 2)?]);
        }
        vertices.push(out);
    }
    let mut indices = Vec::with_capacity(n_indices);
    for i in 0..n_indices {
        indices.push(r.u16(indices_at + i * 2)?);
    }
    let mut pieces = Vec::with_capacity(n_pieces);
    for p in 0..n_pieces {
        let at = pieces_at + p * 48;
        let material = r.i32(at + 8)?;
        pieces.push(Piece {
            first_face: r.u32(at)?,
            faces: r.u32(at + 4)?,
            material: (material >= 0).then_some(material as u32),
            bounds: r.bounds(at + 16)?,
        });
    }
    Ok(StaticMesh {
        name,
        vertex_size,
        vertices,
        uv1,
        uv2,
        indices,
        pieces,
    })
}

#[cfg(test)]
mod tests;
