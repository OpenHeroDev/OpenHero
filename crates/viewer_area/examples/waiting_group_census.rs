//! Lists every creature spawner and encounter that is not there when its area
//! opens, over every area of the install.
//!
//! The first part lists each record that does not start by itself, by class:
//! hidden from the start and brought by a script of the area, hidden and brought
//! by another script, hidden and brought by nothing found, or kept in sight and
//! why. The mission steps that phase a record come before all of this, so a
//! record that a mission names is marked with "phased by a mission".
//!
//! The second part lists the members of started groups that the rule would leave
//! out, and that OpenHero still shows: those that join later, and those whose
//! own spawner does not start. It also lists the records that cannot be read.
//!
//! The third part lists the hidden records whose people a mission asks for, when
//! nobody else of their kind is in sight in the area. Only a script of the area can bring
//! them. Each one is a person that a mission loses if that script does not run.
//!
//! Run: `OPENHERO_GAME_DIR=<install> cargo run -p viewer_area --release
//! --example waiting_group_census -- [part of an area's name or id]...`
//! `CENSUS_THREADS` sets the number of worker threads. The default is 6.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use sim::quests::Log;
use swtor_story::quests::Missions;
use swtor_world::arealist::{self, Area};
use swtor_world::areas::ParsedArea;
use swtor_world::catalog::{InstallSource, PrototypeCatalog, SpawnStart, spawn_start_from};
use swtor_world::spawners::{Spawner, SpawnerKind, area_spawners_from};
use tor_vfs::Install;
use viewer_area::area_stream::dormant::{brought_by, waiting_groups};

/// The lines of each class, and how many placed characters they stand for.
#[derive(Default)]
struct Lists(BTreeMap<String, (BTreeSet<String>, usize)>);

impl Lists {
    fn add(&mut self, class: &str, line: String, places: usize) {
        let (lines, total) = self.0.entry(class.to_string()).or_default();
        lines.insert(line);
        *total += places;
    }

    fn join(&mut self, other: Lists) {
        for (class, (lines, places)) in other.0 {
            let (all, total) = self.0.entry(class).or_default();
            all.extend(lines);
            *total += places;
        }
    }
}

struct Census {
    install: Install,
    catalog: PrototypeCatalog,
    missions: Missions,
    /// The scripts that bring each record, by its lower-case name.
    bringers: HashMap<String, Vec<String>>,
}

impl Census {
    fn people(&self, spawner: &Spawner) -> Vec<String> {
        self.catalog
            .spawned_records(&self.install, spawner)
            .unwrap_or_default()
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    }

