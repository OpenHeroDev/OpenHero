//! The node graph of an animation network (`.mph`, chunk kind 0).
//!
//! An action that names a network state, such as `Attack|Normal|Action|Parry`,
//! does not name a clip. The network's graph picks the clip from the
//! character's inputs: which side the attacker stands on, the attack's
//! height and stroke, the weapon, and so on. This module reads that graph
//! and walks it for one set of input values. It was decoded from the
//! install's own networks and checked against them; see
//! `docs/MORPHEME-NETWORK-GRAPH.md`.
//!
//! The chunk starts with a header of 64-bit numbers. The second is the node
//! count, the third is the offset of a table of node offsets, and the
//! twelfth is the offset of the node-name table. Each node starts with its
//! type and its id, as 32-bit words. The node types this reader walks are:
//!
//! - **Control parameter** (`0x14`). An input the game sets. Word 2 holds its
//!   default value as a float. An input named `input_X` holds the 1-based
//!   index of the value the action table lists for input `X`.
//! - **State machine** (`0x0a`). Word 2 is the default child's index, word 3
//!   the child count, and the children's ids start at word 10, eight words
//!   apart.
//! - **Switch** (`0xc7`, and `0xc6`, which has no padding word). It picks
//!   one child. Word 11 names the control parameter that drives it, or holds
//!   `0xffffffff` when the switch picks at random by the weights from word 3
//!   on. Word 12 is the child count. The children start at word 14 (word 13
//!   for `0xc6`), two words apart.
//! - **Value blend** (`0x66`). Word 6 names the node that drives it, word 8
//!   is the child count, and pairs of (child, value) start at word 9. Type
//!   `0x6c` holds the same fields at words 3, 5 and 6.
//! - **Clip** (`0x68`). Word 2 is the index of the clip record in the
//!   network's clip chunk.
//! - **Two-way blend** (`0x65`). Words 2 and 3 are the two sources and word
//!   4 the node that gives the blend weight.
//! - **Additive blend** (`0x6b`). Word 2 is the layer and word 3 the base
//!   it is laid over. The layer is either a node type this reader does not
//!   read (`0x6d`, over saber throws and some Force powers) or a standing
//!   shot laid over the same shot made on the move (`cb_pistol_fire_1` over
//!   `mv_cb_pistol_fire_1`).
//! - **Operator** (`0x70`). Word 2 is the input node, word 3 the operation,
//!   and words 4 and 5 its two constants. Operation 0 multiplies, operation
//!   2 divides, operation 3 subtracts, and operation 10 clamps between the
//!   two constants.

use std::collections::HashMap;

/// One node of the graph, with only the words the walker reads.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// An input the game sets, with its default value.
    Control { name: String, default: f32 },
    /// A state machine and its default child's index.
    StateMachine { default: usize, children: Vec<u32> },
    /// A switch driven by `input`, or at random by `weights` when `input`
    /// is `None`.
    Switch {
        input: Option<u32>,
        children: Vec<u32>,
        weights: Vec<f32>,
    },
    /// A blend over children placed at values of `input`.
    Value {
        input: u32,
        children: Vec<(u32, f32)>,
    },
    /// A clip, by its record index in the clip chunk.
    Clip { record: u32 },
    /// A two-way blend weighted by `weight`.
    Blend2 { a: u32, b: u32, weight: u32 },
    /// An additive layer laid over `base`.
    Additive { layer: u32, base: u32 },
    /// An arithmetic step on `input`.
    Operator { input: u32, op: u32, a: f32, b: f32 },
    /// A node type the walker does not read.
    Other(u32),
}

/// A network's node graph.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    /// Every node name, lower-cased, to its node id. One node can carry
    /// several names, such as a state's full path.
    names: HashMap<String, u32>,
}

