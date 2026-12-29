//! Model and clip math without a renderer: which way a mesh's triangles
//! wind, which clip bone matches which skeleton bone, and where a skeleton's
//! joints sit at a moment into a clip. The viewer turns these answers into
//! meshes; nothing here needs a window, so it is tested without a GPU.

use fmt_swtor::gr2;
use fmt_swtor::jba::Jba;
use fmt_swtor::lod_schema::{LEVELS, LodSchema, LodSchemas};

use crate::occlusion::Box3;
use crate::spawners::GR2_TO_METRES;

/// Whether these triangles of a mesh wind the way its own normals say they
/// face (counter-clockwise, as most renderers draw front faces). Decided by
/// majority, so a few odd triangles don't flip a whole model.
pub fn winds_counter_clockwise(m: &gr2::Mesh) -> bool {
    winds(m, &m.indices)
}

/// [`winds_counter_clockwise`] for a subset of a mesh's triangles, which is
/// how a mesh split by material is checked one part at a time.
pub fn winds(m: &gr2::Mesh, indices: &[u16]) -> bool {
    let mut votes = 0i64;
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| m.vertices[i as usize].position);
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let face = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let n = m.vertices[t[0] as usize].normal;
        let dot = face[0] * n[0] + face[1] * n[1] + face[2] * n[2];
        votes += dot.signum() as i64;
    }
    votes >= 0
}

/// [`winds`] for a compact [`gr2::StaticMesh`].
pub fn winds_static(m: &gr2::StaticMesh, indices: &[u16]) -> bool {
    let mut votes = 0i64;
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| m.vertices[i as usize].position);
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let face = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let n = m.vertices[t[0] as usize].normal;
        let dot = face[0] * n[0] + face[1] * n[1] + face[2] * n[2];
        votes += dot.signum() as i64;
    }
    votes >= 0
}

/// The box a part of a mesh fills, in metres. A mesh split by material draws
/// one part at a time, and what a part hides, or is hidden by, goes by its
/// own box rather than the whole model's.
/// Whether a mesh is drawn. A mesh with no vertices is not. Nor is a
/// position-only mesh (12-byte vertices, which the game names
/// `generated_collision`): it is the invisible shell the game collides
/// with, and has no normals or texture coordinates to draw with. Walking
/// still uses it, because `collision` reads every placed triangle apart
/// from what is drawn. The viewer and `tor occlusion` both ask this, so
/// they agree part for part.
pub fn drawn(m: &gr2::Mesh) -> bool {
    !m.vertices.is_empty() && m.vertex_size >= 24
}

/// [`drawn`] for a compact [`gr2::StaticMesh`].
pub fn drawn_static(m: &gr2::StaticMesh) -> bool {
    !m.vertices.is_empty() && m.vertex_size >= 24
}

/// The install's level of detail schemas. Without the file every model is
/// drawn at its finest level, at any distance.
pub fn lod_schemas(install: &tor_vfs::Install) -> LodSchemas {
    install
        .read("/resources/art/lodschemas3.lod")
        .and_then(|bytes| LodSchemas::read(&bytes.ok()?).ok())
        .unwrap_or_default()
}

/// What a model's file says about its levels of detail, by the model's path
/// as an area writes it. Only the start of the file is unpacked, which is
/// enough unless the model names a schema (495 of the game's 135,769 do).
/// `None` when the install does not hold the file.
pub fn read_detail(install: &tor_vfs::Install, path: &str) -> Option<gr2::Detail> {
    const START: usize = 4096;
    let file = format!(
        "/resources/{}",
        path.replace('\\', "/").trim_start_matches('/')
    );
    let start = install.read_prefix(&file, START)?.ok()?;
    if let Ok(detail) = gr2::detail(&start) {
        return Some(detail);
    }
    gr2::detail(&install.read(&file)?.ok()?).ok()
}

/// Which of a placed model's meshes are drawn at which size on screen, from
/// the levels its file gives them and the schema it names.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelLevels {
    schema: LodSchema,
    /// Each mesh's level, in the model's order.
    levels: Vec<i16>,
    /// The levels some drawn mesh has.
    present: [bool; LEVELS],
}