    fn area(&self, area: &Area) -> Result<Lists, String> {
        let mut lists = Lists::default();
        let parsed = ParsedArea::read(&self.install, &area.id)?;
        let creatures: Vec<Spawner> = area_spawners_from(&parsed).1;
        let groups = waiting_groups(&parsed, &self.catalog, &self.install, &creatures);
        let creatures: Vec<Spawner> = creatures
            .into_iter()
            .filter(|s| s.kind == SpawnerKind::Creature)
            .collect();
        let mut places: HashMap<&str, usize> = HashMap::new();
        let mut spots: HashMap<String, HashSet<&str>> = HashMap::new();
        let mut seen: HashSet<(&str, &str)> = HashSet::new();
        for s in &creatures {
            *places.entry(&s.fqn).or_default() += 1;
            let slot = s.encounter.as_ref().map_or("", |e| e.slot.as_str());
            if seen.insert((s.fqn.as_str(), slot)) {
                for person in self.people(s) {
                    spots.entry(person).or_default().insert(&s.fqn);
                }
            }
        }

        let log = Log::default();
        let waiting: HashSet<&str> = groups.iter().map(|g| g.record.as_str()).collect();
        let hidden: HashSet<&str> = groups
            .iter()
            .filter(|g| g.kept.is_none() && !g.is_needed(|name| self.missions.asks_for(name)))
            .map(|g| g.record.as_str())
            .collect();
        for group in &groups {
            let record = group.record.as_str();
            let count = places.get(record).copied().unwrap_or(0);
            let phased = self.missions.phase(record, &log).is_some();
            let script = self.bringers.get(&record.to_ascii_lowercase());
            let needed = group.is_needed(|name| self.missions.asks_for(name));
            let class = match (group.kept, group.by_script, script) {
                (Some(kept), ..) => format!("kept in sight, {kept:?}"),
                _ if needed && !phased => "kept in sight, a mission needs it".to_string(),
                (None, true, _) => "hidden, brought by a script of the area".to_string(),
                (None, false, Some(_)) => "hidden, brought by another script".to_string(),
                (None, false, None) => "hidden, brought by nothing found".to_string(),
            };
            let mut line = format!("{}  {record}  x{count}", area.label());
            if phased {
                line.push_str("  phased by a mission");
            }
            if let Some(script) = script.and_then(|scripts| scripts.first()) {
                line.push_str("  by ");
                line.push_str(script);
            }
            lists.add(&class, line, count);
            if group.kept.is_some() || phased || needed {
                continue;
            }
            let lost: Vec<&str> = spots
                .iter()
                .filter(|(_, records)| {
                    records.contains(record) && records.iter().all(|r| hidden.contains(r))
                })
                .map(|(person, _)| person.as_str())
                .chain([record])
                .filter(|name| self.missions.asks_for(name))
                .collect();
            if !lost.is_empty() {
                let line = format!("{}  {record}  {}", area.label(), lost.join(", "));
                lists.add("a mission asks for hidden people", line, count);
            }
        }

        let source = InstallSource {
            catalog: &self.catalog,
            install: &self.install,
        };
        let mut starts: HashMap<(&str, &str), SpawnStart> = HashMap::new();
        let mut members: BTreeMap<(SpawnStart, &str, &str), usize> = BTreeMap::new();
        for s in &creatures {
            let slot = s.encounter.as_ref().map_or("", |e| e.slot.as_str());
            let start = *starts
                .entry((s.fqn.as_str(), slot))
                .or_insert_with(|| spawn_start_from(&source, s));
            if start != SpawnStart::Starts && !waiting.contains(s.fqn.as_str()) {
                *members.entry((start, s.fqn.as_str(), slot)).or_default() += 1;
            }
        }
        for ((start, record, slot), count) in members {
            let class = match start {
                SpawnStart::Unreadable => "in sight, a record cannot be read",
                SpawnStart::LaterWave => "in sight, a member that joins later",
                _ if record.contains(".companion.") => "in sight, a companion",
                _ => "in sight, a member whose spawner does not start",
            };
            let line = format!("{}  {record}  {slot}  x{count}", area.label());
            lists.add(class, line, count);
        }
        Ok(lists)
    }
}

fn main() {
    let started = std::time::Instant::now();
    let root = std::env::var("OPENHERO_GAME_DIR")
        .ok()
        .map(PathBuf::from)
        .or_else(Install::find)
        .expect("set OPENHERO_GAME_DIR");
    let install = Install::open(&root).expect("install");
    let catalog = PrototypeCatalog::new(&install);
    let missions = Missions::load(&install, &catalog, "en-us");
    let mut bringers: HashMap<String, Vec<String>> = HashMap::new();
    for (_, name, fields) in catalog.records_starting_with(&install, "hyd.") {
        for record in brought_by(&swtor_story::hydra::read(&name, &fields.fields)) {
            bringers.entry(record).or_default().push(name.clone());
        }
    }
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    let listed = arealist::listed(&arealist::path()).unwrap_or_default();
    let areas: Vec<Area> = arealist::catalog_with_gom(&install, &catalog, &listed)
        .into_iter()
        .filter(|a| wanted.is_empty() || wanted.iter().any(|w| a.label().contains(w.as_str())))
        .collect();
    let census = Census {
        install,
        catalog,
        missions,
        bringers,
    };

    let threads = std::env::var("CENSUS_THREADS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(6)
        .clamp(1, 9);
    let next = AtomicUsize::new(0);
    let all = Mutex::new(Lists::default());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(area) = areas.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let lists = census.area(area).unwrap_or_else(|problem| {
                        let mut lists = Lists::default();
                        lists.add(
                            "an area that cannot be read",
                            format!("{}  {problem}", area.label()),
                            0,
                        );
                        lists
                    });
                    all.lock().expect("no worker stopped").join(lists);
                }
            });
        }
    });

    let all = all.into_inner().expect("no worker stopped");
    for (class, (lines, _)) in &all.0 {
        println!("== {class}");
        for line in lines {
            println!("  {line}");
        }
    }
    println!("== totals over {} areas", areas.len());
    for (class, (lines, places)) in &all.0 {
        println!("  {class}: {} records, {places} places", lines.len());
    }
    eprintln!("took {:.0} s", started.elapsed().as_secs_f32());
}
