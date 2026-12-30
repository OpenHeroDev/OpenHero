//! The animation networks (`.mph`): which of a skeleton's bones each of a
//! clip's tracks is.
//!
//! A 64-bit client's clip stores its keys by track number and no names, so a
//! clip on its own does not say which bone a track moves. The network in the
//! clip's own folder (`anim_library.mph`) does: it holds rigs, each rig's
//! bones in order, a track map, and a record for every clip that names the
//! map it uses. The layout comes from the SWTOR-Model-Viewer source
//! (`tools/native-rig.mjs`), written here in our own words and checked
//! against the install's own networks:
//!
//! - The file starts with `MAWB`, the version 2, then chunks. A chunk is its
//!   kind, its id, a 64-bit size and its bytes, and the next chunk starts at
//!   the next 16-byte boundary counted from eight bytes into the file. Kind
//!   2 is a rig, 3 a track map, and 1 a folder's clips.
//! - A rig gives every bone's name in one string table, and its parent, its
//!   bind translation and its bind turn, each 16 bytes a bone (the turn is
//!   stored x, y, z, w).
//! - A track map is a list of (rig bone, track) pairs, in any order.
//! - A folder's clip chunk names each clip, and names the rig and the map
//!   its tracks use. Kind 4 is an event track, and a clip's record lists the
//!   event tracks it plays (see [`ClipEvent`]). A clip whose tracks the map fills completely is the
//!   one this reader keeps; a lower-detail network leaves tracks out, and a
//!   half-filled map is not the clip.
//!
//! Every pointer is an offset from the start of the bytes it lives in, and
//! every read is bounds checked, because a wrong number in a network would
//! otherwise run off the file.

use std::collections::BTreeMap;

use crate::math::{Quat, V3};

/// Why a network could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// It does not start with the magic and version this reader knows.
    BadMagic,
    Version(u32),
    /// It ended `needed` bytes short at `at`.
    Short {
        at: usize,
        needed: usize,
    },
    /// A count or offset is not one a network can hold.
    Bad(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::BadMagic => write!(f, "not a MAWB version 2 animation network"),
            Error::Version(v) => write!(f, "MAWB version {v}, which this reader has not seen"),
            Error::Short { at, needed } => {
                write!(f, "the network ends {needed} bytes short at offset {at}")
            }
            Error::Bad(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Error {}

pub const MAGIC: &[u8; 4] = b"MAWB";
pub const VERSION: u32 = 2;

/// The kinds of chunk this reader uses.
const NETWORK_DEF: u32 = 0;
const RIGS: u32 = 2;
const MAPS: u32 = 3;
const CLIPS: u32 = 1;
const EVENTS: u32 = 4;

/// One event a clip fires, such as the moment a swing lands
/// (`right_weapon_hit`) or a foot touches the ground.
///
/// An event track (chunk kind 4) starts with its number of events and 28
/// spare bytes, then gives 12 bytes an event: its start and its length, both
/// as fractions of the clip's length, and the event's id. The id is one the
/// body's action table names in its `<events>` list. A clip's record holds,
/// at 16, how many tracks it plays, and at 24 an offset, counted from the
/// record's own start, to a list of 12 bytes a track whose first number is
/// the track's chunk id. A track id of 0 means none.
///
/// This was checked on `bmnnew`. Its clip library and its five ranged weapon
/// networks each store the events of the clips they share, with their own
/// track ids. The two give the same events for 168 of 173 shared clips, and
/// the other five differ by at most 0.02. Every track id of the library other
/// than 0 names a track that is there. The 16 plain right-hand saber swings
/// fire event 12, `right_weapon_hit`, between 0.14 and 0.32 of the way
/// through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipEvent {
    /// When it starts, as a fraction of the clip's length.
    pub start: f32,
    /// How long it lasts, as a fraction of the clip's length.
    pub length: f32,
    /// The event's id in the body's action table.
    pub id: u32,
}

/// One bone of a rig: its name, its parent, and its bind transform.
#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    pub name: String,
    /// Its parent's index, or −1 for a root.
    pub parent: i32,
    pub translation: V3,
    pub rotation: Quat,
}

/// A rig: its bones, in the order the bones' own lists use.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rig {
    pub bones: Vec<Bone>,
}

/// One clip of a folder: the names of the bones its tracks drive, in track
/// order.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// The clip's file name, with `.jba` on the end.
    pub name: String,
    pub rig: u32,
    pub map: u32,
    pub bones: Vec<String>,
    /// The events the clip fires, in the order its tracks give them.
    pub events: Vec<ClipEvent>,
}

/// One clip contribution produced by evaluating an `.mph` blend tree.
#[derive(Debug, Clone, PartialEq)]
pub struct WeightedClip {
    /// Clip record name without `.jba`.
    pub clip: String,
    /// Normalized blend weight in `[0.0, 1.0]`.
    pub weight: f32,
    /// True when this clip comes from an additive blend layer (`0x6b`).
    pub additive: bool,
}

/// Result of evaluating a runtime `.mph` animation blend tree.
#[derive(Debug, Clone, PartialEq)]
pub struct BlendTreeEval {
    /// Active base and additive clip contributions sorted by descending weight.
    pub clips: Vec<WeightedClip>,
    /// Playback speed multiplier derived from locomotion/speed control parameters.
    pub speed_scale: f32,
}

impl BlendTreeEval {
    /// Returns the highest-weight non-additive clip, if any.
    pub fn primary(&self) -> Option<&WeightedClip> {
        self.clips.iter().find(|c| !c.additive)
    }

    /// Returns all additive layer clips.
    pub fn additives(&self) -> impl Iterator<Item = &WeightedClip> {
        self.clips.iter().filter(|c| c.additive)
    }
}

