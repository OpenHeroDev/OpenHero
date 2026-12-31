//! What the area build asks of its models before it places them: each mesh's
//! box and vertex data, the levels of detail and the occluder walls. The
//! loading screen's worker makes all of it, so the arrival's frame does not
//! read files for it or go through the vertices again. That frame makes
//! whatever the worker left out by the same functions.

use bevy::camera::primitives::{Aabb, MeshAabb};
use bevy::prelude::*;
use fmt_swtor::gr2;
use std::collections::HashMap;
use swtor_world::areas::Placed;
use swtor_world::models::ModelLevels;
use swtor_world::occluder_walls::Walls;

/// One mesh of a model, with what the area build asks of its vertices.
pub struct PreparedMesh {
    pub drawn: viewer::model::ModelMesh,
    /// The box around the mesh. `None` when it has none.
    pub aabb: Option<Aabb>,
    /// Which kinds of vertex data the mesh has
    /// ([`viewer::model::static_attr_mask`]).
    pub attr_mask: u8,
}

/// The meshes of a model. The main world keeps no copy of a mesh with a box
/// once the renderer has it, because nothing asks for its vertices then.
pub fn prepared_meshes(model: &gr2::Model) -> Vec<PreparedMesh> {
    viewer::model::submeshes(model)
        .into_iter()
        .map(|mut drawn| {
            let aabb = drawn.mesh.compute_aabb();
            let attr_mask = viewer::model::static_attr_mask(&drawn.mesh);
            if aabb.is_some() {
                drawn.mesh.asset_usage = bevy::asset::RenderAssetUsages::RENDER_WORLD;
            }
            PreparedMesh {
                drawn,
                aabb,
                attr_mask,
            }
        })
        .collect()
}

/// The levels of detail of `models` from the ones the worker read, which it
/// keeps by the model's address. `None` when one is not among them.
pub fn levels_of(
    read: &HashMap<usize, ModelLevels>,
    models: &[(&gr2::Model, &str)],
) -> Option<Vec<ModelLevels>> {
    models
        .iter()
        .map(|(model, _)| read.get(&(std::ptr::from_ref(*model) as usize)).cloned())
        .collect()
}

/// The designers' occluder shapes in `world`, without those of the sky, which
/// is drawn at another scale. `is_sky` gets a room's name in lower case.
pub fn area_walls<'l>(
    world: &[Placed],
    is_sky: impl Fn(&str) -> bool,
    levels: impl Fn(*const gr2::Model) -> Option<&'l ModelLevels>,
) -> Walls {
    Walls::of_area(world, |p| {
        if is_sky(&p.room.to_ascii_lowercase()) {
            return None;
        }
        levels(std::sync::Arc::as_ptr(&p.model))?.occluder()
    })
}

/// Says in the log that the arrival's frame made what the loading worker
/// should have made ahead.
pub fn note_fallback(what: &str) {
    info!(
        "perf: show_area made {what} on the main thread, because the loading worker had not made \
         all of it"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::lod_schema::LodSchemas;
    use std::sync::Arc;

    /// A model of one triangle for each of `sizes`, in the file's units.
    fn model(sizes: &[f32]) -> Arc<gr2::Model> {
        let mesh = |size: f32| {
            let vertex = |position: [f32; 3]| gr2::Vertex {
                position,
                normal: [0.0, 0.0, 1.0],
                ..Default::default()
            };
            gr2::Mesh {
                name: "part".into(),
                vertex_size: 32,
                vertices: vec![
                    vertex([0.0; 3]),
                    vertex([size, 0.0, 0.0]),
                    vertex([0.0, size, 0.0]),
                ],
                indices: vec![0, 1, 2],
                pieces: vec![gr2::Piece {
                    first_face: 0,
                    faces: 1,
                    material: Some(0),
                    bounds: gr2::Bounds::default(),
                }],
                bones: vec![],
            }
        };
        Arc::new(gr2::Model {
            kind: gr2::Kind::Model,
            bounds: gr2::Bounds::default(),
            meshes: sizes.iter().map(|size| mesh(*size)).collect(),
            materials: vec!["mat".into()],
            skeleton: vec![],
            attachments: vec![],
        })
    }

    fn placed(room: &str, x: f32, model: &Arc<gr2::Model>) -> Placed {
        Placed {
            room: room.into(),
            path: "/art/part.gr2".into(),
            position: [x, 0.0, 0.0],
            scale: [1.0; 3],
            rotation: [0.0, 30.0, 0.0],
            model: model.clone(),
            tint: None,
            env_blend: None,
            casts_sun_shadow: true,
            casts_lamp_shadow: true,
        }
    }

    fn levels(model: &gr2::Model, levels: &[i16]) -> ModelLevels {
        let detail = gr2::Detail {
            schema: None,
            levels: levels.to_vec(),
        };
        ModelLevels::new(model, Some(&detail), &LodSchemas::default())
    }

    fn address(model: &Arc<gr2::Model>) -> usize {
        Arc::as_ptr(model) as usize
    }

    #[test]
    fn a_prepared_mesh_is_the_mesh_with_its_own_box() {
        let model = model(&[10.0, 40.0]);
        let old = viewer::model::submeshes(&model);
        let new = prepared_meshes(&model);
        assert_eq!(new.len(), 2);
        assert_eq!(new.len(), old.len());
        for (new, old) in new.iter().zip(&old) {
            assert_eq!(new.aabb, old.mesh.compute_aabb());
            assert_eq!(new.attr_mask, viewer::model::static_attr_mask(&old.mesh));
            assert_eq!(new.drawn.source, old.source);
            assert_eq!(new.drawn.material, old.material);
            assert_eq!(
                new.drawn.mesh.asset_usage,
                bevy::asset::RenderAssetUsages::RENDER_WORLD
            );
            assert_eq!(
                new.drawn.mesh.create_packed_vertex_buffer_data(),
                old.mesh.create_packed_vertex_buffer_data()
            );
            assert_eq!(
                new.drawn.mesh.get_index_buffer_bytes(),
                old.mesh.get_index_buffer_bytes()
            );
        }
    }

    #[test]
    fn the_workers_levels_are_used_only_when_all_are_there() {
        let (a, b) = (model(&[1.0]), model(&[1.0, 2.0]));
        let read = HashMap::from([
            (address(&a), levels(&a, &[0])),
            (address(&b), levels(&b, &[0, 1])),
        ]);
        assert_eq!(
            levels_of(&read, &[(&*b, "b"), (&*a, "a")]),
            Some(vec![levels(&b, &[0, 1]), levels(&a, &[0])])
        );
        let other = model(&[1.0]);
        assert_eq!(levels_of(&read, &[(&*a, "a"), (&*other, "c")]), None);
    }

    #[test]
    fn the_walls_leave_out_the_sky_and_models_without_an_occluder() {
        let (wall, plain) = (model(&[10.0, 40.0]), model(&[10.0]));
        let known = HashMap::from([
            (address(&wall), levels(&wall, &[0, -3])),
            (address(&plain), levels(&plain, &[0])),
        ]);
        let world = [
            placed("Hall", 0.0, &wall),
            placed("Sky", 5.0, &wall),
            placed("Hall", 9.0, &plain),
            placed("Yard", 20.0, &wall),
        ];
        let walls = area_walls(&world, |room| room == "sky", |m| known.get(&(m as usize)));
        let old = Walls::of_area(&world, |p| {
            (p.room != "Sky" && Arc::ptr_eq(&p.model, &wall)).then_some(1)
        });
        assert_eq!(walls.len(), 2);
        assert_eq!(format!("{walls:?}"), format!("{old:?}"));
    }
}