impl ModelLevels {
    /// `detail` is `None` for a model whose file could not be read again. Its
    /// meshes are then all level 0, as in a model without levels.
    pub fn new(
        model: &gr2::Model,
        detail: Option<&gr2::Detail>,
        schemas: &LodSchemas,
    ) -> ModelLevels {
        let levels: Vec<i16> = (0..model.meshes.len())
            .map(|at| detail.and_then(|d| d.levels.get(at)).copied().unwrap_or(0))
            .collect();
        let mut present = [false; LEVELS];
        for (mesh, &level) in model.meshes.iter().zip(&levels) {
            if drawn(mesh)
                && !mesh.indices.is_empty()
                && let Some(slot) = usize::try_from(level).ok().and_then(|l| present.get_mut(l))
            {
                *slot = true;
            }
        }
        ModelLevels {
            schema: schemas
                .get(detail.and_then(|d| d.schema.as_deref()))
                .clone(),
            levels,
            present,
        }
    }

    /// The level of the model's mesh number `mesh`, and the two thresholds it
    /// is drawn between (see [`LodSchema::span`]). `None` for a mesh that is
    /// never drawn: a portal or an occluder, or a level the schema does not
    /// reach.
    pub fn span(&self, mesh: usize) -> Option<(usize, (f32, f32))> {
        let level = usize::try_from(*self.levels.get(mesh)?).ok()?;
        Some((level, self.schema.span(level, self.present)?))
    }

    /// The model's occluder: a mesh at level -3, which is never drawn and
    /// marks what nothing can be seen through. The game uses only the first.
    pub fn occluder(&self) -> Option<usize> {
        self.levels.iter().position(|&level| level == -3)
    }

    /// The levels that are drawn at some distance.
    pub fn reached(&self) -> [bool; LEVELS] {
        std::array::from_fn(|level| self.schema.span(level, self.present).is_some())
    }
}

/// A mesh's level of detail by its name: the number after a final `_l` or
/// `_lod` (`_l0` is the finest). Only characters and the taxi's vehicle go by
/// the name. Placed models go by [`ModelLevels`], because many of their names
/// disagree with the level their file gives.
pub fn lod_level(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    for tag in ["_lod", "_l"] {
        if let Some(at) = lower.rfind(tag) {
            let digits = &lower[at + tag.len()..];
            if !digits.is_empty() && digits.len() <= 2 && digits.bytes().all(|b| b.is_ascii_digit())
            {
                return digits.parse().ok();
            }
        }
    }
    None
}

/// For each drawn mesh of a model that stores levels of detail, its level
/// and the model's coarsest level; `None` for a mesh of a model with only
/// one level.
pub fn lod_levels(model: &gr2::Model) -> Vec<Option<(u32, u32)>> {
    let levels: Vec<Option<u32>> = model.meshes.iter().map(|m| lod_level(&m.name)).collect();
    let coarsest = levels.iter().flatten().copied().max().unwrap_or(0);
    levels
        .into_iter()
        .map(|l| l.filter(|_| coarsest > 0).map(|l| (l, coarsest)))
        .collect()
}

/// [`lod_levels`] for a compact [`gr2::StaticModel`].
pub fn lod_levels_static(model: &gr2::StaticModel) -> Vec<Option<(u32, u32)>> {
    let levels: Vec<Option<u32>> = model.meshes.iter().map(|m| lod_level(&m.name)).collect();
    let coarsest = levels.iter().flatten().copied().max().unwrap_or(0);
    levels
        .into_iter()
        .map(|l| l.filter(|_| coarsest > 0).map(|l| (l, coarsest)))
        .collect()
}

pub fn part_bounds(m: &gr2::Mesh, indices: &[u16]) -> Box3 {
    Box3::of_points(
        indices
            .iter()
            .map(|i| m.vertices[*i as usize].position.map(|x| x * GR2_TO_METRES)),
    )
    .unwrap_or(Box3::new([0.0; 3], [0.0; 3]))
}

/// [`part_bounds`] for a compact [`gr2::StaticMesh`].
pub fn part_bounds_static(m: &gr2::StaticMesh, indices: &[u16]) -> Box3 {
    Box3::of_points(
        indices
            .iter()
            .map(|i| m.vertices[*i as usize].position.map(|x| x * GR2_TO_METRES)),
    )
    .unwrap_or(Box3::new([0.0; 3], [0.0; 3]))
}

