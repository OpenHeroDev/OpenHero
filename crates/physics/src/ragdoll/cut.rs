//! Cutting a skinned mesh in two at a joint, and closing the wounds. A
//! triangle goes with the side its skin leans to; each side is skinned
//! again so nothing stretches across the cut (the stump's weights on the
//! limb's bones move to the joint the cut is at, the limb's weights on the
//! body's bones to the limb's root). A wound is any open loop of edges at
//! the joint: one the cut left, or one the model always had there (a
//! sleeve's end, an armhole, where it meets another mesh). Each is closed
//! by a fan from its middle: its rim skinned as the mesh is there, its
//! middle wholly to that side's bone.

use std::collections::BTreeMap;

/// A skinned mesh: its vertices (mesh space), their skin (four bone slots
/// and weights each), and its triangles.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkinnedMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

/// Where a mesh is cut: which of its bone slots are the limb's, the slot
/// of the joint the limb hangs on (the stump's weights on the limb move
/// there), and the slot of the limb's root (the limb's weights on the body
/// move there).
pub struct Cut<'a> {
    pub limb: &'a dyn Fn(u16) -> bool,
    pub stump: u16,
    pub root: u16,
}

/// A wound to close: the joint (mesh space), how far from it a loop's
/// middle may be, and the bone slot the cap's middle hangs on.
pub struct Wound {
    pub at: [f32; 3],
    pub within: f32,
    pub slot: u16,
}

/// The flat cut a blade makes through a limb.
pub struct Slice {
    /// A place on the cut, and the way from the body to the limb there.
    pub at: [f32; 3],
    pub way: [f32; 3],
    /// How far from `at` the limb's surface can be. Well past it the skin
    /// alone tells the sides.
    pub reach: f32,
    /// Whether skin that is held by one side alone stays with that side, so
    /// the flat cut does not run on into the body beside the limb.
    pub gated: bool,
}

