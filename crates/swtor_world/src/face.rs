//! A head model's face bones, read from its `.gr2` without a window: what its
//! skeleton offers the bones a FaceFX actor aims at, which is what decides
//! whether the face can be posed at all.
//!
//! FaceFX's actors name the bones a face moves (an `.fxa`'s master bone list)
//! and an animation gives each of those a transform. A head whose own skeleton
//! has none of them has nothing to move: its jaw stays still whatever the
//! `.fxe` says, so this is the fact to settle before drawing one. SWTOR's
//! heads are expected to carry them, named `fc_*` after the face's controls,
//! but that is [verify] until an install says so — which is what `tor face`
//! is for. An actor is the authority: when one is read its own names are
//! compared exactly, not by prefix.

use fmt_swtor::facefx::Actor;
use fmt_swtor::gr2;

/// The prefix FaceFX's face bones are expected to carry in a head's skeleton
/// (`fc_jaw`, `fc_brow`, …). [verify] on a SWTOR head; an actor's own bone
/// list is what settles it.
pub const FACE_PREFIX: &str = "fc_";

/// What a head's skeleton carries for a face.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bones {
    /// Every bone the skeleton names, in file order.
    pub all: Vec<String>,
    /// Every bone the model's meshes say they are skinned to, in file order.
    /// A SWTOR head carries no skeleton at all: its bones are here.
    pub skinned_to: Vec<String>,
    /// The ones named with [`FACE_PREFIX`], from either list.
    pub face: Vec<String>,
    /// Vertices weighted to a bone, and the model's vertices in all: a head
    /// not skinned to its own skeleton cannot be posed either.
    pub skinned: usize,
    pub vertices: usize,
    /// The actor's face bones, and the ones of those the skeleton does not
    /// have (both empty when no actor was read).
    pub actor: Vec<String>,
    pub missing: Vec<String>,
}

impl Bones {
    /// Whether the head carries a face bone at all.
    pub fn carries_face(&self) -> bool {
        !self.face.is_empty()
    }

    /// Whether a face can be posed on this head: it has face bones and, when
    /// an actor was read, every bone the actor aims at.
    pub fn can_be_posed(&self) -> bool {
        self.carries_face() && self.missing.is_empty()
    }
}