/// A whole network.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Network {
    pub rigs: BTreeMap<u32, Rig>,
    pub clips: Vec<Clip>,
    /// Pipe-separated state and node paths read from chunk kind 0 (`NetworkDef`),
    /// such as `Reference_Lookat_Melee_Single1|body_yaw` or `CombatSaber|Action|...`.
    pub states: Vec<String>,
    /// Control parameter names (`ControlParameters|<name>`) exposed by chunk kind 0.
    pub control_parameters: Vec<String>,
    /// The node graph of chunk kind 0, when it could be read.
    pub graph: Option<crate::mph_graph::Graph>,
    /// Every clip record's name, by record index, as the graph's clip nodes
    /// count them. Unlike [`Network::clips`], this keeps records whose
    /// track map is incomplete, because a clip node names a record either
    /// way.
    pub records: Vec<String>,
}

impl Network {
    /// Whether this network's `NetworkDef` (chunk 0) defines `state` (case-insensitive).
    pub fn has_state(&self, state: &str) -> bool {
        let wanted = state.trim();
        !wanted.is_empty() && self.states.iter().any(|s| s.eq_ignore_ascii_case(wanted))
    }

    /// The bones a clip's tracks drive, by its name with or without `.jba`.
    pub fn bones_for(&self, clip: &str) -> Option<&[String]> {
        // The network holds the name without the clip's extension, and a
        // caller may pass it either way.
        let trimmed = clip.trim();
        let wanted =
            if trimmed.len() >= 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case(".jba") {
                &trimmed[..trimmed.len() - 4]
            } else {
                trimmed
            };
        self.clips
            .iter()
            .find(|clip| clip.name.eq_ignore_ascii_case(wanted))
            .map(|clip| clip.bones.as_slice())
    }

    /// The events a clip fires, by its name with or without `.jba`.
    pub fn events_for(&self, clip: &str) -> Option<&[ClipEvent]> {
        let trimmed = clip.trim();
        let wanted =
            if trimmed.len() >= 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case(".jba") {
                &trimmed[..trimmed.len() - 4]
            } else {
                trimmed
            };
        self.clips
            .iter()
            .find(|clip| clip.name.eq_ignore_ascii_case(wanted))
            .map(|clip| clip.events.as_slice())
    }

    /// The clip the graph plays for the state or node called `state`, for
    /// the given control-parameter values. See [`crate::mph_graph::Graph::walk`].
    pub fn state_clip(
        &self,
        state: &str,
        inputs: &dyn Fn(&str) -> Option<f32>,
        pick: &mut dyn FnMut(&[f32]) -> usize,
    ) -> Result<String, crate::mph_graph::WalkError> {
        use crate::mph_graph::WalkError;
        let graph = self
            .graph
            .as_ref()
            .ok_or_else(|| WalkError::NoState(state.to_string()))?;
        let start = graph
            .node(state)
            .ok_or_else(|| WalkError::NoState(state.to_string()))?;
        self.node_clip(start, inputs, pick)
    }

    /// The clip the graph plays from node `start`.
    pub fn node_clip(
        &self,
        start: u32,
        inputs: &dyn Fn(&str) -> Option<f32>,
        pick: &mut dyn FnMut(&[f32]) -> usize,
    ) -> Result<String, crate::mph_graph::WalkError> {
        use crate::mph_graph::WalkError;
        let graph = self.graph.as_ref().ok_or(WalkError::Broken(start))?;
        let record = graph.walk(start, inputs, pick)?;
        self.records
            .get(record as usize)
            .cloned()
            .ok_or(WalkError::Broken(record))
    }

    /// Every clip a walk from the state called `state` could reach.
    pub fn state_clips(&self, state: &str) -> Vec<String> {
        let Some(graph) = self.graph.as_ref() else {
            return Vec::new();
        };
        let Some(start) = graph.node(state) else {
            return Vec::new();
        };
        graph
            .reachable_clips(start)
            .into_iter()
            .filter_map(|r| self.records.get(r as usize).cloned())
            .collect()
    }

    /// Evaluates the `.mph` blend-tree graph from `state`, producing continuous
    /// blend weights for `Blend2`, `Value`, `Switch`, `StateMachine`, and
    /// `Additive` nodes instead of collapsing to a single clip.
    pub fn evaluate_blend_tree(
        &self,
        state: &str,
        inputs: &dyn Fn(&str) -> Option<f32>,
        pick: &mut dyn FnMut(&[f32]) -> usize,
    ) -> Result<BlendTreeEval, crate::mph_graph::WalkError> {
        use crate::mph_graph::WalkError;
        let graph = self
            .graph
            .as_ref()
            .ok_or_else(|| WalkError::NoState(state.to_string()))?;
        let start = graph
            .node(state)
            .ok_or_else(|| WalkError::NoState(state.to_string()))?;
        self.evaluate_node_blend_tree(start, inputs, pick)
    }

