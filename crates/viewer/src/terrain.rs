//! Bevy mesh builder for placed SWTOR terrain heightmap tiles (`.hms`).

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use swtor_world::terrain::TerrainMesh;

/// Converts a decoded [`TerrainMesh`] (already in Y-up Bevy metres) into a
/// Bevy `Mesh` ready for spawning with a `Mesh3d` component.
pub fn terrain_bevy_mesh(tile: &TerrainMesh) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, tile.positions.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, tile.normals.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tile.tangents.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, tile.uvs.clone());
    if tile.positions.len() <= u16::MAX as usize {
        let u16_indices: Vec<u16> = tile.indices.iter().map(|&i| i as u16).collect();
        mesh.insert_indices(Indices::U16(u16_indices));
    } else {
        mesh.insert_indices(Indices::U32(tile.indices.clone()));
    }
    mesh
}