/// Reads `model`'s skeleton, and what `actor` (when given) needs of it.
pub fn bones(model: &gr2::Model, actor: Option<&Actor>) -> Bones {
    let all: Vec<String> = model.skeleton.iter().map(|b| b.name.clone()).collect();
    let mut skinned_to: Vec<String> = Vec::new();
    for mesh in &model.meshes {
        for name in &mesh.bones {
            if !skinned_to.contains(name) {
                skinned_to.push(name.clone());
            }
        }
    }
    let mut face: Vec<String> = Vec::new();
    for name in all.iter().chain(&skinned_to) {
        if name.starts_with(FACE_PREFIX) && !face.contains(name) {
            face.push(name.clone());
        }
    }
    let vertices: usize = model.meshes.iter().map(|m| m.vertices.len()).sum();
    let skinned = model
        .meshes
        .iter()
        .flat_map(|m| &m.vertices)
        .filter(|v| v.weights.iter().any(|w| *w > 0.0))
        .count();
    let actor: Vec<String> = actor
        .map(|a| a.bones.iter().map(|b| b.reference.name.clone()).collect())
        .unwrap_or_default();
    // A head's bones are in its meshes, not in a skeleton of its own, so both
    // lists say what the actor's bones can be found in.
    let missing = actor
        .iter()
        .filter(|name| !all.contains(name) && !skinned_to.contains(name))
        .cloned()
        .collect();
    Bones {
        all,
        skinned_to,
        face,
        skinned,
        vertices,
        actor,
        missing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Benor Unaw speaks Bith: his lines in Callef's cave are in a shared bank.
    #[test]
    fn live_shared_alien_lines_have_a_sound_and_a_face() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open install");
        let catalog = crate::catalog::PrototypeCatalog::new(&install);
        let fields = catalog
            .fields_by_name(
                &install,
                "cnv.location.tython.class.jedi_knight_new.callef",
            )
            .expect("the conversation");
        let c = fmt_swtor::cnv::read(&fields).expect("a conversation");
        for id in [3, 5, 9, 23] {
            let (bank, sound) = c.node(id).unwrap().shared_voice().expect("a shared line");
            let bytes = install
                .read(&fmt_swtor::cnv::shared_bank_path(bank))
                .expect("the bank")
                .expect("read");
            let wanted = fmt_swtor::cnv::voice_entries(bank, sound, "jedi_knight", false);
            let sounds = fmt_swtor::acb::read(&bytes).expect("sounds");
            let wem = sounds
                .iter()
                .find(|s| wanted.iter().any(|w| w == s.name))
                .expect("the line's sound");
            assert!(fmt_swtor::wwise::to_ogg(wem.bytes).is_ok());
            let line = spoken_line_for(&install, bank, sound, "bma", "jedi_knight", false)
                .expect("the line's face");
            println!("UNAW node {id}: {} and face {}", wem.name, line.anim.name);
        }
    }

    fn model(skeleton: &[&str], skinned: usize, loose: usize) -> gr2::Model {
        let vertex = |skinned: bool| gr2::Vertex {
            weights: if skinned {
                [1.0, 0.0, 0.0, 0.0]
            } else {
                [0.0; 4]
            },
            ..gr2::Vertex::default()
        };
        let mut vertices: Vec<gr2::Vertex> = (0..skinned).map(|_| vertex(true)).collect();
        vertices.extend((0..loose).map(|_| vertex(false)));
        gr2::Model {
            kind: gr2::Kind::Model,
            bounds: gr2::Bounds::default(),
            meshes: vec![gr2::Mesh {
                name: "head".into(),
                vertex_size: 44,
                vertices,
                indices: Vec::new(),
                pieces: Vec::new(),
                bones: skeleton.iter().map(|name| (*name).to_string()).collect(),
            }],
            materials: Vec::new(),
            skeleton: skeleton
                .iter()
                .map(|name| gr2::Bone {
                    name: (*name).into(),
                    parent: None,
                    local: [[0.0; 4]; 4],
                    inverse_bind: [[0.0; 4]; 4],
                })
                .collect(),
            attachments: Vec::new(),
        }
    }

    fn actor(bones: &[&str]) -> Actor {
        Actor {
            name: "test".into(),
            bones: bones
                .iter()
                .map(|name| fmt_swtor::facefx::MasterBone {
                    reference: fmt_swtor::facefx::Bone {
                        name: (*name).into(),
                        ..Default::default()
                    },
                    ..Default::default()
                })
                .collect(),
            ..Actor::default()
        }
    }

    #[test]
    fn a_head_with_face_bones_can_be_posed() {
        let model = model(&["root", "fc_jaw", "fc_brow"], 3, 0);
        let actor = actor(&["fc_jaw", "fc_brow"]);
        let bones = bones(&model, Some(&actor));
        assert_eq!(bones.all, ["root", "fc_jaw", "fc_brow"]);
        assert_eq!(bones.face, ["fc_jaw", "fc_brow"]);
        assert_eq!(bones.actor, ["fc_jaw", "fc_brow"]);
        assert!(bones.missing.is_empty());
        assert!(bones.carries_face());
        assert!(bones.can_be_posed());
        assert_eq!((bones.skinned, bones.vertices), (3, 3));
    }

    #[test]
    fn a_head_without_them_is_named() {
        let model = model(&["root", "jaw"], 2, 0);
        let bones = bones(&model, None);
        assert!(bones.face.is_empty());
        assert!(!bones.carries_face());
        assert!(!bones.can_be_posed(), "nothing for FaceFX to move");
        assert!(bones.actor.is_empty());
    }

    #[test]
    fn an_actor_bone_the_head_lacks_is_named() {
        let model = model(&["fc_jaw"], 1, 0);
        let actor = actor(&["fc_jaw", "fc_tongue"]);
        let bones = bones(&model, Some(&actor));
        assert_eq!(bones.missing, ["fc_tongue"]);
        assert!(!bones.can_be_posed(), "one bone short");
    }

    #[test]
    fn a_head_with_no_skeleton_keeps_the_bones_its_meshes_name() {
        let mut model = model(&[], 1, 0);
        model.meshes[0].bones = vec!["Head".into(), "fc_jaw".into(), "fc_brow".into()];
        let bones = bones(&model, None);
        assert!(bones.all.is_empty(), "a head has no skeleton of its own");
        assert_eq!(bones.skinned_to, ["Head", "fc_jaw", "fc_brow"]);
        assert_eq!(bones.face, ["fc_jaw", "fc_brow"]);
        assert!(bones.carries_face());
        assert!(bones.can_be_posed());
    }

    #[test]
    fn only_weighted_vertices_count_as_skinned() {
        let model = model(&["fc_jaw"], 3, 2);
        assert_eq!(
            (bones(&model, None).skinned, bones(&model, None).vertices),
            (3, 5)
        );
    }
}