    /// Evaluates the `.mph` blend-tree graph starting from node `start`.
    pub fn evaluate_node_blend_tree(
        &self,
        start: u32,
        inputs: &dyn Fn(&str) -> Option<f32>,
        pick: &mut dyn FnMut(&[f32]) -> usize,
    ) -> Result<BlendTreeEval, crate::mph_graph::WalkError> {
        use crate::mph_graph::{Node, WalkError};
        let graph = self.graph.as_ref().ok_or(WalkError::Broken(start))?;

        fn eval_node(
            net: &Network,
            graph: &crate::mph_graph::Graph,
            id: u32,
            weight: f32,
            additive: bool,
            depth: u32,
            inputs: &dyn Fn(&str) -> Option<f32>,
            pick: &mut dyn FnMut(&[f32]) -> usize,
            out: &mut Vec<WeightedClip>,
        ) -> Result<(), WalkError> {
            if weight <= 1e-4 {
                return Ok(());
            }
            if depth > 64 {
                return Err(WalkError::Broken(id));
            }
            let node = graph.nodes.get(id as usize).ok_or(WalkError::Broken(id))?;
            match node {
                Node::Clip { record } => {
                    let clip = net
                        .records
                        .get(*record as usize)
                        .cloned()
                        .ok_or(WalkError::Broken(*record))?;
                    if let Some(existing) = out
                        .iter_mut()
                        .find(|c| c.additive == additive && c.clip.eq_ignore_ascii_case(&clip))
                    {
                        existing.weight += weight;
                    } else {
                        out.push(WeightedClip {
                            clip,
                            weight,
                            additive,
                        });
                    }
                    Ok(())
                }
                Node::StateMachine { default, children } => {
                    let child = *children
                        .get(*default)
                        .or(children.first())
                        .ok_or(WalkError::Broken(id))?;
                    eval_node(
                        net,
                        graph,
                        child,
                        weight,
                        additive,
                        depth + 1,
                        inputs,
                        pick,
                        out,
                    )
                }
                Node::Switch {
                    input,
                    children,
                    weights,
                } => {
                    if children.is_empty() {
                        return Err(WalkError::Broken(id));
                    }
                    let index = match input {
                        Some(inp) => {
                            let v = graph.value(*inp, inputs).ok_or(WalkError::Broken(*inp))?;
                            (v.round() as i64 - 1).clamp(0, children.len() as i64 - 1) as usize
                        }
                        None => {
                            let w: Vec<f32> = (0..children.len())
                                .map(|k| weights.get(k).copied().unwrap_or(1.0))
                                .collect();
                            pick(&w).min(children.len() - 1)
                        }
                    };
                    eval_node(
                        net,
                        graph,
                        children[index],
                        weight,
                        additive,
                        depth + 1,
                        inputs,
                        pick,
                        out,
                    )
                }
                Node::Value { input, children } => {
                    if children.is_empty() {
                        return Err(WalkError::Broken(id));
                    }
                    let v = graph
                        .value(*input, inputs)
                        .ok_or(WalkError::Broken(*input))?;
                    let mut sorted = children.clone();
                    sorted.sort_by(|a, b| a.1.total_cmp(&b.1));
                    if sorted.len() == 1 || v <= sorted[0].1 {
                        return eval_node(
                            net,
                            graph,
                            sorted[0].0,
                            weight,
                            additive,
                            depth + 1,
                            inputs,
                            pick,
                            out,
                        );
                    }
                    let last = sorted.len() - 1;
                    if v >= sorted[last].1 {
                        return eval_node(
                            net,
                            graph,
                            sorted[last].0,
                            weight,
                            additive,
                            depth + 1,
                            inputs,
                            pick,
                            out,
                        );
                    }
                    for pair in sorted.windows(2) {
                        let (c0, v0) = pair[0];
                        let (c1, v1) = pair[1];
                        if v >= v0 && v <= v1 {
                            let span = (v1 - v0).max(1e-5);
                            let t = ((v - v0) / span).clamp(0.0, 1.0);
                            eval_node(
                                net,
                                graph,
                                c0,
                                weight * (1.0 - t),
                                additive,
                                depth + 1,
                                inputs,
                                pick,
                                out,
                            )?;
                            eval_node(
                                net,
                                graph,
                                c1,
                                weight * t,
                                additive,
                                depth + 1,
                                inputs,
                                pick,
                                out,
                            )?;
                            return Ok(());
                        }
                    }
                    eval_node(
                        net,
                        graph,
                        sorted[0].0,
                        weight,
                        additive,
                        depth + 1,
                        inputs,
                        pick,
                        out,
                    )
                }
                Node::Blend2 { a, b, weight: w_id } => {
                    let w = graph.value(*w_id, inputs).unwrap_or(0.0).clamp(0.0, 1.0);
                    eval_node(
                        net,
                        graph,
                        *a,
                        weight * (1.0 - w),
                        additive,
                        depth + 1,
                        inputs,
                        pick,
                        out,
                    )?;
                    eval_node(
                        net,
                        graph,
                        *b,
                        weight * w,
                        additive,
                        depth + 1,
                        inputs,
                        pick,
                        out,
                    )
                }
                Node::Additive { layer, base } => {
                    let base_ok = eval_node(
                        net,
                        graph,
                        *base,
                        weight,
                        additive,
                        depth + 1,
                        inputs,
                        pick,
                        out,
                    );
                    let layer_weight = inputs("HitFlinch")
                        .or_else(|| inputs("AdditiveWeight"))
                        .unwrap_or(1.0)
                        .clamp(0.0, 1.0);
                    let layer_ok = if layer_weight > 1e-4 {
                        eval_node(
                            net,
                            graph,
                            *layer,
                            weight * layer_weight,
                            true,
                            depth + 1,
                            inputs,
                            pick,
                            out,
                        )
                    } else {
                        Ok(())
                    };
                    if base_ok.is_ok() || layer_ok.is_ok() {
                        Ok(())
                    } else {
                        base_ok
                    }
                }
                Node::Control { .. } | Node::Operator { .. } => Err(WalkError::Broken(id)),
                Node::Other(kind) => Err(WalkError::Unread {
                    node: id,
                    kind: *kind,
                }),
            }
        }

        let mut clips = Vec::new();
        eval_node(self, graph, start, 1.0, false, 0, inputs, pick, &mut clips)?;
        let base_sum: f32 = clips.iter().filter(|c| !c.additive).map(|c| c.weight).sum();
        if base_sum > 1e-5 {
            for c in clips.iter_mut().filter(|c| !c.additive) {
                c.weight /= base_sum;
            }
        }
        clips.sort_by(|a, b| {
            a.additive
                .cmp(&b.additive)
                .then_with(|| b.weight.total_cmp(&a.weight))
        });

        let speed_scale = ["MoveSpeed", "Speed", "LocomotionSpeed", "PlaybackSpeed"]
            .iter()
            .find_map(|name| inputs(name))
            .map(|s| s.clamp(0.5, 2.0))
            .unwrap_or(1.0);

        Ok(BlendTreeEval { clips, speed_scale })
    }

    /// When a clip first fires event `id`, as a fraction of its length.
    pub fn event_start(&self, clip: &str, id: u32) -> Option<f32> {
        self.events_for(clip)?
            .iter()
            .filter(|event| event.id == id)
            .map(|event| event.start)
            .reduce(f32::min)
    }
}

/// A 32-bit number at `at`.
fn word(data: &[u8], at: usize) -> Result<u32, Error> {
    match data.get(at..at + 4) {
        Some(bytes) => Ok(u32::from_le_bytes(bytes.try_into().unwrap())),
        None => Err(Error::Short {
            at: data.len(),
            needed: at + 4 - data.len(),
        }),
    }
}

