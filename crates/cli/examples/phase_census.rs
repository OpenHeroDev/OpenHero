//! Which records mission steps show or hide: how many are shown by some
//! step (and so exist only while a mission shows them), and those whose
//! only showing is a mission's first step, or whose names look like
//! services (vendors, trainers, taxis), for checking the phasing rule.
//!
//! cargo run --release -p cli --example phase_census -- [name part]

use std::collections::BTreeMap;

fn main() {
    let want = std::env::args().nth(1).unwrap_or_default();
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let missions = swtor_story::quests::Missions::load(&install, &catalog, "en-us");
    // Record -> (mission, branch, step, shown) for every naming.
    let mut uses: BTreeMap<u64, Vec<(String, i64, i64, bool)>> = BTreeMap::new();
    for m in missions.iter() {
        for s in &m.steps {
            for &(id, shown) in &s.phases {
                uses.entry(id)
                    .or_default()
                    .push((m.name.clone(), s.branch, s.number, shown));
            }
        }
    }
    let names = catalog.names_by_ids(&install, uses.keys().copied());
    let (mut shown_any, mut only_hidden, mut first_only) = (0, 0, 0);
    for (id, list) in &uses {
        let name = names
            .get(id)
            .cloned()
            .unwrap_or_else(|| format!("{id:016x}"));
        let shows: Vec<_> = list.iter().filter(|u| u.3).collect();
        if shows.is_empty() {
            only_hidden += 1;
            continue;
        }
        shown_any += 1;
        let first = shows.iter().all(|u| u.1 == 1 && u.2 == 1);
        if first {
            first_only += 1;
        }
        let service = [
            "vendor",
            "trainer",
            "taxi",
            "mailbox",
            "medcenter",
            "hearth",
        ]
        .iter()
        .any(|w| name.contains(w));
        if (!want.is_empty() && name.contains(&want)) || (want.is_empty() && (first || service)) {
            println!(
                "{name}: {}{}",
                if first { "FIRST-STEP-ONLY " } else { "" },
                shows
                    .iter()
                    .map(|u| format!("{} b{} s{}", u.0, u.1, u.2))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    println!(
        "{} records phased: {shown_any} shown by some step, {only_hidden} only hidden; {first_only} shown only by a first step",
        uses.len()
    );
}