/// A mesh's triangles on both sides of a [`Slice`]. The corners the slice
/// made are numbered after the mesh's own, one for each of `edges`: the two
/// corners it lies between, and how far it is from the first to the second.
#[derive(Debug, Default)]
pub struct Sliced {
    pub edges: Vec<(u32, u32, f32)>,
    pub stay: Vec<[u32; 3]>,
    pub go: Vec<[u32; 3]>,
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The skin between two corners: the four strongest bones of both.
fn skin_between(
    (ja, wa): ([u16; 4], [f32; 4]),
    (jb, wb): ([u16; 4], [f32; 4]),
    t: f32,
) -> ([u16; 4], [f32; 4]) {
    let mut held: Vec<(u16, f32)> = Vec::with_capacity(8);
    let all = (0..4)
        .map(|i| (ja[i], wa[i] * (1.0 - t)))
        .chain((0..4).map(|i| (jb[i], wb[i] * t)));
    for (joint, weight) in all.filter(|&(_, w)| w > 0.0) {
        match held.iter_mut().find(|(j, _)| *j == joint) {
            Some((_, w)) => *w += weight,
            None => held.push((joint, weight)),
        }
    }
    held.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    held.truncate(4);
    let total: f32 = held.iter().map(|(_, w)| w).sum();
    let (mut joints, mut weights) = ([0; 4], [0.0; 4]);
    for (i, (joint, weight)) in held.into_iter().enumerate() {
        (joints[i], weights[i]) = (joint, weight / total.max(1e-9));
    }
    (joints, weights)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn cross(u: [f32; 3], v: [f32; 3]) -> [f32; 3] {
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

impl SkinnedMesh {
    /// How much of vertex `v`'s skin is the limb's (0 to 1).
    fn limb_share(&self, v: usize, limb: &dyn Fn(u16) -> bool) -> f32 {
        let (joints, weights) = (self.joints[v], self.weights[v]);
        let total: f32 = weights.iter().sum();
        let on_limb: f32 = (0..4)
            .filter(|&i| limb(joints[i]))
            .map(|i| weights[i])
            .sum();
        if total > 0.0 { on_limb / total } else { 0.0 }
    }

    /// The body's slot (not the limb's) the limb's skin blends into most:
    /// where the mesh hangs on the body at the cut, when no node above the
    /// cut has a slot of its own (a neck skinned beside the chest, not under
    /// it). None if no vertex of the limb blends into the body.
    pub fn blended(&self, limb: &dyn Fn(u16) -> bool) -> Option<u16> {
        let mut shares: BTreeMap<u16, f32> = BTreeMap::new();
        for (joints, weights) in self.joints.iter().zip(&self.weights) {
            let pairs = || joints.iter().zip(weights).filter(|&(_, &w)| w > 0.0);
            if pairs().any(|(&j, _)| limb(j)) {
                for (&j, &w) in pairs().filter(|&(&j, _)| !limb(j)) {
                    *shares.entry(j).or_default() += w;
                }
            }
        }
        shares
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(slot, _)| slot)
    }

    /// The triangles that stay with the body, and those that go with the
    /// limb: each goes with the side its skin leans to.
    pub fn sides(&self, limb: &dyn Fn(u16) -> bool) -> (Vec<[u32; 3]>, Vec<[u32; 3]>) {
        let (triangles, _) = self.indices.as_chunks::<3>();
        triangles.iter().partition(|t| {
            let share: f32 = t.iter().map(|&v| self.limb_share(v as usize, limb)).sum();
            share <= 1.5
        })
    }

    /// Cuts the mesh: the part that stays, and the part that goes with the
    /// limb (either may be empty).
    pub fn cut(&self, cut: &Cut) -> (SkinnedMesh, SkinnedMesh) {
        let (stay, go) = self.sides(cut.limb);
        self.parts(&stay, &go, cut)
    }

    /// The two parts these triangles make, each held by its own side.
    pub fn parts(
        &self,
        stay: &[[u32; 3]],
        go: &[[u32; 3]],
        cut: &Cut,
    ) -> (SkinnedMesh, SkinnedMesh) {
        let stays = self.part(stay, |slot| if (cut.limb)(slot) { cut.stump } else { slot });
        let goes = self.part(go, |slot| if (cut.limb)(slot) { slot } else { cut.root });
        (stays, goes)
    }

    /// How far along the slice's way the skin passes from the body to the
    /// limb, at each edge near the slice where it does.
    pub fn crossings(&self, limb: &dyn Fn(u16) -> bool, slice: &Slice) -> Vec<f32> {
        let share: Vec<f32> = (0..self.positions.len())
            .map(|v| self.limb_share(v, limb) - 0.5)
            .collect();
        let (triangles, _) = self.indices.as_chunks::<3>();
        let mut out = Vec::new();
        for t in triangles {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let (a, b) = (a as usize, b as usize);
                if (share[a] > 0.0) == (share[b] > 0.0) {
                    continue;
                }
                let t = share[a] / (share[a] - share[b]);
                let p = std::array::from_fn(|i| {
                    self.positions[a][i] + (self.positions[b][i] - self.positions[a][i]) * t
                });
                let off = sub(p, slice.at);
                if dot(off, off).sqrt() < slice.reach * 1.5 {
                    out.push(dot(off, slice.way));
                }
            }
        }
        out
    }

    /// Slices the mesh flat: every triangle the slice goes through is split
    /// there, so both sides end in one straight edge.
    pub fn slice(&self, limb: &dyn Fn(u16) -> bool, slice: &Slice) -> Sliced {
        // Which side a place is on, and about how far in: below 0 it stays.
        let side = |v: usize| {
            let share = self.limb_share(v, limb);
            let off = sub(self.positions[v], slice.at);
            let mut flat = dot(off, slice.way);
            if slice.gated {
                // Skin that is nearly all one side's own.
                let own = (share - 0.85).max(0.0) / 0.15 - (0.15 - share).max(0.0) / 0.15;
                flat += own * slice.reach * 2.0;
            }
            let far = smooth(dot(off, off).sqrt() / slice.reach - 1.5);
            let skin = (share - 0.5) * slice.reach * 2.0;
            flat + (skin - flat) * far
        };
        let flat = |v: u32| dot(sub(self.positions[v as usize], slice.at), slice.way);
        // Corners at one place are on one side, whatever seam parts them.
        let bits = |v: usize| self.positions[v].map(f32::to_bits);
        let mut at_place = BTreeMap::new();
        let sides: Vec<f32> = (0..self.positions.len())
            .map(|v| *at_place.entry(bits(v)).or_insert_with(|| side(v)))
            .collect();
        let goes = |v: u32| sides[v as usize] > 0.0;
        let mut out = Sliced::default();
        let mut made: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        let (triangles, _) = self.indices.as_chunks::<3>();
        for &t in triangles {
            let with = t.iter().filter(|&&v| goes(v)).count();
            if with == 0 {
                out.stay.push(t);
                continue;
            }
            if with == 3 {
                out.go.push(t);
                continue;
            }
            // Turned so that the corner alone on its side is first.
            let alone = (0..3)
                .find(|&i| goes(t[i]) == (with == 1))
                .unwrap_or_default();
            let [a, b, c] = std::array::from_fn(|i| t[(alone + i) % 3]);
            let mut between = |a: u32, b: u32| {
                // Always from the same end, so that both triangles at an
                // edge, and both sides of a seam, get the very same place.
                let (a, b) = if (bits(a as usize), a) < (bits(b as usize), b) {
                    (a, b)
                } else {
                    (b, a)
                };
                *made.entry((a, b)).or_insert_with(|| {
                    // On the flat cut itself, where that lies between them.
                    let (fa, fb) = if (flat(a) > 0.0, flat(b) > 0.0) == (goes(a), goes(b)) {
                        (flat(a), flat(b))
                    } else {
                        (sides[a as usize], sides[b as usize])
                    };
                    out.edges.push((a, b, fa / (fa - fb)));
                    (self.positions.len() + out.edges.len() - 1) as u32
                })
            };
            let (ab, ac) = (between(a, b), between(a, c));
            let (one, two) = if with == 1 {
                (&mut out.go, &mut out.stay)
            } else {
                (&mut out.stay, &mut out.go)
            };
            one.push([a, ab, ac]);
            two.extend([[ab, b, c], [ab, c, ac]]);
        }
        out
    }

    /// The mesh with the corners a slice made after its own.
    pub fn with_corners(&self, edges: &[(u32, u32, f32)]) -> SkinnedMesh {
        fn mix<const N: usize>(list: &mut Vec<[f32; N]>, edges: &[(u32, u32, f32)]) {
            for &(a, b, t) in edges {
                let (Some(&a), Some(&b)) = (list.get(a as usize), list.get(b as usize)) else {
                    return;
                };
                list.push(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t));
            }
        }
        let mut out = self.clone();
        mix(&mut out.positions, edges);
        mix(&mut out.normals, edges);
        mix(&mut out.uvs, edges);
        for &(a, b, t) in edges {
            let of = |v: u32| (self.joints[v as usize], self.weights[v as usize]);
            let (joints, weights) = skin_between(of(a), of(b), t);
            out.joints.push(joints);
            out.weights.push(weights);
        }
        out
    }

