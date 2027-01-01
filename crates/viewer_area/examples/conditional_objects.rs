//! Lists the objects that the condition of their spawner keeps from a new
//! character, by the names of their spawners.
//!
//! The names come from the standard input, one on each line:
//!
//! `tor spawners <area> | grep placeable | grep -o 'spn[.a-z0-9_]*' | sort -u |
//! cargo run --release -p viewer_area --example conditional_objects [class] [level]`

use std::collections::{BTreeMap, HashMap};
use std::io::BufRead;

use swtor_combat_data::conditions::{Fact, PlayerContext, class_record};

fn main() {
    let mut args = std::env::args().skip(1);
    let class = args.next().unwrap_or_else(|| "jedi_knight".into());
    let level = args.next().and_then(|l| l.parse().ok()).unwrap_or(1);
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let republic = ["jedi_knight", "jedi_wizard", "trooper", "smuggler"].contains(&class.as_str());
    let player = PlayerContext {
        class_id: catalog.id_by_name(&install, &class_record(&class)),
        faction: Some(swtor_combat_data::conditions::faction_id(republic)),
        level,
        filled: vec![Fact::Effects, Fact::Events],
        ..Default::default()
    };
    let (mut ids, mut counts) = (HashMap::new(), [0usize; 3]);
    let mut hidden: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut unknown: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for name in std::io::stdin().lock().lines().map_while(Result::ok) {
        let name = name.trim().to_string();
        let Some(id) =
            viewer_area::area_stream::spawner_condition(&install, &catalog, &name, &mut ids)
        else {
            continue;
        };
        let condition = catalog.name_by_id(&install, id);
        let condition = condition.unwrap_or_else(|| format!("{id:016x}"));
        match swtor_combat_data::conditions::evaluate_by_id(&install, &catalog, id, &player) {
            Some(true) => counts[0] += 1,
            Some(false) => {
                counts[1] += 1;
                hidden.entry(condition).or_default().push(name);
            }
            None => {
                counts[2] += 1;
                unknown.entry(condition).or_default().push(name);
            }
        }
    }
    println!(
        "{class} at level {level}: {} shown, {} hidden, {} with a condition that has no answer",
        counts[0], counts[1], counts[2]
    );
    for (title, list) in [("hidden", hidden), ("no answer", unknown)] {
        for (condition, names) in list {
            println!("{title}\t{condition}\t{}\t{}", names.len(), names.join(" "));
        }
    }
}
