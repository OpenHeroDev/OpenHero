//! Made-up files only: a builder writes the layout `read` expects.

use super::*;

/// Appends bytes, padding to 16 when asked, and remembers string offsets.
struct W(Vec<u8>);

impl W {
    fn at(&self) -> u32 {
        self.0.len() as u32
    }
    fn u16(&mut self, v: u16) {
        self.0.extend(v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend(v.to_le_bytes());
    }
    fn pad(&mut self) {
        while !self.0.len().is_multiple_of(16) {
            self.0.push(0);
        }
    }
    fn put_u32(&mut self, at: usize, v: u32) {
        self.0[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn string(&mut self, s: &str) -> u32 {
        let at = self.at();
        self.0.extend(s.as_bytes());
        self.0.push(0);
        at
    }
}

/// 1.0 and 0.5 as half floats.
const HALF_ONE: u16 = 0x3C00;
const HALF_HALF: u16 = 0x3800;

fn header(w: &mut W, kind: u32, meshes: u16, materials: u16, bones: u16, attach: u16) {
    w.0.extend(b"GAWB");
    w.u32(4);
    w.u32(3);
    w.u32(0); // no BNRY section
    w.u32(0);
    w.u32(kind);
    for n in [meshes, materials, bones, attach] {
        w.u16(n);
    }
    w.0.extend([0u8; 16]);
    for v in [-1.0, -1.0, -1.0, 1.0, 1.0, 1.0, 1.0, 1.0] {
        w.f32(v);
    }
    for _ in 0..5 {
        w.u32(0); // offsets, patched below
    }
    w.pad();
}

fn skinned_triangle() -> Vec<u8> {
    let mut w = W(vec![]);
    header(&mut w, 0, 1, 1, 0, 1);
    let mesh = w.at() as usize;
    w.put_u32(0x54, mesh as u32);
    w.0.extend([0u8; 40]);
    w.pad();
    // Vertices: 32 bytes each.
    let verts = w.at();
    for (i, p) in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        .iter()
        .enumerate()
    {
        for c in p {
            w.f32(*c);
        }
        w.0.extend([255, 0, 0, 0]); // all weight on the first bone
        w.0.extend([i as u8 % 2, 0, 0, 0]);
        w.0.extend([127, 127, 255, 255]); // normal ~ +z
        w.0.extend([255, 127, 127, 255]); // tangent ~ +x
        w.u16(HALF_HALF);
        w.u16(HALF_ONE);
    }
    w.pad();
    let indices = w.at();
    for i in [0u16, 1, 2] {
        w.u16(i);
    }
    w.pad();
    let pieces = w.at();
    w.u32(0); // first face
    w.u32(1); // faces
    w.u32(0); // material 0
    w.u32(0);
    for v in [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0] {
        w.f32(v);
    }
    let bone_list = w.at();
    let bone_names = [w.at() + 2 * 28, 0];
    let _ = bone_names;
    // Two bone-list rows; names written after.
    let rows = w.at() as usize;
    w.0.extend([0u8; 2 * 28]);
    w.pad();
    let materials = w.at();
    w.u32(0); // patched
    w.pad();
    let attach = w.at();
    w.0.extend([0u8; 72]);
    w.pad();
    // Strings.
    let mesh_name = w.string("triangle");
    let root = w.string("Bip01");
    let hand = w.string("Bip01_RHand");
    let mat = w.string("test_material");
    let blaster = w.string("blaster");
    w.put_u32(rows, root);
    w.put_u32(rows + 28, hand);
    w.put_u32(materials as usize, mat);
    w.put_u32(0x58, materials);
    w.put_u32(attach as usize, blaster);
    w.put_u32(attach as usize + 4, hand);
    for k in 0..16 {
        let v: f32 = if k % 5 == 0 { 1.0 } else { 0.0 };
        w.0[attach as usize + 8 + k * 4..attach as usize + 12 + k * 4]
            .copy_from_slice(&v.to_le_bytes());
    }
    w.put_u32(0x60, attach);
    // The mesh record.
    let m = mesh;
    w.put_u32(m, mesh_name);
    w.0[m + 8..m + 10].copy_from_slice(&1u16.to_le_bytes()); // pieces
    w.0[m + 10..m + 12].copy_from_slice(&2u16.to_le_bytes()); // used bones
    w.0[m + 14..m + 16].copy_from_slice(&32u16.to_le_bytes()); // vertex size
    w.put_u32(m + 16, 3);
    w.put_u32(m + 20, 3);
    w.put_u32(m + 24, verts);
    w.put_u32(m + 28, pieces);
    w.put_u32(m + 32, indices);
    w.put_u32(m + 36, bone_list);
    w.0
}

/// A `.gr2` whose one material name is readable and whose mesh table
/// points past the end of the file: enough for the names, not for a model.
fn material_names_file(material: &str) -> Vec<u8> {
    let mut f = vec![0u8; 0x70];
    f[0..4].copy_from_slice(b"GAWB");
    f[4..8].copy_from_slice(&4u32.to_le_bytes());
    f[8..12].copy_from_slice(&3u32.to_le_bytes());
    f[0x18..0x1a].copy_from_slice(&1u16.to_le_bytes()); // one mesh
    f[0x1a..0x1c].copy_from_slice(&1u16.to_le_bytes()); // one material
    f[0x54..0x58].copy_from_slice(&0x4000_0000u32.to_le_bytes()); // past the end
    let table = f.len() as u32;
    f[0x58..0x5c].copy_from_slice(&table.to_le_bytes());
    f.extend((table + 4).to_le_bytes());
    f.extend(material.as_bytes());
    f.push(0);
    f
}

#[test]
fn material_names_read_without_the_meshes() {
    let file = material_names_file(r"\art\room_a");
    assert_eq!(materials(&file).unwrap(), [r"\art\room_a"]);
    assert!(
        read(&file).is_err(),
        "the mesh table is past the end, so the model does not read"
    );
    assert!(materials(b"nope").is_err(), "a file that is not a model");
}

#[test]
fn reads_a_skinned_mesh() {
    let model = read(&skinned_triangle()).unwrap();
    assert_eq!(model.kind, Kind::Model);
    assert_eq!(model.materials, ["test_material"]);
    let m = &model.meshes[0];
    assert_eq!(m.name, "triangle");
    assert_eq!(m.indices, [0, 1, 2]);
    assert_eq!(m.vertices.len(), 3);
    assert_eq!(m.vertices[1].position, [1.0, 0.0, 0.0]);
    assert_eq!(m.vertices[1].bones[0], 1);
    assert_eq!(m.vertices[0].weights[0], 1.0);
    assert_eq!(m.vertices[0].uv[0], [0.5, 1.0]);
    assert!(m.vertices[0].normal[2] > 0.99);
    assert_eq!(m.pieces[0].material, Some(0));
    assert_eq!(m.bones, ["Bip01", "Bip01_RHand"]);
    assert_eq!(model.attachments[0].bone, "Bip01_RHand");
    assert_eq!(model.attachments[0].matrix[0], 1.0);
    assert!(model.problems().is_empty(), "{:?}", model.problems());
}

#[test]
fn problems_catch_a_misread() {
    let mut model = read(&skinned_triangle()).unwrap();
    model.meshes[0].indices[2] = 9;
    model.meshes[0].vertices[0].position = [50.0, 0.0, 0.0];
    let p = model.problems();
    assert!(p.iter().any(|x| x.contains("index 9")));
    assert!(p.iter().any(|x| x.contains("outside")));
}

#[test]
fn reads_a_skeleton() {
    let s = read(&skeleton_file()).unwrap();
    assert!(s.skeleton_mismatch() < 1e-5, "{}", s.skeleton_mismatch());
    assert_eq!(s.world_transforms()[1][3][1], 2.0);
    assert_eq!(s.kind, Kind::Skeleton);
    assert_eq!(s.skeleton[0].parent, None);
    assert_eq!(s.skeleton[1].parent, Some(0));
    assert_eq!(s.skeleton[1].name, "Bip01_Spine");
}

/// Two bones: the root at the origin and a spine 2 units up.
fn skeleton_file() -> Vec<u8> {
    let mut w = W(vec![]);
    header(&mut w, 2, 0, 0, 2, 0);
    let bones = w.at() as usize;
    w.put_u32(0x5C, bones as u32);
    w.0.extend([0u8; 2 * 136]);
    // Root at the origin; spine 2 units up. Inverse binds as the game
    // stores them: inverse(world x half turn about y).
    let ident: Mat4 = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut up = ident;
    up[3][1] = 2.0;
    let put = |w: &mut W, at: usize, m: &Mat4| {
        for (k, v) in m.iter().flatten().enumerate() {
            w.0[at + k * 4..at + k * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
    };
    put(&mut w, bones + 8, &ident);
    put(
        &mut w,
        bones + 72,
        &inverse(&mul(&ident, &HALF_TURN_Y)).unwrap(),
    );
    put(&mut w, bones + 136 + 8, &up);
    put(
        &mut w,
        bones + 136 + 72,
        &inverse(&mul(&up, &HALF_TURN_Y)).unwrap(),
    );
    let root = w.string("Bip01");
    let spine = w.string("Bip01_Spine");
    w.put_u32(bones, root);
    w.put_u32(bones + 4, u32::MAX); // -1
    w.put_u32(bones + 136, spine);
    w.put_u32(bones + 140, 0);
    w.0
}

#[test]
fn rejects_other_files() {
    assert_eq!(read(b"RIFF....").unwrap_err(), Error::BadMagic);
    let mut w = W(vec![]);
    header(&mut w, 0, 0, 0, 0, 0);
    w.put_u32(8, 4);
    assert_eq!(read(&w.0).unwrap_err(), Error::Version(4, 4));
}

#[test]
fn half_floats() {
    assert_eq!(half(0x3C00), 1.0);
    assert_eq!(half(0xC000), -2.0);
    assert_eq!(half(0x3555), 0.333_251_95);
}

#[test]
fn posing_with_rest_keys_gives_the_rest_pose_and_turns_carry_down() {
    use crate::math::{Quat, V3};
    let model = read(&skeleton_file()).unwrap();
    let rest_key = |name: &str| {
        let b = model.skeleton.iter().find(|b| b.name == name)?;
        let m = b.local;
        let col = |i: usize| V3::new(m[i][0], m[i][1], m[i][2]);
        Some((
            Quat::from_columns(col(0), col(1), col(2)),
            V3::new(m[3][0], m[3][1], m[3][2]),
        ))
    };
    let rest = model.world_transforms();
    let posed = model.posed(&rest_key);
    for (a, b) in rest.iter().flatten().zip(posed.iter().flatten()) {
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() < 1e-5);
        }
    }
    // Turning the root a quarter about z carries the spine from up to -x.
    let turned = model.posed(&|name: &str| {
        (name == "Bip01").then(|| (Quat::from_axis_degrees(V3::Z, 90.0), V3::ZERO))
    });
    let at = turned[1][3];
    assert!((at[0] + 2.0).abs() < 1e-5 && at[1].abs() < 1e-5, "{at:?}");
}

/// A mesh of three faces, with one vertex per index so a face's indices
/// read back as its own numbers.
fn three_faces(pieces: Vec<Piece>) -> Mesh {
    Mesh {
        name: "floor".into(),
        vertex_size: 24,
        vertices: (0..9)
            .map(|i| Vertex {
                position: [i as f32, 0.0, 0.0],
                ..Default::default()
            })
            .collect(),
        indices: (0..9).collect(),
        pieces,
        bones: vec![],
    }
}

fn piece(first_face: u32, faces: u32, material: Option<u32>) -> Piece {
    Piece {
        first_face,
        faces,
        material,
        bounds: Default::default(),
    }
}

#[test]
fn submeshes_group_faces_by_their_pieces_material() {
    let mesh = three_faces(vec![piece(0, 2, Some(0)), piece(2, 1, Some(1))]);
    let submeshes = mesh.submeshes();
    assert_eq!(submeshes.len(), 2);
    assert_eq!(submeshes[0].material, Some(0));
    assert_eq!(submeshes[0].indices, vec![0, 1, 2, 3, 4, 5]);
    assert_eq!(submeshes[1].material, Some(1));
    assert_eq!(submeshes[1].indices, vec![6, 7, 8]);

    // Neighbouring pieces of one material are one group.
    let joined = three_faces(vec![piece(0, 1, Some(2)), piece(1, 2, Some(2))]);
    let submeshes = joined.submeshes();
    assert_eq!(submeshes.len(), 1);
    assert_eq!(submeshes[0].indices.len(), 9);

    // A mesh with no pieces is one group with no material.
    let bare = three_faces(vec![]).submeshes();
    assert_eq!(bare.len(), 1);
    assert_eq!(bare[0].material, None);
    assert_eq!(bare[0].indices.len(), 9);
}

#[test]
fn submeshes_keep_every_face_once_when_pieces_are_wrong() {
    // The piece starts at face 1 and claims five faces of a three-face mesh.
    let mesh = three_faces(vec![piece(1, 5, Some(0))]);
    let submeshes = mesh.submeshes();
    assert_eq!(submeshes.len(), 2);
    assert_eq!(submeshes[0].material, None, "face 0 lies outside it");
    assert_eq!(submeshes[0].indices, vec![0, 1, 2]);
    assert_eq!(submeshes[1].material, Some(0));
    assert_eq!(submeshes[1].indices, vec![3, 4, 5, 6, 7, 8]);

    // Nothing to draw gives no groups.
    assert!(three_faces(vec![]).with_no_faces().submeshes().is_empty());
}

impl Mesh {
    /// The mesh with its faces removed, for checking the empty case.
    fn with_no_faces(mut self) -> Mesh {
        self.indices.clear();
        self
    }
}

/// A made-up version 5.3 file, laid out as the live game's files are:
/// eight-byte offsets, the bounding box at 0x20, 64-byte mesh records and
/// vertices laid out by each mesh's flags. It holds two meshes whose
/// vertices are both 32 bytes: a skinned triangle (flags 0x12f) and a
/// static triangle with three UV sets (flags 0xef). It also holds a
/// two-bone skeleton and one attachment.
fn version_5_file() -> Vec<u8> {
    fn put(f: &mut [u8], at: usize, bytes: &[u8]) {
        f[at..at + bytes.len()].copy_from_slice(bytes);
    }
    let mut f = vec![0u8; 0x80];
    put(&mut f, 0, b"GAWB");
    put(&mut f, 4, &5u32.to_le_bytes());
    put(&mut f, 8, &3u32.to_le_bytes());
    put(&mut f, 0x14, &0u32.to_le_bytes()); // a model
    for (k, n) in [2u16, 1, 2, 1].iter().enumerate() {
        put(&mut f, 0x18 + k * 2, &n.to_le_bytes());
    }
    for (k, v) in [-1.0f32, -2.0, -3.0, 1.0, 1.0, 2.0, 3.0, 1.0]
        .iter()
        .enumerate()
    {
        put(&mut f, 0x20 + k * 4, &v.to_le_bytes());
    }
    // Everything after the header is appended, and offsets are patched in.
    let append = |f: &mut Vec<u8>, bytes: &[u8]| -> u64 {
        while !f.len().is_multiple_of(16) {
            f.push(0);
        }
        let at = f.len() as u64;
        f.extend_from_slice(bytes);
        at
    };
    let string = |f: &mut Vec<u8>, s: &str| -> u64 {
        let at = f.len() as u64;
        f.extend_from_slice(s.as_bytes());
        f.push(0);
        at
    };
    let meshes = append(&mut f, &[0u8; 2 * 0x40]);
    // Skinned: position, weights, bone indices, normal, tangent, one UV.
    let mut skinned = vec![];
    for (i, p) in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        .iter()
        .enumerate()
    {
        p.iter().for_each(|c| skinned.extend(c.to_le_bytes()));
        skinned.extend([255, 0, 0, 0, i as u8 % 2, 0, 0, 0]);
        skinned.extend([127, 127, 255, 255, 255, 127, 127, 255]);
        skinned.extend(HALF_HALF.to_le_bytes());
        skinned.extend(HALF_ONE.to_le_bytes());
    }
    // Static: position, normal, tangent, three UVs.
    let mut plain = vec![];
    for p in [[0.0f32, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]] {
        p.iter().for_each(|c| plain.extend(c.to_le_bytes()));
        plain.extend([127, 127, 255, 255, 255, 127, 127, 255]);
        for uv in [
            [HALF_HALF, HALF_ONE],
            [HALF_ONE, HALF_HALF],
            [HALF_ONE, HALF_ONE],
        ] {
            uv.iter().for_each(|h| plain.extend(h.to_le_bytes()));
        }
    }
    let triangle: Vec<u8> = [0u16, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect();
    let mut piece = vec![];
    for v in [0u32, 1, 0, 0] {
        piece.extend(v.to_le_bytes());
    }
    for v in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0] {
        piece.extend(v.to_le_bytes());
    }
    let mut records = vec![];
    for (name, flags, vertices, bone_rows) in [
        ("skinned", 0x12fu16, skinned, 2usize),
        ("plain", 0xef, plain, 0),
    ] {
        let vertices_at = append(&mut f, &vertices);
        let pieces_at = append(&mut f, &piece);
        let indices_at = append(&mut f, &triangle);
        let bones_at = if bone_rows > 0 {
            append(&mut f, &vec![0u8; bone_rows * 32])
        } else {
            0
        };
        let name_at = string(&mut f, name);
        records.push((
            name_at,
            flags,
            vertices_at,
            pieces_at,
            indices_at,
            bones_at,
            bone_rows,
        ));
    }
    let materials = append(&mut f, &[0u8; 8]);
    let material = string(&mut f, "test_material");
    put(&mut f, materials as usize, &material.to_le_bytes());
    let skeleton = append(&mut f, &[0u8; 2 * 144]);
    let attach = append(&mut f, &[0u8; 80]);
    let root = string(&mut f, "Bip01");
    let hand = string(&mut f, "Bip01_RHand");
    let blaster = string(&mut f, "blaster");
    for (m, (name, flags, vertices, pieces, indices, bones, rows)) in records.iter().enumerate() {
        let at = meshes as usize + m * 0x40;
        put(&mut f, at, &name.to_le_bytes());
        put(&mut f, at + 0x0C, &1u16.to_le_bytes());
        put(&mut f, at + 0x0E, &(*rows as u16).to_le_bytes());
        put(&mut f, at + 0x10, &flags.to_le_bytes());
        put(&mut f, at + 0x14, &32u16.to_le_bytes());
        put(&mut f, at + 0x18, &3u32.to_le_bytes());
        put(&mut f, at + 0x1C, &3u32.to_le_bytes());
        for (k, o) in [vertices, pieces, indices, bones].iter().enumerate() {
            put(&mut f, at + 0x20 + k * 8, &o.to_le_bytes());
        }
        if *bones != 0 {
            put(&mut f, *bones as usize, &root.to_le_bytes());
            put(&mut f, *bones as usize + 32, &hand.to_le_bytes());
        }
    }
    // The skeleton: the root at the origin and the hand one unit up y.
    let identity = |shift_y: f32| -> Vec<u8> {
        let mut m = [[0.0f32; 4]; 4];
        (0..4).for_each(|i| m[i][i] = 1.0);
        m[3][1] = shift_y;
        m.iter().flatten().flat_map(|v| v.to_le_bytes()).collect()
    };
    for (k, (name, parent, local)) in [(root, -1i32, 0.0f32), (hand, 0, 1.0)].iter().enumerate() {
        let at = skeleton as usize + k * 144;
        put(&mut f, at, &name.to_le_bytes());
        put(&mut f, at + 8, &parent.to_le_bytes());
        put(&mut f, at + 16, &identity(*local));
        // Stored inverse bind: the inverse of (world x half turn about y).
        let mut inverse = [[0.0f32; 4]; 4];
        inverse[0][0] = -1.0;
        inverse[1][1] = 1.0;
        inverse[2][2] = -1.0;
        inverse[3][3] = 1.0;
        inverse[3][1] = -local * k as f32;
        let bytes: Vec<u8> = inverse
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        put(&mut f, at + 80, &bytes);
    }
    put(&mut f, attach as usize, &blaster.to_le_bytes());
    put(&mut f, attach as usize + 8, &hand.to_le_bytes());
    put(&mut f, attach as usize + 16, &identity(0.5));
    for (k, o) in [meshes, materials, skeleton, attach].iter().enumerate() {
        put(&mut f, 0x58 + k * 8, &o.to_le_bytes());
    }
    f
}

#[test]
fn reads_version_5_with_eight_byte_offsets() {
    let m = read(&version_5_file()).unwrap();
    assert_eq!(m.kind, Kind::Model);
    assert_eq!(m.bounds.min, [-1.0, -2.0, -3.0]);
    assert_eq!(m.bounds.max, [1.0, 2.0, 3.0]);
    assert_eq!(m.materials, ["test_material"]);
    assert_eq!(materials(&version_5_file()).unwrap(), ["test_material"]);
    assert_eq!(m.meshes.len(), 2);
    let skinned = &m.meshes[0];
    assert_eq!(skinned.name, "skinned");
    assert_eq!(skinned.bones, ["Bip01", "Bip01_RHand"]);
    assert_eq!(skinned.indices, [0, 1, 2]);
    assert_eq!(skinned.vertices[1].position, [1.0, 0.0, 0.0]);
    assert_eq!(skinned.vertices[1].bones, [1, 0, 0, 0]);
    assert_eq!(skinned.vertices[1].weights, [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(skinned.vertices[1].uv[0], [0.5, 1.0]);
    assert!(skinned.vertices[1].normal[2] > 0.99);
    assert_eq!(m.attachments[0].name, "blaster");
    assert_eq!(m.attachments[0].bone, "Bip01_RHand");
    assert_eq!(m.attachments[0].matrix[13], 0.5);
    assert_eq!(m.skeleton.len(), 2);
    assert_eq!(m.skeleton[1].name, "Bip01_RHand");
    assert_eq!(m.skeleton[1].parent, Some(0));
    assert!(m.skeleton_mismatch() < 1e-5, "{}", m.skeleton_mismatch());
    assert!(m.problems().is_empty(), "{:?}", m.problems());
}

#[test]
fn version_5_lays_out_a_vertex_by_its_mesh_flags_not_its_size() {
    // Both meshes have 32-byte vertices. The static one's flags say three
    // UV sets and no skin, so its bytes 12..20 are the normal and tangent,
    // not weights and bone indices.
    let m = read(&version_5_file()).unwrap();
    let plain = &m.meshes[1];
    assert_eq!(plain.name, "plain");
    assert_eq!(plain.vertex_size, 32);
    let v = plain.vertices[0];
    assert_eq!(v.weights, [0.0; 4]);
    assert_eq!(v.bones, [0; 4]);
    assert!(v.normal[2] > 0.99, "{:?}", v.normal);
    assert!(v.tangent[0] > 0.99, "{:?}", v.tangent);
    assert_eq!(v.uv, [[0.5, 1.0], [1.0, 0.5], [1.0, 1.0]]);
}

#[test]
fn version_5_flags_give_every_vertex_size_the_game_uses() {
    // Each pair is a flag set seen in the live game and its stored size.
    for (bits, size) in [
        (0x1, 12),
        (0x2f, 24),
        (0x3f, 28),
        (0x12f, 32),
        (0xef, 32),
        (0x13f, 36),
        (0x16f, 36),
        (0xff, 36),
        (0x17f, 40),
        (0x1ef, 40),
    ] {
        assert_eq!(VertexLayout::from_flags(bits).size, size, "flags {bits:#x}");
    }
    // A colour sits before the UVs, so a 40-byte vertex with skin, a
    // colour and two UV sets keeps its UVs at bytes 32 and 36.
    assert_eq!(
        VertexLayout::from_flags(0x17f).uv,
        [Some(32), Some(36), None]
    );
}

#[test]
fn version_5_rejects_flags_that_disagree_with_the_vertex_size() {
    let mut f = version_5_file();
    let meshes = u64::from_le_bytes(f[0x58..0x60].try_into().unwrap()) as usize;
    // Skin and one UV make 32 bytes; say 0x2f (24 bytes) instead.
    f[meshes + 0x10..meshes + 0x12].copy_from_slice(&0x2fu16.to_le_bytes());
    assert_eq!(read(&f).unwrap_err(), Error::VertexSize(32));
}

#[test]
fn static_vertex_is_roughly_half_the_size_of_skinned_vertex() {
    let static_size = std::mem::size_of::<StaticVertex>();
    let skinned_size = std::mem::size_of::<Vertex>();
    assert_eq!(static_size, 52);
    assert_eq!(skinned_size, 88);
    assert!(
        static_size * 10 <= skinned_size * 6,
        "expected StaticVertex ({static_size}) to be <= 60% of Vertex ({skinned_size})"
    );
}

#[test]
fn read_static_matches_read_geometry_normals_tangents_and_uvs() {
    let bytes = version_5_file();
    let full = read(&bytes).unwrap();
    let compact = read_static(&bytes).unwrap();
    assert_eq!(compact.kind, full.kind);
    assert_eq!(compact.bounds, full.bounds);
    assert_eq!(compact.materials, full.materials);
    assert_eq!(compact.attachments, full.attachments);
    assert_eq!(compact.meshes.len(), full.meshes.len());

    // First mesh has only UV0, so uv1/uv2 stay empty (zero heap allocation).
    assert!(compact.meshes[0].uv1.is_empty());
    assert!(compact.meshes[0].uv2.is_empty());
    // Second mesh ("plain") carries all three UV sets.
    assert_eq!(compact.meshes[1].uv1.len(), full.meshes[1].vertices.len());
    assert_eq!(compact.meshes[1].uv2.len(), full.meshes[1].vertices.len());

    for (sm, fm) in compact.meshes.iter().zip(&full.meshes) {
        assert_eq!(sm.name, fm.name);
        assert_eq!(sm.vertex_size, fm.vertex_size);
        assert_eq!(sm.indices, fm.indices);
        assert_eq!(sm.pieces, fm.pieces);
        assert_eq!(sm.submeshes(), fm.submeshes());
        assert_eq!(sm.vertices.len(), fm.vertices.len());
        for (i, (sv, fv)) in sm.vertices.iter().zip(&fm.vertices).enumerate() {
            assert_eq!(sv.position, fv.position);
            assert_eq!(sv.normal, fv.normal);
            assert_eq!(sv.tangent, fv.tangent);
            assert_eq!(sv.uv, fv.uv[0]);
            assert_eq!(sv.colour, fv.colour);
            if !sm.uv1.is_empty() {
                assert_eq!(sm.uv1[i], fv.uv[1]);
            }
            if !sm.uv2.is_empty() {
                assert_eq!(sm.uv2[i], fv.uv[2]);
            }
        }
    }

    // Round-trip conversion for the unskinned "plain" mesh is exact.
    let round_tripped = compact.meshes[1].to_mesh();
    assert_eq!(round_tripped, full.meshes[1]);
    assert_eq!(StaticMesh::from_mesh(&full.meshes[1]), compact.meshes[1]);
}

#[test]
fn detail_reads_the_schema_and_each_mesh_level_from_the_start_of_the_file() {
    let mut file = version_5_file();
    let plain = detail(&file).unwrap();
    assert_eq!(plain.schema, None);
    assert_eq!(plain.levels, [0, 0]);

    let mesh_at = u64::from_le_bytes(file[0x58..0x60].try_into().unwrap()) as usize;
    file[mesh_at + 8..mesh_at + 10].copy_from_slice(&2i16.to_le_bytes());
    file[mesh_at + 64 + 8..mesh_at + 64 + 10].copy_from_slice(&(-1i16).to_le_bytes());
    // The records alone are enough while the model names no schema.
    let start = &file[..mesh_at + 2 * 64];
    assert_eq!(detail(start).unwrap().levels, [2, -1]);

    let name_at = file.len();
    file[0x40..0x48].copy_from_slice(&(name_at as u64).to_le_bytes());
    file.extend(b"tree_medium\0");
    assert!(detail(&file[..name_at]).is_err(), "the name is cut off");
    assert!(
        detail(&file[..name_at + 4]).is_err(),
        "the name is cut short"
    );
    let named = detail(&file).unwrap();
    assert_eq!(named.schema.as_deref(), Some("tree_medium"));
    assert_eq!(named.levels, [2, -1]);

    assert_eq!(detail(&skinned_triangle()).unwrap().levels, [0]);
}
