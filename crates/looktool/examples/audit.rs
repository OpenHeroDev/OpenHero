//! Walks every NPC's look and names the slots that draw nothing, which is
//! what a part missing from the window looks like from the data side.
//! `cargo run --release -p looktool --example audit -- [find:…] [deep]`.
//!
//! Without `deep` no texture is decoded and no window is opened: a slot is
//! reported when its index is not in the install, one of its models cannot
//! be read, or none of its meshes has a face to draw. With `deep` each look
//! is built with its materials decoded, and a piece is reported when it would
//! show no texel at all: a test cut above every opacity the colour map holds,
//! a blended piece that is everywhere transparent, or a material that did not
//! resolve at all. Those are the pieces that are in the data and still
//! invisible in the window.

use std::collections::HashMap;

use looktool::npcs;
use looktool::scene::{self, Look};
use swtor_world::catalog::PrototypeCatalog;
use swtor_world::materials::Library;
use tor_vfs::Install;

fn main() {
    let root = std::env::var("OPENHERO_GAME_DIR").expect("set OPENHERO_GAME_DIR");
    let install = Install::open(std::path::Path::new(&root)).expect("the install opens");
    for notice in &install.all_notices() {
        println!("notice: {notice:?}");
    }
    let catalog = PrototypeCatalog::new(&install);
    let mut filter = None;
    let mut deep = false;
    for arg in std::env::args().skip(1) {
        if arg == "deep" {
            deep = true;
        } else {
            filter = Some(arg.trim_start_matches("find:").to_ascii_lowercase());
        }
    }
    println!(
        "{}",
        if deep {
            "deep: every look is built and its materials decoded"
        } else {
            "shallow: slots that build nothing, without decoding a texture (add `deep` for pieces that draw nothing)"
        }
    );

    let mut indexes: HashMap<String, Option<fmt_swtor::appearance::Index>> = HashMap::new();
    for slot in looktool::record::SLOT_NAMES {
        indexes.insert(slot.to_string(), npcs::slot_index(&install, slot));
    }

    // Each model is read once however many NPCs wear it: only its meshes'
    // face counts matter here, so nothing is decoded.
    let mut models: HashMap<String, Result<usize, String>> = HashMap::new();
    let mut faces_per = |path: &str| -> Result<usize, String> {
        if let Some(known) = models.get(path) {
            return known.clone();
        }
        let known = match scene::read_model(&install, path) {
            Ok(model) => {
                let pieces = scene::pieces_with(&model, "", |_| Look::default());
                Ok(pieces.iter().map(|piece| piece.indices.len() / 3).sum())
            }
            Err(e) => Err(e),
        };
        models.insert(path.to_string(), known.clone());
        known
    };

    let all = npcs::index(&install);
    let npcs: Vec<_> = all
        .iter()
        .filter(|npc| {
            filter
                .as_ref()
                .is_none_or(|needle| npc.name.to_ascii_lowercase().contains(needle))
        })
        .collect();
    println!("{} of {} NPCs", npcs.len(), all.len());

    // The materials of every look are kept for the whole run, so a texture
    // two hundred NPCs share is decoded once. The budget is far larger than
    // a window's, because shrinking a texture averages its opacity: a tested
    // piece would look cut away only because its mask was blurred.
    let mut library = Library::with_budget(1024 * 1024 * 1024);
    let mut problems = 0;
    for npc in npcs {
        let appearance =
            match swtor_world::appearance::appearance_for_record(&install, &catalog, &npc.name) {
                Ok(appearance) => appearance,
                Err(e) => {
                    println!("{}: no appearance: {e}", npc.name);
                    problems += 1;
                    continue;
                }
            };
        let outfit = scene::outfit(&appearance, &indexes);
        for slot in &outfit.no_index {
            println!(
                "{}: slot {slot} has no model index in the install",
                npc.name
            );
            problems += 1;
        }
        if deep {
            let built = scene::build(&install, &outfit, &mut library);
            for note in &built.notes {
                println!("{}: {note}", npc.name);
                problems += 1;
            }
            for piece in &built.pieces {
                if let Some(reason) = invisible(piece) {
                    println!("{}: slot {} {reason}", npc.name, piece.slot);
                    problems += 1;
                }
            }
            continue;
        }
        for part in &outfit.parts {
            let mut drawn = 0;
            let mut files = vec![&part.mesh];
            files.extend(part.attachments.iter());
            for path in files {
                match faces_per(path) {
                    Ok(faces) => drawn += faces,
                    Err(e) => {
                        println!(
                            "{}: slot {} model {} cannot be drawn: {e}",
                            npc.name, part.slot, path
                        );
                        problems += 1;
                    }
                }
            }
            if drawn == 0 {
                println!(
                    "{}: slot {} model {} has no faces",
                    npc.name,
                    part.slot,
                    scene::name_of(&part.mesh)
                );
                problems += 1;
            }
        }
    }
    if deep {
        println!("{}", library.report());
    }
    println!("{problems} problems");
}

/// Why a built piece would show nothing, if it would: its material draws no
/// texel, its opacity test discards all of them, or its colour map did not
/// resolve. A piece whose material simply has no colour map is still drawn
/// flat, so it is named too, because the window shows it in the default
/// colour rather than the art.
fn invisible(piece: &scene::Piece) -> Option<String> {
    let highest = piece.look.texture.as_ref().map_or(0, |texture| {
        texture
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|texel| texel[3])
            .max()
            .unwrap_or(0)
    });
    if piece.look.texture.is_none() {
        return Some("piece has no colour map, so its material did not resolve".to_string());
    }
    let opacity = f32::from(highest) / 255.0;
    if let Some(cut) = piece.look.cut
        && opacity <= cut
    {
        return Some(format!(
            "piece is cut away: its material keeps opacity above {cut:.2} and none is above {opacity:.2}"
        ));
    }
    if piece.look.blended && highest == 0 {
        return Some("piece is fully transparent".to_string());
    }
    None
}
