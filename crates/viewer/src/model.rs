//! Game models into Bevy meshes, read from the player's own install when
//! the viewer runs. Nothing from the game is stored or shipped.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::math::{Mat3, Mat4, Quat, Vec3, Vec4};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology, VertexAttributeValues};
use bevy::transform::components::Transform;
use fmt_swtor::gr2;
use fmt_swtor::jba::Jba;
use swtor_world::occlusion::Box3;

pub use swtor_world::areas::{Placed, PlacedPart, area_models, placed_parts};
pub use swtor_world::models::part_bounds;
pub use swtor_world::models::{match_bones, winds_counter_clockwise};
pub use swtor_world::spawners::{
    EncounterSlot, GR2_TO_METRES, Spawner, SpawnerKind, area_spawners,
};

/// A model's own tangents, ready for Bevy, or `None` when a vertex has no
/// usable one: the file stores none, or one that is nowhere near unit length.
///
/// The game builds the bitangent as `cross(normal, tangent) * w`, and it
/// points down the texture. The normal maps' green is flipped when they are
/// unpacked, so here it has to point up the texture, and `w` changes sign.
fn authored_tangents(stored: impl ExactSizeIterator<Item = [f32; 4]>) -> Option<Vec<[f32; 4]>> {
    let mut out = Vec::with_capacity(stored.len());
    for [x, y, z, w] in stored {
        let tangent = Vec3::new(x, y, z);
        if !(0.5..=1.5).contains(&tangent.length_squared()) {
            return None;
        }
        let tangent = tangent.normalize();
        let w = if w > 0.0 { -1.0 } else { 1.0 };
        out.push([tangent.x, tangent.y, tangent.z, w]);
    }
    Some(out)
}

/// One Bevy mesh of a `.gr2` mesh's faces, in metres and wound for Bevy,
/// compacted to only the vertices referenced by `indices`.
fn bevy_submesh(
    m: &gr2::Mesh,
    indices: &[u16],
    counter_clockwise: bool,
    skin_joints: Option<&[[u16; 4]]>,
    skin_weights: Option<&[[f32; 4]]>,
    needs_tangents: bool,
) -> (Mesh, Vec<u16>) {
    let mut remap = vec![u32::MAX; m.vertices.len()];
    let mut used_count = 0usize;
    for &old_idx in indices {
        if let Some(slot) = remap.get_mut(old_idx as usize)
            && *slot == u32::MAX
        {
            *slot = 0;
            used_count += 1;
        }
    }
    let mut used_vertices: Vec<usize> = Vec::with_capacity(used_count);
    for (old, slot) in remap.iter_mut().enumerate() {
        if *slot != u32::MAX {
            *slot = used_vertices.len() as u32;
            used_vertices.push(old);
        }
    }
    let mut remapped_indices: Vec<u16> = Vec::with_capacity(indices.len());
    for &old in indices {
        let old = old as usize;
        if old < m.vertices.len() {
            remapped_indices.push(remap[old] as u16);
        }
    }
    if !counter_clockwise {
        for t in remapped_indices.as_chunks_mut::<3>().0 {
            t.swap(1, 2);
        }
    }
    let positions: Vec<[f32; 3]> = used_vertices
        .iter()
        .map(|&i| m.vertices[i].position.map(|x| x * GR2_TO_METRES))
        .collect();
    let usages = if skin_joints.is_none() && skin_weights.is_none() {
        RenderAssetUsages::RENDER_WORLD
    } else {
        RenderAssetUsages::default()
    };
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, usages);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    // The green and red colour bytes, where the model has them: how far a
    // tree's or bush's vertex sways in the wind, and how much light shines
    // through it (`vegetation`).
    if let Some(sway) =
        crate::vegetation::sway_attribute(used_vertices.iter().map(|&i| m.vertices[i].colour))
    {
        mesh.insert_attribute(crate::vegetation::ATTRIBUTE_SWAY, sway);
    }
    if m.vertex_size >= 24 {
        let normals: Vec<[f32; 3]> = used_vertices
            .iter()
            .map(|&i| m.vertices[i].normal)
            .collect();
        let uvs: Vec<[f32; 2]> = used_vertices.iter().map(|&i| m.vertices[i].uv[0]).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        // A second set where the model has its own: an effect's moving
        // layer tiles on it (`animated_uv`).
        let second = used_vertices.iter().any(|&i| {
            m.vertices[i].uv[1] != m.vertices[i].uv[0] && m.vertices[i].uv[1] != [0.0, 0.0]
        });
        if second {
            let uvs: Vec<[f32; 2]> = used_vertices.iter().map(|&i| m.vertices[i].uv[1]).collect();
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, uvs);
        }
        let third = used_vertices.iter().any(|&i| {
            m.vertices[i].uv[2] != m.vertices[i].uv[0] && m.vertices[i].uv[2] != [0.0, 0.0]
        });
        if third {
            let uvs: Vec<[f32; 2]> = used_vertices.iter().map(|&i| m.vertices[i].uv[2]).collect();
            mesh.insert_attribute(crate::animated_uv::ATTRIBUTE_UV_2, uvs);
        }
    }
    let mut used_bones: Vec<u16> = Vec::new();
    if let (Some(joints), Some(weights)) = (skin_joints, skin_weights) {
        let mut compacted_joints: Vec<[u16; 4]> = Vec::with_capacity(used_vertices.len());
        let mut compacted_weights: Vec<[f32; 4]> = Vec::with_capacity(used_vertices.len());
        let mut seen = [0u64; 16];
        let mut overflow: Vec<u16> = Vec::new();
        for &i in &used_vertices {
            let j = joints[i];
            let w = weights[i];
            compacted_joints.push(j);
            compacted_weights.push(w);
            for slot in 0..4 {
                if w[slot] > 0.0 {
                    let bone = j[slot];
                    let idx = bone as usize;
                    if idx < seen.len() * 64 {
                        seen[idx >> 6] |= 1u64 << (idx & 63);
                    } else {
                        overflow.push(bone);
                    }
                }
            }
        }
        for (word_idx, &word) in seen.iter().enumerate() {
            let mut bits = word;
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                used_bones.push(((word_idx << 6) + bit) as u16);
                bits &= bits - 1;
            }
        }
        if !overflow.is_empty() {
            overflow.sort_unstable();
            overflow.dedup();
            used_bones.extend(overflow);
        }
        mesh.insert_attribute(
            Mesh::ATTRIBUTE_JOINT_INDEX,
            bevy::mesh::VertexAttributeValues::Uint16x4(compacted_joints),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, compacted_weights);
    }
    mesh.insert_indices(Indices::U16(remapped_indices));
    if m.vertex_size < 24 {
        // Bevy computes flat normals only on unshared vertices.
        mesh.duplicate_vertices();
        mesh.compute_flat_normals();
    } else if needs_tangents {
        // Only a piece with a material can sample a normal map. MikkTSpace
        // tangents are made only where the file has none, and need UVs.
        if let Some(tangents) =
            authored_tangents(used_vertices.iter().map(|&i| m.vertices[i].tangent))
        {
            mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
        } else if used_vertices
            .iter()
            .any(|&i| m.vertices[i].uv[0] != [0.0, 0.0])
        {
            let _ = mesh.generate_tangents();
        }
    }
    (mesh, used_bones)
}

/// One part of a model ready to draw: its name, the material the model
/// names for it, and its mesh.
pub struct ModelMesh {
    pub name: String,
    /// The material's name as the `.gr2` writes it; `None` where the mesh's
    /// piece names no material.
    pub material: Option<String>,
    /// The part's own box in model space, in metres: what a placement's
    /// occlusion test and its box as an occluder are built from.
    pub bounds: Box3,
    pub mesh: Mesh,
    /// (level, coarsest level) by the mesh's name
    /// (`swtor_world::models::lod_levels`). Placed models go by `source`.
    pub lod: Option<(u32, u32)>,
    /// Which of the model's meshes the part is from: the number
    /// `swtor_world::models::ModelLevels::span` takes.
    pub source: usize,
}

/// Every face of every mesh, split by the material its piece uses, in
/// metres and wound for Bevy. A model whose parts use different materials
/// is drawn as one mesh per material, which is how the game draws it.
/// Meshes with no triangles, and the invisible collision shells, are left
/// out (see `swtor_world::models::drawn`, which `placed_parts` asks too).
pub fn submeshes(model: &gr2::Model) -> Vec<ModelMesh> {
    let mut out = Vec::new();
    let lods = swtor_world::models::lod_levels(model);
    for (mi, m) in model.meshes.iter().enumerate() {
        if !swtor_world::models::drawn(m) {
            continue;
        }
        for (i, part) in m.submeshes().into_iter().enumerate() {
            if part.indices.is_empty() {
                continue;
            }
            let counter_clockwise = swtor_world::models::winds(m, &part.indices);
            let bounds = part_bounds(m, &part.indices);
            let (mesh, _) = bevy_submesh(
                m,
                &part.indices,
                counter_clockwise,
                None,
                None,
                part.material.is_some(),
            );
            out.push(ModelMesh {
                name: if i == 0 {
                    m.name.clone()
                } else {
                    format!("{}.{i}", m.name)
                },
                material: part
                    .material
                    .and_then(|at| model.materials.get(at as usize))
                    .cloned(),
                bounds,
                mesh,
                lod: lods[mi],
                source: mi,
            });
        }
    }
    out
}

/// Bitmask of optional vertex attributes present on a static `Mesh`, used to
/// ensure only attribute-compatible meshes are merged into one chunk batch.
pub fn static_attr_mask(mesh: &Mesh) -> u8 {
    let mut mask = 0u8;
    if mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some() {
        mask |= 1 << 0;
    }
    if mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some() {
        mask |= 1 << 1;
    }
    if mesh.attribute(Mesh::ATTRIBUTE_UV_1).is_some() {
        mask |= 1 << 2;
    }
    if mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some() {
        mask |= 1 << 3;
    }
    if mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_some() {
        mask |= 1 << 4;
    }
    if mesh.attribute(crate::vegetation::ATTRIBUTE_SWAY).is_some() {
        mask |= 1 << 5;
    }
    if mesh.attribute(crate::animated_uv::ATTRIBUTE_UV_2).is_some() {
        mask |= 1 << 6;
    }
    mask
}

/// Merges static `(mesh, world_transform)` instances that share the same
/// [`static_attr_mask`] into one or more combined `Mesh`es with `Indices::U16`
/// (splitting at 60,000 vertices) and pre-baked world transforms.
pub fn merge_static_meshes(parts: &[(&Mesh, Mat4)]) -> Vec<Mesh> {
    const MAX_VERTS_PER_BATCH: usize = 60_000;
    let Some(&(first, _)) = parts.first() else {
        return Vec::new();
    };
    let mask = static_attr_mask(first);
    let has_normal = mask & (1 << 0) != 0;
    let has_uv0 = mask & (1 << 1) != 0;
    let has_uv1 = mask & (1 << 2) != 0;
    let has_tangent = mask & (1 << 3) != 0;
    let has_color = mask & (1 << 4) != 0;
    let has_sway = mask & (1 << 5) != 0;
    let has_uv2 = mask & (1 << 6) != 0;

    let mut out = Vec::new();
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uv0s: Vec<[f32; 2]> = Vec::new();
    let mut uv1s: Vec<[f32; 2]> = Vec::new();
    let mut uv2s: Vec<[f32; 2]> = Vec::new();
    let mut tangents: Vec<[f32; 4]> = Vec::new();
    let mut colors: Vec<[f32; 4]> = Vec::new();
    let mut sways: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u16> = Vec::new();

    let flush = |positions: &mut Vec<[f32; 3]>,
                 normals: &mut Vec<[f32; 3]>,
                 uv0s: &mut Vec<[f32; 2]>,
                 uv1s: &mut Vec<[f32; 2]>,
                 uv2s: &mut Vec<[f32; 2]>,
                 tangents: &mut Vec<[f32; 4]>,
                 colors: &mut Vec<[f32; 4]>,
                 sways: &mut Vec<[f32; 2]>,
                 indices: &mut Vec<u16>,
                 out: &mut Vec<Mesh>| {
        if positions.is_empty() || indices.is_empty() {
            positions.clear();
            normals.clear();
            uv0s.clear();
            uv1s.clear();
            uv2s.clear();
            tangents.clear();
            colors.clear();
            sways.clear();
            indices.clear();
            return;
        }
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, std::mem::take(positions));
        if has_normal {
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, std::mem::take(normals));
        }
        if has_uv0 {
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, std::mem::take(uv0s));
        }
        if has_uv1 {
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, std::mem::take(uv1s));
        }
        if has_uv2 {
            mesh.insert_attribute(crate::animated_uv::ATTRIBUTE_UV_2, std::mem::take(uv2s));
        }
        if has_tangent {
            mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, std::mem::take(tangents));
        }
        if has_color {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, std::mem::take(colors));
        }
        if has_sway {
            mesh.insert_attribute(crate::vegetation::ATTRIBUTE_SWAY, std::mem::take(sways));
        }
        mesh.insert_indices(Indices::U16(std::mem::take(indices)));
        out.push(mesh);
    };

    for &(src, mat) in parts {
        let Some(VertexAttributeValues::Float32x3(src_pos)) =
            src.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            continue;
        };
        if !positions.is_empty() && positions.len() + src_pos.len() > MAX_VERTS_PER_BATCH {
            flush(
                &mut positions,
                &mut normals,
                &mut uv0s,
                &mut uv1s,
                &mut uv2s,
                &mut tangents,
                &mut colors,
                &mut sways,
                &mut indices,
                &mut out,
            );
        }
        let base = positions.len() as u16;
        let det = mat.determinant();
        let flip_winding = det < 0.0;
        let lin3 = Mat3::from_mat4(mat);
        let norm3 = if det.abs() > 1e-8 {
            lin3.inverse().transpose()
        } else {
            lin3
        };
        for &p in src_pos {
            positions.push(mat.transform_point3(Vec3::from_array(p)).to_array());
        }
        if has_normal
            && let Some(VertexAttributeValues::Float32x3(src_n)) =
                src.attribute(Mesh::ATTRIBUTE_NORMAL)
        {
            for &n in src_n {
                normals.push((norm3 * Vec3::from_array(n)).normalize_or_zero().to_array());
            }
        }
        if has_uv0
            && let Some(VertexAttributeValues::Float32x2(src_u)) =
                src.attribute(Mesh::ATTRIBUTE_UV_0)
        {
            uv0s.extend_from_slice(src_u);
        }
        if has_uv1
            && let Some(VertexAttributeValues::Float32x2(src_u)) =
                src.attribute(Mesh::ATTRIBUTE_UV_1)
        {
            uv1s.extend_from_slice(src_u);
        }
        if has_uv2
            && let Some(VertexAttributeValues::Float32x2(src_u)) =
                src.attribute(crate::animated_uv::ATTRIBUTE_UV_2)
        {
            uv2s.extend_from_slice(src_u);
        }
        if has_tangent
            && let Some(VertexAttributeValues::Float32x4(src_t)) =
                src.attribute(Mesh::ATTRIBUTE_TANGENT)
        {
            let w_sign = if flip_winding { -1.0 } else { 1.0 };
            for &t in src_t {
                let v = (lin3 * Vec3::new(t[0], t[1], t[2])).normalize_or_zero();
                tangents.push([v.x, v.y, v.z, t[3] * w_sign]);
            }
        }
        if has_color
            && let Some(VertexAttributeValues::Float32x4(src_c)) =
                src.attribute(Mesh::ATTRIBUTE_COLOR)
        {
            colors.extend_from_slice(src_c);
        }
        if has_sway
            && let Some(VertexAttributeValues::Float32x2(src_s)) =
                src.attribute(crate::vegetation::ATTRIBUTE_SWAY)
        {
            sways.extend_from_slice(src_s);
        }
        let start_idx = indices.len();
        match src.indices() {
            Some(Indices::U16(idx)) => {
                indices.extend(idx.iter().map(|&i| base + i));
            }
            Some(Indices::U32(idx)) => {
                indices.extend(idx.iter().map(|&i| base + i as u16));
            }
            None => {
                indices.extend((0..src_pos.len() as u16).map(|i| base + i));
            }
        }
        if flip_winding {
            for tri in indices[start_idx..].chunks_exact_mut(3) {
                tri.swap(1, 2);
            }
        }
    }
    flush(
        &mut positions,
        &mut normals,
        &mut uv0s,
        &mut uv1s,
        &mut uv2s,
        &mut tangents,
        &mut colors,
        &mut sways,
        &mut indices,
        &mut out,
    );
    out
}

