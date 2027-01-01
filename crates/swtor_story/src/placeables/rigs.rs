//! Placeables whose model is a character specification (`.mag`).
//!
//! Doors, chests, turrets, dropships and the capital ships outside a window
//! are built like a creature. The specification names a mesh, the materials
//! of its groups, a skeleton and a folder of clips. The `dyn.` record says for
//! each state whether the rig is seen and which action it asks its animation
//! table for (`SnapClose`, `SnapLanded`). The action sets an input of the
//! network (`State` = `Closed`), and each value of that input has a clip the
//! rig rests in (`idle_close`).
//!
//! A placeable stands still nearly all the time, so a rig is posed once in the
//! clip it rests in and is then drawn like any other fixed model. A rig that
//! rests in several poses gives one model for each. The way from one pose to
//! the next is not played.
//!
//! The clips leave the skeleton's root unturned, while its rest pose turns the
//! root by half a turn. A posed rig is therefore half a turn round from the way
//! its mesh is stored. The collision models that some ships carry beside their
//! rig agree: they fit it only that way round. The networks call the track of
//! the root `GOD`, while the skeletons call the bone `Bip01`.

use std::collections::HashMap;
use std::sync::Arc;

use fmt_swtor::aam::{Action, ActionTable};
use fmt_swtor::gom::fields::Value;
use fmt_swtor::gr2::{self, Bounds, HALF_TURN_Y, Mat4, Model, mul};
use fmt_swtor::math::{Quat, V3};
use fmt_swtor::{aam, charspec, jba, mph};
use swtor_world::areas::read_model;
use swtor_world::catalog::{as_text, object_field};
use swtor_world::skin::joint_matrix;

use super::{DYN_OBJECT_STATES, DynPieceState};

/// The number in a state's entry. Its lowest bit says the visual is seen, and
/// the next one that it is solid.
pub(super) const STATE_FLAGS: u64 = 0x4000_0004_950f_6072;
const SEEN: i64 = 1;
const SOLID: i64 = 2;
/// The action a state asks the rig's animation table for.
const STATE_REQUEST: u64 = 0x4000_0004_950f_6073;

/// The start of a pose that goes by the state's name, because the state asks
/// for no action.
const STATE_POSE: &str = "state:";
const OPEN: &str = "snapopen";
const CLOSED: &str = "snapclose";

/// Whether a visual's path is a rig's.
pub fn is_rig(path: &str) -> bool {
    path.trim().to_ascii_lowercase().ends_with(".mag")
}

/// One pose a rig rests in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RigPose {
    /// What [`Rigs::model`] finds the clip by.
    pub pose: String,
    /// Every state the rig knows, in lower case, and whether it is seen in
    /// this pose there.
    pub states: HashMap<String, bool>,
    pub solid: bool,
}

/// The name of a rig's piece in one pose. `piece` is the name of its row.
pub(super) fn piece_name(piece: &str, pose: &str) -> String {
    format!("{piece}@{pose}")
}

/// The row a piece belongs to: the name without the pose a rig's piece adds.
pub fn row_name(piece: &str) -> &str {
    match piece.rsplit_once('@') {
        Some((row, _)) if is_rig(row.split('#').next().unwrap_or(row)) => row,
        _ => piece,
    }
}

