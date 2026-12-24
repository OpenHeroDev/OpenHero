//! Prints the events, condition groups and actions of each hydra script
//! (`hyd.…` record) whose name starts with the given prefix.
//!
//! cargo run --release -p cli --example hyd_dump -- <prefix> [<prefix> …]

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    if std::env::args().nth(1).as_deref() == Some("--travel") {
        // Every action whose name mentions travel, with its script and event.
        for (_, name, fields) in catalog.records_starting_with(&install, "hyd.") {
            let script = swtor_story::hydra::read(&name, &fields.fields);
            for e in &script.events {
                for g in &e.groups {
                    for a in &g.actions {
                        let lower = a.name.to_ascii_lowercase();
                        if lower.contains("travel")
                            || lower.contains("area")
                            || lower.contains("teleport")
                        {
                            println!("{}\t{}\t{}\t{}", a.name, name, e.name, a.arg);
                        }
                    }
                }
            }
        }
        return;
    }
    for prefix in std::env::args().skip(1) {
        let records = catalog.records_starting_with(&install, &prefix);
        for (_, name, fields) in records.into_iter().take(40) {
            let script = swtor_story::hydra::read(&name, &fields.fields);
            println!("== {name}");
            for e in &script.events {
                println!("  event {:?}", e.name);
                for (i, g) in e.groups.iter().enumerate() {
                    let conds: Vec<String> = g
                        .conditions
                        .iter()
                        .map(|c| {
                            format!(
                                "{} {} {}",
                                c.subject.as_ref().map_or("-", |t| t.name.as_str()),
                                c.op,
                                c.value
                            )
                        })
                        .collect();
                    println!(
                        "    group {i} if [{}]{}",
                        conds.join(if g.any { " or " } else { " and " }),
                        ""
                    );
                    for a in &g.actions {
                        println!(
                            "      {:?} {:?}{}",
                            a.name,
                            a.arg,
                            a.subject
                                .as_ref()
                                .map(|t| format!(" on {}", t.name))
                                .unwrap_or_default()
                        );
                    }
                }
            }
        }
    }
}
