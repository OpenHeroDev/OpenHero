//! Which world-script events play a conversation: every `hyd.` record's
//! events, counted by event name and action, with a few examples each.
//! Optional name prefix narrows the records (`hyd.location.tython`).
//!
//! cargo run --release -p cli --example hyd_census -- [prefix]

use std::collections::BTreeMap;

fn main() {
    let prefix = std::env::args().nth(1).unwrap_or_else(|| "hyd.".into());
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let names: Vec<String> = catalog.names_starting_with(&prefix);
    let mut by: BTreeMap<(String, String), (usize, Vec<String>)> = BTreeMap::new();
    for name in &names {
        let Ok(fields) = catalog.fields_by_name(&install, name) else {
            continue;
        };
        let script = swtor_story::hydra::read(name, &fields.fields);
        for e in &script.events {
            let event = if e.name.starts_with("On Custom") {
                "On Custom:*".to_string()
            } else {
                e.name.clone()
            };
            for a in e.groups.iter().flat_map(|g| &g.actions) {
                if !a.name.contains("Conversation") {
                    continue;
                }
                let entry = by.entry((event.clone(), a.name.clone())).or_default();
                entry.0 += 1;
                if entry.1.len() < 4 && !entry.1.contains(name) {
                    entry.1.push(name.clone());
                }
            }
        }
    }
    println!("{} scripts", names.len());
    for ((event, action), (n, examples)) in by {
        println!("{n:6}  {event} / {action}");
        for x in examples {
            println!("          {x}");
        }
    }
}
