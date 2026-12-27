//! Who the Dismemberment option may cut and who it keeps whole, over every
//! NPC record, with an example of each reason.
//!
//! Run: `OPENHERO_GAME_DIR=<install> cargo run -p swtor_story --release
//! --example scene_cast_census [record …]`
//! With records named, only those are reported.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use swtor_story::scene_cast::{Kept, SceneCast};
use swtor_world::catalog::PrototypeCatalog;
use tor_vfs::Install;

fn main() {
    let root = std::env::var("OPENHERO_GAME_DIR")
        .ok()
        .map(PathBuf::from)
        .or_else(Install::find)
        .expect("no game install found; set OPENHERO_GAME_DIR");
    let install = Install::open(&root).expect("the install opens");
    let catalog = PrototypeCatalog::new(&install);
    let started = Instant::now();
    let cast = SceneCast::read(&install, &catalog);
    println!("cast {:?} read in {:?}", cast.len(), started.elapsed());
    let asked: Vec<String> = std::env::args().skip(1).collect();
    if !asked.is_empty() {
        for record in asked {
            let kept = cast.keeps(&install, &catalog, &record, None, None);
            println!("{record}: {kept:?}");
        }
        return;
    }
    let mut groups: BTreeMap<(bool, Option<Kept>), Vec<String>> = BTreeMap::new();
    for record in catalog.names_starting_with("npc.") {
        let kept = cast.keeps(&install, &catalog, &record, None, None);
        let mob = record.contains(".mob.") || record.contains(".enemy.");
        groups.entry((mob, kept)).or_default().push(record);
    }
    for ((mob, kept), records) in &groups {
        let what = if *mob { "enemies" } else { "others" };
        println!("{what} {kept:?}: {}", records.len());
        for record in records.iter().step_by((records.len() / 4).max(1)).take(4) {
            println!("    {record}");
        }
    }
}