/// One Bevy mesh of a compact [`gr2::StaticMesh`]'s faces, in metres and wound
/// for Bevy, compacted to only the vertices referenced by `indices`.
fn bevy_submesh_static(
    m: &gr2::StaticMesh,
    indices: &[u16],
    counter_clockwise: bool,
    needs_tangents: bool,
) -> Mesh {
    let mut remap = vec![u32::MAX; m.vertices.len()];
    let mut used_count = 0usize;
    for &old_idx in indices {
        if let Some(slot) = remap.get_mut(old_idx as usize)
            && *slot == u32::MAX
        {
            *slot = 0;
            used_count += 1;
        }
    }
    let mut used_vertices: Vec<usize> = Vec::with_capacity(used_count);
    for (old, slot) in remap.iter_mut().enumerate() {
        if *slot != u32::MAX {
            *slot = used_vertices.len() as u32;
            used_vertices.push(old);
        }
    }
    let mut remapped_indices: Vec<u16> = Vec::with_capacity(indices.len());
    for &old in indices {
        let old = old as usize;
        if old < m.vertices.len() {
            remapped_indices.push(remap[old] as u16);
        }
    }
    if !counter_clockwise {
        for t in remapped_indices.as_chunks_mut::<3>().0 {
            t.swap(1, 2);
        }
    }
    let positions: Vec<[f32; 3]> = used_vertices
        .iter()
        .map(|&i| m.vertices[i].position.map(|x| x * GR2_TO_METRES))
        .collect();
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    if let Some(sway) =
        crate::vegetation::sway_attribute(used_vertices.iter().map(|&i| m.vertices[i].colour))
    {
        mesh.insert_attribute(crate::vegetation::ATTRIBUTE_SWAY, sway);
    }
    if m.vertex_size >= 24 {
        let normals: Vec<[f32; 3]> = used_vertices
            .iter()
            .map(|&i| m.vertices[i].normal)
            .collect();
        let uvs: Vec<[f32; 2]> = used_vertices.iter().map(|&i| m.vertices[i].uv).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        if !m.uv1.is_empty()
            && used_vertices
                .iter()
                .any(|&i| m.uv1[i] != m.vertices[i].uv && m.uv1[i] != [0.0, 0.0])
        {
            let uvs: Vec<[f32; 2]> = used_vertices.iter().map(|&i| m.uv1[i]).collect();
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, uvs);
        }
        if !m.uv2.is_empty()
            && used_vertices
                .iter()
                .any(|&i| m.uv2[i] != m.vertices[i].uv && m.uv2[i] != [0.0, 0.0])
        {
            let uvs: Vec<[f32; 2]> = used_vertices.iter().map(|&i| m.uv2[i]).collect();
            mesh.insert_attribute(crate::animated_uv::ATTRIBUTE_UV_2, uvs);
        }
    }
    mesh.insert_indices(Indices::U16(remapped_indices));
    if m.vertex_size < 24 {
        mesh.duplicate_vertices();
        mesh.compute_flat_normals();
    } else if needs_tangents {
        if let Some(tangents) =
            authored_tangents(used_vertices.iter().map(|&i| m.vertices[i].tangent))
        {
            mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
        } else if used_vertices
            .iter()
            .any(|&i| m.vertices[i].uv != [0.0, 0.0])
        {
            let _ = mesh.generate_tangents();
        }
    }
    mesh
}

/// [`submeshes`] for a compact [`gr2::StaticModel`], producing identical Bevy
/// GPU meshes without requiring full [`gr2::SkinnedVertex`] allocations.
pub fn static_submeshes(model: &gr2::StaticModel) -> Vec<ModelMesh> {
    let mut out = Vec::new();
    let lods = swtor_world::models::lod_levels_static(model);
    for (mi, m) in model.meshes.iter().enumerate() {
        if !swtor_world::models::drawn_static(m) {
            continue;
        }
        for (i, part) in m.submeshes().into_iter().enumerate() {
            if part.indices.is_empty() {
                continue;
            }
            let counter_clockwise = swtor_world::models::winds_static(m, &part.indices);
            let bounds = swtor_world::models::part_bounds_static(m, &part.indices);
            let mesh =
                bevy_submesh_static(m, &part.indices, counter_clockwise, part.material.is_some());
            out.push(ModelMesh {
                name: if i == 0 {
                    m.name.clone()
                } else {
                    format!("{}.{i}", m.name)
                },
                material: part
                    .material
                    .and_then(|at| model.materials.get(at as usize))
                    .cloned(),
                bounds,
                mesh,
                lod: lods[mi],
                source: mi,
            });
        }
    }
    out
}

/// [`meshes`] for a compact [`gr2::StaticModel`].
pub fn static_meshes(model: &gr2::StaticModel) -> Vec<(String, Mesh)> {
    static_submeshes(model)
        .into_iter()
        .map(|part| (part.name, part.mesh))
        .collect()
}

/// One Bevy mesh per material of a model, named, for callers that draw it
/// with a stand-in material (the model stand, a resolved head).
pub fn meshes(model: &gr2::Model) -> Vec<(String, Mesh)> {
    submeshes(model)
        .into_iter()
        .map(|part| (part.name, part.mesh))
        .collect()
}

/// A checker pattern, `cells` squares a side: drawn on a model, stretched or
/// broken squares show bad texture coordinates at a glance.
pub fn checker(size: u32, cells: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let on = ((x * cells / size) + (y * cells / size)).is_multiple_of(2);
            out.extend(if on {
                [230, 230, 225, 255]
            } else {
                [70, 90, 140, 255]
            });
        }
    }
    out
}

/// Every joint's rest place, in Bevy's space (metres, y up): where a look
/// assembled from parts is drawn until it is skinned.
pub fn rest_joints(skeleton: &gr2::Model) -> Vec<Vec3> {
    swtor_world::models::rest_joints(skeleton)
        .into_iter()
        .map(Vec3::from)
        .collect()
}

/// Every joint's place at `seconds` into the clip, in Bevy's space
/// (metres, y up). The skeleton is y up already, in units of 10 m.
pub fn mannequin_joints(
    skeleton: &gr2::Model,
    clip: &fmt_swtor::jba::Jba,
    clip_bone: &[Option<usize>],
    seconds: f32,
) -> Vec<Vec3> {
    swtor_world::models::mannequin_joints(skeleton, clip, clip_bone, seconds)
        .into_iter()
        .map(Vec3::from)
        .collect()
}

/// One drawn mesh of a model weighted to a skeleton: the mesh Bevy draws and
/// the weights that put each of its vertices where a clip says.
pub struct SkinnedPart {
    /// The mesh's own name, as the file writes it.
    pub name: String,
    /// The model's material group the faces belong to, where the mesh's
    /// piece names one. A head's eyeballs are the `defaultMirror` group, and
    /// drawing them with the skin's material paints them over.
    pub group: Option<u32>,
    pub mesh: Mesh,
    pub skin: Skin,
}

/// A model's vertices weighted to a skeleton's joints, in metres, y up. At
/// rest it skins to exactly the vertices the file stores, which is what
/// [`posed_from_world`] is checked against.
#[derive(Debug, Clone, PartialEq)]
pub struct Skin {
    /// Up to four skeleton joints a vertex hangs from, by skeleton index.
    pub bones: Vec<[u16; 4]>,
    /// Those joints' weights, summing to one for a vertex weighted at all.
    pub weights: Vec<[f32; 4]>,
    /// Where the file puts each vertex, in metres.
    pub rest: Vec<[f32; 3]>,
    /// The file's normals, turned with the joints when the skin is posed.
    pub normals: Vec<[f32; 3]>,
    /// Each joint's rest place's inverse, in metres.
    inverse_bind: Vec<gr2::Mat4>,
}

impl Skin {
    /// The vertices this skin poses.
    pub fn vertices(&self) -> usize {
        self.rest.len()
    }
}

/// The identity place, for a joint whose rest place cannot be inverted.
#[cfg(test)]
const IDENTITY: gr2::Mat4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Each joint's rest place under the skeleton's root, in metres, y up.
#[cfg(test)]
fn rest_places(skeleton: &gr2::Model) -> Vec<gr2::Mat4> {
    skeleton
        .world_transforms()
        .into_iter()
        .map(in_metres)
        .collect()
}

/// A file place in metres.
fn in_metres(mut m: gr2::Mat4) -> gr2::Mat4 {
    for x in m[3].iter_mut().take(3) {
        *x *= GR2_TO_METRES;
    }
    m
}

/// Spine and neck bones sharing the yaw turn, summing to 1.0.
const COMPILED_YAW_CHAIN: &[(&str, f32)] = &[
    ("LowerBack", 0.10),
    ("Chest", 0.20),
    ("Chest1", 0.20),
    ("Chest2", 0.20),
    ("Neck", 0.20),
    ("Neck1", 0.10),
];

/// Upper spine and neck bones sharing the pitch turn, summing to 1.0.
const COMPILED_PITCH_CHAIN: &[(&str, f32)] = &[("Chest2", 0.20), ("Neck", 0.40), ("Neck1", 0.40)];

/// Spine bones sharing the sideways turn of a body that points a gun, summing
/// to 1.0. The arms hang from `Chest2`, so the gun makes the whole turn. The
/// neck and the head hang from it too, and get the turn from there.
const COMPILED_GUN_YAW_CHAIN: &[(&str, f32)] = &[
    ("LowerBack", 0.15),
    ("Chest", 0.25),
    ("Chest1", 0.30),
    ("Chest2", 0.30),
];

/// Spine bones sharing the tilt of a body that points a gun, summing to 1.0.
/// The gun makes the whole tilt, as it does the turn.
const COMPILED_GUN_PITCH_CHAIN: &[(&str, f32)] =
    &[("Chest", 0.30), ("Chest1", 0.35), ("Chest2", 0.35)];

/// Neck and head bones sharing the cutscene look-at turn.
const COMPILED_HEAD_LOOK_CHAIN: &[(&str, f32)] = &[("Neck", 0.25), ("Neck1", 0.25), ("Head", 0.50)];

/// Precomputed skeleton lookup tables and Euler-tour ancestry intervals.
///
/// Built once per loaded rig so per-frame pose evaluation, mask resolution,
/// aim chains, head look-at chains, and outfit attachment perform zero string
/// scans and constant-time ancestry checks.
#[derive(Debug, Clone)]
pub struct CompiledSkeleton {
    pub bone_count: usize,
    pub bone_indices: HashMap<Box<str>, usize>,
    pub tin: Vec<u32>,
    pub tout: Vec<u32>,
    pub root_spine: Option<usize>,
    pub neck: Option<usize>,
    pub head: Option<usize>,
    pub right_weapon: Option<usize>,
    pub left_weapon: Option<usize>,
    pub bip01: Option<usize>,
    pub yaw_chain: Vec<(usize, f32)>,
    pub pitch_chain: Vec<(usize, f32)>,
    /// The chain that turns a gun sideways. Its shares sum to 1.0 on every
    /// skeleton that has one of its bones.
    pub gun_yaw_chain: Vec<(usize, f32)>,
    /// The chain that tilts a gun. Its shares sum to 1.0 on every skeleton
    /// that has one of its bones.
    pub gun_pitch_chain: Vec<(usize, f32)>,
    pub head_look_chain: Vec<(usize, f32)>,
    pub upper_body_mask: Option<Vec<bool>>,
    pub head_only_mask: Option<Vec<bool>>,
    pub keep_joint_bones: Vec<bool>,
    pub rest_local: Vec<LocalBone>,
    /// The three bones whose places give a head's wrinkles
    /// ([`wrinkle_amounts`]). No vertex hangs from them, so they get no joint
    /// entity; the pose is worked out for every bone, theirs included.
    pub wrinkle_bones: Option<[usize; 3]>,
}

impl CompiledSkeleton {
    /// Compiles `skeleton` once into index maps, Euler ancestry intervals,
    /// pre-resolved bone masks, standard attachment indices, and rest local
    /// bone poses.
    pub fn new(skeleton: &gr2::Model) -> Self {
        let n = skeleton.skeleton.len();
        let mut bone_indices: HashMap<Box<str>, usize> = HashMap::with_capacity(n);
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut roots: Vec<usize> = Vec::new();
        let mut rest_local: Vec<LocalBone> = Vec::with_capacity(n);
        let mut keep_joint_bones = vec![false; n];

        for (i, bone) in skeleton.skeleton.iter().enumerate() {
            let lower: Box<str> = bone.name.to_ascii_lowercase().into_boxed_str();
            let keep = i == 0
                || matches!(
                    lower.as_ref(),
                    "head"
                        | "rightweapon"
                        | "leftweapon"
                        | "bip01"
                        | "root"
                        | "pelvis"
                        | "chest"
                        | "chest1"
                        | "chest2"
                        | "lowerback"
                        | "neck"
                        | "neck1"
                        | "leftwrist"
                        | "rightwrist"
                        | "lefthand"
                        | "righthand"
                        | "lefttoe"
                        | "righttoe"
                        | "leftankle"
                        | "rightankle"
                )
                || lower.starts_with("bip01 ")
                || lower.starts_with("fx_")
                || lower.starts_with("vfx_")
                || lower.starts_with("socket_");
            keep_joint_bones[i] = keep;
            bone_indices.entry(lower).or_insert(i);
            rest_local.push(LocalBone::from_gr2_matrix(&bone.local));

            match bone.parent {
                Some(p) if (p as usize) < n && (p as usize) != i => {
                    children[p as usize].push(i);
                }
                _ => roots.push(i),
            }
        }

        let mut tin = vec![0u32; n];
        let mut tout = vec![0u32; n];
        let mut visited = vec![false; n];
        let mut timer = 0u32;
        let mut stack: Vec<(usize, bool)> = Vec::with_capacity(n);

        for start in roots.into_iter().chain(0..n) {
            if visited[start] {
                continue;
            }
            stack.push((start, false));
            while let Some((node, exiting)) = stack.pop() {
                if exiting {
                    tout[node] = timer;
                    continue;
                }
                if visited[node] {
                    continue;
                }
                visited[node] = true;
                timer += 1;
                tin[node] = timer;
                stack.push((node, true));
                for &child in children[node].iter().rev() {
                    if !visited[child] {
                        stack.push((child, false));
                    }
                }
            }
        }

        let lookup = |name: &str| -> Option<usize> {
            let lower = name.to_ascii_lowercase();
            bone_indices.get(lower.as_str()).copied()
        };

        let root_spine = lookup("RootSpine");
        let neck = lookup("Neck");
        let head = lookup("Head");
        let right_weapon = lookup("RightWeapon");
        let left_weapon = lookup("LeftWeapon");
        let bip01 = lookup("Bip01");
        // The root is no wrinkle bone, whatever it is called.
        let wrinkle = |name: &str| lookup(name).filter(|&at| at > 0);
        let wrinkle_bones = match (
            wrinkle("fc_wrinkle1"),
            wrinkle("fc_wrinkle2"),
            wrinkle("fc_wrinkle3"),
        ) {
            (Some(one), Some(two), Some(three)) => Some([one, two, three]),
            _ => None,
        };

        let resolve_chain = |chain: &[(&str, f32)]| -> Vec<(usize, f32)> {
            chain
                .iter()
                .filter_map(|(name, share)| lookup(name).map(|idx| (idx, *share)))
                .collect()
        };
        let yaw_chain = resolve_chain(COMPILED_YAW_CHAIN);
        let pitch_chain = resolve_chain(COMPILED_PITCH_CHAIN);
        let head_look_chain = resolve_chain(COMPILED_HEAD_LOOK_CHAIN);
        // The bones that the skeleton has take over the parts of the bones
        // that it lacks.
        let resolve_whole_chain = |chain: &[(&str, f32)]| -> Vec<(usize, f32)> {
            let mut found = resolve_chain(chain);
            let total: f32 = found.iter().map(|(_, share)| share).sum();
            for (_, share) in &mut found {
                *share /= total;
            }
            found
        };
        let gun_yaw_chain = resolve_whole_chain(COMPILED_GUN_YAW_CHAIN);
        let gun_pitch_chain = resolve_whole_chain(COMPILED_GUN_PITCH_CHAIN);

        let build_mask = |anchor: Option<usize>| -> Option<Vec<bool>> {
            let anchor = anchor?;
            let tin_a = tin[anchor];
            let tout_a = tout[anchor];
            Some(
                (0..n)
                    .map(|j| tin[j] >= tin_a && tout[j] <= tout_a)
                    .collect(),
            )
        };
        let upper_body_mask = build_mask(root_spine);
        let head_only_mask = build_mask(neck);

        Self {
            bone_count: n,
            bone_indices,
            tin,
            tout,
            root_spine,
            neck,
            head,
            right_weapon,
            left_weapon,
            bip01,
            yaw_chain,
            pitch_chain,
            gun_yaw_chain,
            gun_pitch_chain,
            head_look_chain,
            upper_body_mask,
            head_only_mask,
            keep_joint_bones,
            rest_local,
            wrinkle_bones,
        }
    }