/// Letters and digits only, in lower case, so that `Fly_In_High` and
/// `mv_fly_in_high` can be told to match.
fn letters(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// An action's name as a pose. The two poses of a door have several names.
/// Some records spell them in ways the table does not know (`snap_open`,
/// `snapRclose`), and they are taken for the names they mean.
fn request_pose(request: &str) -> String {
    match letters(request).as_str() {
        "snapopen" | "snapopened" | "open" | "opened" => OPEN.into(),
        "snapclose" | "snapclosed" | "close" | "closed" | "snaprclose" => CLOSED.into(),
        _ => request.trim().to_ascii_lowercase(),
    }
}

/// The poses a rig's row of a `dyn.` record asks for, and the states of each.
/// A row without states gives one pose that is always seen.
pub(super) fn poses(object: &Value) -> Vec<RigPose> {
    let mut read: Vec<(String, i64, Option<String>)> = Vec::new();
    if let Some(Value::Map(entries)) = object_field(object, DYN_OBJECT_STATES) {
        for (key, entry) in entries {
            let Some(state) = as_text(key).map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let flags = match object_field(entry, STATE_FLAGS) {
                Some(Value::Int(n) | Value::Enum(n)) => *n,
                _ => 0,
            };
            let request = object_field(entry, STATE_REQUEST)
                .and_then(as_text)
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(request_pose);
            read.push((state.to_ascii_lowercase(), flags, request));
        }
    }
    if read.is_empty() {
        return vec![RigPose {
            pose: STATE_POSE.into(),
            states: HashMap::new(),
            solid: true,
        }];
    }
    let asks_for = |pose: &str| read.iter().any(|(_, _, r)| r.as_deref() == Some(pose));
    let opens = asks_for(OPEN);
    let closes = asks_for(CLOSED);
    let all: HashMap<String, bool> = read.iter().map(|(s, _, _)| (s.clone(), false)).collect();
    let mut out: Vec<RigPose> = Vec::new();
    for (state, flags, request) in &read {
        // The clip of an action that hides the rig does not move it away, so
        // the rig is left out instead.
        let hides = request.as_deref().is_some_and(|r| {
            let r = letters(r);
            r.contains("hidden") || (r.ends_with("hide") && !r.ends_with("unhide"))
        });
        if flags & SEEN == 0 || hides {
            continue;
        }
        let pose = match request {
            Some(request) => request.clone(),
            // A door that asks for nothing stays as it is, which is closed
            // unless the state's own name says otherwise (inferred).
            None if opens && state.contains("open") => OPEN.into(),
            None if closes => CLOSED.into(),
            None => format!("{STATE_POSE}{state}"),
        };
        let at = out.iter().position(|p| p.pose == pose).unwrap_or_else(|| {
            out.push(RigPose {
                pose,
                states: all.clone(),
                solid: false,
            });
            out.len() - 1
        });
        out[at].states.insert(state.clone(), true);
        out[at].solid |= flags & SOLID != 0;
    }
    out
}

/// The pieces a rig's row adds after the rows of its record, one for each pose.
pub(super) fn pose_pieces(object: &Value, row: &str) -> Vec<DynPieceState> {
    poses(object)
        .into_iter()
        .map(|pose| DynPieceState {
            visual: Some(piece_name(row, &pose.pose)),
            states: pose.states,
        })
        .collect()
}

/// How a rig rests.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Rest {
    /// The action takes it out of sight.
    Hidden,
    /// In the first frame of a clip, or in the last one of a clip that leads
    /// somewhere.
    Clip { name: String, at_end: bool },
    /// No clip is known.
    NoClip,
}

/// The network inputs that say which clip a rig rests in.
fn is_rest_input(name: &str) -> bool {
    ["state", "idlestate"]
        .iter()
        .any(|input| name.eq_ignore_ascii_case(input))
}

fn rest_value(action: &Action) -> Option<&str> {
    action
        .inputs
        .iter()
        .find(|(name, _)| is_rest_input(name))
        .map(|(_, value)| value.as_str())
}

