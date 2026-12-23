//! The install's own hide rules on real looks, through the function every
//! body in the game is dressed with. Needs a SWTOR install.

use fmt_swtor::appearance::{Appearance, Slot};
use swtor_world::appearance::outfit_for_appearance;

fn slot(name: &str, model: u32) -> Slot {
    Slot {
        slot: name.into(),
        model,
        material: None,
        attachments: vec![],
        hues: vec![],
    }
}

/// The model id an index gives the first asset whose mesh holds `word`.
fn model(install: &tor_vfs::Install, slot: &str, word: &str) -> u32 {
    swtor_world::appearance::slot_index(install, slot)
        .unwrap()
        .entries
        .iter()
        .find(|e| {
            fmt_swtor::rules::file_words(&e.mesh)
                .iter()
                .any(|w| w == word)
        })
        .unwrap_or_else(|| panic!("no {slot} model named {word}"))
        .model
}

#[test]
#[ignore = "needs a SWTOR install"]
fn real_helmets_hide_what_they_cover() {
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).unwrap();
    let cases = [
        // A closed helmet takes the hair and the face under it.
        ("human", "gehelmet170", vec!["face"]),
        ("human", "bhhelmet59", vec!["face"]),
        // An open one takes the hair only.
        ("human", "jkhelmet16", vec!["face", "head"]),
        // A circlet no group names takes nothing.
        ("human", "jkcirclet10", vec!["face", "hair", "head"]),
        // A player Togruta wears no helmet: the montrals, which are their
        // hair piece, stay instead.
        ("pctogruta", "gehelmet170", vec!["hair", "head"]),
    ];
    for (hair, helmet, want) in cases {
        let look = Appearance {
            body_type: "bfn".into(),
            slots: vec![
                slot("head", model(&install, "head", "human")),
                slot("hair", model(&install, "hair", hair)),
                slot("face", model(&install, "face", helmet)),
            ],
        };
        let outfit = outfit_for_appearance(&install, &look);
        let mut left: Vec<&str> = outfit.parts.iter().map(|p| p.slot.as_str()).collect();
        left.sort_unstable();
        println!(
            "{hair} hair with {helmet}: {left:?} (unresolved {:?})",
            outfit.unresolved
        );
        assert!(outfit.unresolved.is_empty());
        assert_eq!(left, want, "{hair} hair with {helmet}");
    }
}

/// No head in the game hides itself when it is worn alone.
#[test]
#[ignore = "needs a SWTOR install"]
fn npc_looks_keep_their_heads() {
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).unwrap();
    let heads = swtor_world::appearance::slot_index(&install, "head").unwrap();
    for entry in &heads.entries {
        let look = Appearance {
            body_type: "bmn".into(),
            slots: vec![slot("head", entry.model)],
        };
        let outfit = outfit_for_appearance(&install, &look);
        assert!(
            !outfit.parts.is_empty() || !outfit.unresolved.is_empty(),
            "{} hides itself",
            entry.mesh
        );
    }
}