    /// Looks up a bone index by ASCII case-insensitive name without allocating
    /// heap memory in the common case.
    #[inline]
    pub fn index_of(&self, name: &str) -> Option<usize> {
        if !name.bytes().any(|b| b.is_ascii_uppercase()) {
            return self.bone_indices.get(name).copied();
        }
        let bytes = name.as_bytes();
        if bytes.len() <= 128 {
            let mut buf = [0u8; 128];
            for (dst, &src) in buf[..bytes.len()].iter_mut().zip(bytes) {
                *dst = src.to_ascii_lowercase();
            }
            if let Ok(lower) = std::str::from_utf8(&buf[..bytes.len()]) {
                return self.bone_indices.get(lower).copied();
            }
        }
        let lower = name.to_ascii_lowercase();
        self.bone_indices.get(lower.as_str()).copied()
    }

    /// Returns true when `child` is `parent` or a descendant of `parent`.
    #[inline]
    pub fn is_descendant(&self, parent: usize, child: usize) -> bool {
        if parent >= self.bone_count || child >= self.bone_count {
            return false;
        }
        self.tin[parent] <= self.tin[child] && self.tout[child] <= self.tout[parent]
    }
}

/// Reusable scratch buffers for zero-allocation per-frame pose evaluation.
#[derive(Debug, Clone, Default)]
pub struct PoseScratch {
    pub local: Vec<LocalBone>,
    pub layer_local: Vec<LocalBone>,
    pub crossfade_local: Vec<LocalBone>,
    pub world: Vec<gr2::Mat4>,
    pub places: Vec<Transform>,
}

/// One drawn mesh of a model weighted to a skeleton for GPU skinning without
/// retaining CPU [`Skin`] arrays.
pub struct SkinnedGpuPart {
    pub name: String,
    pub group: Option<u32>,
    pub mesh: Mesh,
    pub has_skin: bool,
    pub used_bones: Vec<u16>,
    /// `(level, coarsest)` when the source model stores multiple mesh LODs.
    pub lod: Option<(u32, u32)>,
}

/// Assigns unweighted vertices the bone indices and weights of their nearest
/// weighted vertex using a 3D spatial cell grid.
fn fill_unweighted_nearest_spatial(
    positions: &[[f32; 3]],
    weighted_at: &[usize],
    bones: &mut [[u16; 4]],
    weights: &mut [[f32; 4]],
) {
    if weighted_at.is_empty() {
        return;
    }
    let has_unweighted = weights.iter().any(|w| w.iter().sum::<f32>() <= 0.0);
    if !has_unweighted {
        return;
    }

    // Small meshes do not need grid construction overhead.
    if weighted_at.len() <= 32 {
        for i in 0..bones.len() {
            if weights[i].iter().sum::<f32>() > 0.0 {
                continue;
            }
            let at = Vec3::from_array(positions[i]);
            let mut near = weighted_at[0];
            let mut best = f32::INFINITY;
            for &j in weighted_at {
                let d = (Vec3::from_array(positions[j]) - at).length_squared();
                if d < best {
                    best = d;
                    near = j;
                }
            }
            bones[i] = bones[near];
            weights[i] = weights[near];
        }
        return;
    }

    let mut min_p = Vec3::splat(f32::INFINITY);
    let mut max_p = Vec3::splat(f32::NEG_INFINITY);
    for &j in weighted_at {
        let p = Vec3::from_array(positions[j]);
        min_p = min_p.min(p);
        max_p = max_p.max(p);
    }
    let diag = (max_p - min_p).length().max(1e-3);
    let n_cbrt = (weighted_at.len() as f32).cbrt().max(1.0);
    let cell = (diag / n_cbrt).clamp(0.01, 1.0);
    let inv_cell = 1.0 / cell;
    let cell_of = |p: Vec3| -> (i32, i32, i32) {
        (
            (p.x * inv_cell).floor() as i32,
            (p.y * inv_cell).floor() as i32,
            (p.z * inv_cell).floor() as i32,
        )
    };

    let mut entries: Vec<((i32, i32, i32), usize)> = Vec::with_capacity(weighted_at.len());
    for &j in weighted_at {
        entries.push((cell_of(Vec3::from_array(positions[j])), j));
    }
    entries.sort_unstable_by_key(|&(c, j)| (c.0, c.1, c.2, j));

    let mut cells: HashMap<(i32, i32, i32), (usize, usize)> = HashMap::new();
    let mut start = 0usize;
    while start < entries.len() {
        let key = entries[start].0;
        let mut end = start + 1;
        while end < entries.len() && entries[end].0 == key {
            end += 1;
        }
        cells.insert(key, (start, end));
        start = end;
    }

    for i in 0..bones.len() {
        if weights[i].iter().sum::<f32>() > 0.0 {
            continue;
        }
        let at = Vec3::from_array(positions[i]);
        let clamped = at.clamp(min_p, max_p);
        let (cx, cy, cz) = cell_of(clamped);

        let mut near = weighted_at[0];
        let mut best = f32::INFINITY;
        let mut visited_cells = 0usize;

        let check_cell =
            |nx: i32, ny: i32, nz: i32, near: &mut usize, best: &mut f32, visited: &mut usize| {
                if let Some(&(s, e)) = cells.get(&(nx, ny, nz)) {
                    *visited += 1;
                    for &(_, j) in &entries[s..e] {
                        let d = (Vec3::from_array(positions[j]) - at).length_squared();
                        if d < *best || (d == *best && j < *near) {
                            *best = d;
                            *near = j;
                        }
                    }
                }
            };

        check_cell(cx, cy, cz, &mut near, &mut best, &mut visited_cells);

        let mut r = 1i32;
        loop {
            let min_x = (cx - (r - 1)) as f32 * cell;
            let max_x = (cx + r) as f32 * cell;
            let min_y = (cy - (r - 1)) as f32 * cell;
            let max_y = (cy + r) as f32 * cell;
            let min_z = (cz - (r - 1)) as f32 * cell;
            let max_z = (cz + r) as f32 * cell;
            let ox = if at.x < min_x || at.x > max_x {
                0.0
            } else {
                (at.x - min_x).min(max_x - at.x)
            };
            let oy = if at.y < min_y || at.y > max_y {
                0.0
            } else {
                (at.y - min_y).min(max_y - at.y)
            };
            let oz = if at.z < min_z || at.z > max_z {
                0.0
            } else {
                (at.z - min_z).min(max_z - at.z)
            };
            let shell_min = (ox.min(oy).min(oz) - 1e-5).max(0.0);
            if best < shell_min * shell_min {
                break;
            }
            if r > 12 || visited_cells >= cells.len() {
                for &j in weighted_at {
                    let d = (Vec3::from_array(positions[j]) - at).length_squared();
                    if d < best || (d == best && j < near) {
                        best = d;
                        near = j;
                    }
                }
                break;
            }
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        if dx.abs() != r && dy.abs() != r && dz.abs() != r {
                            continue;
                        }
                        check_cell(
                            cx + dx,
                            cy + dy,
                            cz + dz,
                            &mut near,
                            &mut best,
                            &mut visited_cells,
                        );
                    }
                }
            }
            r += 1;
        }

        bones[i] = bones[near];
        weights[i] = weights[near];
    }
}

/// Every drawn mesh of `model` whose vertices hang from `skeleton`, weighted
/// to it. A mesh no vertex of which is weighted is left out, so the caller
/// draws it as the file has it.
pub fn skinned(model: &gr2::Model, skeleton: &gr2::Model) -> Vec<SkinnedPart> {
    skinned_with(model, skeleton, &HashMap::new())
}

/// [`skinned`], with cloth bones a `.clo` defines: `extra` maps a bone name
/// to the joint it was given after the skeleton's own bones. A hair or skirt
/// weighs its vertices to `newtonparticle*` bones the skeleton does not have,
/// and `viewer::model::skinned` used to drop those weights.
pub fn skinned_with(
    model: &gr2::Model,
    skeleton: &gr2::Model,
    extra: &HashMap<String, usize>,
) -> Vec<SkinnedPart> {
    let place: HashMap<&str, usize> = skeleton
        .skeleton
        .iter()
        .enumerate()
        .map(|(i, bone)| (bone.name.as_str(), i))
        .collect();
    // The model is stored half a turn from the skeleton, and the shared
    // inverse bind matrices carry that turn (see `swtor_world::skin`).
    let inverse_bind = swtor_world::skin::inverse_bind_rest(skeleton);
    let mut out = Vec::new();
    for m in &model.meshes {
        if !swtor_world::models::drawn(m) || m.indices.is_empty() {
            continue;
        }
        let mut skin = Skin {
            bones: Vec::with_capacity(m.vertices.len()),
            weights: Vec::with_capacity(m.vertices.len()),
            rest: Vec::with_capacity(m.vertices.len()),
            normals: Vec::with_capacity(m.vertices.len()),
            inverse_bind: inverse_bind.clone(),
        };
        let mut weighted = false;
        let mut weighted_at: Vec<usize> = Vec::new();
        for v in &m.vertices {
            let mut bones = [0u16; 4];
            let mut weights = [0f32; 4];
            for (slot, (bone, weight)) in v.bones.iter().zip(v.weights).enumerate() {
                if weight <= 0.0 {
                    continue;
                }
                let Some(name) = m.bones.get(*bone as usize) else {
                    continue;
                };
                // A bone the skeleton does not have is dropped, and the
                // vertex's other bones share the whole of it.
                let Some(&at) = place
                    .get(name.as_str())
                    .or_else(|| extra.get(name.as_str()))
                else {
                    continue;
                };
                bones[slot] = at as u16;
                weights[slot] = weight;
            }
            let total: f32 = weights.iter().sum();
            if total > 0.0 {
                for w in &mut weights {
                    *w /= total;
                }
                weighted = true;
                weighted_at.push(skin.bones.len());
            }
            skin.bones.push(bones);
            skin.weights.push(weights);
            skin.rest.push(v.position.map(|x| x * GR2_TO_METRES));
            skin.normals.push(v.normal);
        }
        // A vertex the file weights to no bone takes the joints of the nearest
        // weighted vertex instead.
        fill_unweighted_nearest_spatial(
            &skin.rest,
            &weighted_at,
            &mut skin.bones,
            &mut skin.weights,
        );
        if !weighted {
            continue;
        }
        // The joints and weights go on the mesh too, so the GPU can skin it
        // with Bevy's own skinning. A vertex weighted to nothing hangs from
        // joint 0, the skeleton's root, which no clip moves away from rest.
        let mut joints: Vec<[u16; 4]> = Vec::with_capacity(skin.bones.len());
        let mut weights: Vec<[f32; 4]> = Vec::with_capacity(skin.weights.len());
        for (bones, w) in skin.bones.iter().zip(&skin.weights) {
            if w.iter().sum::<f32>() > 0.0 {
                joints.push(*bones);
                weights.push(*w);
            } else {
                joints.push([0; 4]);
                weights.push([1.0, 0.0, 0.0, 0.0]);
            }
        }
        // A model's groups draw with different materials: a head's second
        // group is its eyeballs. Each run of faces is its own mesh, so the
        // caller can give each the material its index swaps in.
        for sub in m.submeshes() {
            if sub.indices.is_empty() {
                continue;
            }
            let counter_clockwise = swtor_world::models::winds(m, &sub.indices);
            let (mut mesh, _) = bevy_submesh(
                m,
                &sub.indices,
                counter_clockwise,
                Some(&joints),
                Some(&weights),
                sub.material.is_some(),
            );
            // Each joint's share of the mesh, so the piece's culling box can
            // follow its joints wherever a clip takes them (a cutscene's
            // actor walked or turned away from where it was placed).
            if let Err(error) = mesh.generate_skinned_mesh_bounds() {
                bevy::log::warn!("{}: no skinned bounds ({error:?})", m.name);
            }
            out.push(SkinnedPart {
                name: m.name.clone(),
                group: sub.material,
                mesh,
                skin: skin.clone(),
            });
        }
    }
    out
}

/// GPU-only skinning preparation matching [`skinned_with`] without allocating
/// CPU [`Skin`] vectors or inverse bind matrices.
pub fn skinned_gpu_with(
    model: &gr2::Model,
    skeleton: &gr2::Model,
    extra: &HashMap<String, usize>,
) -> Vec<SkinnedGpuPart> {
    let place: HashMap<&str, usize> = skeleton
        .skeleton
        .iter()
        .enumerate()
        .map(|(i, bone)| (bone.name.as_str(), i))
        .collect();
    skinned_gpu_inner(model, &|name| place.get(name).copied(), extra)
}

/// [`skinned_gpu_with`] using a precompiled skeleton bone index table.
pub fn skinned_gpu_with_compiled(
    model: &gr2::Model,
    compiled: &CompiledSkeleton,
    extra: &HashMap<String, usize>,
) -> Vec<SkinnedGpuPart> {
    skinned_gpu_inner(model, &|name| compiled.index_of(name), extra)
}

fn skinned_gpu_inner(
    model: &gr2::Model,
    lookup: &dyn Fn(&str) -> Option<usize>,
    extra: &HashMap<String, usize>,
) -> Vec<SkinnedGpuPart> {
    let mut out = Vec::new();
    let lods = swtor_world::models::lod_levels(model);
    for (mi, m) in model.meshes.iter().enumerate() {
        if !swtor_world::models::drawn(m) || m.indices.is_empty() {
            continue;
        }
        let vcount = m.vertices.len();
        let mut joints: Vec<[u16; 4]> = Vec::with_capacity(vcount);
        let mut weights: Vec<[f32; 4]> = Vec::with_capacity(vcount);
        let mut weighted = false;
        let mut has_unweighted = false;

        for v in &m.vertices {
            let mut bones = [0u16; 4];
            let mut w = [0f32; 4];
            for (slot, (bone, weight)) in v.bones.iter().zip(v.weights).enumerate() {
                if weight <= 0.0 {
                    continue;
                }
                let Some(name) = m.bones.get(*bone as usize) else {
                    continue;
                };
                let Some(at) = lookup(name.as_str()).or_else(|| extra.get(name.as_str()).copied())
                else {
                    continue;
                };
                bones[slot] = at as u16;
                w[slot] = weight;
            }
            let total: f32 = w.iter().sum();
            if total > 0.0 {
                for weight in &mut w {
                    *weight /= total;
                }
                weighted = true;
            } else {
                has_unweighted = true;
            }
            joints.push(bones);
            weights.push(w);
        }

        if !weighted {
            continue;
        }

        if has_unweighted {
            let positions: Vec<[f32; 3]> = m
                .vertices
                .iter()
                .map(|v| v.position.map(|x| x * GR2_TO_METRES))
                .collect();
            let weighted_at: Vec<usize> = weights
                .iter()
                .enumerate()
                .filter_map(|(idx, w)| (w.iter().sum::<f32>() > 0.0).then_some(idx))
                .collect();
            fill_unweighted_nearest_spatial(&positions, &weighted_at, &mut joints, &mut weights);
            for (j, w) in joints.iter_mut().zip(&mut weights) {
                if w.iter().sum::<f32>() <= 0.0 {
                    *j = [0; 4];
                    *w = [1.0, 0.0, 0.0, 0.0];
                }
            }
        }

        for sub in m.submeshes() {
            if sub.indices.is_empty() {
                continue;
            }
            let counter_clockwise = swtor_world::models::winds(m, &sub.indices);
            let (mut mesh, used_bones) = bevy_submesh(
                m,
                &sub.indices,
                counter_clockwise,
                Some(&joints),
                Some(&weights),
                sub.material.is_some(),
            );
            if let Err(error) = mesh.generate_skinned_mesh_bounds() {
                bevy::log::warn!("{}: no skinned bounds ({error:?})", m.name);
            }
            out.push(SkinnedGpuPart {
                name: m.name.clone(),
                group: sub.material,
                mesh,
                has_skin: true,
                used_bones,
                lod: lods[mi],
            });
        }
    }
    out
}