/// A 64-bit number at `at`.
fn long(data: &[u8], at: usize) -> Result<u64, Error> {
    match data.get(at..at + 8) {
        Some(bytes) => Ok(u64::from_le_bytes(bytes.try_into().unwrap())),
        None => Err(Error::Short {
            at: data.len(),
            needed: at + 8 - data.len(),
        }),
    }
}

/// A 32-bit float at `at`.
fn float(data: &[u8], at: usize) -> Result<f32, Error> {
    match data.get(at..at + 4) {
        Some(bytes) => Ok(f32::from_le_bytes(bytes.try_into().unwrap())),
        None => Err(Error::Short {
            at: data.len(),
            needed: at + 4 - data.len(),
        }),
    }
}

/// A C string starting at `at`.
fn text(data: &[u8], at: usize) -> Result<String, Error> {
    let rest = data.get(at..).ok_or(Error::Short { at, needed: 1 })?;
    let end = rest
        .iter()
        .position(|byte| *byte == 0)
        .ok_or_else(|| Error::Bad("a name runs off the network".into()))?;
    Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
}

/// An offset read at `at` and taken from `base`, bounds checked.
fn pointer(data: &[u8], at: usize, base: usize) -> Result<usize, Error> {
    let offset = usize::try_from(long(data, at)?)
        .map_err(|_| Error::Bad(format!("an offset at {at} does not fit")))?;
    let at = base
        .checked_add(offset)
        .filter(|at| *at < data.len())
        .ok_or_else(|| Error::Bad(format!("an offset at {at} points outside the network")))?;
    Ok(at)
}

/// Reads a network.
pub fn read(file: &[u8]) -> Result<Network, Error> {
    if file.get(..4) != Some(MAGIC.as_slice()) {
        return Err(Error::BadMagic);
    }
    let version = word(file, 4)?;
    if version != VERSION {
        return Err(Error::Version(version));
    }
    const ORIGIN: usize = 8;
    let mut chunks = Vec::new();
    let mut at = ORIGIN;
    while at + 16 <= file.len() {
        let kind = word(file, at)?;
        let id = word(file, at + 4)?;
        let size = usize::try_from(long(file, at + 8)?)
            .map_err(|_| Error::Bad(format!("the chunk at {at} is too big to be real")))?;
        let start = at + 16;
        let end = start
            .checked_add(size)
            .ok_or_else(|| Error::Bad(format!("the chunk at {at} is too big to be real")))?;
        if end > file.len() {
            return Err(Error::Short {
                at: file.len(),
                needed: end - file.len(),
            });
        }
        chunks.push((kind, id, &file[start..end]));
        at = ORIGIN + (end - ORIGIN).div_ceil(16) * 16;
    }
    if chunks.is_empty() {
        return Err(Error::Bad(
            "the network holds no chunks, so nothing in it can be named".into(),
        ));
    }
    // Each chunk is padded out to 16 bytes, so a tail of real bytes is a chunk
    // that was cut short rather than padding.
    if at < file.len() && file[at..].iter().any(|byte| *byte != 0) {
        return Err(Error::Short {
            at: file.len(),
            needed: 16 - (file.len() - at),
        });
    }

    let mut network = Network::default();
    for (kind, id, data) in &chunks {
        if *kind == RIGS
            && let Ok(rig) = rig(data)
        {
            network.rigs.insert(*id, rig);
        }
    }
    let mut maps = BTreeMap::new();
    for (kind, id, data) in &chunks {
        if *kind == MAPS {
            maps.insert(*id, map(data)?);
        }
    }
    let mut tracks = BTreeMap::new();
    for (kind, id, data) in &chunks {
        if *kind == EVENTS
            && let Ok(track) = event_track(data)
        {
            tracks.insert(*id, track);
        }
    }
    for (kind, _, data) in &chunks {
        if *kind == CLIPS {
            clips(data, &network.rigs, &maps, &tracks, &mut network.clips)?;
            if network.records.is_empty() {
                network.records = record_names(data).unwrap_or_default();
            }
        }
    }
    for (kind, _, data) in &chunks {
        if *kind == NETWORK_DEF {
            parse_network_def_strings(data, &mut network.states, &mut network.control_parameters);
            if network.graph.is_none() {
                network.graph = crate::mph_graph::Graph::read(data);
            }
        }
    }
    Ok(network)
}

/// Extracts printable Morpheme state/node paths (`A|B|...`) and control
/// parameters (`ControlParameters|<name>`) from a chunk kind 0 (`NetworkDef`)
/// payload without duplicating entries.
fn parse_network_def_strings(
    data: &[u8],
    states: &mut Vec<String>,
    control_parameters: &mut Vec<String>,
) {
    let mut seen_params: std::collections::HashSet<String> =
        control_parameters.iter().cloned().collect();
    let mut seen_states: std::collections::HashSet<String> = states.iter().cloned().collect();
    let mut cur = Vec::new();
    for &b in data.iter().chain(std::iter::once(&0u8)) {
        if (0x20..0x7f).contains(&b) {
            cur.push(b);
            continue;
        }
        if cur.len() >= 4
            && cur.contains(&b'|')
            && let Ok(s) = std::str::from_utf8(&cur)
        {
            if let Some(param) = s.strip_prefix("ControlParameters|") {
                if is_morpheme_ident(param) && seen_params.insert(param.to_string()) {
                    control_parameters.push(param.to_string());
                }
            } else if is_morpheme_path(s) && seen_states.insert(s.to_string()) {
                states.push(s.to_string());
            }
        }
        cur.clear();
    }
}

fn is_morpheme_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_morpheme_path(s: &str) -> bool {
    let mut parts = s.split('|');
    let first = parts.next().unwrap_or("");
    let second = parts.next().unwrap_or("");
    !first.is_empty() && !second.is_empty() && s.split('|').all(is_morpheme_ident)
}

