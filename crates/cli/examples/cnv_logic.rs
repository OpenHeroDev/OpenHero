//! Prints each node of a conversation with what gates it and what it does:
//! its compiled condition, quest steps, the variable it sets, grants and
//! ends, with quest variables named.
//!
//! cargo run --release -p cli --example cnv_logic -- <cnv name>

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let missions = swtor_story::quests::Missions::load(&install, &catalog, "en-us");
    let name_of = |v: u64| -> String {
        let quest = swtor_story::talk::quest_of_variable(v);
        missions
            .get(quest)
            .and_then(|m| {
                m.variables
                    .iter()
                    .find(|(id, _)| *id == v)
                    .map(|(_, n)| format!("{}.{n}", m.name.rsplit('.').next().unwrap_or("")))
            })
            .unwrap_or_else(|| format!("{v:#x}"))
    };
    for want in &a {
        let (name, c) = catalog
            .find_conversation(&install, want)
            .expect("conversation");
        println!("{name}: starts {:?} links {:?}", c.root, c.links);
        for n in &c.nodes {
            let cond: Vec<String> = n
                .condition
                .iter()
                .map(|v| {
                    if *v > 0x1000 {
                        name_of(*v)
                    } else {
                        v.to_string()
                    }
                })
                .collect();
            let quests: Vec<String> = n
                .quests
                .iter()
                .map(|q| format!("{:x} flag {:?} steps {:x?}", q.quest, q.flag, q.steps))
                .collect();
            let action = n.action.as_ref().map(|(q, e)| {
                format!(
                    "{:x}: {:?}",
                    q,
                    e.iter()
                        .map(|v| if *v > 0x1000 {
                            name_of(*v)
                        } else {
                            v.to_string()
                        })
                        .collect::<Vec<_>>()
                )
            });
            println!(
                "  {} -> {:?} line {} cond {:?} quests {:?} action {:?} grants {:x?} ends {:x?} other {}",
                n.id,
                n.next,
                n.line.is_some(),
                cond,
                quests,
                action,
                n.grants,
                n.ends,
                n.other_conditions
            );
        }
    }
}