/// Combines multiple compatible skinned `TriangleList` meshes into a single
/// Bevy `Mesh` so modular character pieces sharing a material draw in one call.
pub fn merge_skinned_meshes(meshes: &[&Mesh]) -> Option<Mesh> {
    use bevy::mesh::VertexAttributeValues;

    if meshes.len() < 2 {
        return None;
    }
    let mut total_verts = 0usize;
    let mut total_indices = 0usize;
    let mut any_uv1 = false;
    let mut any_uv2 = false;
    let mut any_tangent = false;

    for m in meshes {
        if m.primitive_topology() != PrimitiveTopology::TriangleList {
            return None;
        }
        let Some(VertexAttributeValues::Float32x3(pos)) = m.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            return None;
        };
        if m.attribute(Mesh::ATTRIBUTE_NORMAL).is_none()
            || m.attribute(Mesh::ATTRIBUTE_UV_0).is_none()
            || m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_none()
            || m.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT).is_none()
        {
            return None;
        }
        let indices = m.indices()?;
        total_verts = total_verts.checked_add(pos.len())?;
        total_indices = total_indices.checked_add(indices.len())?;
        any_uv1 |= m.attribute(Mesh::ATTRIBUTE_UV_1).is_some();
        any_uv2 |= m.attribute(crate::animated_uv::ATTRIBUTE_UV_2).is_some();
        any_tangent |= m.attribute(Mesh::ATTRIBUTE_TANGENT).is_some();
    }

    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(total_verts);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(total_verts);
    let mut uv0s: Vec<[f32; 2]> = Vec::with_capacity(total_verts);
    let mut uv1s: Vec<[f32; 2]> = if any_uv1 {
        Vec::with_capacity(total_verts)
    } else {
        Vec::new()
    };
    let mut uv2s: Vec<[f32; 2]> = if any_uv2 {
        Vec::with_capacity(total_verts)
    } else {
        Vec::new()
    };
    let mut tangents: Vec<[f32; 4]> = if any_tangent {
        Vec::with_capacity(total_verts)
    } else {
        Vec::new()
    };
    let mut joints: Vec<[u16; 4]> = Vec::with_capacity(total_verts);
    let mut weights: Vec<[f32; 4]> = Vec::with_capacity(total_verts);
    let mut indices_u32: Vec<u32> = Vec::with_capacity(total_indices);

    for m in meshes {
        let base = positions.len() as u32;
        let VertexAttributeValues::Float32x3(pos) = m.attribute(Mesh::ATTRIBUTE_POSITION)? else {
            return None;
        };
        let VertexAttributeValues::Float32x3(norm) = m.attribute(Mesh::ATTRIBUTE_NORMAL)? else {
            return None;
        };
        let VertexAttributeValues::Float32x2(u0) = m.attribute(Mesh::ATTRIBUTE_UV_0)? else {
            return None;
        };
        let VertexAttributeValues::Uint16x4(ji) = m.attribute(Mesh::ATTRIBUTE_JOINT_INDEX)? else {
            return None;
        };
        let VertexAttributeValues::Float32x4(jw) = m.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)?
        else {
            return None;
        };
        let vcount = pos.len();
        if norm.len() != vcount || u0.len() != vcount || ji.len() != vcount || jw.len() != vcount {
            return None;
        }
        positions.extend_from_slice(pos);
        normals.extend_from_slice(norm);
        uv0s.extend_from_slice(u0);
        joints.extend_from_slice(ji);
        weights.extend_from_slice(jw);

        if any_uv1 {
            if let Some(VertexAttributeValues::Float32x2(u1)) = m.attribute(Mesh::ATTRIBUTE_UV_1)
                && u1.len() == vcount
            {
                uv1s.extend_from_slice(u1);
            } else {
                uv1s.extend(std::iter::repeat_n([0.0, 0.0], vcount));
            }
        }
        if any_uv2 {
            if let Some(VertexAttributeValues::Float32x2(u2)) =
                m.attribute(crate::animated_uv::ATTRIBUTE_UV_2)
                && u2.len() == vcount
            {
                uv2s.extend_from_slice(u2);
            } else {
                uv2s.extend(std::iter::repeat_n([0.0, 0.0], vcount));
            }
        }
        if any_tangent {
            if let Some(VertexAttributeValues::Float32x4(t)) = m.attribute(Mesh::ATTRIBUTE_TANGENT)
                && t.len() == vcount
            {
                tangents.extend_from_slice(t);
            } else {
                tangents.extend(std::iter::repeat_n([1.0, 0.0, 0.0, 1.0], vcount));
            }
        }
        match m.indices()? {
            Indices::U16(idx) => indices_u32.extend(idx.iter().map(|&i| base + u32::from(i))),
            Indices::U32(idx) => indices_u32.extend(idx.iter().map(|&i| base + i)),
        }
    }

    let mut merged = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    merged.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    merged.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    merged.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv0s);
    if any_uv1 {
        merged.insert_attribute(Mesh::ATTRIBUTE_UV_1, uv1s);
    }
    if any_uv2 {
        merged.insert_attribute(crate::animated_uv::ATTRIBUTE_UV_2, uv2s);
    }
    if any_tangent {
        merged.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
    }
    merged.insert_attribute(
        Mesh::ATTRIBUTE_JOINT_INDEX,
        VertexAttributeValues::Uint16x4(joints),
    );
    merged.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights);
    if total_verts <= u16::MAX as usize {
        merged.insert_indices(Indices::U16(
            indices_u32.into_iter().map(|i| i as u16).collect(),
        ));
    } else {
        merged.insert_indices(Indices::U32(indices_u32));
    }
    let _ = merged.generate_skinned_mesh_bounds();
    Some(merged)
}

/// Each joint's place at `seconds` into `clip`, in metres, y up: what
/// [`posed_from_world`] moves a skin's vertices by.
pub fn pose_world(
    skeleton: &gr2::Model,
    clip: &Jba,
    clip_bone: &[Option<usize>],
    seconds: f32,
) -> Vec<gr2::Mat4> {
    let pose = clip.skeleton_pose_at(seconds);
    let index: HashMap<&str, usize> = skeleton
        .skeleton
        .iter()
        .zip(clip_bone)
        .filter_map(|(bone, clip)| Some((bone.name.as_str(), (*clip)?)))
        .collect();
    skeleton
        .posed(&|name: &str| index.get(name).map(|&i| pose[i]))
        .into_iter()
        .map(in_metres)
        .collect()
}

/// Evaluates [`pose_world`] into a reusable `out` buffer with zero heap
/// allocations once `out` has capacity for `skeleton.skeleton.len()`.
pub fn pose_world_into(
    skeleton: &gr2::Model,
    clip: &Jba,
    clip_bone: &[Option<usize>],
    seconds: f32,
    out: &mut Vec<gr2::Mat4>,
) {
    use fmt_swtor::jba::SkeletonSpace;
    use fmt_swtor::math::V3;

    out.clear();
    let n = skeleton.skeleton.len();
    out.reserve(n);
    let has_keys = clip.frames > 0 && !clip.bones.is_empty();
    let (i_frame, j_frame, t_blend) = if has_keys {
        let at = (seconds.max(0.0) * clip.fps).min((clip.frames.saturating_sub(1)) as f32);
        let i = at.floor() as usize;
        let j = (i + 1).min(clip.frames.saturating_sub(1));
        (i, j, at - i as f32)
    } else {
        (0, 0, 0.0)
    };
    for (bone_idx, bone) in skeleton.skeleton.iter().enumerate() {
        let local = match clip_bone.get(bone_idx).copied().flatten() {
            Some(clip_idx) if has_keys => {
                if let Some(cb) = clip.bones.get(clip_idx) {
                    let q = SkeletonSpace::rotation(
                        cb.rotations[i_frame].slerp(cb.rotations[j_frame], t_blend),
                    );
                    let t = SkeletonSpace::point(
                        cb.translations[i_frame].lerp(cb.translations[j_frame], t_blend),
                    );
                    let row = |v: V3, w: f32| [v.x, v.y, v.z, w];
                    [
                        row(q.rotate(V3::X), 0.0),
                        row(q.rotate(V3::Y), 0.0),
                        row(q.rotate(V3::Z), 0.0),
                        row(t, 1.0),
                    ]
                } else {
                    bone.local
                }
            }
            _ => bone.local,
        };
        let world = match bone.parent.and_then(|p| {
            let p = p as usize;
            (p < bone_idx).then(|| &out[p])
        }) {
            Some(parent) => gr2::mul(&local, parent),
            None => local,
        };
        out.push(world);
    }
    for m in out.iter_mut() {
        *m = in_metres(*m);
    }
}

/// Each joint's inverse bind matrix for Bevy's skinning: the same matrices
/// [`swtor_world::skin::inverse_bind_rest`] works out, half turn included,
/// written for column vectors.
pub fn inverse_bindposes(skeleton: &gr2::Model) -> Vec<bevy::math::Mat4> {
    inverse_bindposes_with(skeleton, &[])
}

/// [`inverse_bindposes`], then one matrix per cloth joint from the `.clo`
/// asset's `root_to_bone` inverse bind transforms (in metres).
pub fn inverse_bindposes_with(
    skeleton: &gr2::Model,
    cloth_inverse_binds: &[gr2::Mat4],
) -> Vec<bevy::math::Mat4> {
    let mut out: Vec<bevy::math::Mat4> = swtor_world::skin::inverse_bind_rest(skeleton)
        .iter()
        .map(bevy::math::Mat4::from_cols_array_2d)
        .collect();
    for inv in cloth_inverse_binds {
        out.push(bevy::math::Mat4::from_cols_array_2d(inv));
    }
    out
}

/// A cloth joint's transform from [`swtor_physics::cloth::ClothInstance::joint_matrices_metres`].
/// The matrix already carries the model-space half turn, matching [`joint_transforms`].
pub fn cloth_joint_transform(place: &gr2::Mat4) -> Transform {
    Transform::from_matrix(bevy::math::Mat4::from_cols_array_2d(place))
}

/// Each joint's transform under the body's root for Bevy's skinning, from
/// [`pose_world`]'s places. A joint carries its posed place followed by the
/// half turn back into the model's own frame, so that with
/// [`inverse_bindposes`] a vertex moves exactly as
/// [`swtor_world::skin::joint_matrix`] moves it.
pub fn joint_transforms(world: &[gr2::Mat4]) -> Vec<Transform> {
    let mut out = Vec::with_capacity(world.len());
    joint_transforms_into(world, &mut out);
    out
}

/// Writes [`joint_transforms`] into a reusable `out` buffer with zero
/// allocations once `out` has sufficient capacity.
pub fn joint_transforms_into(world: &[gr2::Mat4], out: &mut Vec<Transform>) {
    out.clear();
    out.reserve(world.len());
    for place in world {
        let turned = gr2::mul(place, &gr2::HALF_TURN_Y);
        out.push(Transform::from_matrix(
            bevy::math::Mat4::from_cols_array_2d(&turned),
        ));
    }
}

/// One bone's local-space rotation and translation in SWTOR's skeleton frame
/// (before `GR2_TO_METRES` scaling and parent multiplication).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalBone {
    pub rotation: Quat,
    pub translation: Vec3,
}

impl LocalBone {
    /// Decomposes a row-vector `gr2::Mat4` local bone matrix into rotation and
    /// translation.
    ///
    /// The effect points on a body's left hip, knee and elbow are stored
    /// mirrored along Y. A pose holds turns and moves only, so the mirror is
    /// lost, and what is left has to keep the bone's own X and Z axes
    /// (inferred). A Zakuul Knight's shield then lies along the outside of the
    /// forearm. With the sign taken out of X, as the plain decomposition does,
    /// it hangs behind the elbow.
    pub fn from_gr2_matrix(m: &gr2::Mat4) -> Self {
        let mut mat = bevy::math::Mat4::from_cols_array_2d(m);
        if mat.determinant() < 0.0 {
            mat.y_axis = -mat.y_axis;
        }
        let (_, rotation, translation) = mat.to_scale_rotation_translation();
        let rotation = if rotation.is_finite() && rotation.length_squared() > 1e-6 {
            rotation.normalize()
        } else {
            Quat::IDENTITY
        };
        Self {
            rotation,
            translation,
        }
    }

    /// Rebuilds the row-vector `gr2::Mat4` local bone matrix from rotation and
    /// translation.
    pub fn to_gr2_matrix(self) -> gr2::Mat4 {
        let q = if self.rotation.is_finite() && self.rotation.length_squared() > 1e-6 {
            self.rotation.normalize()
        } else {
            Quat::IDENTITY
        };
        bevy::math::Mat4::from_rotation_translation(q, self.translation).to_cols_array_2d()
    }
}

/// Samples a `.jba` clip into one local-space [`LocalBone`] per joint in
/// `skeleton`. Any bone not keyed by the clip keeps its rest local matrix from
/// `skeleton`.
pub fn sample_local(
    skeleton: &gr2::Model,
    clip: &Jba,
    clip_bone: &[Option<usize>],
    seconds: f32,
) -> Vec<LocalBone> {
    let pose = clip.skeleton_pose_at(seconds);
    skeleton
        .skeleton
        .iter()
        .enumerate()
        .map(|(i, bone)| match clip_bone.get(i).copied().flatten() {
            Some(clip_idx) => {
                let (q, t) = pose[clip_idx];
                LocalBone {
                    rotation: Quat::from_xyzw(q.x, q.y, q.z, q.w),
                    translation: Vec3::new(t.x, t.y, t.z),
                }
            }
            None => LocalBone::from_gr2_matrix(&bone.local),
        })
        .collect()
}

/// Samples a `.jba` clip into `out` using precomputed rest poses from
/// `compiled`, performing zero heap allocations once `out` has capacity.
pub fn sample_local_into(
    compiled: &CompiledSkeleton,
    clip: &Jba,
    clip_bone: &[Option<usize>],
    seconds: f32,
    out: &mut Vec<LocalBone>,
) {
    out.clear();
    out.reserve(compiled.bone_count);
    if clip.frames == 0 || clip.bones.is_empty() {
        out.extend_from_slice(&compiled.rest_local);
        return;
    }
    let at = (seconds.max(0.0) * clip.fps).min((clip.frames.saturating_sub(1)) as f32);
    let i = at.floor() as usize;
    let j = (i + 1).min(clip.frames.saturating_sub(1));
    let t = at - i as f32;
    for (bone_idx, rest) in compiled.rest_local.iter().enumerate() {
        let local = match clip_bone.get(bone_idx).copied().flatten() {
            Some(clip_idx) => {
                if let Some(cb) = clip.bones.get(clip_idx) {
                    let q = fmt_swtor::jba::SkeletonSpace::rotation(
                        cb.rotations[i].slerp(cb.rotations[j], t),
                    );
                    let p = fmt_swtor::jba::SkeletonSpace::point(
                        cb.translations[i].lerp(cb.translations[j], t),
                    );
                    LocalBone {
                        rotation: Quat::from_xyzw(q.x, q.y, q.z, q.w),
                        translation: Vec3::new(p.x, p.y, p.z),
                    }
                } else {
                    *rest
                }
            }
            None => *rest,
        };
        out.push(local);
    }
}