/// One rig's bones.
fn rig(data: &[u8]) -> Result<Rig, Error> {
    let count = word(data, 64)? as usize;
    if count == 0 || count > 4096 {
        return Err(Error::Bad(format!("a rig of {count} bones")));
    }
    let table = pointer(data, 32, 0)?;
    if word(data, table)? as usize != count {
        return Err(Error::Bad(format!(
            "a rig's table names {} bones, its header {count}",
            word(data, table)?
        )));
    }
    let rotations = pointer(data, 40, 0)?;
    let translations = pointer(data, 48, 0)?;
    let offsets = pointer(data, table + 16, table)?;
    let strings = pointer(data, table + 24, table)?;
    let mut bones = Vec::with_capacity(count);
    for i in 0..count {
        let name = text(data, strings + word(data, offsets + 4 * i)? as usize)?;
        let at = translations + 16 * i;
        let translation = V3::new(float(data, at)?, float(data, at + 4)?, float(data, at + 8)?);
        let at = rotations + 16 * i;
        let rotation = Quat {
            x: float(data, at)?,
            y: float(data, at + 4)?,
            z: float(data, at + 8)?,
            w: float(data, at + 12)?,
        };
        let parent = i32::from_le_bytes(
            data.get(80 + 4 * i..84 + 4 * i)
                .ok_or_else(|| Error::Short {
                    at: data.len(),
                    needed: (84 + 4 * i).saturating_sub(data.len()),
                })?
                .try_into()
                .unwrap(),
        );
        if !(translation.x.is_finite()
            && translation.y.is_finite()
            && translation.z.is_finite()
            && rotation.x.is_finite()
            && rotation.y.is_finite()
            && rotation.z.is_finite()
            && rotation.w.is_finite())
        {
            return Err(Error::Bad(format!(
                "bone {i}'s bind transform is not a number"
            )));
        }
        bones.push(Bone {
            name,
            parent,
            translation,
            rotation,
        });
    }
    Ok(Rig { bones })
}

/// One event track's events.
fn event_track(data: &[u8]) -> Result<Vec<ClipEvent>, Error> {
    let count = word(data, 0)? as usize;
    if count > 4096 {
        return Err(Error::Bad(format!("an event track of {count} events")));
    }
    let mut events = Vec::with_capacity(count);
    for i in 0..count {
        let at = 0x20 + 12 * i;
        let start = float(data, at)?;
        let length = float(data, at + 4)?;
        if !(start.is_finite() && length.is_finite()) {
            return Err(Error::Bad(format!("event {i}'s time is not a number")));
        }
        events.push(ClipEvent {
            start,
            length,
            id: word(data, at + 8)?,
        });
    }
    Ok(events)
}

/// The events of the tracks a clip's record lists.
fn record_events(
    data: &[u8],
    record: usize,
    tracks: &BTreeMap<u32, Vec<ClipEvent>>,
) -> Result<Vec<ClipEvent>, Error> {
    let count = word(data, record + 16)? as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    if count > 64 {
        return Err(Error::Bad(format!("a clip of {count} event tracks")));
    }
    let list = pointer(data, record + 24, record)?;
    let mut events = Vec::new();
    for i in 0..count {
        let id = word(data, list + 12 * i)?;
        if let Some(track) = tracks.get(&id) {
            events.extend_from_slice(track);
        }
    }
    Ok(events)
}

/// A track map: (rig bone, track) pairs.
fn map(data: &[u8]) -> Result<Vec<(u16, u16)>, Error> {
    let count = word(data, 0)? as usize;
    if count == 0 || count > 4096 {
        return Err(Error::Bad(format!("a track map of {count} pairs")));
    }
    let start = pointer(data, 8, 0)?;
    if start + 4 * count > data.len() {
        return Err(Error::Short {
            at: data.len(),
            needed: start + 4 * count - data.len(),
        });
    }
    let mut pairs = Vec::with_capacity(count);
    for i in 0..count {
        let at = start + 4 * i;
        let rig = u16::from_le_bytes([data[at], data[at + 1]]);
        let track = u16::from_le_bytes([data[at + 2], data[at + 3]]);
        pairs.push((rig, track));
    }
    Ok(pairs)
}

/// A folder's clip records, each resolved to the names of the bones its
/// tracks drive.
fn clips(
    data: &[u8],
    rigs: &BTreeMap<u32, Rig>,
    maps: &BTreeMap<u32, Vec<(u16, u16)>>,
    tracks: &BTreeMap<u32, Vec<ClipEvent>>,
    out: &mut Vec<Clip>,
) -> Result<(), Error> {
    let names = names(data)?;
    let rig_count = word(data, 0)? as usize;
    if rig_count == 0 || rig_count > 1024 {
        return Err(Error::Bad(format!("a clip list of {rig_count} rigs")));
    }
    let table = pointer(data, 8, 0)?;
    for i in 0..rig_count {
        // The group offsets are taken from the chunk's own start, not from
        // the table that holds them.
        let group = pointer(data, table + 8 * i, 0)?;
        let rig_id = word(data, group)?;
        let count = word(data, group + 16)? as usize;
        if count > 100_000 {
            return Err(Error::Bad(format!("{count} clips on one rig")));
        }
        let records = pointer(data, group + 24, group)?;
        let stride = 88;
        if records + count * stride > data.len() {
            return Err(Error::Short {
                at: data.len(),
                needed: records + count * stride - data.len(),
            });
        }
        for j in 0..count {
            let record = records + j * stride;
            let Some(name) = names.get(&word(data, record + 80)?) else {
                continue;
            };
            let Some(map) = maps.get(&word(data, record + 84)?) else {
                continue;
            };
            let Some(rig) = rigs.get(&rig_id) else {
                continue;
            };
            // A map that leaves a track out is a lower detail's, not a clip.
            let mut bones: Vec<Option<String>> = vec![None; map.len()];
            let mut filled = 0;
            for &(bone, track) in map {
                let track = track as usize;
                if let Some(slot) = bones.get_mut(track)
                    && slot.is_none()
                    && let Some(bone) = rig.bones.get(bone as usize)
                {
                    *slot = Some(bone.name.clone());
                    filled += 1;
                }
            }
            // A map with a hole in it belongs to a lower detail's skeleton,
            // not to a clip. One that covers fewer bones than the rig holds is
            // still a clip: it drives those bones and leaves the rest alone.
            if filled != map.len() {
                continue;
            }
            out.push(Clip {
                name: name.clone(),
                rig: rig_id,
                map: word(data, record + 84)?,
                bones: bones.into_iter().flatten().collect(),
                // A clip whose event list cannot be read still plays; it
                // only has no events.
                events: record_events(data, record, tracks).unwrap_or_default(),
            });
        }
    }
    Ok(())
}

