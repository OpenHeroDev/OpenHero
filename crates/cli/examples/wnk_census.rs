//! A census of the elevator panels in every area the GOM lists: each
//! panel's package, whether its floors match its script's floor events,
//! whether each floor's "Teleport To" names a marker the area places, and
//! whether each floor's panel is placed in the area.
//!
//! cargo run --release -p cli --example wnk_census -- [--detail] [<area id> …]
//!
//! With no ids it walks every area. `--detail` prints each panel's floors.

use std::collections::{BTreeMap, HashMap, HashSet};

use swtor_story::hydra::Script;
use swtor_world::elevators;

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let detail = std::env::args().any(|a| a == "--detail");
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
    let packages = elevators::read_packages(&source);
    println!("{} packages", packages.len());
    let mut totals: BTreeMap<&str, usize> = BTreeMap::new();
    let mut problems: Vec<String> = Vec::new();
    // Every action name in a lift's floor events, with how often it is used.
    let mut action_names: BTreeMap<String, usize> = BTreeMap::new();
    for id in &ids {
        let Ok(parsed) = swtor_world::areas::ParsedArea::read(&install, id) else {
            continue;
        };
        let spawners = swtor_world::spawners::area_spawners_from(&parsed).1;
        let infos = swtor_story::placeables::placeable_infos(&source, &spawners);
        let named = elevators::markers(&parsed);
        let notes = swtor_world::map_notes::load(&install, &catalog, id);
        let area = names.get(id).cloned().unwrap_or_default();
        // Every "Teleport To" of every panel's floor events, resolved.
        let args: Vec<String> = infos
            .iter()
            .filter(|i| i.elevator_package.is_some())
            .filter_map(|i| i.script.as_deref())
            .flat_map(|s| s.events.iter())
            .filter(|e| elevators::floor_of_event(&e.name).is_some())
            .flat_map(|e| e.groups.iter().flat_map(|g| g.actions.iter()))
            .filter(|a| a.name.eq_ignore_ascii_case("Teleport To"))
            .map(|a| a.arg.clone())
            .collect();
        let markers =
            elevators::resolve_targets(&parsed, &named, &notes, args.iter().map(String::as_str));
        // One line per distinct (record, package) in the area.
        let mut seen: HashSet<(String, i64)> = HashSet::new();
        let mut placed: HashMap<(String, i64), usize> = HashMap::new();
        for info in &infos {
            if let Some(p) = info.elevator_package {
                *placed.entry((info.record.clone(), p)).or_default() += 1;
            }
        }
        for info in &infos {
            let Some(pid) = info.elevator_package else {
                continue;
            };
            if !seen.insert((info.record.clone(), pid)) {
                continue;
            }
            *totals.entry("panel records").or_default() += 1;
            let Some(package) = packages.get(&pid) else {
                *totals.entry("package missing").or_default() += 1;
                problems.push(format!(
                    "{id} [{area}] {}: package {pid} not in the table",
                    info.record
                ));
                continue;
            };
            let Some(script) = info.script.as_deref() else {
                *totals.entry("no script").or_default() += 1;
                problems.push(format!("{id} [{area}] {}: no script", info.record));
                continue;
            };
            // A package whose floors never move the player (a jukebox's
            // songs) is no lift.
            let moves = script
                .events
                .iter()
                .filter(|e| elevators::floor_of_event(&e.name).is_some())
                .flat_map(|e| e.groups.iter().flat_map(|g| g.actions.iter()))
                .any(|a| {
                    let n = a.name.to_ascii_lowercase();
                    n == "teleport to" || n.starts_with("travel to")
                });
            if !moves {
                *totals
                    .entry("not a lift (no floor moves the player)")
                    .or_default() += 1;
                if detail {
                    println!(
                        "{id} [{area}] {} ({}): not a lift",
                        info.record, script.name
                    );
                }
                continue;
            }
            for e in script
                .events
                .iter()
                .filter(|e| elevators::floor_of_event(&e.name).is_some())
            {
                for a in e.groups.iter().flat_map(|g| g.actions.iter()) {
                    *action_names.entry(a.name.clone()).or_default() += 1;
                }
            }
            let events: Vec<usize> = script
                .events
                .iter()
                .filter_map(|e| elevators::floor_of_event(&e.name))
                .collect();
            let most = events.iter().copied().max().unwrap_or(0);
            if most != package.floors.len() || events.len() != package.floors.len() {
                *totals.entry("floor count differs").or_default() += 1;
                problems.push(format!(
                    "{id} [{area}] {} ({}): package has {} floors, script has floor events {:?}",
                    info.record,
                    script.name,
                    package.floors.len(),
                    events
                ));
            } else {
                *totals.entry("floor count matches").or_default() += 1;
            }
            let panel_ids: HashSet<u64> = package.floors.iter().filter_map(|f| f.panel).collect();
            let places = elevators::instance_places(&parsed, &panel_ids);
            let copies = placed
                .get(&(info.record.clone(), pid))
                .copied()
                .unwrap_or(0);
            if detail {
                println!(
                    "{id} [{area}] {} ({}) package {pid}: {} floors, {copies} placed",
                    info.record,
                    script.name,
                    package.floors.len()
                );
            }
            for (i, floor) in package.floors.iter().enumerate() {
                let n = i + 1;
                let event = elevators::floor_event(n);
                let actions = floor_actions(script, &event);
                let mut teleports = 0;
                for (name, arg) in &actions {
                    if name.eq_ignore_ascii_case("Teleport To") {
                        teleports += 1;
                        let key = arg.trim().to_ascii_lowercase();
                        if markers.contains_key(&key) {
                            let kind = match elevators::target_of(arg) {
                                Some(elevators::Target::Instance(_)) => {
                                    "teleport marker found (wb id)"
                                }
                                Some(elevators::Target::MapNote(_)) => {
                                    "teleport marker found (map note)"
                                }
                                _ => "teleport marker found (name)",
                            };
                            *totals.entry(kind).or_default() += 1;
                        } else {
                            *totals.entry("teleport marker missing").or_default() += 1;
                            problems.push(format!(
                                "{id} [{area}] {} floor {n}: no marker {arg}",
                                info.record
                            ));
                        }
                    }
                }
                let travels = actions
                    .iter()
                    .filter(|(name, _)| name.to_ascii_lowercase().starts_with("travel to"))
                    .count();
                if teleports == 0 && travels == 0 {
                    *totals
                        .entry("floor without teleport or travel")
                        .or_default() += 1;
                }
                let panel_here = floor.panel.and_then(|p| places.get(&p));
                if panel_here.is_some() {
                    *totals.entry("floor panel placed here").or_default() += 1;
                } else {
                    *totals.entry("floor panel not here").or_default() += 1;
                }
                if detail {
                    let summary: Vec<String> = actions
                        .iter()
                        .map(|(name, arg)| format!("{name} {arg}"))
                        .collect();
                    let marker = actions
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("Teleport To"))
                        .and_then(|(_, arg)| markers.get(&arg.trim().to_ascii_lowercase()));
                    println!(
                        "  floor {n}: name id {:?}, panel {:?} at {:?}; marker {:?}; actions {summary:?}",
                        floor.name_string,
                        floor.panel.map(|p| format!("{p:#x}")),
                        panel_here,
                        marker.map(|m| (m.at, m.facing)),
                    );
                }
            }
        }
    }
    println!("totals:");
    for (k, v) in &totals {
        println!("  {k}: {v}");
    }
    println!("floor event actions:");
    for (k, v) in &action_names {
        println!("  {k}: {v}");
    }
    println!("problems ({}):", problems.len());
    for p in &problems {
        println!("  {p}");
    }
}

/// Every action of every group of a script's event, as (name, argument),
/// with the actions of the events it calls by "Execute Hydra Script" left
/// as calls.
fn floor_actions(script: &Script, event: &str) -> Vec<(String, String)> {
    script
        .event_named(event)
        .map(|e| {
            e.groups
                .iter()
                .flat_map(|g| g.actions.iter())
                .map(|a| (a.name.clone(), a.arg.clone()))
                .collect()
        })
        .unwrap_or_default()
}