/// How fast a line's face fades in over the body's own face, per second:
/// a quarter of a second from none to whole.
pub const FACE_FADE_IN_PER_SECOND: f32 = 4.0;

/// How fast the face fades out once its line is over, per second: half a
/// second from whole to none.
pub const FACE_FADE_OUT_PER_SECOND: f32 = 2.0;

/// Adds one face bone's key to the body's current pose of that bone, `out`.
/// `rest` is the bone's rest pose. The bone turns by the turn from its rest
/// toward the key, and moves by the move from its rest toward the key, both
/// at `weight`, so what the body's clip does with the bone stays.
///
/// The order of the turns is the game's own: the rest turn undone, then the
/// part way turn, then the bone's current turn. On a bone whose rest turn is
/// large and about another axis than the key's (the gree's jaw), that is not
/// the key's own turn.
fn add_face_key(
    out: &mut LocalBone,
    rest: &LocalBone,
    key: &fmt_swtor::facefx::SkeletonKey,
    weight: f32,
) {
    let w = (weight * key.weight).clamp(0.0, 1.0);
    if w <= 0.0 {
        return;
    }
    let turn = Quat::from_xyzw(key.turn.x, key.turn.y, key.turn.z, key.turn.w);
    let place = Vec3::new(key.place.x, key.place.y, key.place.z);
    // `slerp` takes the shorter way round.
    let delta = rest.rotation.conjugate() * rest.rotation.slerp(turn, w);
    out.rotation = (delta * out.rotation).normalize();
    out.translation += (place - rest.translation) * w;
}

/// Adds a whole face to `local` ([`apply_face_local_weighted`]).
pub fn apply_face_local(
    skeleton: &gr2::Model,
    local: &mut [LocalBone],
    face: &[fmt_swtor::facefx::SkeletonKey],
) {
    apply_face_local_weighted(skeleton, local, face, 1.0);
}

/// Adds the face's keys to the body's current pose at `weight`: the `fc_*`
/// bones, and the head and neck, which nod and tilt over the body's own
/// motion.
pub fn apply_face_local_weighted(
    skeleton: &gr2::Model,
    local: &mut [LocalBone],
    face: &[fmt_swtor::facefx::SkeletonKey],
    weight: f32,
) {
    for key in face {
        let found = skeleton.skeleton.iter().position(|b| b.name == key.name);
        if let Some(at) = found
            && let Some(out) = local.get_mut(at)
        {
            let rest = LocalBone::from_gr2_matrix(&skeleton.skeleton[at].local);
            add_face_key(out, &rest, key, weight);
        }
    }
}

/// [`apply_face_local_weighted`] with `compiled`'s bone indices and rest
/// pose, and no heap allocations.
pub fn apply_face_local_weighted_into(
    compiled: &CompiledSkeleton,
    local: &mut [LocalBone],
    face: &[fmt_swtor::facefx::SkeletonKey],
    weight: f32,
) {
    if weight <= 0.0 {
        return;
    }
    for key in face {
        if let Some(at) = compiled.index_of(&key.name)
            && let (Some(out), Some(rest)) = (local.get_mut(at), compiled.rest_local.get(at))
        {
            add_face_key(out, rest, key, weight);
        }
    }
}

/// How far each part of a head's wrinkle maps shows, from the places of the
/// three wrinkle bones in the posed skeleton: the two amounts its shader
/// takes. Zero on a skeleton without the bones.
///
/// Each bone's place is read in centimetres. A place past 1 cm on all three
/// axes counts as 1 on each, and one past -1 cm on all three as -1. The first
/// two bones fill the first three numbers of an amount each, and the third
/// bone's x and y fill the last ones.
pub fn wrinkle_amounts(compiled: &CompiledSkeleton, local: &[LocalBone]) -> [Vec4; 2] {
    let Some(bones) = compiled.wrinkle_bones else {
        return [Vec4::ZERO; 2];
    };
    let [one, two, three] = bones.map(|at| {
        let place =
            local.get(at).map_or(Vec3::ZERO, |b| b.translation) * fmt_swtor::facefx::SKELETON_UNITS;
        if place.cmpgt(Vec3::ONE).all() {
            Vec3::ONE
        } else if place.cmplt(Vec3::NEG_ONE).all() {
            Vec3::NEG_ONE
        } else {
            place
        }
    });
    [one.extend(three.x), two.extend(three.y)]
}

/// Runs forward kinematics over `local` (one [`LocalBone`] per joint in
/// `skeleton`) and returns clip-frame world matrices in metres.
pub fn world_from_local(skeleton: &gr2::Model, local: &[LocalBone]) -> Vec<gr2::Mat4> {
    let mut out = Vec::with_capacity(skeleton.skeleton.len());
    world_from_local_into(skeleton, local, &mut out);
    out
}

/// Runs forward kinematics over `local` into `out` with zero allocations once
/// `out` has capacity for `skeleton.skeleton.len()`.
pub fn world_from_local_into(skeleton: &gr2::Model, local: &[LocalBone], out: &mut Vec<gr2::Mat4>) {
    out.clear();
    out.reserve(skeleton.skeleton.len());
    for (i, bone) in skeleton.skeleton.iter().enumerate() {
        let local_mat = local.get(i).map_or(bone.local, |b| b.to_gr2_matrix());
        let world = match bone.parent.and_then(|p| {
            let p = p as usize;
            (p < i).then(|| &out[p])
        }) {
            Some(parent) => gr2::mul(&local_mat, parent),
            None => local_mat,
        };
        out.push(world);
    }
    for m in out.iter_mut() {
        *m = in_metres(*m);
    }
}

/// [`pose_world`] with a face added to the clip's pose
/// ([`apply_face_local`]). The face's keys are in the skeleton's own space
/// already ([`fmt_swtor::facefx::skeleton_keys`]).
pub fn pose_world_with_face(
    skeleton: &gr2::Model,
    clip: &Jba,
    clip_bone: &[Option<usize>],
    seconds: f32,
    face: &[fmt_swtor::facefx::SkeletonKey],
) -> Vec<gr2::Mat4> {
    let mut local = sample_local(skeleton, clip, clip_bone, seconds);
    apply_face_local(skeleton, &mut local, face);
    let posed: HashMap<&str, &LocalBone> = skeleton
        .skeleton
        .iter()
        .map(|bone| bone.name.as_str())
        .zip(&local)
        .collect();
    skeleton
        .posed(&|name: &str| {
            posed.get(name).map(|b| {
                let (q, t) = (b.rotation, b.translation);
                (
                    fmt_swtor::math::Quat {
                        x: q.x,
                        y: q.y,
                        z: q.z,
                        w: q.w,
                    },
                    fmt_swtor::math::V3::new(t.x, t.y, t.z),
                )
            })
        })
        .into_iter()
        .map(in_metres)
        .collect()
}

/// Where a skin's vertices and normals go with `world`, one place a joint, in
/// metres and y up: the weighted places, the way a renderer skins them.
pub fn posed_from_world(skin: &Skin, world: &[gr2::Mat4]) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
    let mut positions = Vec::with_capacity(skin.rest.len());
    let mut normals = Vec::with_capacity(skin.rest.len());
    for i in 0..skin.rest.len() {
        let mut blended: gr2::Mat4 = [[0.0; 4]; 4];
        let mut total = 0.0;
        for (slot, weight) in skin.weights[i].iter().enumerate() {
            if *weight <= 0.0 {
                continue;
            }
            let joint = skin.bones[i][slot] as usize;
            let (Some(place), Some(inverse)) = (world.get(joint), skin.inverse_bind.get(joint))
            else {
                continue;
            };
            let moved = swtor_world::skin::joint_matrix(inverse, place);
            for (row, out) in blended.iter_mut().enumerate() {
                for (cell, value) in out.iter_mut().enumerate() {
                    *value += weight * moved[row][cell];
                }
            }
            total += weight;
        }
        let rest = skin.rest[i];
        if total <= 0.0 {
            positions.push(rest);
            normals.push(skin.normals[i]);
            continue;
        }
        // The weights were made to sum to one over the joints that were
        // found; the rest of the skeleton's own place leaves the vertex as
        // the file has it.
        let place = blended.map(|row| row.map(|x| x / total));
        positions.push(moved_by(&place, [rest[0], rest[1], rest[2], 1.0]));
        let n = skin.normals[i];
        let turned = [0, 1, 2].map(|j| (0..3).map(|k| n[k] * place[k][j]).sum::<f32>());
        let length = turned.iter().map(|x| x * x).sum::<f32>().sqrt();
        normals.push(if length > 1e-6 {
            turned.map(|x| x / length)
        } else {
            n
        });
    }
    (positions, normals)
}

/// `v` through `m`, for row vectors.
fn moved_by(m: &gr2::Mat4, v: [f32; 4]) -> [f32; 3] {
    [0, 1, 2].map(|j| (0..4).map(|k| v[k] * m[k][j]).sum())
}

/// An instance's rotation property as a turn. The three numbers are
/// degrees. On the Jedi Knight's ship, upright furniture turns only by the
/// second (0, ±90, 180), so it is yaw about the vertical (y); the first is
/// read as pitch about x and the third as roll about z, applied yaw, then
/// pitch, then roll. [verify] the direction of positive yaw, and the order
/// when more than one is non-zero (none on that ship).
pub fn placement_rotation(r: [f32; 3]) -> Quat {
    bevy_turn(swtor_world::spawners::placement_turn(r))
}

/// A turn from the world crate's math into Bevy's.
pub fn bevy_turn(q: fmt_swtor::math::Quat) -> Quat {
    let [x, y, z, w] = q.to_xyzw();
    Quat::from_xyzw(x, y, z, w)
}

