//! Game models into Bevy meshes, read from the player's own install when
//! the viewer runs. Nothing from the game is stored or shipped.

use bevy::asset::RenderAssetUsages;
use bevy::math::{EulerRot, Quat, Vec3};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use fmt_swtor::gr2;

/// `.gr2` units to metres. A rifle measures about 0.09 units long, which
/// makes a unit 10 m. [verify] against a character's height.
pub const GR2_TO_METRES: f32 = 10.0;

/// Whether a mesh's triangles wind the way its own normals say they face
/// (counter-clockwise, as Bevy draws front faces). Decided by majority, so
/// a few odd triangles don't flip a whole model.
pub fn winds_counter_clockwise(m: &gr2::Mesh) -> bool {
    let mut votes = 0i64;
    for t in m.indices.as_chunks::<3>().0 {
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

/// One Bevy mesh per `.gr2` mesh, in metres, wound for Bevy. Meshes with
/// no triangles (collision proxies, say) are left out.
pub fn meshes(model: &gr2::Model) -> Vec<(String, Mesh)> {
    model
        .meshes
        .iter()
        .filter(|m| !m.indices.is_empty() && !m.vertices.is_empty())
        .map(|m| {
            let positions: Vec<[f32; 3]> = m
                .vertices
                .iter()
                .map(|v| v.position.map(|x| x * GR2_TO_METRES))
                .collect();
            let normals: Vec<[f32; 3]> = m.vertices.iter().map(|v| v.normal).collect();
            let uvs: Vec<[f32; 2]> = m.vertices.iter().map(|v| v.uv[0]).collect();
            let mut indices = m.indices.clone();
            if !winds_counter_clockwise(m) {
                for t in indices.as_chunks_mut::<3>().0 {
                    t.swap(1, 2);
                }
            }
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            );
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
            if m.vertex_size >= 24 {
                mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
                mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
            }
            mesh.insert_indices(Indices::U16(indices));
            if m.vertex_size < 24 {
                mesh.compute_flat_normals();
            }
            (m.name.clone(), mesh)
        })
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

/// One model placed in an area: its path, where, how big, and the model.
pub struct Placed {
    pub path: String,
    /// In metres, Bevy space (the game's 10 m units times 10; both are
    /// y-up, so no axes change).
    pub position: [f32; 3],
    pub scale: [f32; 3],
    /// The instance's rotation property as stored: degrees, read as
    /// (pitch about x, yaw about y, roll about z); see [`placement_rotation`].
    pub rotation: [f32; 3],
    pub model: std::rc::Rc<gr2::Model>,
}

/// An area's placed models, read from the install: every room's instances
/// whose asset is a `.gr2` the install holds. Models are read once each.
pub fn area_models(
    install: &tor_vfs::Install,
    area_id: &str,
) -> Result<(fmt_swtor::area::Area, Vec<Placed>, Vec<String>), String> {
    use fmt_swtor::area::{read_area, read_room};
    let base = format!("/resources/world/areas/{area_id}");
    let bytes = install
        .read(&format!("{base}/area.dat"))
        .ok_or("area.dat is not in the install")?
        .map_err(|e| e.to_string())?;
    let area = read_area(&bytes).map_err(|e| e.to_string())?;
    let mut cache: std::collections::HashMap<u64, Option<std::rc::Rc<gr2::Model>>> =
        Default::default();
    let (mut placed, mut problems) = (vec![], vec![]);
    for room in &area.rooms {
        let Some(Ok(bytes)) = install.read(&format!("{base}/{room}.dat")) else {
            continue;
        };
        let instances = match read_room(&bytes) {
            Ok(i) => i,
            Err(e) => {
                problems.push(format!("{room}: {e}"));
                continue;
            }
        };
        for inst in instances {
            let Some(path) = area.asset(inst.asset) else {
                continue;
            };
            if !path.ends_with(".gr2") {
                continue;
            }
            let model = cache
                .entry(inst.asset)
                .or_insert_with(|| {
                    let file = format!("/resources{}", path.replace('\\', "/"));
                    let bytes = install.read(&file)?.ok()?;
                    gr2::read(&bytes).ok().map(std::rc::Rc::new)
                })
                .clone();
            let Some(model) = model else {
                problems.push(format!("not in the install: {path}"));
                continue;
            };
            let p = inst.position().unwrap_or([0.0; 3]);
            placed.push(Placed {
                path: path.to_string(),
                position: p.map(|x| x * GR2_TO_METRES),
                scale: inst.scale().unwrap_or([1.0; 3]),
                rotation: inst.rotation().unwrap_or([0.0; 3]),
                model,
            });
        }
    }
    problems.sort();
    problems.dedup();
    Ok((area, placed, problems))
}

/// A creature spawner the area data places. `position` is in metres and
/// `heading` is the spawner's forward direction about the vertical.
pub struct Spawner {
    pub name: String,
    pub path: String,
    pub position: [f32; 3],
    pub heading: f32,
}

/// Every creature spawner in an area's rooms, with its authored transform.
/// The spawner's name is the last part of its asset path, without `.spn_c`;
/// this is the only name the client-side area data carries.
pub fn area_spawners(install: &tor_vfs::Install, area_id: &str) -> Result<Vec<Spawner>, String> {
    use fmt_swtor::area::{read_area, read_room};
    let base = format!("/resources/world/areas/{area_id}");
    let bytes = install
        .read(&format!("{base}/area.dat"))
        .ok_or("area.dat is not in the install")?
        .map_err(|e| e.to_string())?;
    let area = read_area(&bytes).map_err(|e| e.to_string())?;
    let mut out = vec![];
    for room in &area.rooms {
        let Some(Ok(bytes)) = install.read(&format!("{base}/{room}.dat")) else {
            continue;
        };
        let instances = match read_room(&bytes) {
            Ok(i) => i,
            Err(_) => continue,
        };
        let objects: std::collections::HashMap<u64, &fmt_swtor::area::Instance> =
            instances.iter().map(|i| (i.id, i)).collect();
        for inst in &instances {
            let Some(path) = area.asset(inst.asset) else {
                continue;
            };
            if !path.to_ascii_lowercase().ends_with(".spn_c") {
                continue;
            }
            let Some((at, turn)) = world_transform(&objects, inst.id) else {
                continue;
            };
            let forward = turn * Vec3::Z;
            out.push(Spawner {
                name: spawner_name(path),
                path: path.to_string(),
                position: (at * GR2_TO_METRES).to_array(),
                heading: forward.x.atan2(forward.z),
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
    Ok(out)
}

fn spawner_name(path: &str) -> String {
    let leaf = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let stem = leaf
        .strip_suffix(".spn_c")
        .or_else(|| leaf.strip_suffix(".SPN_C"))
        .unwrap_or(leaf);
    stem.rsplit(':').next().unwrap_or(stem).to_string()
}

fn world_transform(
    objects: &std::collections::HashMap<u64, &fmt_swtor::area::Instance>,
    id: u64,
) -> Option<(Vec3, Quat)> {
    let start = *objects.get(&id)?;
    let mut at = Vec3::from(start.position().unwrap_or([0.0; 3]));
    let mut turn = placement_rotation(start.rotation().unwrap_or([0.0; 3]));
    let mut seen = std::collections::HashSet::from([id]);
    let mut next = start.parent();
    while let Some(parent_id) = next {
        if parent_id == 0 || !seen.insert(parent_id) {
            break;
        }
        let parent = *objects.get(&parent_id)?;
        let parent_turn = placement_rotation(parent.rotation().unwrap_or([0.0; 3]));
        let scale = Vec3::from(parent.scale().unwrap_or([1.0; 3]));
        at = Vec3::from(parent.position().unwrap_or([0.0; 3])) + parent_turn * (at * scale);
        turn = parent_turn * turn;
        next = parent.parent();
    }
    Some((at, turn))
}

/// For each skeleton bone, the clip bone of the same name, if any.
pub fn match_bones(skeleton: &gr2::Model, clip: &fmt_swtor::jba::Jba) -> Vec<Option<usize>> {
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

/// Every joint's place at `seconds` into the clip, in Bevy's space
/// (metres, y up). The skeleton is y up already, in units of 10 m.
pub fn mannequin_joints(
    skeleton: &gr2::Model,
    clip: &fmt_swtor::jba::Jba,
    clip_bone: &[Option<usize>],
    seconds: f32,
) -> Vec<Vec3> {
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
        .map(|m| Vec3::new(m[3][0], m[3][1], m[3][2]) * 10.0)
        .collect()
}

/// An instance's rotation property as a turn. The three numbers are
/// degrees. On the Jedi Knight's ship, upright furniture turns only by the
/// second (0, ±90, 180), so it is yaw about the vertical (y); the first is
/// read as pitch about x and the third as roll about z, applied yaw, then
/// pitch, then roll. [verify] the direction of positive yaw, and the order
/// when more than one is non-zero (none on that ship).
pub fn placement_rotation(r: [f32; 3]) -> Quat {
    let [pitch, yaw, roll] = r.map(f32::to_radians);
    Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll)
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn winding_follows_the_normals() {
        // Facing +z: counter-clockwise seen from +z.
        assert!(winds_counter_clockwise(&quad(vec![0, 1, 2, 0, 2, 3])));
        assert!(!winds_counter_clockwise(&quad(vec![0, 2, 1, 0, 3, 2])));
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
}