/// One conversation line's face, ready to be played on a skinned head: the
/// speaker's FaceFX actor and the line's animation from the conversation's
/// `.fxe`.
#[derive(Debug, Clone)]
pub struct SpokenLine {
    pub actor: Actor,
    pub anim: fmt_swtor::facefx::Anim,
    /// The `.fxe` the animation came from.
    pub fxe: String,
}

impl SpokenLine {
    /// The animation's length, in seconds.
    pub fn length(&self) -> f32 {
        self.anim.end()
    }

    /// Every face bone's place and turn at `seconds` into the line, in the
    /// skeleton's own space (see [`fmt_swtor::facefx::skeleton_keys`]).
    pub fn keys_at(&self, seconds: f32) -> Vec<fmt_swtor::facefx::SkeletonKey> {
        let values = fmt_swtor::facefx::node_values(&self.actor, &self.anim, seconds);
        fmt_swtor::facefx::skeleton_keys(&self.actor, &values)
    }
}

/// Reads `node` of `conversation` as its speaker's face plays it. The actor
/// is the body type's own (`bfn` reads `/resources/server/facefx/bfn_base.fxa`).
/// The animation is found by the line's sound in the conversation's voice
/// bank when the bank has one, and otherwise by the node's number. An error
/// names what could not be found.
pub fn spoken_line(
    install: &tor_vfs::Install,
    conversation: &str,
    node: i64,
    body_type: &str,
    class: &str,
) -> Result<SpokenLine, String> {
    spoken_line_for(install, conversation, node, body_type, class, false)
}

/// Same as [`spoken_line`], with the player's gender chosen for player-spoken
/// lines (`_f` when `female` is true, `_m` otherwise).
/// Reads the FaceFX actor and animation for one spoken conversation line
/// using the default `"en-us"` locale.
pub fn spoken_line_for(
    install: &tor_vfs::Install,
    conversation: &str,
    node: i64,
    body_type: &str,
    class: &str,
    female: bool,
) -> Result<SpokenLine, String> {
    spoken_line_for_lang(
        install,
        "en-us",
        conversation,
        node,
        body_type,
        class,
        female,
    )
}

/// Reads the FaceFX actor and animation for one spoken conversation line
/// using the given install locale (for example `"en-us"`, `"fr-fr"`, `"de-de"`).
pub fn spoken_line_for_lang(
    install: &tor_vfs::Install,
    lang: &str,
    conversation: &str,
    node: i64,
    body_type: &str,
    class: &str,
    female: bool,
) -> Result<SpokenLine, String> {
    let read = |path: &str| match install.read(path) {
        Some(Ok(bytes)) => Ok(bytes.into_owned()),
        Some(Err(e)) => Err(format!("{path}: {e}")),
        None => Err(format!("{path}: not in the install")),
    };
    let actor_path = fmt_swtor::facefx::actor_path(body_type);
    let actor = fmt_swtor::facefx::read_actor(&read(&actor_path)?)
        .map_err(|e| format!("{actor_path}: {e}"))?;
    let mut tried = Vec::new();
    let mut found = None;
    for path in fmt_swtor::cnv::face_anim_paths(lang, conversation) {
        match read(&path) {
            Ok(bytes) => {
                let set =
                    fmt_swtor::facefx::read_anim_set(&bytes).map_err(|e| format!("{path}: {e}"))?;
                found = Some((path, set));
                break;
            }
            Err(e) => tried.push(e),
        }
    }
    let Some((fxe, set)) = found else {
        return Err(format!("no .fxe for {conversation}: {}", tried.join("; ")));
    };
    let wanted = fmt_swtor::cnv::voice_entries(conversation, node, class, female);
    let bank = fmt_swtor::cnv::voice_bank_path(lang, conversation);
    let sound = read(&bank).ok().and_then(|bytes| {
        let sounds = fmt_swtor::acb::read(&bytes).ok()?;
        wanted
            .iter()
            .find(|w| sounds.iter().any(|s| s.name == w.as_str()))
            .cloned()
    });
    let line = set.line(node, sound.as_deref().unwrap_or(""), &wanted);
    let Some(anim) = line.anim else {
        return Err(if line.ambiguous() {
            format!(
                "{fxe}: several animations match node {node}: {}",
                line.matched.join(", ")
            )
        } else {
            format!("{fxe}: no animation matches node {node}")
        });
    };
    Ok(SpokenLine {
        actor,
        anim: anim.clone(),
        fxe,
    })
}