/// Turns a `+Z`-facing character model to face the spawner's `-Z` forward axis.
pub fn npc_spawn_rotation(q: fmt_swtor::math::Quat) -> Quat {
    bevy_turn(q) * Quat::from_rotation_y(std::f32::consts::PI)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mirrored_effect_point_keeps_its_x_and_z_axes() {
        use bevy::math::{Mat4, Quat, Vec3};
        let turn = Quat::from_euler(bevy::math::EulerRot::XYZ, 0.4, -1.1, 2.0);
        let at = Vec3::new(0.1, -0.2, 0.3);
        let plain = Mat4::from_rotation_translation(turn, at);
        let mirrored = plain * Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0));
        for m in [plain, mirrored] {
            let bone = LocalBone::from_gr2_matrix(&m.to_cols_array_2d());
            let whole = Mat4::from_quat(bone.rotation);
            for axis in [Vec3::X, Vec3::Z] {
                let off = whole.transform_vector3(axis) - m.transform_vector3(axis);
                assert!(off.length() < 1e-5, "{axis} is off by {off}");
            }
            assert!((bone.translation - at).length() < 1e-5);
        }
    }
    use fmt_swtor::gr2::{Mesh as GMesh, Piece, Vertex};

    fn quad(indices: Vec<u16>) -> GMesh {
        let v = |x: f32, y: f32| Vertex {
            position: [x, y, 0.0],
            normal: [0.0, 0.0, 1.0],
            ..Default::default()
        };
        GMesh {
            name: "quad".into(),
            vertex_size: 24,
            vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)],
            indices,
            pieces: vec![],
            bones: vec![],
        }
    }

    #[test]
    fn a_face_fading_in_moves_its_bones_part_way() {
        let bone = |name: &str| gr2::Bone {
            name: name.into(),
            parent: None,
            local: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            inverse_bind: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        };
        let skeleton = gr2::Model {
            kind: gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![bone("Head"), bone("fc_jaw")],
            attachments: vec![],
        };
        let turned = Quat::from_rotation_x(1.0);
        let key = fmt_swtor::facefx::SkeletonKey {
            name: "fc_jaw".into(),
            turn: fmt_swtor::math::Quat {
                x: turned.x,
                y: turned.y,
                z: turned.z,
                w: turned.w,
            },
            place: fmt_swtor::math::V3::new(0.0, 0.2, 0.0),
            weight: 1.0,
        };
        let rest = || {
            vec![
                LocalBone {
                    rotation: Quat::IDENTITY,
                    translation: Vec3::ZERO
                };
                2
            ]
        };
        let mut half = rest();
        apply_face_local_weighted(&skeleton, &mut half, std::slice::from_ref(&key), 0.5);
        assert!((half[1].translation.y - 0.1).abs() < 1e-5);
        assert!((half[1].rotation.angle_between(Quat::IDENTITY) - 0.5).abs() < 1e-4);
        assert_eq!(
            half[0].rotation,
            Quat::IDENTITY,
            "the face has no key for the head"
        );
        let mut whole = rest();
        apply_face_local(&skeleton, &mut whole, std::slice::from_ref(&key));
        assert!((whole[1].translation.y - 0.2).abs() < 1e-6);
        let mut none = rest();
        apply_face_local_weighted(&skeleton, &mut none, std::slice::from_ref(&key), 0.0);
        assert_eq!(none[1].translation, Vec3::ZERO);
    }

    fn face_skeleton() -> gr2::Model {
        let bone = |name: &str, parent: Option<u32>, turn: Quat, place: Vec3| gr2::Bone {
            name: name.into(),
            parent,
            local: LocalBone {
                rotation: turn,
                translation: place,
            }
            .to_gr2_matrix(),
            inverse_bind: IDENTITY,
        };
        let still = Quat::IDENTITY;
        gr2::Model {
            kind: gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                bone("Root", None, still, Vec3::ZERO),
                bone("Head", Some(0), still, Vec3::new(0.0, 0.016, 0.0)),
                bone(
                    "fc_eye_left",
                    Some(1),
                    Quat::from_rotation_y(0.136),
                    Vec3::new(0.003, 0.001, 0.008),
                ),
                bone("fc_wrinkle1", Some(1), still, Vec3::ZERO),
                bone("fc_wrinkle2", Some(1), still, Vec3::ZERO),
                bone("fc_wrinkle3", Some(1), still, Vec3::ZERO),
            ],
            attachments: vec![],
        }
    }

    fn face_key(name: &str, turn: Quat, place: Vec3) -> fmt_swtor::facefx::SkeletonKey {
        fmt_swtor::facefx::SkeletonKey {
            name: name.into(),
            turn: fmt_swtor::math::Quat {
                x: turn.x,
                y: turn.y,
                z: turn.z,
                w: turn.w,
            },
            place: fmt_swtor::math::V3::new(place.x, place.y, place.z),
            weight: 1.0,
        }
    }

    #[test]
    fn a_face_adds_to_the_body_pose_and_moves_the_head() {
        let skeleton = face_skeleton();
        let compiled = CompiledSkeleton::new(&skeleton);
        // The body's clip has turned the head and looks to a side.
        let mut body = compiled.rest_local.clone();
        body[1].rotation = Quat::from_rotation_y(0.4);
        body[2].rotation = Quat::from_rotation_y(0.136 + 0.3);
        body[2].translation += Vec3::new(0.0, 0.0005, 0.0);
        // The face nods the head, and leaves the eye where it rests.
        let rest = compiled.rest_local[2];
        let face = [
            face_key("Head", Quat::from_rotation_x(0.2), rest_place(&compiled, 1)),
            face_key("fc_eye_left", rest.rotation, rest.translation),
        ];
        let mut posed = body.clone();
        apply_face_local_weighted_into(&compiled, &mut posed, &face, 1.0);
        let nodded = Quat::from_rotation_x(0.2) * Quat::from_rotation_y(0.4);
        assert!(posed[1].rotation.angle_between(nodded) < 3e-3);
        assert!(posed[1].translation.distance(body[1].translation) < 1e-6);
        assert!(
            posed[2].rotation.angle_between(body[2].rotation) < 3e-3,
            "an eye the face leaves alone keeps the clip's look"
        );
        assert!(posed[2].translation.distance(body[2].translation) < 1e-7);
        // Half way in, the head has nodded half as far.
        let mut half = body.clone();
        apply_face_local_weighted_into(&compiled, &mut half, &face, 0.5);
        let nodded = Quat::from_rotation_x(0.1) * Quat::from_rotation_y(0.4);
        assert!(half[1].rotation.angle_between(nodded) < 3e-3);
        // A bone the actor gives no weight stays with the body.
        let mut root = face.clone();
        root[0].weight = 0.0;
        let mut still = body.clone();
        apply_face_local_weighted_into(&compiled, &mut still, &root, 1.0);
        assert_eq!(still[1], body[1]);
    }

    fn rest_place(compiled: &CompiledSkeleton, bone: usize) -> Vec3 {
        compiled.rest_local[bone].translation
    }

    #[test]
    fn wrinkle_bones_give_the_shader_its_amounts() {
        let skeleton = face_skeleton();
        let compiled = CompiledSkeleton::new(&skeleton);
        assert_eq!(compiled.wrinkle_bones, Some([3, 4, 5]));
        let mut local = compiled.rest_local.clone();
        assert_eq!(wrinkle_amounts(&compiled, &local), [Vec4::ZERO; 2]);
        local[3].translation = Vec3::new(0.0005, -0.00025, 0.0021);
        local[4].translation = Vec3::new(0.0012, 0.003, 0.0011);
        local[5].translation = Vec3::new(0.001, -0.0005, 0.009);
        let [first, second] = wrinkle_amounts(&compiled, &local);
        // One axis past 1 cm is left as it is; the last number is the third
        // bone's x.
        assert!(first.abs_diff_eq(Vec4::new(0.5, -0.25, 2.1, 1.0), 1e-5));
        // Past 1 cm on every axis counts as 1.
        assert!(second.abs_diff_eq(Vec4::new(1.0, 1.0, 1.0, -0.5), 1e-5));
        local[4].translation = Vec3::splat(-0.0015);
        let [_, second] = wrinkle_amounts(&compiled, &local);
        assert!(second.abs_diff_eq(Vec4::new(-1.0, -1.0, -1.0, -0.5), 1e-5));

        // A skeleton without all three bones draws none.
        let mut bald = face_skeleton();
        bald.skeleton.pop();
        let bald = CompiledSkeleton::new(&bald);
        assert_eq!(wrinkle_amounts(&bald, &local), [Vec4::ZERO; 2]);
    }

    #[test]
    fn converts_to_metres_and_flips_when_needed() {
        let model = gr2::Model {
            kind: gr2::Kind::Model,
            bounds: Default::default(),
            meshes: vec![quad(vec![0, 2, 1, 0, 3, 2]), quad(vec![])],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };
        let out = meshes(&model);
        assert_eq!(out.len(), 1, "the empty mesh is left out");
        let mesh = &out[0].1;
        let bounds = super::submeshes(&model)[0].bounds;
        assert_eq!(bounds.min, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.max, [10.0, 10.0, 0.0], "the part's box in metres");
        let Some(Indices::U16(i)) = mesh.indices() else {
            panic!()
        };
        assert_eq!(i[..3], [0, 1, 2], "flipped to counter-clockwise");
        let pos = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap();
        assert_eq!(pos[2], [10.0, 10.0, 0.0]);
    }

    #[test]
    fn a_part_takes_the_material_its_piece_names() {
        let mut mesh = quad(vec![0, 1, 2, 0, 2, 3]);
        mesh.name = "prop".into();
        mesh.pieces = vec![Piece {
            first_face: 0,
            faces: 2,
            material: Some(1),
            bounds: Default::default(),
        }];
        let model = gr2::Model {
            kind: gr2::Kind::Model,
            bounds: Default::default(),
            meshes: vec![mesh],
            materials: vec![
                r"\art\shaders\materials\a".into(),
                r"\art\shaders\materials\b".into(),
            ],
            skeleton: vec![],
            attachments: vec![],
        };
        let parts = submeshes(&model);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].name, "prop");
        assert_eq!(
            parts[0].material.as_deref(),
            Some(r"\art\shaders\materials\b")
        );

        // Two materials make two parts, the second numbered; a piece that
        // names an index the model does not have keeps no material.
        let mut split = quad(vec![0, 1, 2, 0, 2, 3]);
        split.pieces = vec![
            Piece {
                first_face: 0,
                faces: 1,
                material: Some(0),
                bounds: Default::default(),
            },
            Piece {
                first_face: 1,
                faces: 1,
                material: Some(9),
                bounds: Default::default(),
            },
        ];
        let model = gr2::Model {
            meshes: vec![split],
            ..model
        };
        let parts = submeshes(&model);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].name, "quad");
        assert_eq!(
            parts[0].material.as_deref(),
            Some(r"\art\shaders\materials\a")
        );
        assert_eq!(parts[1].name, "quad.1");
        assert_eq!(parts[1].material, None, "no material at that index");
    }

    /// A skeleton of one joint at the origin, and a quad weighted wholly to
    /// it.
    fn weighted_quad() -> (gr2::Model, gr2::Model) {
        let mut mesh = quad(vec![0, 1, 2, 0, 2, 3]);
        mesh.bones = vec!["Root".into()];
        for v in &mut mesh.vertices {
            v.bones = [0, 0, 0, 0];
            v.weights = [1.0, 0.0, 0.0, 0.0];
        }
        let model = gr2::Model {
            kind: gr2::Kind::Model,
            bounds: Default::default(),
            meshes: vec![mesh],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };
        let skeleton = gr2::Model {
            kind: gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![gr2::Bone {
                name: "Root".into(),
                parent: None,
                local: IDENTITY,
                inverse_bind: IDENTITY,
            }],
            attachments: vec![],
        };
        (model, skeleton)
    }

    #[test]
    fn a_skin_at_rest_keeps_the_files_vertices_and_goes_where_its_joint_goes() {
        let (model, skeleton) = weighted_quad();
        let parts = super::skinned(&model, &skeleton);
        assert_eq!(parts.len(), 1, "a weighted mesh is one skinned part");
        assert_eq!(parts[0].skin.vertices(), 4);
        let rest = super::rest_places(&skeleton);
        let (positions, normals) = super::posed_from_world(&parts[0].skin, &rest);
        for (got, was) in positions.iter().zip(&parts[0].skin.rest) {
            assert!((got[0] - was[0]).abs() < 1e-5, "{got:?} from {was:?}");
            assert!((got[1] - was[1]).abs() < 1e-5, "{got:?} from {was:?}");
        }
        assert_eq!(normals[0], [0.0, 0.0, 1.0], "the normal is turned too");

        // The joint moves two metres along the skeleton's x, so every vertex
        // goes with it. The model is stored half a turn about y from the
        // skeleton, so in the model's own frame that is two metres along −x.
        let mut moved = rest.clone();
        moved[0][3][0] += 2.0;
        let (positions, _) = super::posed_from_world(&parts[0].skin, &moved);
        for (got, was) in positions.iter().zip(&parts[0].skin.rest) {
            assert!(
                (got[0] - (was[0] - 2.0)).abs() < 1e-5,
                "{got:?} from {was:?}"
            );
        }
    }

    #[test]
    fn the_gpu_skinning_matrices_move_a_vertex_as_the_cpu_skin_does() {
        let (model, skeleton) = weighted_quad();
        let parts = super::skinned(&model, &skeleton);
        let skin = &parts[0].skin;
        // A posed joint: turned a quarter about z and moved, so neither the
        // order of the matrices nor the half turn can hide.
        let mut posed = super::rest_places(&skeleton);
        posed[0] = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.3, 0.5, -0.2, 1.0],
        ];
        let (cpu, _) = super::posed_from_world(skin, &posed);
        let joint = super::joint_transforms(&posed)[0].to_matrix();
        let bind = super::inverse_bindposes(&skeleton)[0];
        for (i, rest) in skin.rest.iter().enumerate() {
            let gpu = (joint * bind).transform_point3(bevy::math::Vec3::from(*rest));
            for k in 0..3 {
                assert!((gpu[k] - cpu[i][k]).abs() < 1e-4, "{gpu:?} vs {:?}", cpu[i]);
            }
        }
    }

    #[test]
    fn a_cloth_bone_binds_after_the_skeleton_and_moves_with_its_particle() {
        let (model, skeleton) = weighted_quad();
        let mut mesh = model.meshes[0].clone();
        mesh.bones = vec!["newtonparticle0".into()];
        let model = gr2::Model {
            meshes: vec![mesh],
            ..model
        };
        let extra = HashMap::from([("newtonparticle0".to_string(), 1usize)]);
        let parts = super::skinned_with(&model, &skeleton, &extra);
        assert_eq!(parts.len(), 1);
        let skin = &parts[0].skin;
        assert_eq!(skin.vertices(), 4);
        for bones in &skin.bones {
            assert_eq!(bones[0], 1, "the particle takes the joint after Root");
        }

        // A skeleton of one joint and a cloth bone that rests a metre up: the
        // bind array is the skeleton's, then the inverse of that place.
        let rest = [0.0, 1.0, 0.0];
        let mut inv_rest = IDENTITY;
        inv_rest[3] = [-rest[0], -rest[1], -rest[2], 1.0];
        let bind = super::inverse_bindposes_with(&skeleton, &[inv_rest]);
        assert_eq!(bind.len(), 2);
        let mut at_rest = IDENTITY;
        at_rest[3] = [rest[0], rest[1], rest[2], 1.0];
        let joint = super::cloth_joint_transform(&at_rest).to_matrix();
        for was in &skin.rest {
            let gpu = (joint * bind[1]).transform_point3(bevy::math::Vec3::from(*was));
            assert!((gpu.x - was[0]).abs() < 1e-5, "{gpu:?} from {was:?}");
            assert!((gpu.y - was[1]).abs() < 1e-5, "{gpu:?} from {was:?}");
        }

        // A quarter turn about z at the particle, then half a metre up: a
        // vertex two metres across from the particle turns to lie above it.
        let mut moved = IDENTITY;
        moved[0] = [0.0, 1.0, 0.0, 0.0];
        moved[1] = [-1.0, 0.0, 0.0, 0.0];
        moved[3] = [rest[0], rest[1] + 0.5, rest[2], 1.0];
        let joint = super::cloth_joint_transform(&moved).to_matrix();
        let two_across = bevy::math::Vec3::new(2.0, 1.0, 0.0);
        let gpu = (joint * bind[1]).transform_point3(two_across);
        let want = bevy::math::Vec3::new(0.0, 3.5, 0.0);
        assert!((gpu - want).length() < 1e-5, "{gpu:?} wanted {want:?}");
    }

    #[test]
    fn a_mesh_splits_by_material_group_so_each_draws_its_own() {
        // A head's eyeballs are its second material group: the caller needs
        // them as their own mesh to give them the eye material.
        let (mut model, skeleton) = weighted_quad();
        model.meshes[0].pieces = vec![
            Piece {
                first_face: 0,
                faces: 1,
                material: Some(0),
                bounds: Default::default(),
            },
            Piece {
                first_face: 1,
                faces: 1,
                material: Some(1),
                bounds: Default::default(),
            },
        ];
        let parts = super::skinned(&model, &skeleton);
        assert_eq!(parts.len(), 2, "one piece a material group");
        assert_eq!(parts[0].group, Some(0));
        assert_eq!(parts[1].group, Some(1));
        assert_eq!(parts[0].skin.vertices(), 4);
        let Some(Indices::U16(first)) = parts[0].mesh.indices() else {
            panic!()
        };
        assert_eq!(first.len(), 3, "each group keeps its own faces");
    }

    #[test]
    fn a_vertex_with_no_weight_takes_the_nearest_weighted_vertexs_joints() {
        // A hair mesh writes some of its strands with no weight at all. Those
        // vertices used to keep joint 0, the skeleton's root, and stayed in
        // place when the head moved.
        let mut mesh = quad(vec![0, 1, 2, 0, 2, 3]);
        mesh.bones = vec!["Head".into()];
        for v in &mut mesh.vertices {
            v.bones = [0, 0, 0, 0];
            v.weights = [1.0, 0.0, 0.0, 0.0];
        }
        for v in &mut mesh.vertices[1..] {
            v.weights = [0.0; 4];
        }
        let model = gr2::Model {
            kind: gr2::Kind::Model,
            bounds: Default::default(),
            meshes: vec![mesh],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };
        let bone = |name: &str, parent: Option<u32>| gr2::Bone {
            name: name.into(),
            parent,
            local: IDENTITY,
            inverse_bind: IDENTITY,
        };
        let skeleton = gr2::Model {
            kind: gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![bone("Root", None), bone("Head", Some(0))],
            attachments: vec![],
        };
        let parts = super::skinned(&model, &skeleton);
        assert_eq!(parts.len(), 1);
        let skin = &parts[0].skin;
        for (i, bones) in skin.bones.iter().enumerate() {
            assert_eq!(bones[0], 1, "vertex {i} should take the head joint");
            assert!((skin.weights[i][0] - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn a_mesh_with_no_weights_is_left_to_the_file() {
        let (mut model, skeleton) = weighted_quad();
        for v in &mut model.meshes[0].vertices {
            v.weights = [0.0; 4];
        }
        assert!(super::skinned(&model, &skeleton).is_empty());
    }

    #[test]
    fn placement_yaw_turns_about_the_vertical() {
        let q = super::placement_rotation([0.0, 90.0, 0.0]);
        let up = q * bevy::math::Vec3::Y;
        assert!((up - bevy::math::Vec3::Y).length() < 1e-5);
        // A quarter yaw takes +z to +x (counter-clockwise seen from above).
        let fwd = q * bevy::math::Vec3::Z;
        assert!((fwd - bevy::math::Vec3::X).length() < 1e-5, "{fwd}");
        let none = super::placement_rotation([0.0, 0.0, 0.0]);
        assert!(none.angle_between(bevy::math::Quat::IDENTITY) < 1e-6);
    }

    #[test]
    fn npc_spawn_rotation_turns_model_forward_to_spawner_forward() {
        let spawner_turn = swtor_world::spawners::placement_turn([0.0, 0.0, 0.0]);
        let npc_rot = super::npc_spawn_rotation(spawner_turn);
        let facing = npc_rot * bevy::math::Vec3::Z;
        assert!(
            (facing - bevy::math::Vec3::NEG_Z).length() < 1e-5,
            "{facing}"
        );
    }

    #[cfg(unix)]
    mod alloc_guard {
        use std::alloc::{GlobalAlloc, Layout, System};
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

        struct CountingAlloc;

        static ACTIVE: AtomicBool = AtomicBool::new(false);
        static OWNER_TID: AtomicU64 = AtomicU64::new(0);
        static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
        static REALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
        static TEST_LOCK: Mutex<()> = Mutex::new(());

        #[global_allocator]
        static GLOBAL: CountingAlloc = CountingAlloc;

        #[inline]
        fn is_tracked() -> bool {
            if !ACTIVE.load(Ordering::Relaxed) {
                return false;
            }
            // SAFETY: `libc::pthread_self` reads the OS thread ID without TLS lazy init or allocation.
            let tid = unsafe { libc::pthread_self() as u64 };
            OWNER_TID.load(Ordering::Relaxed) == tid
        }

        unsafe impl GlobalAlloc for CountingAlloc {
            unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
                if is_tracked() {
                    ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
                }
                unsafe { System.alloc(layout) }
            }

            unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
                if is_tracked() {
                    ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
                }
                unsafe { System.alloc_zeroed(layout) }
            }

            unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
                if is_tracked() {
                    REALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
                }
                unsafe { System.realloc(ptr, layout, new_size) }
            }

            unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
                unsafe { System.dealloc(ptr, layout) }
            }
        }

        pub struct Scope {
            _guard: std::sync::MutexGuard<'static, ()>,
        }

        impl Scope {
            pub fn start() -> Self {
                let guard = TEST_LOCK.lock().unwrap();
                ALLOC_COUNT.store(0, Ordering::SeqCst);
                REALLOC_COUNT.store(0, Ordering::SeqCst);
                let tid = unsafe { libc::pthread_self() as u64 };
                OWNER_TID.store(tid, Ordering::SeqCst);
                ACTIVE.store(true, Ordering::SeqCst);
                Self { _guard: guard }
            }

            pub fn counts(&self) -> (usize, usize) {
                (
                    ALLOC_COUNT.load(Ordering::SeqCst),
                    REALLOC_COUNT.load(Ordering::SeqCst),
                )
            }
        }

        impl Drop for Scope {
            fn drop(&mut self) {
                ACTIVE.store(false, Ordering::SeqCst);
            }
        }
    }

    fn multi_bone_skeleton() -> gr2::Model {
        let bone = |name: &str, parent: Option<u32>, y: f32| {
            let mut local = IDENTITY;
            local[3][1] = y;
            gr2::Bone {
                name: name.into(),
                parent,
                local,
                inverse_bind: IDENTITY,
            }
        };
        // Includes multiple roots, branching chains, and an out-of-order parent
        // (index 10 has parent 11) to verify DFS intervals handle arbitrary order.
        gr2::Model {
            kind: gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                bone("Root", None, 0.0),                 // 0
                bone("Pelvis", Some(0), 0.1),            // 1
                bone("LeftLeg", Some(1), -0.05),         // 2
                bone("RootSpine", Some(0), 0.05),        // 3
                bone("LowerBack", Some(3), 0.02),        // 4
                bone("Chest", Some(4), 0.02),            // 5
                bone("Chest2", Some(5), 0.02),           // 6
                bone("Neck", Some(6), 0.02),             // 7
                bone("Neck1", Some(7), 0.01),            // 8
                bone("Head", Some(8), 0.02),             // 9
                bone("fc_jaw", Some(11), 0.005),         // 10 (parent 11 > 10)
                bone("fc_root", Some(9), 0.005),         // 11
                bone("RightWeapon", Some(5), 0.03),      // 12
                bone("LeftWeapon", Some(5), 0.03),       // 13
                bone("socket_saber_left", Some(1), 0.0), // 14
                bone("fx_hand", Some(12), 0.01),         // 15
                bone("IndependentRoot", None, 0.2),      // 16
                bone("IndependentChild", Some(16), 0.1), // 17
            ],
            attachments: vec![],
        }
    }

    #[test]
    fn compiled_skeleton_is_descendant_matches_legacy_parent_walk() {
        let skeleton = multi_bone_skeleton();
        let compiled = CompiledSkeleton::new(&skeleton);
        let n = skeleton.skeleton.len();
        for a in 0..n {
            for b in 0..n {
                let want = crate::blend::is_descendant(&skeleton, b, a);
                let got = compiled.is_descendant(a, b);
                assert_eq!(got, want, "mismatch for parent={a}, child={b}");
            }
        }
        assert!(!compiled.is_descendant(n, 0));
        assert!(!compiled.is_descendant(0, n));
        assert_eq!(compiled.index_of("HEAD"), Some(9));
        assert_eq!(compiled.index_of("socket_saber_left"), Some(14));
        assert_eq!(compiled.head, Some(9));
        assert_eq!(compiled.right_weapon, Some(12));
        assert_eq!(compiled.left_weapon, Some(13));
        assert_eq!(
            crate::blend::BoneMask::UpperBody.resolve_compiled(&compiled),
            crate::blend::BoneMask::UpperBody
                .resolve(&skeleton)
                .as_deref()
        );
        assert_eq!(
            crate::blend::BoneMask::HeadOnly.resolve_compiled(&compiled),
            crate::blend::BoneMask::HeadOnly
                .resolve(&skeleton)
                .as_deref()
        );
    }

    #[test]
    fn compiled_skeleton_keep_joint_bones_retains_fx_and_skips_helpers() {
        let bone = |name: &str, parent: Option<u32>| gr2::Bone {
            name: name.into(),
            parent,
            local: IDENTITY,
            inverse_bind: IDENTITY,
        };
        let skeleton = gr2::Model {
            kind: gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                bone("Root", None),             // 0
                bone("Bip01 R Hand", Some(0)),  // 1
                bone("LeftWrist", Some(0)),     // 2
                bone("RightWrist", Some(0)),    // 3
                bone("LeftHand", Some(0)),      // 4
                bone("RightHand", Some(0)),     // 5
                bone("Neck", Some(0)),          // 6
                bone("Neck1", Some(6)),         // 7
                bone("Chest1", Some(0)),        // 8
                bone("Chest2", Some(8)),        // 9
                bone("LowerBack", Some(0)),     // 10
                bone("fc_jaw", Some(0)),        // 11
                bone("helper_unused", Some(0)), // 12
            ],
            attachments: vec![],
        };
        let compiled = CompiledSkeleton::new(&skeleton);
        for idx in 0..=10 {
            assert!(
                compiled.keep_joint_bones[idx],
                "expected bone {} ({}) to be retained",
                idx, skeleton.skeleton[idx].name
            );
        }
        assert!(!compiled.keep_joint_bones[11], "fc_jaw should be skipped");
        assert!(
            !compiled.keep_joint_bones[12],
            "helper_unused should be skipped"
        );
    }

    #[test]
    fn pose_scratch_into_matches_legacy_with_zero_allocations() {
        use fmt_swtor::jba::{BoneKeys, Jba, RootMotion};
        use fmt_swtor::math::{Quat as JQuat, V3};

        let skeleton = multi_bone_skeleton();
        let compiled = CompiledSkeleton::new(&skeleton);
        let mk_track = |name: &str, yaw0: f32, yaw1: f32| BoneKeys {
            name: Some(name.into()),
            decoding: Default::default(),
            rotations: vec![
                JQuat::from_axis_degrees(V3::Z, yaw0),
                JQuat::from_axis_degrees(V3::Z, yaw1),
            ],
            translations: vec![V3::new(0.0, 0.0, 100.0), V3::new(10.0, 0.0, 120.0)],
            moves: true,
        };
        let clip = std::sync::Arc::new(Jba {
            length: 1.0,
            fps: 1.0,
            frames: 2,
            bones: vec![
                mk_track("Pelvis", 0.0, 25.0),
                mk_track("Chest", 5.0, -20.0),
                mk_track("Head", -10.0, 15.0),
            ],
            root_motion: RootMotion::default(),
        });
        let clip_bone = match_bones(&skeleton, &clip);
        let face = vec![fmt_swtor::facefx::SkeletonKey {
            name: "fc_jaw".into(),
            turn: JQuat::from_axis_degrees(V3::X, 18.0),
            place: V3::new(0.0, 0.02, 0.0),
            weight: 1.0,
        }];

        // Compare outputs at t = 0.35s against legacy allocating paths.
        let t = 0.35;
        let legacy_world = pose_world(&skeleton, &clip, &clip_bone, t);
        let mut scratch = PoseScratch::default();
        pose_world_into(&skeleton, &clip, &clip_bone, t, &mut scratch.world);
        assert_eq!(scratch.world.len(), legacy_world.len());
        for (a, b) in scratch.world.iter().zip(&legacy_world) {
            for r in 0..4 {
                for c in 0..4 {
                    assert!((a[r][c] - b[r][c]).abs() < 1e-5, "{a:?} vs {b:?}");
                }
            }
        }

        let mut legacy_local = sample_local(&skeleton, &clip, &clip_bone, t);
        sample_local_into(&compiled, &clip, &clip_bone, t, &mut scratch.local);
        assert_eq!(scratch.local.len(), legacy_local.len());
        for (a, b) in scratch.local.iter().zip(&legacy_local) {
            assert!((a.translation - b.translation).length() < 1e-5);
            assert!(a.rotation.angle_between(b.rotation) < 1e-5);
        }

        apply_face_local_weighted(&skeleton, &mut legacy_local, &face, 0.6);
        apply_face_local_weighted_into(&compiled, &mut scratch.local, &face, 0.6);
        for (a, b) in scratch.local.iter().zip(&legacy_local) {
            assert!((a.translation - b.translation).length() < 1e-5);
            assert!(a.rotation.angle_between(b.rotation) < 1e-5);
        }

        // Overlay stack parity check.
        let mut stack = crate::blend::OverlayStack::default();
        stack.play(
            clip.clone(),
            clip_bone.clone(),
            crate::blend::PlaySpec {
                looping: true,
                fade_in: 0.0,
                mask: crate::blend::BoneMask::UpperBody,
                ..Default::default()
            },
        );
        stack.step(0.2);
        crate::blend::apply_overlays_local(&skeleton, &mut legacy_local, &stack);
        crate::blend::apply_overlays_local_into(
            &compiled,
            &mut scratch.local,
            &stack,
            &mut scratch.layer_local,
        );
        for (a, b) in scratch.local.iter().zip(&legacy_local) {
            assert!((a.translation - b.translation).length() < 1e-5);
            assert!(a.rotation.angle_between(b.rotation) < 1e-5);
        }

        let legacy_fk = world_from_local(&skeleton, &legacy_local);
        world_from_local_into(&skeleton, &scratch.local, &mut scratch.world);
        for (a, b) in scratch.world.iter().zip(&legacy_fk) {
            for r in 0..4 {
                for c in 0..4 {
                    assert!((a[r][c] - b[r][c]).abs() < 1e-5);
                }
            }
        }

        let mut legacy_places = joint_transforms(&legacy_fk);
        joint_transforms_into(&scratch.world, &mut scratch.places);
        let aim = crate::blend::AimLook {
            yaw: 0.3,
            pitch: -0.15,
        };
        crate::blend::apply_aim_look(&skeleton, &mut legacy_places, aim);
        crate::blend::apply_aim_look_compiled(&compiled, &mut scratch.places, aim);
        for (idx, (a, b)) in scratch.places.iter().zip(&legacy_places).enumerate() {
            assert!(
                (a.translation - b.translation).length() < 1e-5,
                "bone {idx}: {:?} vs {:?}",
                a.translation,
                b.translation
            );
            let qa = bevy::math::Vec4::from(a.rotation);
            let qb = bevy::math::Vec4::from(b.rotation);
            let q_diff = 2.0 * (qa - qb).length().min((qa + qb).length());
            assert!(
                q_diff < 1e-5,
                "bone {idx}: a={:?} b={:?} diff={q_diff}",
                a.rotation,
                b.rotation
            );
        }

        #[cfg(unix)]
        {
            // Warm up once, then verify zero heap allocations over 10 frames.
            let scope = alloc_guard::Scope::start();
            for step in 0..10 {
                let st = (step as f32) * 0.08;
                pose_world_into(&skeleton, &clip, &clip_bone, st, &mut scratch.world);
                sample_local_into(&compiled, &clip, &clip_bone, st, &mut scratch.local);
                apply_face_local_weighted_into(&compiled, &mut scratch.local, &face, 0.6);
                crate::blend::apply_overlays_local_into(
                    &compiled,
                    &mut scratch.local,
                    &stack,
                    &mut scratch.layer_local,
                );
                world_from_local_into(&skeleton, &scratch.local, &mut scratch.world);
                joint_transforms_into(&scratch.world, &mut scratch.places);
                crate::blend::apply_aim_look_compiled(&compiled, &mut scratch.places, aim);
                crate::blend::world_from_transforms_into(&scratch.places, &mut scratch.world);
            }
            let (allocs, reallocs) = scope.counts();
            assert_eq!(allocs, 0, "expected zero allocs, got {allocs}");
            assert_eq!(reallocs, 0, "expected zero reallocs, got {reallocs}");
        }
    }

    #[test]
    fn spatial_nearest_vertex_matches_bruteforce_and_compacts_submeshes() {
        let mut vertices = Vec::with_capacity(200);
        for i in 0..200 {
            let fi = i as f32;
            let weighted = i % 3 == 0 && i < 180;
            let bone = if i < 100 { 0 } else { 1 };
            vertices.push(Vertex {
                position: [
                    (fi * 0.13).sin() * 0.4 + (i / 100) as f32 * 0.2,
                    fi * 0.01,
                    (fi * 0.29).cos() * 0.4,
                ],
                normal: [0.0, 1.0, 0.0],
                uv: [[fi * 0.005, 1.0 - fi * 0.005]; 3],
                bones: [bone, 0, 0, 0],
                weights: if weighted {
                    [1.0, 0.0, 0.0, 0.0]
                } else {
                    [0.0; 4]
                },
                ..Default::default()
            });
        }
        // Build 2 submeshes: submesh 0 uses only vertices 0..100, submesh 1 uses 100..200.
        let mut indices = Vec::new();
        for base in 0..98u16 {
            indices.extend_from_slice(&[base, base + 1, base + 2]);
        }
        let faces0 = (indices.len() / 3) as u32;
        for base in 100..198u16 {
            indices.extend_from_slice(&[base, base + 1, base + 2]);
        }
        let faces1 = (indices.len() / 3) as u32 - faces0;

        let mesh = GMesh {
            name: "split_hair".into(),
            vertex_size: 24,
            vertices,
            indices,
            pieces: vec![
                Piece {
                    first_face: 0,
                    faces: faces0,
                    material: Some(0),
                    bounds: Default::default(),
                },
                Piece {
                    first_face: faces0,
                    faces: faces1,
                    material: Some(1),
                    bounds: Default::default(),
                },
            ],
            bones: vec!["Root".into(), "Head".into()],
        };
        let model = gr2::Model {
            kind: gr2::Kind::Model,
            bounds: Default::default(),
            meshes: vec![mesh.clone()],
            materials: vec!["mat0".into(), "mat1".into()],
            skeleton: vec![],
            attachments: vec![],
        };
        let skeleton = multi_bone_skeleton();

        // Explicit brute-force nearest-vertex reference.
        let weighted_idx: Vec<usize> = mesh
            .vertices
            .iter()
            .enumerate()
            .filter(|(_, v)| v.weights[0] > 0.0)
            .map(|(i, _)| i)
            .collect();
        let mut expected_bone = vec![0u16; mesh.vertices.len()];
        for (i, v) in mesh.vertices.iter().enumerate() {
            if v.weights[0] > 0.0 {
                expected_bone[i] = if v.bones[0] == 0 { 0 } else { 9 }; // Head = 9
            } else {
                let at = Vec3::from_array(v.position.map(|x| x * GR2_TO_METRES));
                let mut near = weighted_idx[0];
                let mut best = f32::INFINITY;
                for &j in &weighted_idx {
                    let p = Vec3::from_array(mesh.vertices[j].position.map(|x| x * GR2_TO_METRES));
                    let d = (p - at).length_squared();
                    if d < best {
                        best = d;
                        near = j;
                    }
                }
                expected_bone[i] = if mesh.vertices[near].bones[0] == 0 {
                    0
                } else {
                    9
                };
            }
        }

        let cpu_parts = skinned_with(&model, &skeleton, &HashMap::new());
        let gpu_parts = skinned_gpu_with(&model, &skeleton, &HashMap::new());
        let static_parts = submeshes(&model);
        assert_eq!(cpu_parts.len(), 2);
        assert_eq!(gpu_parts.len(), 2);
        assert_eq!(static_parts.len(), 2);

        for (i, b) in cpu_parts[0].skin.bones.iter().enumerate() {
            assert_eq!(b[0], expected_bone[i], "nearest mismatch at vertex {i}");
        }

        for (sub_idx, sub) in mesh.submeshes().iter().enumerate() {
            let gpu_mesh = &gpu_parts[sub_idx].mesh;
            let cpu_mesh = &cpu_parts[sub_idx].mesh;
            let stat_mesh = &static_parts[sub_idx].mesh;
            for compacted in [gpu_mesh, cpu_mesh, stat_mesh] {
                let pos = compacted
                    .attribute(Mesh::ATTRIBUTE_POSITION)
                    .unwrap()
                    .as_float3()
                    .unwrap();
                assert_eq!(
                    pos.len(),
                    100,
                    "submesh {sub_idx} must compact from 200 to 100 vertices"
                );
                let norm = compacted
                    .attribute(Mesh::ATTRIBUTE_NORMAL)
                    .unwrap()
                    .as_float3()
                    .unwrap();
                let uv = match compacted.attribute(Mesh::ATTRIBUTE_UV_0).unwrap() {
                    bevy::mesh::VertexAttributeValues::Float32x2(v) => v,
                    _ => panic!(),
                };
                let Some(Indices::U16(comp_idx)) = compacted.indices() else {
                    panic!()
                };
                let ccw = swtor_world::models::winds(&mesh, &sub.indices);
                assert_eq!(comp_idx.len(), sub.indices.len());
                for (tri_i, (orig_tri, comp_tri)) in sub
                    .indices
                    .chunks_exact(3)
                    .zip(comp_idx.chunks_exact(3))
                    .enumerate()
                {
                    let expected_orig = if ccw {
                        [orig_tri[0], orig_tri[1], orig_tri[2]]
                    } else {
                        [orig_tri[0], orig_tri[2], orig_tri[1]]
                    };
                    for k in 0..3 {
                        let ov = &mesh.vertices[expected_orig[k] as usize];
                        let cv = comp_tri[k] as usize;
                        assert_eq!(
                            pos[cv],
                            ov.position.map(|x| x * GR2_TO_METRES),
                            "tri {tri_i}"
                        );
                        assert_eq!(norm[cv], ov.normal);
                        assert_eq!(uv[cv], ov.uv[0]);
                    }
                }
            }
            let Some(bevy::mesh::VertexAttributeValues::Uint16x4(j_attr)) =
                gpu_mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX)
            else {
                panic!()
            };
            let Some(Indices::U16(comp_idx)) = gpu_mesh.indices() else {
                panic!()
            };
            let ccw = swtor_world::models::winds(&mesh, &sub.indices);
            for (orig_tri, comp_tri) in sub.indices.chunks_exact(3).zip(comp_idx.chunks_exact(3)) {
                let expected_orig = if ccw {
                    [orig_tri[0], orig_tri[1], orig_tri[2]]
                } else {
                    [orig_tri[0], orig_tri[2], orig_tri[1]]
                };
                for k in 0..3 {
                    assert_eq!(
                        j_attr[comp_tri[k] as usize][0],
                        expected_bone[expected_orig[k] as usize]
                    );
                }
            }
            assert!(gpu_parts[sub_idx].has_skin);
        }
    }

    #[test]
    fn static_submeshes_match_full_submeshes_attributes_and_tangents() {
        let mut model = gr2::Model {
            kind: gr2::Kind::Model,
            bounds: gr2::Bounds::default(),
            meshes: vec![gr2::Mesh {
                name: "prop_l0".into(),
                vertex_size: 32,
                vertices: vec![
                    gr2::Vertex {
                        position: [0.0, 0.0, 0.0],
                        uv: [[0.0, 0.0], [0.25, 0.5], [0.75, 0.25]],
                        normal: [0.0, 0.0, 1.0],
                        tangent: [1.0, 0.0, 0.0, 1.0],
                        colour: [9, 128, 0, 255],
                        ..Default::default()
                    },
                    gr2::Vertex {
                        position: [1.0, 0.0, 0.0],
                        uv: [[1.0, 0.0], [0.5, 0.5], [0.75, 0.5]],
                        normal: [0.0, 0.0, 1.0],
                        tangent: [1.0, 0.0, 0.0, 1.0],
                        colour: [0, 64, 255, 255],
                        ..Default::default()
                    },
                    gr2::Vertex {
                        position: [0.0, 1.0, 0.0],
                        uv: [[0.0, 1.0], [0.25, 0.75], [0.5, 0.25]],
                        normal: [0.0, 0.0, 1.0],
                        tangent: [1.0, 0.0, 0.0, 1.0],
                        colour: [0, 255, 51, 255],
                        ..Default::default()
                    },
                ],
                indices: vec![0, 1, 2],
                pieces: vec![gr2::Piece {
                    first_face: 0,
                    faces: 1,
                    material: Some(0),
                    bounds: gr2::Bounds::default(),
                }],
                bones: vec![],
            }],
            materials: vec!["prop_mat".into()],
            skeleton: vec![],
            attachments: vec![],
        };
        let static_model = gr2::StaticModel::from_model(&model);
        let full_parts = submeshes(&model);
        let static_parts = static_submeshes(&static_model);
        assert_eq!(static_parts.len(), full_parts.len());
        assert_eq!(static_parts[0].name, full_parts[0].name);
        assert_eq!(static_parts[0].material, full_parts[0].material);
        assert_eq!(static_parts[0].bounds, full_parts[0].bounds);
        assert_eq!(static_parts[0].lod, full_parts[0].lod);
        for attr in [
            Mesh::ATTRIBUTE_POSITION,
            Mesh::ATTRIBUTE_NORMAL,
            Mesh::ATTRIBUTE_TANGENT,
            Mesh::ATTRIBUTE_UV_0,
            Mesh::ATTRIBUTE_UV_1,
            crate::animated_uv::ATTRIBUTE_UV_2,
            crate::vegetation::ATTRIBUTE_SWAY,
        ] {
            assert_eq!(
                static_parts[0].mesh.attribute(attr),
                full_parts[0].mesh.attribute(attr),
                "attribute {attr:?} mismatch"
            );
        }
        // Green is the sway and red the light through the leaf. The file has
        // red as its third byte.
        let Some(VertexAttributeValues::Float32x2(sway)) = static_parts[0]
            .mesh
            .attribute(crate::vegetation::ATTRIBUTE_SWAY)
        else {
            panic!("the sway numbers");
        };
        let mut sway = sway.clone();
        sway.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert_eq!(
            sway,
            [
                [64.0 / 255.0, 1.0],
                [128.0 / 255.0, 0.0],
                [1.0, 51.0 / 255.0]
            ]
        );
        assert_eq!(static_parts[0].mesh.indices(), full_parts[0].mesh.indices());
        // Verify single-UV static props also match when UV1/UV2 are absent.
        for v in &mut model.meshes[0].vertices {
            v.uv[1] = [0.0, 0.0];
            v.uv[2] = [0.0, 0.0];
        }
        let single_uv = gr2::StaticModel::from_model(&model);
        assert!(single_uv.meshes[0].uv1.is_empty());
        assert!(single_uv.meshes[0].uv2.is_empty());
        let single_parts = static_submeshes(&single_uv);
        assert!(
            single_parts[0]
                .mesh
                .attribute(Mesh::ATTRIBUTE_UV_1)
                .is_none()
        );
        assert!(
            single_parts[0]
                .mesh
                .attribute(crate::animated_uv::ATTRIBUTE_UV_2)
                .is_none()
        );
    }

    /// One face with its texture's u along +x and v along -y, so the texture
    /// is upright seen from +z, and the tangent the game stores for it.
    fn upright_face(tangent: [f32; 4]) -> gr2::Mesh {
        let vertex = |x: f32, y: f32| gr2::Vertex {
            position: [x, y, 0.0],
            uv: [[x, 1.0 - y], [0.0; 2], [0.0; 2]],
            normal: [0.0, 0.0, 1.0],
            tangent,
            ..Default::default()
        };
        gr2::Mesh {
            name: "face".into(),
            vertex_size: 24,
            vertices: vec![vertex(0.0, 0.0), vertex(1.0, 0.0), vertex(0.0, 1.0)],
            indices: vec![0, 1, 2],
            pieces: vec![],
            bones: vec![],
        }
    }

    fn tangents_of(mesh: &Mesh) -> Vec<[f32; 4]> {
        match mesh.attribute(Mesh::ATTRIBUTE_TANGENT) {
            Some(VertexAttributeValues::Float32x4(t)) => t.clone(),
            other => panic!("no tangents: {other:?}"),
        }
    }

    #[test]
    fn authored_tangents_are_used_and_only_missing_ones_are_made() {
        let build = |m: &gr2::Mesh| bevy_submesh(m, &m.indices, true, None, None, true).0;
        // Down the texture is -y here, and cross(+z, +x) is +y, so the file
        // stores w = -1. Up the texture is what Bevy wants.
        let stored = tangents_of(&build(&upright_face([1.0, 0.0, 0.0, -1.0])));
        assert_eq!(stored, vec![[1.0, 0.0, 0.0, 1.0]; 3]);
        // Bevy's own tangents for the same face agree.
        for missing in [[0.0; 4], [-1.0; 4]] {
            for t in tangents_of(&build(&upright_face(missing))) {
                assert!((Vec3::new(t[0], t[1], t[2]) - Vec3::X).length() < 1e-3);
                assert_eq!(t[3], 1.0);
            }
        }
        // A tangent the texture coordinates do not give shows the file's own
        // is used, and a mirrored one keeps its other sign.
        let turned = upright_face([0.0, 1.0, 0.0, 1.0]);
        assert_eq!(tangents_of(&build(&turned)), vec![[0.0, 1.0, 0.0, -1.0]; 3]);
        let compact = gr2::StaticMesh::from_mesh(&turned);
        let compact = bevy_submesh_static(&compact, &compact.indices, true, true);
        assert_eq!(tangents_of(&compact), vec![[0.0, 1.0, 0.0, -1.0]; 3]);
    }

    /// On a real model the bitangent points up the texture, against v.
    #[test]
    fn a_real_models_bitangents_point_up_the_texture() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let path = "/art/static/area/oss_ossus/env/oss_env_cliff_spire_04.gr2";
        let model = swtor_world::areas::read_model(&install, path).unwrap();
        let (mut up, mut all) = (0, 0);
        for part in submeshes(&model) {
            let mesh = &part.mesh;
            let (
                Some(VertexAttributeValues::Float32x3(at)),
                Some(VertexAttributeValues::Float32x3(normal)),
                Some(VertexAttributeValues::Float32x2(uv)),
                Some(Indices::U16(indices)),
            ) = (
                mesh.attribute(Mesh::ATTRIBUTE_POSITION),
                mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
                mesh.attribute(Mesh::ATTRIBUTE_UV_0),
                mesh.indices(),
            )
            else {
                panic!("{path}: a part without normals or UVs");
            };
            let tangents = tangents_of(mesh);
            for t in indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(usize::from);
                let [pa, pb, pc] = [a, b, c].map(|i| Vec3::from(at[i]));
                let (e1, e2) = (pb - pa, pc - pa);
                let (u1, v1) = (uv[b][0] - uv[a][0], uv[b][1] - uv[a][1]);
                let (u2, v2) = (uv[c][0] - uv[a][0], uv[c][1] - uv[a][1]);
                let det = u1 * v2 - u2 * v1;
                if det.abs() < 1e-9 {
                    continue;
                }
                let along_v = (e2 * u1 - e1 * u2) / det;
                let [x, y, z, w] = tangents[a];
                let bitangent = Vec3::from(normal[a]).cross(Vec3::new(x, y, z)) * w;
                all += 1;
                up += usize::from(bitangent.dot(along_v) < 0.0);
            }
        }
        assert!(all > 100, "{all} faces");
        assert!(up * 100 > all * 95, "{up} of {all}");
    }

    #[test]
    fn merge_skinned_meshes_combines_vertices_and_offsets_indices() {
        let make_tri = |x0: f32, joint: u16| {
            let mut m = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            );
            m.insert_attribute(
                Mesh::ATTRIBUTE_POSITION,
                vec![[x0, 0.0, 0.0], [x0 + 1.0, 0.0, 0.0], [x0, 1.0, 0.0]],
            );
            m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 3]);
            m.insert_attribute(
                Mesh::ATTRIBUTE_UV_0,
                vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            );
            m.insert_attribute(
                Mesh::ATTRIBUTE_JOINT_INDEX,
                bevy::mesh::VertexAttributeValues::Uint16x4(vec![[joint, 0, 0, 0]; 3]),
            );
            m.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0, 0.0, 0.0, 0.0]; 3]);
            m.insert_indices(Indices::U16(vec![0, 1, 2]));
            m
        };
        let m1 = make_tri(0.0, 2);
        let m2 = make_tri(5.0, 7);
        let merged = merge_skinned_meshes(&[&m1, &m2]).unwrap();
        assert_eq!(merged.count_vertices(), 6);
        assert_eq!(
            merged.indices(),
            Some(&Indices::U16(vec![0, 1, 2, 3, 4, 5]))
        );
    }

    #[test]
    fn skinned_gpu_inner_tracks_mesh_lod_levels() {
        let bone = gr2::Bone {
            name: "Root".into(),
            parent: None,
            local: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            inverse_bind: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        };
        let make_mesh = |name: &str| gr2::Mesh {
            name: name.into(),
            vertex_size: 32,
            vertices: vec![
                gr2::Vertex {
                    position: [0.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    bones: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    ..Default::default()
                },
                gr2::Vertex {
                    position: [1.0, 0.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    bones: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    ..Default::default()
                },
                gr2::Vertex {
                    position: [0.0, 1.0, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    bones: [0, 0, 0, 0],
                    weights: [1.0, 0.0, 0.0, 0.0],
                    ..Default::default()
                },
            ],
            indices: vec![0, 1, 2],
            pieces: vec![gr2::Piece {
                first_face: 0,
                faces: 1,
                material: Some(0),
                bounds: gr2::Bounds::default(),
            }],
            bones: vec!["Root".into()],
        };
        let model = gr2::Model {
            kind: gr2::Kind::Model,
            bounds: gr2::Bounds::default(),
            meshes: vec![make_mesh("armor_l0"), make_mesh("armor_l1")],
            materials: vec!["mat".into()],
            skeleton: vec![bone],
            attachments: vec![],
        };
        let parts = skinned_gpu_inner(
            &model,
            &|name| (name == "Root").then_some(0),
            &HashMap::new(),
        );
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].lod, Some((0, 1)));
        assert_eq!(parts[1].lod, Some((1, 1)));
    }

    #[test]
    fn merge_static_meshes_bakes_transforms_and_splits_large_batches() {
        let mut tri = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        tri.insert_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        );
        tri.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 3]);
        tri.insert_attribute(
            Mesh::ATTRIBUTE_UV_0,
            vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        );
        tri.insert_indices(Indices::U16(vec![0, 1, 2]));

        let xf_a = Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0));
        let xf_b = Mat4::from_translation(Vec3::new(-5.0, 2.0, 3.0));
        let merged = merge_static_meshes(&[(&tri, xf_a), (&tri, xf_b)]);
        assert_eq!(merged.len(), 1);
        let Some(VertexAttributeValues::Float32x3(pos)) =
            merged[0].attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("merged mesh missing positions");
        };
        assert_eq!(pos.len(), 6);
        assert_eq!(pos[0], [10.0, 0.0, 0.0]);
        assert_eq!(pos[3], [-5.0, 2.0, 3.0]);
        assert_eq!(merged[0].indices().unwrap().len(), 6);
    }

    #[test]
    fn merge_static_meshes_keeps_both_sway_numbers() {
        let mut tri = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        tri.insert_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        );
        tri.insert_indices(Indices::U16(vec![0, 1, 2]));
        let sway = vec![[0.0, 1.0], [0.5, 0.25], [1.0, 0.0]];
        tri.insert_attribute(crate::vegetation::ATTRIBUTE_SWAY, sway.clone());
        let merged = merge_static_meshes(&[(&tri, Mat4::IDENTITY), (&tri, Mat4::IDENTITY)]);
        let Some(VertexAttributeValues::Float32x2(got)) =
            merged[0].attribute(crate::vegetation::ATTRIBUTE_SWAY)
        else {
            panic!("the merged mesh lost its sway numbers");
        };
        assert_eq!(got.len(), 6);
        assert_eq!(got[..3], sway[..]);
        assert_eq!(got[3..], sway[..]);
    }

    #[test]
    fn merge_static_meshes_keeps_the_third_uv_set() {
        let mut tri = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        );
        tri.insert_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        );
        tri.insert_indices(Indices::U16(vec![0, 1, 2]));
        let without = static_attr_mask(&tri);
        let uvs = vec![[0.0, 0.0], [3.0, 0.0], [0.0, 4.0]];
        tri.insert_attribute(crate::animated_uv::ATTRIBUTE_UV_2, uvs.clone());
        // Meshes with and without the set must not share a batch.
        assert_ne!(static_attr_mask(&tri), without);

        let merged = merge_static_meshes(&[(&tri, Mat4::IDENTITY), (&tri, Mat4::IDENTITY)]);
        let Some(VertexAttributeValues::Float32x2(got)) =
            merged[0].attribute(crate::animated_uv::ATTRIBUTE_UV_2)
        else {
            panic!("merged mesh lost its third UV set");
        };
        assert_eq!(got.len(), 6);
        assert_eq!(got[3..], uvs[..]);
    }
}
