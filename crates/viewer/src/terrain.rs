//! Bevy mesh builder for placed SWTOR terrain heightmap tiles (`.hms`).

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use swtor_world::terrain::TerrainMesh;

/// Converts a decoded [`TerrainMesh`] (already in Y-up Bevy metres) into a
/// Bevy `Mesh` ready for spawning with a `Mesh3d` component.
pub fn terrain_bevy_mesh(tile: &TerrainMesh) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_bevy_mesh_uses_render_world_and_u16_indices() {
        let tile = TerrainMesh {
            room: "room_a".to_string(),
            instance: 1,
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            normals: vec![[0.0, 1.0, 0.0]; 3],
            tangents: vec![[1.0, 0.0, 0.0, 1.0]; 3],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            indices: vec![0, 1, 2],
            layers: 0,
        };
        let mesh = terrain_bevy_mesh(&tile);
        assert_eq!(mesh.asset_usage, RenderAssetUsages::RENDER_WORLD);
        assert!(matches!(mesh.indices(), Some(Indices::U16(idx)) if idx == &[0, 1, 2]));
    }
}