/// The name of every clip record in the first rig's group, by record
/// index. Every rig's group lists the same clips in the same order.
fn record_names(data: &[u8]) -> Result<Vec<String>, Error> {
    let names = names(data)?;
    let table = pointer(data, 8, 0)?;
    let group = pointer(data, table, 0)?;
    let count = word(data, group + 16)? as usize;
    if count > 100_000 {
        return Err(Error::Bad(format!("{count} clips on one rig")));
    }
    let records = pointer(data, group + 24, group)?;
    (0..count)
        .map(|j| {
            let id = word(data, records + j * 88 + 80)?;
            Ok(names.get(&id).cloned().unwrap_or_default())
        })
        .collect()
}

/// The clip names of a folder's chunk, by id.
fn names(data: &[u8]) -> Result<BTreeMap<u32, String>, Error> {
    let table = pointer(data, 16, 0)?;
    let count = word(data, table)? as usize;
    if count == 0 || count > 100_000 {
        return Err(Error::Bad(format!("{count} clip names")));
    }
    let ids = pointer(data, table + 8, table)?;
    let offsets = pointer(data, table + 16, table)?;
    let strings = pointer(data, table + 24, table)?;
    let mut names = BTreeMap::new();
    for i in 0..count {
        let name = text(data, strings + word(data, offsets + 4 * i)? as usize)?;
        names.insert(word(data, ids + 4 * i)?, name);
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_u32(out: &mut [u8], at: usize, value: u32) {
        out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u64(out: &mut [u8], at: usize, value: u64) {
        out[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn put_text(out: &mut Vec<u8>, value: &str) {
        out.extend(value.as_bytes());
        out.push(0);
    }

    /// A chunk with its header, padded so the next one starts on the
    /// network's 16-byte boundary.
    fn chunk(file: &mut Vec<u8>, kind: u32, id: u32, data: &[u8]) {
        file.extend(kind.to_le_bytes());
        file.extend(id.to_le_bytes());
        file.extend((data.len() as u64).to_le_bytes());
        file.extend(data);
        while !(file.len() - 8).is_multiple_of(16) {
            file.push(0);
        }
    }

    /// One rig of `names`, each bone a step further along x than the last.
    fn rig_chunk(names: &[&str]) -> Vec<u8> {
        let n = names.len();
        let mut data = vec![0u8; 0x40 + 16 + 4 * n];
        let table = 0x40 + 16 + 4 * n;
        let offsets = table + 40;
        let strings = offsets + 4 * n;
        let rotations = strings + names.iter().map(|n| n.len() + 1).sum::<usize>();
        let translations = rotations + 16 * n;
        data.resize(translations + 16 * n, 0);
        put_u32(&mut data, 64, n as u32);
        for i in 0..n {
            put_u32(&mut data, 80 + 4 * i, if i == 0 { -1i32 as u32 } else { 0 });
        }
        put_u64(&mut data, 32, table as u64);
        put_u64(&mut data, 40, rotations as u64);
        put_u64(&mut data, 48, translations as u64);
        put_u32(&mut data, table, n as u32);
        put_u64(&mut data, table + 16, 40);
        put_u64(&mut data, table + 24, (40 + 4 * n) as u64);
        let mut name_at = 0;
        for (i, name) in names.iter().enumerate() {
            put_u32(&mut data, offsets + 4 * i, name_at as u32);
            name_at += name.len() + 1;
            let at = translations + 16 * i;
            for (j, value) in [0.1 * i as f32, 0.2, 0.3].iter().enumerate() {
                data[at + 4 * j..at + 4 * j + 4].copy_from_slice(&value.to_le_bytes());
            }
            let at = rotations + 16 * i;
            for (j, value) in [0.0f32, 0.0, 0.0, 1.0].iter().enumerate() {
                data[at + 4 * j..at + 4 * j + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        let mut at = strings;
        for name in names {
            data[at..at + name.len()].copy_from_slice(name.as_bytes());
            at += name.len() + 1;
        }
        data
    }

    /// A map chunk pairing rig bone `i` with track `i`.
    fn map_chunk(n: usize) -> Vec<u8> {
        let pairs: Vec<(u16, u16)> = (0..n).map(|i| (i as u16, i as u16)).collect();
        map_pairs(&pairs)
    }

    /// A map chunk from explicit bone and track pairs.
    fn map_pairs(pairs: &[(u16, u16)]) -> Vec<u8> {
        let mut data = vec![0u8; 0x20 + 4 * pairs.len()];
        put_u32(&mut data, 0, pairs.len() as u32);
        put_u64(&mut data, 8, 0x20);
        for (i, (bone, track)) in pairs.iter().enumerate() {
            data[0x20 + 4 * i..0x22 + 4 * i].copy_from_slice(&bone.to_le_bytes());
            data[0x22 + 4 * i..0x24 + 4 * i].copy_from_slice(&track.to_le_bytes());
        }
        data
    }

    /// A clips chunk with one clip on `rig`, on `map`, called `name`.
    fn clips_chunk(name: &str, rig: u32, map: u32) -> Vec<u8> {
        // The rig table, its one group, and that group's one record; the
        // names table sits after all of them, at 0xd0.
        let table = 0xd0usize;
        let mut data = vec![0u8; table + 0x28];
        put_u32(&mut data, 0, 1);
        put_u64(&mut data, 8, 0x40);
        put_u64(&mut data, 16, table as u64);
        // One rig, whose group starts at 0x50.
        put_u64(&mut data, 0x40, 0x50);
        put_u32(&mut data, 0x50, rig);
        put_u32(&mut data, 0x50 + 16, 1);
        put_u64(&mut data, 0x50 + 24, 0x20);
        // The record, 88 bytes from the group's start, at 0x70.
        put_u32(&mut data, 0x70 + 80, 7);
        put_u32(&mut data, 0x70 + 84, map);
        // The names table: one name, id 7.
        put_u32(&mut data, table, 1);
        put_u64(&mut data, table + 8, 0x20);
        put_u64(&mut data, table + 16, 0x24);
        put_u64(&mut data, table + 24, 0x28);
        put_u32(&mut data, table + 0x20, 7);
        put_u32(&mut data, table + 0x24, 0);
        data.resize(table + 0x28, 0);
        put_text(&mut data, name);
        data
    }

    fn network() -> Vec<u8> {
        let mut file = Vec::new();
        file.extend(MAGIC);
        file.extend(VERSION.to_le_bytes());
        chunk(
            &mut file,
            RIGS,
            1,
            &rig_chunk(&["Bip01", "Root", "RightHip"]),
        );
        chunk(&mut file, MAPS, 2, &map_chunk(3));
        // Real networks hold the clip's name without its extension.
        chunk(&mut file, CLIPS, 3, &clips_chunk("mv_walk_forward", 1, 2));
        file
    }

    #[test]
    fn names_a_clips_tracks_from_its_rig_and_map() {
        let network = read(&network()).unwrap();
        assert_eq!(network.rigs.len(), 1);
        let bones = network.bones_for("mv_walk_forward").unwrap();
        assert_eq!(bones, ["Bip01", "Root", "RightHip"]);
        assert!(network.bones_for("mv_walk_forward.jba").is_some());
        assert!(network.bones_for("something_else").is_none());
        let rig = &network.rigs[&1];
        assert_eq!(rig.bones[0].parent, -1);
        assert!(crate::math::close_v3(
            rig.bones[2].translation,
            V3::new(0.2, 0.2, 0.3),
            1e-6
        ));
        assert!(rig.bones[2].rotation.same_turn(Quat::IDENTITY, 1e-6));
    }

    /// An event track chunk of (start, length, id) events.
    fn event_chunk(events: &[(f32, f32, u32)]) -> Vec<u8> {
        let mut data = vec![0u8; 0x20 + 12 * events.len()];
        put_u32(&mut data, 0, events.len() as u32);
        for (i, (start, length, id)) in events.iter().enumerate() {
            let at = 0x20 + 12 * i;
            data[at..at + 4].copy_from_slice(&start.to_le_bytes());
            data[at + 4..at + 8].copy_from_slice(&length.to_le_bytes());
            put_u32(&mut data, at + 8, *id);
        }
        data
    }

    #[test]
    fn a_clip_names_the_event_tracks_it_plays() {
        let mut clips = clips_chunk("cb_saber_attack_right_1", 1, 2);
        // The record at 0x70 plays two tracks: chunk 9, and an id of 0 for
        // none. Its list is appended after the names, counted from the
        // record's own start at 0x70, as real networks write it.
        while !clips.len().is_multiple_of(4) {
            clips.push(0);
        }
        let list = clips.len();
        clips.resize(list + 24, 0);
        put_u32(&mut clips, list, 9);
        put_u32(&mut clips, list + 8, 18);
        put_u32(&mut clips, list + 12, 0);
        put_u32(&mut clips, list + 20, 18);
        put_u32(&mut clips, 0x70 + 16, 2);
        put_u64(&mut clips, 0x70 + 24, (list - 0x70) as u64);
        let mut file = Vec::new();
        file.extend(MAGIC);
        file.extend(VERSION.to_le_bytes());
        chunk(
            &mut file,
            RIGS,
            1,
            &rig_chunk(&["Bip01", "Root", "RightHip"]),
        );
        chunk(&mut file, MAPS, 2, &map_chunk(3));
        chunk(&mut file, CLIPS, 3, &clips);
        // The swing's events, as a real right-hand swing has them.
        chunk(
            &mut file,
            EVENTS,
            9,
            &event_chunk(&[(0.162, 0.038, 18), (0.268, 0.107, 12), (0.5, 0.5, 2)]),
        );
        let read_back = read(&file).unwrap();
        let events = read_back.events_for("cb_saber_attack_right_1.jba").unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[1].id, 12);
        assert_eq!(
            read_back.event_start("cb_saber_attack_right_1", 12),
            Some(0.268)
        );
        assert_eq!(read_back.event_start("cb_saber_attack_right_1", 99), None);
        // A clip with no tracks has no events, and still reads.
        assert_eq!(
            read(&network()).unwrap().events_for("mv_walk_forward"),
            Some(&[][..])
        );
    }

    #[test]
    fn a_map_that_leaves_a_track_out_is_not_a_clip() {
        let mut file = Vec::new();
        file.extend(MAGIC);
        file.extend(VERSION.to_le_bytes());
        chunk(
            &mut file,
            RIGS,
            1,
            &rig_chunk(&["Bip01", "Root", "RightHip"]),
        );
        // Tracks 0 and 2 are placed and track 1 is missed, so the map cannot
        // be the whole of a clip: it is a lower detail's.
        chunk(&mut file, MAPS, 2, &map_pairs(&[(0, 0), (1, 2)]));
        chunk(
            &mut file,
            CLIPS,
            3,
            &clips_chunk("cc_stand_idle_1.jba", 1, 2),
        );
        let network = read(&file).unwrap();
        assert!(network.clips.is_empty());
        assert!(network.bones_for("cc_stand_idle_1").is_none());
    }

    #[test]
    fn other_files_and_cut_files_are_refused() {
        assert_eq!(read(b"JAWB\x02\0\0\0"), Err(Error::BadMagic));
        let mut newer = network();
        newer[4..8].copy_from_slice(&3u32.to_le_bytes());
        assert_eq!(read(&newer), Err(Error::Version(3)));
        let file = network();
        for cut in [12, 40, file.len() / 2, file.len() - 20] {
            assert!(read(&file[..cut]).is_err(), "{cut} bytes should not read");
        }
    }

    /// Builds a minimal chunk-0 `NetworkDef` payload for testing runtime
    /// blend-tree evaluation (`Blend2`, `Value`, `Additive`, `Control`, `Clip`).
    fn synthetic_blend_graph_chunk() -> Vec<u8> {
        // Nodes:
        // 0: Control("MoveSpeed", default = 0.0)
        // 1: Clip(record = 0)  -> "mv_cb_walk_forward"
        // 2: Clip(record = 1)  -> "mv_cb_run_forward"
        // 3: Clip(record = 2)  -> "ad_dg_saber_2h_north"
        // 4: Value(input = 0, [(1, 0.0), (2, 1.0)])
        // 5: Additive(layer = 3, base = 4)
        let mut buf = vec![0u8; 0x100];
        let mut node_offsets = Vec::new();
        let push_words = |b: &mut Vec<u8>, words: &[u32]| -> usize {
            while !b.len().is_multiple_of(8) {
                b.push(0);
            }
            let at = b.len();
            for &w in words {
                b.extend_from_slice(&w.to_le_bytes());
            }
            at
        };
        // Node 0: Control (0x14), id 0, default 0.0
        node_offsets.push(push_words(&mut buf, &[0x14, 0, 0.0f32.to_bits()]));
        // Node 1: Clip (0x68), id 1, record 0
        node_offsets.push(push_words(&mut buf, &[0x68, 1, 0]));
        // Node 2: Clip (0x68), id 2, record 1
        node_offsets.push(push_words(&mut buf, &[0x68, 2, 1]));
        // Node 3: Clip (0x68), id 3, record 2
        node_offsets.push(push_words(&mut buf, &[0x68, 3, 2]));
        // Node 4: Value (0x6c), id 4, w3=input(0), w4=0, w5=count(2), w6..9=(1,0.0),(2,1.0)
        node_offsets.push(push_words(
            &mut buf,
            &[
                0x6c,
                4,
                0,
                0,
                0,
                2,
                1,
                0.0f32.to_bits(),
                2,
                1.0f32.to_bits(),
            ],
        ));
        // Node 5: Additive (0x6b), id 5, layer=3, base=4
        node_offsets.push(push_words(&mut buf, &[0x6b, 5, 3, 4]));

        while !buf.len().is_multiple_of(8) {
            buf.push(0);
        }
        let table_off = buf.len();
        for &off in &node_offsets {
            buf.extend_from_slice(&(off as u64).to_le_bytes());
        }

        // Name table: (0, "ControlParameters|MoveSpeed"), (5, "Combat|Locomotion")
        let names_off = buf.len();
        let entries: [(u32, &str); 2] =
            [(0, "ControlParameters|MoveSpeed"), (5, "Combat|Locomotion")];
        buf.resize(names_off + 32, 0);
        put_u32(&mut buf, names_off, entries.len() as u32);
        let ids_rel = 32usize;
        let offs_rel = ids_rel + 4 * entries.len();
        let strs_rel = offs_rel + 4 * entries.len();
        put_u64(&mut buf, names_off + 8, ids_rel as u64);
        put_u64(&mut buf, names_off + 16, offs_rel as u64);
        put_u64(&mut buf, names_off + 24, strs_rel as u64);
        for (id, _) in &entries {
            buf.extend_from_slice(&id.to_le_bytes());
        }
        let mut str_cursor = 0u32;
        for (_, name) in &entries {
            buf.extend_from_slice(&str_cursor.to_le_bytes());
            str_cursor += name.len() as u32 + 1;
        }
        for (_, name) in &entries {
            put_text(&mut buf, name);
        }

        put_u64(&mut buf, 0x08, node_offsets.len() as u64);
        put_u64(&mut buf, 0x10, table_off as u64);
        put_u64(&mut buf, 0x58, names_off as u64);
        buf
    }

    #[test]
    fn evaluate_blend_tree_interpolates_value_nodes_and_additive_flinch() {
        let graph = crate::mph_graph::Graph::read(&synthetic_blend_graph_chunk())
            .expect("synthetic graph reads");
        let net = Network {
            graph: Some(graph),
            records: vec![
                "mv_cb_walk_forward".into(),
                "mv_cb_run_forward".into(),
                "ad_dg_saber_2h_north".into(),
            ],
            ..Default::default()
        };

        let eval = net
            .evaluate_blend_tree(
                "Combat|Locomotion",
                &|cp| match cp {
                    "MoveSpeed" => Some(0.75),
                    "HitFlinch" => Some(0.6),
                    _ => None,
                },
                &mut |_| 0,
            )
            .expect("blend tree evaluates");

        assert!((eval.speed_scale - 0.75).abs() < 1e-4);
        let run = eval
            .clips
            .iter()
            .find(|c| c.clip == "mv_cb_run_forward" && !c.additive)
            .expect("run clip present");
        let walk = eval
            .clips
            .iter()
            .find(|c| c.clip == "mv_cb_walk_forward" && !c.additive)
            .expect("walk clip present");
        let flinch = eval
            .clips
            .iter()
            .find(|c| c.clip == "ad_dg_saber_2h_north" && c.additive)
            .expect("additive flinch present");
        assert!((run.weight - 0.75).abs() < 1e-4);
        assert!((walk.weight - 0.25).abs() < 1e-4);
        assert!((flinch.weight - 0.6).abs() < 1e-4);

        // Zero HitFlinch suppresses the additive hit-flinch layer cleanly.
        let calm = net
            .evaluate_blend_tree(
                "Combat|Locomotion",
                &|cp| match cp {
                    "MoveSpeed" => Some(0.2),
                    "HitFlinch" => Some(0.0),
                    _ => None,
                },
                &mut |_| 0,
            )
            .expect("calm blend tree evaluates");
        assert_eq!(calm.additives().count(), 0);
        assert_eq!(calm.primary().unwrap().clip, "mv_cb_walk_forward");
    }
}