    /// `triangles` as a mesh of their own, skinned again by `rebind`.
    fn part(&self, triangles: &[[u32; 3]], rebind: impl Fn(u16) -> u16) -> SkinnedMesh {
        let mut mesh = SkinnedMesh::default();
        let mut index = BTreeMap::new();
        for t in triangles {
            for &v in t {
                let local = *index.entry(v).or_insert_with(|| {
                    let at = v as usize;
                    mesh.positions.push(self.positions[at]);
                    if let Some(&n) = self.normals.get(at) {
                        mesh.normals.push(n);
                    }
                    if let Some(&uv) = self.uvs.get(at) {
                        mesh.uvs.push(uv);
                    }
                    mesh.joints.push(self.joints[at].map(&rebind));
                    mesh.weights.push(self.weights[at]);
                    (mesh.positions.len() - 1) as u32
                });
                mesh.indices.push(local);
            }
        }
        mesh
    }

    /// The caps closing the mesh's wounds at `wound`: each open loop of
    /// edges (edges of one triangle only) whose middle lies within reach of
    /// the joint, fanned from its middle and turned to face out of the
    /// mesh. Vertex uv x is 0 at a cap's middle and 1 at its rim.
    pub fn caps(&self, wound: &Wound) -> SkinnedMesh {
        self.caps_where(wound, &|_, _| true)
    }