/// Every joint's rest place, in metres, y up: the skeleton as its bones
/// place each other, before any clip. A look assembled from parts is drawn
/// here until it is skinned.
pub fn rest_joints(skeleton: &gr2::Model) -> Vec<[f32; 3]> {
    skeleton
        .world_transforms()
        .iter()
        .map(|m| [m[3][0], m[3][1], m[3][2]].map(|x| x * GR2_TO_METRES))
        .collect()
}

/// For each skeleton bone, the clip bone of the same name, if any.
pub fn match_bones(skeleton: &gr2::Model, clip: &Jba) -> Vec<Option<usize>> {
    skeleton
        .skeleton
        .iter()
        .map(|b| {
            clip.bones
                .iter()
                .position(|c| c.name.as_deref() == Some(b.name.as_str()))
        })
        .collect()
}

/// Every joint's place at `seconds` into the clip, in metres, y up. The
/// skeleton is y up already, in units of 10 m.
pub fn mannequin_joints(
    skeleton: &gr2::Model,
    clip: &Jba,
    clip_bone: &[Option<usize>],
    seconds: f32,
) -> Vec<[f32; 3]> {
    let pose = clip.skeleton_pose_at(seconds);
    let index: std::collections::HashMap<&str, usize> = skeleton
        .skeleton
        .iter()
        .zip(clip_bone)
        .filter_map(|(b, c)| Some((b.name.as_str(), (*c)?)))
        .collect();
    skeleton
        .posed(&|name: &str| index.get(name).map(|&i| pose[i]))
        .iter()
        .map(|m| [m[3][0], m[3][1], m[3][2]].map(|x| x * GR2_TO_METRES))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placed_models_take_their_levels_from_the_file_not_from_names() {
        let named = |name: &str| GMesh {
            name: name.into(),
            ..quad(vec![0, 1, 2])
        };
        let model = gr2::Model {
            kind: gr2::Kind::Model,
            bounds: Default::default(),
            // The finest mesh's name has no number, as in some real cliffs.
            meshes: vec![
                named("spire"),
                named("spire_lod1"),
                named("spire_l004"),
                named("portal"),
            ],
            materials: vec![],
            skeleton: vec![],
            attachments: vec![],
        };
        let schemas = LodSchemas::read(
            br#"<LODSchemaGroup>
                <LODSchema name="cliff_rocks">
                    <LOD threshold="0.0018"/><LOD threshold="0.0034"/><LOD threshold="0.05"/>
                </LODSchema>
                <LODSchema name="granny_legacy_default">
                    <LOD threshold="0.06"/><LOD threshold="0.06"/><LOD threshold="0.06"/>
                </LODSchema>
            </LODSchemaGroup>"#,
        )
        .unwrap();
        let detail = gr2::Detail {
            schema: Some("cliff_rocksLastPose".into()),
            levels: vec![0, 1, 2, -2],
        };
        let levels = ModelLevels::new(&model, Some(&detail), &schemas);
        assert_eq!(levels.span(0), Some((0, (0.0, 0.0018))));
        assert_eq!(levels.span(1), Some((1, (0.0018, 0.0034))));
        assert_eq!(levels.span(2), Some((2, (0.0034, 0.05))));
        assert_eq!(levels.span(3), None, "a portal is not drawn");
        assert_eq!(levels.reached(), [true, true, true, false]);
        assert_eq!(levels.occluder(), None);

        let hiding = gr2::Detail {
            schema: None,
            levels: vec![0, -2, -3, -3],
        };
        let hiding = ModelLevels::new(&model, Some(&hiding), &schemas);
        assert_eq!(hiding.occluder(), Some(2), "the first one");
        assert_eq!(hiding.span(2), None, "an occluder is not drawn");

        let unread = ModelLevels::new(&model, None, &schemas);
        assert_eq!(unread.span(1), Some((0, (0.0, 0.06))));
    }

    /// The real schema file, and a real tree and cliff whose levels the
    /// research notes list.
    #[test]
    fn real_models_name_their_schema_and_levels() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let schemas = lod_schemas(&install);
        assert_eq!(schemas.len(), 18);
        assert_eq!(
            schemas.get(Some("tree_medium")).thresholds(),
            [0.0017, 0.0088, 0.05]
        );
        assert_eq!(schemas.get(None).thresholds(), [0.06; 3]);
        for (path, schema, reached) in [
            (
                "\\art\\static\\area\\tyt_tython\\speedtree\\tyt_speedtree_main_pine02.gr2",
                "tree_medium",
                [true, true, true, false],
            ),
            (
                "/art/static/area/zak_zakuul/env/zak_env_largetree_02.gr2",
                "prop_huge",
                [true; LEVELS],
            ),
            (
                // It has a level 3 that its three thresholds never reach.
                "/art/static/area/umb_umbara/env/umb_env_large_plants_large_pod.gr2",
                "tree_medium",
                [true, true, true, false],
            ),
        ] {
            let detail = read_detail(&install, path).expect(path);
            assert_eq!(detail.schema.as_deref(), Some(schema), "{path}");
            let model = crate::areas::read_model(&install, path).unwrap();
            assert_eq!(detail.levels.len(), model.meshes.len(), "{path}");
            let levels = ModelLevels::new(&model, Some(&detail), &schemas);
            assert_eq!(levels.reached(), reached, "{path}");
        }
        assert!(read_detail(&install, "/art/static/no_such_model.gr2").is_none());
    }

    #[test]
    fn lod_names() {
        assert_eq!(lod_level("tyt_speedtree_main_pine02_l2"), Some(2));
        assert_eq!(lod_level("rock_lod1"), Some(1));
        assert_eq!(lod_level("wall_large"), None);
        assert_eq!(lod_level("all_arch_l"), None);
    }
    use fmt_swtor::gr2::{Mesh as GMesh, Vertex};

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
    fn a_part_box_is_in_metres_and_reads_only_the_vertices_it_names() {
        let mesh = quad(vec![0, 1, 2, 0, 2, 3]);
        let bounds = part_bounds(&mesh, &[0, 1, 2, 0, 2, 3]);
        assert_eq!(bounds.min, [0.0, 0.0, 0.0]);
        assert_eq!(bounds.max, [10.0, 10.0, 0.0], "a unit is 10 m");
        // A part that names two corners keeps only those.
        let bounds = part_bounds(&mesh, &[0, 1]);
        assert_eq!(bounds.max, [10.0, 0.0, 0.0]);
    }

    #[test]
    fn rest_joints_follow_the_bones_own_placement() {
        let local = |at: [f32; 3]| {
            let mut m = [[0.0f32; 4]; 4];
            m[0][0] = 1.0;
            m[1][1] = 1.0;
            m[2][2] = 1.0;
            m[3][3] = 1.0;
            m[3][0] = at[0];
            m[3][1] = at[1];
            m[3][2] = at[2];
            m
        };
        let skeleton = gr2::Model {
            kind: gr2::Kind::Skeleton,
            bounds: Default::default(),
            meshes: vec![],
            materials: vec![],
            skeleton: vec![
                gr2::Bone {
                    name: "Root".into(),
                    parent: None,
                    local: local([1.0, 2.0, 3.0]),
                    inverse_bind: local([0.0; 3]),
                },
                gr2::Bone {
                    name: "Head".into(),
                    parent: Some(0),
                    local: local([0.0, 0.0, 1.0]),
                    inverse_bind: local([0.0; 3]),
                },
            ],
            attachments: vec![],
        };
        let joints = rest_joints(&skeleton);
        let at = |v: [f32; 3]| v.map(|x| x * GR2_TO_METRES);
        assert_eq!(joints[0], at([1.0, 2.0, 3.0]));
        assert_eq!(joints[1], at([1.0, 2.0, 4.0]));
    }

    #[test]
    fn winding_follows_the_normals() {
        // Facing +z: counter-clockwise seen from +z.
        assert!(winds_counter_clockwise(&quad(vec![0, 1, 2, 0, 2, 3])));
        assert!(!winds_counter_clockwise(&quad(vec![0, 2, 1, 0, 3, 2])));
    }
}