/// Where a rig rests in `pose`. `states` are the paths of its network's nodes
/// and `clips` the clips the install has for it.
fn resting(pose: &str, table: &ActionTable, states: &[String], clips: &[String]) -> Rest {
    let clip = |name: &str| clips.iter().find(|c| c.eq_ignore_ascii_case(name)).cloned();
    let start = |name: String| Rest::Clip {
        name,
        at_end: false,
    };
    // A clip's name without `mv` in front and `idle` behind.
    let core = |name: &str| {
        let name = letters(name);
        let name = name.strip_prefix("mv").unwrap_or(&name);
        name.strip_suffix("idle").unwrap_or(name).to_string()
    };
    let idle = |value: &str| -> Option<Rest> {
        let wanted = letters(value);
        if wanted == "hidden" {
            return Some(Rest::Hidden);
        }
        // `Closed|idle_close` is the node of the value `Closed` and its clip.
        let by_node = states.iter().find_map(|path| {
            let (node, rest) = path.split_once('|')?;
            node.eq_ignore_ascii_case(value).then_some(())?;
            clip(rest.rsplit('|').next()?)
        });
        // `Action2|action_2` is the way to that pose, and `action_idle_2` is
        // the pose.
        let settled = |name: String| {
            let way = letters(&name);
            let pose = clips.iter().find(|c| {
                let c = letters(c);
                !way.contains("idle") && c.contains("idle") && c.replacen("idle", "", 1) == way
            });
            pose.cloned().unwrap_or(name)
        };
        let by_name = |wanted: &str| clips.iter().find(|c| core(c) == wanted).cloned();
        by_node
            .map(settled)
            .or_else(|| by_name(&wanted))
            .or_else(|| by_name(&format!("{}idlespun", wanted.strip_suffix("back")?)))
            .map(start)
    };
    let names: Vec<String> = match pose.strip_prefix(STATE_POSE) {
        // `Fly_In_High_Left` goes by the clip `mv_fly_in_high_left`.
        Some(state) => {
            let state = letters(state);
            let crashed = state.replace("crash", "crashed");
            clips
                .iter()
                .filter(|c| !state.is_empty() && [&state, &crashed].contains(&&core(c)))
                .cloned()
                .collect()
        }
        None if pose == OPEN => vec![OPEN.into(), "open".into()],
        None if pose == CLOSED => vec![CLOSED.into(), "snapclosed".into(), "close".into()],
        None => vec![pose.to_string()],
    };
    for name in &names {
        if let Some(action) = table.find(name, None) {
            if let Some(rest) = rest_value(action).and_then(&idle) {
                return rest;
            }
            let played = action.clip.as_deref().or(action.state.as_deref());
            if let Some(name) = played.and_then(|p| clip(p.rsplit('|').next()?)) {
                return Rest::Clip { name, at_end: true };
            }
        }
        if let Some(name) = clip(name) {
            let at_end = !letters(&name).contains("idle");
            return Rest::Clip { name, at_end };
        }
    }
    // A table of the rig's own can name the two poses differently.
    let word = match pose {
        OPEN => Some("open"),
        CLOSED => Some("clos"),
        _ => None,
    };
    if let Some(name) = word.and_then(|word| {
        clips.iter().find(|c| {
            let c = letters(c);
            c.contains("idle") && c.contains(word)
        })
    }) {
        return start(name.clone());
    }
    // Without an action the network stands at the first value of its input.
    let first = table
        .inputs
        .iter()
        .find(|(name, _)| is_rest_input(name))
        .and_then(|(_, values)| values.first());
    first
        .and_then(|value| idle(value))
        .filter(|rest| *rest != Rest::Hidden)
        .or_else(|| {
            clips
                .iter()
                .filter(|c| letters(c).contains("idle"))
                .min_by_key(|c| (c.len(), c.to_ascii_lowercase()))
                .cloned()
                .map(start)
        })
        .unwrap_or(Rest::NoClip)
}

/// `model` as its skeleton carries it, with every vertex where the pose puts
/// it, and no bones left to move it. `key` gives a bone's turn and offset from
/// its parent, and a bone it has none for keeps its rest pose.
fn posed(
    model: &Model,
    skeleton: Option<&Model>,
    key: &dyn Fn(&str) -> Option<(Quat, V3)>,
) -> Model {
    let mut out = model.clone();
    let joints: HashMap<&str, Mat4> = skeleton
        .map(|skeleton| {
            let rest = skeleton.world_transforms();
            let place = skeleton.posed(key);
            skeleton
                .skeleton
                .iter()
                .zip(rest.iter().zip(&place))
                .filter_map(|(bone, (rest, place))| {
                    let bind = mul(&HALF_TURN_Y, &gr2::inverse(rest)?);
                    Some((bone.name.as_str(), joint_matrix(&bind, place)))
                })
                .collect()
        })
        .unwrap_or_default();
    // A vertex that hangs from no bone goes with the root.
    let root = joints.get(jba::ROOT).copied().unwrap_or(HALF_TURN_Y);
    let turned = |m: &Mat4, v: [f32; 3]| -> [f32; 3] {
        [0, 1, 2].map(|j| (0..3).map(|k| v[k] * m[k][j]).sum())
    };
    let unit = |v: [f32; 3]| -> [f32; 3] {
        let length = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if length > 1e-6 {
            v.map(|x| x / length)
        } else {
            v
        }
    };
    let mut whole: Option<Bounds> = None;
    for mesh in &mut out.meshes {
        let carried: Vec<Option<Mat4>> = mesh
            .bones
            .iter()
            .map(|name| joints.get(name.as_str()).copied())
            .collect();
        for v in &mut mesh.vertices {
            let mut m = [[0.0f32; 4]; 4];
            let mut total = 0.0;
            for (bone, weight) in v.bones.iter().zip(v.weights) {
                let Some(Some(joint)) = carried.get(*bone as usize) else {
                    continue;
                };
                if weight <= 0.0 {
                    continue;
                }
                for (row, from) in m.iter_mut().zip(joint) {
                    for (x, y) in row.iter_mut().zip(from) {
                        *x += weight * y;
                    }
                }
                total += weight;
            }
            if total > 0.0 {
                m = m.map(|row| row.map(|x| x / total));
            } else {
                m = root;
            }
            let at = turned(&m, v.position);
            v.position = [0, 1, 2].map(|j| at[j] + m[3][j]);
            v.normal = unit(turned(&m, v.normal));
            let [x, y, z] = unit(turned(&m, [v.tangent[0], v.tangent[1], v.tangent[2]]));
            v.tangent = [x, y, z, v.tangent[3]];
            v.bones = [0; 4];
            v.weights = [0.0; 4];
            whole = Some(grown(whole, v.position));
        }
        mesh.bones.clear();
        let (indices, vertices) = (&mesh.indices, &mesh.vertices);
        for piece in &mut mesh.pieces {
            let from = (piece.first_face as usize * 3).min(indices.len());
            let to = (from + piece.faces as usize * 3).min(indices.len());
            let places = indices[from..to]
                .iter()
                .filter_map(|i| vertices.get(*i as usize))
                .map(|v| v.position);
            if let Some(bounds) = places.fold(None, |b, at| Some(grown(b, at))) {
                piece.bounds = bounds;
            }
        }
    }
    if let Some(bounds) = whole {
        out.bounds = bounds;
    }
    out
}

