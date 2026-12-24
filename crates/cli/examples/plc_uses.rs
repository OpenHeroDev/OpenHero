//! Each area's usable placeables with their interact ability and hydra
//! script, to find the doors that lead to another area.
//!
//! cargo run --release -p cli --example plc_uses -- [--all] [<area id> …]
//!
//! With no ids it walks every area the GOM lists and prints each distinct
//! (ability, script) pair once with a count and three examples. `--all`
//! prints every placeable instead.

use std::collections::BTreeMap;

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let all = std::env::args().any(|a| a == "--all");
    let mut ids: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("--"))
        .collect();
    let names: BTreeMap<String, String> =
        swtor_world::arealist::discover_from_gom(&install, &catalog)
            .into_iter()
            .map(|a| (a.id, a.name))
            .collect();
    if ids.is_empty() {
        ids = names.keys().cloned().collect();
    }
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let mut pairs: BTreeMap<(String, String), (usize, Vec<String>)> = BTreeMap::new();
    for id in &ids {
        let Ok(parsed) = swtor_world::areas::ParsedArea::read(&install, id) else {
            continue;
        };
        let spawners = swtor_world::spawners::area_spawners_from(&parsed).1;
        let area = names.get(id).cloned().unwrap_or_default();
        for info in swtor_story::placeables::placeable_infos(&source, &spawners) {
            let ability = info.use_ability.clone().unwrap_or_default();
            let script = info
                .script
                .as_ref()
                .map(|s| s.name.clone())
                .unwrap_or_default();
            if all {
                println!(
                    "{id} [{area}] {} at ({:.1}, {:.1}, {:.1}) ability {ability} script {script}",
                    info.record, info.position[0], info.position[1], info.position[2]
                );
                continue;
            }
            let e = pairs.entry((ability, script)).or_default();
            e.0 += 1;
            if e.1.len() < 3 {
                e.1.push(format!("{area}: {}", info.record));
            }
        }
    }
    for ((ability, script), (n, ex)) in pairs {
        println!(
            "{n:5} ability {ability:?} script {script:?}: {}",
            ex.join(" | ")
        );
    }
}
