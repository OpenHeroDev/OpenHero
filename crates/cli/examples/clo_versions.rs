//! Every cloth file (`OLCB`) beside a garment, hair or head model in the
//! appearance indexes, by its format version, with examples of each.
//!
//! cargo run --release -p cli --example clo_versions

use std::collections::{BTreeMap, BTreeSet};

const SLOTS: [&str; 10] = [
    "boot", "bracer", "chest", "face", "hand", "leg", "waist", "head", "hair", "facehair",
];

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let mut models = BTreeSet::new();
    for slot in SLOTS {
        let Some(index) = swtor_world::appearance::slot_index(&install, slot) else {
            println!("{slot}: no index");
            continue;
        };
        for e in &index.entries {
            if let Some(m) = index.mesh(e.model) {
                models.insert(m.to_ascii_lowercase());
            }
        }
        for (id, _) in &index.attachments {
            if let Some(m) = index.attachment(*id) {
                models.insert(m.to_ascii_lowercase());
            }
        }
    }
    println!("{} models in the indexes", models.len());
    let mut found: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
    for model in &models {
        let Some(stem) = model.strip_suffix(".gr2") else {
            continue;
        };
        let clo = format!("{stem}.clo");
        let Some(Ok(head)) = install.read_prefix(&clo, 8) else {
            continue;
        };
        let key = if head.len() >= 8 && &head[0..4] == b"OLCB" {
            format!(
                "version {}",
                u32::from_le_bytes(head[4..8].try_into().unwrap())
            )
        } else {
            "not OLCB".to_string()
        };
        let parsed = match install.read(&clo) {
            Some(Ok(b)) => match fmt_swtor::clo::read(&b) {
                Ok(c) => format!("reads ({} particles)", c.particles.len()),
                Err(e) => format!("fails: {e}"),
            },
            _ => "unreadable".into(),
        };
        let key = format!(
            "{key}, {}",
            if parsed.starts_with("reads") {
                "reads"
            } else {
                parsed.as_str()
            }
        );
        let entry = found.entry(key).or_default();
        entry.0 += 1;
        if entry.1.len() < 12 {
            entry.1.push(clo);
        }
    }
    for (key, (count, examples)) in found {
        println!("{key}: {count} cloth files");
        for e in examples {
            println!("   {e}");
        }
    }
}