fn grown(bounds: Option<Bounds>, at: [f32; 3]) -> Bounds {
    let b = bounds.unwrap_or(Bounds { min: at, max: at });
    Bounds {
        min: [0, 1, 2].map(|i| b.min[i].min(at[i])),
        max: [0, 1, 2].map(|i| b.max[i].max(at[i])),
    }
}

/// The path of a file the records name, in the install. Some of them double
/// the slashes, and some leave out the folder they all start with.
fn install_path(path: &str) -> String {
    let mut parts: Vec<String> = path
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if parts.first().is_none_or(|first| first != "resources") {
        parts.insert(0, "resources".into());
    }
    format!("/{}", parts.join("/"))
}

/// One specification, read.
struct Rig {
    /// The mesh's path, and the mesh with the specification's materials.
    path: String,
    model: Model,
    skeleton: Option<Model>,
    folder: String,
    table: Arc<ActionTable>,
    /// The nodes and clips of the rig's networks.
    networks: Vec<mph::Network>,
    states: Vec<String>,
    /// The clips the install has.
    clips: Vec<String>,
}

type Made = Result<Option<(String, Arc<Model>)>, String>;

/// The rigs of an area, each read once, and posed once for every clip.
#[derive(Default)]
pub(super) struct Rigs {
    specs: HashMap<String, Result<Rig, String>>,
    tables: HashMap<String, Arc<ActionTable>>,
    made: HashMap<(String, String, bool), Made>,
}

impl Rigs {
    /// The model of the rig `spec` in `pose` ([`RigPose::pose`]), with the path
    /// of its mesh. `None` when the pose takes it out of sight.
    pub fn model(&mut self, install: &tor_vfs::Install, spec: &str, pose: &str) -> Made {
        let path = install_path(spec);
        if !self.specs.contains_key(&path) {
            let rig = self.read(install, &path);
            self.specs.insert(path.clone(), rig);
        }
        let rig = match &self.specs[&path] {
            Ok(rig) => rig,
            Err(problem) => return Err(problem.clone()),
        };
        let (name, at_end) = match resting(pose, &rig.table, &rig.states, &rig.clips) {
            Rest::Hidden => return Ok(None),
            Rest::Clip { name, at_end } => (name, at_end),
            Rest::NoClip => (String::new(), false),
        };
        self.made
            .entry((path.clone(), name.clone(), at_end))
            .or_insert_with(|| {
                let model = rig
                    .in_clip(install, &name, at_end)
                    .map_err(|problem| format!("{path}: {problem}"))?;
                Ok(Some((rig.path.clone(), Arc::new(model))))
            })
            .clone()
    }