    /// As [`caps`](Self::caps), closing only the loops `wanted` picks by
    /// their corners and their middle.
    pub fn caps_where(
        &self,
        wound: &Wound,
        wanted: &dyn Fn(&[[f32; 3]], [f32; 3]) -> bool,
    ) -> SkinnedMesh {
        let (triangles, _) = self.indices.as_chunks::<3>();
        // Edges as the triangles run them; an edge whose reverse is not
        // there is open. Vertices at one place are one corner (meshes split
        // vertices along uv seams).
        let key = |v: u32| self.positions[v as usize].map(f32::to_bits);
        let mut first: BTreeMap<[u32; 3], u32> = BTreeMap::new();
        let corner_of =
            |v: u32, first: &mut BTreeMap<[u32; 3], u32>| *first.entry(key(v)).or_insert(v);
        let mut runs = BTreeMap::new();
        for t in triangles {
            let t = t.map(|v| corner_of(v, &mut first));
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if a != b {
                    runs.insert((a, b), ());
                }
            }
        }
        // The open edges out of each corner: more than one where two loops
        // pinch through it.
        let mut next: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for &(a, b) in runs.keys().filter(|&&(a, b)| !runs.contains_key(&(b, a))) {
            next.entry(a).or_default().push(b);
        }
        // One open edge out of `at`, taken.
        fn take(next: &mut BTreeMap<u32, Vec<u32>>, at: u32) -> Option<u32> {
            let outs = next.get_mut(&at)?;
            let to = outs.pop();
            if outs.is_empty() {
                next.remove(&at);
            }
            to
        }
        // Walk the edges; coming back to a corner closes the loop since it.
        // A walk that leads nowhere is dropped.
        let mut laps = Vec::new();
        while let Some(start) = next.keys().next().copied() {
            let mut lap = vec![start];
            while let Some(to) = take(&mut next, *lap.last().unwrap_or(&start)) {
                if let Some(back) = lap.iter().position(|&v| v == to) {
                    laps.push(lap.split_off(back));
                    if lap.is_empty() {
                        break;
                    }
                }
                lap.push(to);
            }
        }
        let mut cap = SkinnedMesh::default();
        for lap in laps.into_iter().filter(|lap| lap.len() >= 3) {
            let corner = |v: u32| self.positions[v as usize];
            let middle = lap
                .iter()
                .fold([0.0f32; 3], |sum, &v| {
                    std::array::from_fn(|i| sum[i] + corner(v)[i])
                })
                .map(|c| c / lap.len() as f32);
            let off = sub(middle, wound.at);
            if (off[0] * off[0] + off[1] * off[1] + off[2] * off[2]).sqrt() > wound.within {
                continue;
            }
            let corners: Vec<[f32; 3]> = lap.iter().map(|&v| corner(v)).collect();
            if !wanted(&corners, middle) {
                continue;
            }
            self.fan(&mut cap, &lap, middle, wound.slot);
        }
        cap
    }

    /// One cap over a loop `lap` (as the mesh's triangles run its edges),
    /// fanned from `middle`.
    fn fan(&self, cap: &mut SkinnedMesh, lap: &[u32], middle: [f32; 3], slot: u16) {
        let corner = |v: u32| self.positions[v as usize];
        // The mesh runs the loop's edges one way; the cap runs them back,
        // so it faces out of the hole.
        let pairs: Vec<(u32, u32)> = lap
            .iter()
            .zip(lap.iter().cycle().skip(1))
            .map(|(&a, &b)| (b, a))
            .collect();
        let facing = pairs.iter().fold([0.0f32; 3], |sum, &(a, b)| {
            let n = cross(sub(corner(a), middle), sub(corner(b), middle));
            std::array::from_fn(|i| sum[i] + n[i])
        });
        let length = facing.iter().map(|c| c * c).sum::<f32>().sqrt().max(1e-9);
        let normal = facing.map(|c| c / length);
        let mut push = |p: [f32; 3], uv: [f32; 2], joints: [u16; 4], weights: [f32; 4]| {
            cap.positions.push(p);
            cap.normals.push(normal);
            cap.uvs.push(uv);
            cap.joints.push(joints);
            cap.weights.push(weights);
            (cap.positions.len() - 1) as u32
        };
        let centre = push(middle, [0.0, 0.0], [slot, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
        let rim: BTreeMap<u32, u32> = lap
            .iter()
            .map(|&v| {
                let at = v as usize;
                (
                    v,
                    push(corner(v), [1.0, 0.0], self.joints[at], self.weights[at]),
                )
            })
            .collect();
        for (a, b) in pairs {
            cap.indices.extend([rim[&a], rim[&b], centre]);
        }
    }
}