/// Why a walk stopped without a clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalkError {
    /// The graph has no node with this name.
    NoState(String),
    /// The walk reached a node type it does not read.
    Unread { node: u32, kind: u32 },
    /// A node pointed at a node that is not in the graph, or the walk went
    /// round in a loop.
    Broken(u32),
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
}

fn long(data: &[u8], at: usize) -> Option<usize> {
    data.get(at..at + 8)
        .and_then(|b| usize::try_from(u64::from_le_bytes(b.try_into().unwrap())).ok())
}

fn text(data: &[u8], at: usize) -> Option<String> {
    let rest = data.get(at..)?;
    let end = rest.iter().position(|b| *b == 0)?;
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

/// The most nodes or children a real network holds is a few hundred; these
/// caps only stop a broken file from asking for absurd allocations.
const MAX_NODES: usize = 100_000;
const MAX_CHILDREN: usize = 4_096;

impl Graph {
    /// Reads the graph from a chunk kind 0 payload. A chunk that does not
    /// hold a graph in the known layout gives `None`.
    pub fn read(data: &[u8]) -> Option<Graph> {
        let count = long(data, 0x08)?;
        if count == 0 || count > MAX_NODES {
            return None;
        }
        let table = long(data, 0x10)?;
        let offsets: Vec<usize> = (0..count)
            .map(|i| long(data, table + 8 * i))
            .collect::<Option<_>>()?;
        let names = read_names(data, long(data, 0x58)?)?;
        let mut first_name: HashMap<u32, String> = HashMap::new();
        let mut by_name = HashMap::new();
        for (id, name) in &names {
            first_name.entry(*id).or_insert_with(|| name.clone());
            by_name.entry(name.to_ascii_lowercase()).or_insert(*id);
        }
        let mut nodes = Vec::with_capacity(count);
        for (i, &at) in offsets.iter().enumerate() {
            let w = |k: usize| word(data, at + 4 * k);
            let f = |k: usize| w(k).map(f32::from_bits);
            let kind = w(0)?;
            let list = |first: usize, n: usize, stride: usize| -> Option<Vec<u32>> {
                (n <= MAX_CHILDREN)
                    .then(|| (0..n).map(|k| w(first + stride * k)).collect())
                    .flatten()
            };
            let node = match kind {
                0x14 => {
                    let name = first_name.get(&(i as u32)).cloned().unwrap_or_default();
                    let name = name
                        .strip_prefix("ControlParameters|")
                        .unwrap_or(&name)
                        .to_string();
                    Node::Control {
                        name,
                        default: f(2)?,
                    }
                }
                0x0a => {
                    let n = w(3)? as usize;
                    Node::StateMachine {
                        default: w(2)? as usize,
                        children: list(10, n, 8)?,
                    }
                }
                0xc6 | 0xc7 => {
                    let n = w(12)? as usize;
                    let input = w(11)?;
                    let first = if kind == 0xc7 { 14 } else { 13 };
                    Node::Switch {
                        input: (input != u32::MAX).then_some(input),
                        children: list(first, n, 2)?,
                        weights: list(3, n.min(8), 1)?
                            .into_iter()
                            .map(f32::from_bits)
                            .collect(),
                    }
                }
                0x66 | 0x6c => {
                    // The two value nodes hold the same fields at different
                    // words.
                    let (input, count, first) = if kind == 0x66 { (6, 8, 9) } else { (3, 5, 6) };
                    let n = w(count)? as usize;
                    if n > MAX_CHILDREN {
                        return None;
                    }
                    let children = (0..n)
                        .map(|k| Some((w(first + 2 * k)?, f(first + 1 + 2 * k)?)))
                        .collect::<Option<_>>()?;
                    Node::Value {
                        input: w(input)?,
                        children,
                    }
                }
                0x68 => Node::Clip { record: w(2)? },
                0x65 => Node::Blend2 {
                    a: w(2)?,
                    b: w(3)?,
                    weight: w(4)?,
                },
                0x6b => Node::Additive {
                    layer: w(2)?,
                    base: w(3)?,
                },
                0x70 => Node::Operator {
                    input: w(2)?,
                    op: w(3)?,
                    a: f(4)?,
                    b: f(5)?,
                },
                other => Node::Other(other),
            };
            nodes.push(node);
        }
        Some(Graph {
            nodes,
            names: by_name,
        })
    }

    /// The id of the node called `name`, matched without regard to case.
    pub fn node(&self, name: &str) -> Option<u32> {
        self.names.get(&name.trim().to_ascii_lowercase()).copied()
    }

    /// The id of the control parameter called `name` (`input_EnemyQuadrant`,
    /// `ImpactDirection`).
    pub fn control(&self, name: &str) -> Option<u32> {
        self.nodes
            .iter()
            .position(
                |n| matches!(n, Node::Control { name: own, .. } if own.eq_ignore_ascii_case(name)),
            )
            .map(|i| i as u32)
    }

    /// The value a node gives: a control parameter's input or default, or
    /// an operator's result.
    pub fn value(&self, id: u32, inputs: &dyn Fn(&str) -> Option<f32>) -> Option<f32> {
        self.value_at(id, inputs, 0)
    }

    fn value_at(&self, id: u32, inputs: &dyn Fn(&str) -> Option<f32>, depth: u32) -> Option<f32> {
        if depth > 32 {
            return None;
        }
        match self.nodes.get(id as usize)? {
            Node::Control { name, default } => Some(inputs(name).unwrap_or(*default)),
            Node::Operator { input, op, a, b } => {
                let v = self.value_at(*input, inputs, depth + 1)?;
                Some(match op {
                    0 => v * a,
                    2 if *a != 0.0 => v / a,
                    3 => v - a,
                    10 => v.clamp(a.min(*b), a.max(*b)),
                    _ => v,
                })
            }
            _ => None,
        }
    }

    /// Walks the graph from node `start` to one clip, and returns the clip's
    /// record index. `inputs` gives the value of a control parameter by name
    /// (any it does not give keeps its default), and `pick` chooses a child
    /// of a random switch from its weights.
    ///
    /// - A state machine goes to its default child.
    /// - A switch driven by an input whose value is `v` goes to child
    ///   `round(v) - 1`, held to the children it has.
    /// - A value blend goes to the child whose value is nearest the input.
    /// - A two-way blend goes to its first source while the weight is under
    ///   one half, and to its second otherwise.
    /// - An additive blend goes to its layer when the layer leads to a clip,
    ///   and to its base otherwise. A gun's fire states lay the standing shot
    ///   (`cb_pistol_fire_1`) over the shot made on the move
    ///   (`mv_cb_pistol_fire_1`), and the standing shot is the one that
    ///   points at the target. A layer that leads to no clip is worked out
    ///   by the game itself (the aim over a saber throw), so the walk
    ///   takes the base (inferred).
    pub fn walk(
        &self,
        start: u32,
        inputs: &dyn Fn(&str) -> Option<f32>,
        pick: &mut dyn FnMut(&[f32]) -> usize,
    ) -> Result<u32, WalkError> {
        let mut id = start;
        for _ in 0..256 {
            let node = self.nodes.get(id as usize).ok_or(WalkError::Broken(id))?;
            id = match node {
                Node::Clip { record } => return Ok(*record),
                Node::StateMachine { default, children } => *children
                    .get(*default)
                    .or(children.first())
                    .ok_or(WalkError::Broken(id))?,
                Node::Switch {
                    input,
                    children,
                    weights,
                } => {
                    if children.is_empty() {
                        return Err(WalkError::Broken(id));
                    }
                    let index = match input {
                        Some(input) => {
                            let v = self
                                .value(*input, inputs)
                                .ok_or(WalkError::Broken(*input))?;
                            (v.round() as i64 - 1).clamp(0, children.len() as i64 - 1) as usize
                        }
                        None => {
                            let w: Vec<f32> = (0..children.len())
                                .map(|k| weights.get(k).copied().unwrap_or(1.0))
                                .collect();
                            pick(&w).min(children.len() - 1)
                        }
                    };
                    children[index]
                }
                Node::Value { input, children } => {
                    let v = self
                        .value(*input, inputs)
                        .ok_or(WalkError::Broken(*input))?;
                    children
                        .iter()
                        .min_by(|a, b| (a.1 - v).abs().total_cmp(&(b.1 - v).abs()))
                        .map(|c| c.0)
                        .ok_or(WalkError::Broken(id))?
                }
                Node::Blend2 { a, b, weight } => {
                    let w = self.value(*weight, inputs).unwrap_or(0.0);
                    if w < 0.5 { *a } else { *b }
                }
                Node::Additive { layer, base } => {
                    let moving = inputs("MoveSpeed").unwrap_or(0.0) > 0.0
                        || inputs("IsMoving").unwrap_or(0.0) > 0.0;
                    if moving && self.layer_has_clip(*base) {
                        *base
                    } else if self.layer_has_clip(*layer) {
                        *layer
                    } else {
                        *base
                    }
                }
                Node::Control { .. } | Node::Operator { .. } => {
                    return Err(WalkError::Broken(id));
                }
                Node::Other(kind) => {
                    return Err(WalkError::Unread {
                        node: id,
                        kind: *kind,
                    });
                }
            };
        }
        Err(WalkError::Broken(id))
    }

    /// Whether the layer of an additive blend leads to any clip.
    fn layer_has_clip(&self, layer: u32) -> bool {
        !self.reachable_clips(layer).is_empty()
    }

    /// Every clip record a walk from `start` could reach, for any input
    /// values, in the order the graph lists them.
    pub fn reachable_clips(&self, start: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut stack = vec![start];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) || seen.len() > MAX_NODES {
                continue;
            }
            let Some(node) = self.nodes.get(id as usize) else {
                continue;
            };
            let next: Vec<u32> = match node {
                Node::Clip { record } => {
                    if !out.contains(record) {
                        out.push(*record);
                    }
                    Vec::new()
                }
                Node::StateMachine { children, .. } | Node::Switch { children, .. } => {
                    children.clone()
                }
                Node::Value { children, .. } => children.iter().map(|c| c.0).collect(),
                Node::Blend2 { a, b, .. } => vec![*a, *b],
                Node::Additive { layer, base } => vec![*layer, *base],
                _ => Vec::new(),
            };
            stack.extend(next.into_iter().rev());
        }
        out
    }
}