    fn read(&mut self, install: &tor_vfs::Install, path: &str) -> Result<Rig, String> {
        let bytes = |path: &str| install.read(&install_path(path)).and_then(Result::ok);
        let spec =
            charspec::read(&bytes(path).ok_or_else(|| format!("not in the install: {path}"))?)
                .map_err(|problem| format!("{path}: {problem}"))?;
        let mesh = spec
            .parts
            .get("Mesh")
            .map(|mesh| {
                install_path(mesh)
                    .trim_start_matches("/resources")
                    .to_string()
            })
            .ok_or_else(|| format!("{path}: names no mesh"))?;
        let mut model = (*read_model(install, &mesh)?).clone();
        // One material for each group of the mesh, in order.
        let named = spec.parts.get("Material").map_or("", String::as_str);
        for (group, name) in named.split_whitespace().enumerate() {
            match model.materials.get_mut(group) {
                Some(material) => *material = name.to_string(),
                None => model.materials.push(name.to_string()),
            }
        }
        // The title of some specifications leaves out the end of the skeleton's
        // name. The file of their model names the skeleton in full.
        let of_model = || {
            let model = fmt_swtor::charspec::parse_dyc_spec(&bytes(&spec.dyc_path()?)?);
            let name = model.skeleton?.to_ascii_lowercase();
            let name = name.trim_end_matches(".gr2");
            bytes(&format!("/resources/art/dynamic/spec/{name}.gr2"))
        };
        let skeleton = spec
            .skeleton_path()
            .and_then(|path| bytes(&path))
            .or_else(of_model)
            .and_then(|b| gr2::read(&b).ok());
        let folder = install_path(&spec.anim_folder_path().unwrap_or_default());
        let table = spec
            .anim_metadata_paths()
            .into_iter()
            .next()
            .map(|path| {
                self.tables
                    .entry(path)
                    .or_insert_with_key(|path| {
                        let table = bytes(path).and_then(|b| aam::read(&b).ok());
                        Arc::new(table.unwrap_or_default())
                    })
                    .clone()
            })
            .unwrap_or_default();
        let prefix = spec
            .anim_network_prefix
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let files = [
            format!("{prefix}.mph"),
            format!("{prefix}_action.mph"),
            "anim_library.mph".to_string(),
        ];
        let networks: Vec<mph::Network> = files
            .iter()
            .filter_map(|file| mph::read(&bytes(&format!("{folder}/{file}"))?).ok())
            .collect();
        let mut clips: Vec<String> = Vec::new();
        for clip in networks.iter().flat_map(|n| &n.clips) {
            let name = clip.name.trim_end_matches(".jba");
            if !clips.iter().any(|c| c.eq_ignore_ascii_case(name))
                && install.locate(&format!("{folder}/{name}.jba")).is_some()
            {
                clips.push(name.to_string());
            }
        }
        Ok(Rig {
            path: mesh,
            model,
            skeleton,
            folder,
            table,
            states: networks.iter().flat_map(|n| n.states.clone()).collect(),
            networks,
            clips,
        })
    }
}

impl Rig {
    fn in_clip(
        &self,
        install: &tor_vfs::Install,
        name: &str,
        at_end: bool,
    ) -> Result<Model, String> {
        let skeleton = self.skeleton.as_ref();
        if name.is_empty() {
            // Every clip leaves the root unturned.
            let unturned = |bone: &str| (bone == jba::ROOT).then_some((Quat::IDENTITY, V3::ZERO));
            return Ok(posed(&self.model, skeleton, &unturned));
        }
        let bytes = install
            .read(&format!("{}/{name}.jba", self.folder))
            .and_then(Result::ok)
            .ok_or_else(|| format!("the clip {name} could not be read"))?;
        let mut clip = jba::read(&bytes).map_err(|e| format!("the clip {name}: {e:?}"))?;
        // The clip numbers its tracks, and the network names them.
        if let Some(bones) = self.networks.iter().find_map(|n| n.bones_for(name)) {
            let bones: Vec<&str> = bones.iter().map(String::as_str).collect();
            clip.name_bones(&bones);
        }
        let pose = clip.skeleton_pose_at(if at_end { clip.length } else { 0.0 });
        let keys = bone_keys(
            clip.bones
                .iter()
                .zip(pose)
                .filter_map(|(bone, key)| Some((bone.name.as_deref()?, key))),
        );
        if keys.is_empty() {
            return Err(format!("the clip {name} names no bones"));
        }
        Ok(posed(&self.model, skeleton, &|bone| {
            keys.get(bone).copied()
        }))
    }
}

/// The keys of a clip's `tracks` by the names the skeleton gives its bones.
/// The networks call the root's track `GOD`, and the skeleton's bone is
/// `Bip01`. Without its key the root would keep the half turn of its rest
/// pose, and the rig would stand back to front.
fn bone_keys<'a>(
    tracks: impl Iterator<Item = (&'a str, (Quat, V3))>,
) -> HashMap<&'a str, (Quat, V3)> {
    tracks
        .map(|(name, key)| {
            let bone = if name == jba::FILE_ROOT {
                jba::ROOT
            } else {
                name
            };
            (bone, key)
        })
        .collect()
}

#[cfg(test)]
mod tests;
