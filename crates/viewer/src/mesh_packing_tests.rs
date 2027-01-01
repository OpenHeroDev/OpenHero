//! Models with random attributes that check how Bevy packs vertices for the
//! graphics chip. OpenHero has changed that (see
//! `third_party/bevy_mesh/README.md`).

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues, VertexFormat};
use bevy::prelude::*;

/// The packed vertices of a model, with each value copied by itself.
fn packed_one_by_one(mesh: &Mesh) -> Vec<u8> {
    let vertex_size = mesh.get_vertex_size() as usize;
    let count = mesh.count_vertices();
    let mut packed = vec![0; count * vertex_size];
    let mut offset = 0;
    for (attribute, values) in mesh.attributes() {
        let size = attribute.format.size() as usize;
        for (n, value) in values
            .get_bytes()
            .chunks_exact(size)
            .take(count)
            .enumerate()
        {
            packed[n * vertex_size + offset..][..size].copy_from_slice(value);
        }
        offset += size;
    }
    packed
}

/// `count` values of a format, which are different from each other. `kind`
/// chooses one of the formats with 2, 4, 8, 12 and 16 bytes.
fn values(kind: u32, count: usize, seed: u32) -> (VertexFormat, VertexAttributeValues) {
    let number = |n: usize, part: u32| (n as u32 * 4 + part).wrapping_add(seed);
    let float = |n: usize, part: u32| number(n, part) as f32;
    let all = 0..count;
    match kind {
        0 => (
            VertexFormat::Unorm8x2,
            VertexAttributeValues::Unorm8x2(
                all.map(|n| (number(n, 0) as u16).to_le_bytes()).collect(),
            ),
        ),
        1 => (
            VertexFormat::Unorm8x4,
            VertexAttributeValues::Unorm8x4(all.map(|n| number(n, 0).to_le_bytes()).collect()),
        ),
        2 => (
            VertexFormat::Uint16x4,
            VertexAttributeValues::Uint16x4(
                all.map(|n| [0, 1, 2, 3].map(|part| number(n, part) as u16))
                    .collect(),
            ),
        ),
        3 => (
            VertexFormat::Float32x3,
            VertexAttributeValues::Float32x3(
                all.map(|n| [0, 1, 2].map(|part| float(n, part))).collect(),
            ),
        ),
        _ => (
            VertexFormat::Float32x4,
            VertexAttributeValues::Float32x4(
                all.map(|n| [0, 1, 2, 3].map(|part| float(n, part)))
                    .collect(),
            ),
        ),
    }
}

#[test]
fn every_value_of_a_vertex_gets_to_its_place() {
    const NAMES: [&str; 5] = ["First", "Second", "Third", "Fourth", "Fifth"];
    let mut random = 1u32;
    let mut next = |below: u32| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 8) % below
    };
    // Bevy packs 8 KB at a time. The counts are for models of less than that,
    // of a few times that, and for some that end in the middle.
    for count in [0, 1, 2, 127, 128, 129, 500, 1_365, 2_048, 5_000] {
        for _ in 0..20 {
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            );
            for (n, name) in NAMES.iter().enumerate().take(1 + next(5) as usize) {
                // One that is longer than the others is cut off.
                let longer = if next(4) == 0 { 3 } else { 0 };
                let (format, values) = values(next(5), count + longer, next(1_000_000));
                let attribute = MeshVertexAttribute::new(name, 7_000 + n as u64, format);
                mesh.insert_attribute(attribute, values);
            }
            let packed = mesh.create_packed_vertex_buffer_data();
            assert_eq!(packed.len(), mesh.get_vertex_buffer_size());
            assert!(packed == packed_one_by_one(&mesh), "{count} vertices");
        }
    }
}