/// The node-name table: a count, a size, and offsets to the ids, the name
/// offsets and the name bytes, each taken from the table's own start.
fn read_names(data: &[u8], table: usize) -> Option<Vec<(u32, String)>> {
    let count = word(data, table)? as usize;
    if count > MAX_NODES * 4 {
        return None;
    }
    let ids = table.checked_add(long(data, table + 8)?)?;
    let offsets = table.checked_add(long(data, table + 16)?)?;
    let strings = table.checked_add(long(data, table + 24)?)?;
    (0..count)
        .map(|i| {
            let id = word(data, ids + 4 * i)?;
            let at = strings.checked_add(word(data, offsets + 4 * i)? as usize)?;
            Some((id, text(data, at)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn additive_walk_prefers_base_when_moving() {
        let g = Graph {
            nodes: vec![
                Node::Additive { layer: 1, base: 2 },
                Node::Clip { record: 10 },
                Node::Clip { record: 20 },
            ],
            names: std::collections::HashMap::new(),
        };
        let mut pick = |_: &[f32]| 0;
        let standing = g.walk(0, &|_| None, &mut pick).unwrap();
        assert_eq!(standing, 10);
        let moving = g
            .walk(0, &|k| (k == "MoveSpeed").then_some(1.0), &mut pick)
            .unwrap();
        assert_eq!(moving, 20);
    }
}
