//! `tor planet <name>`: every check that can be made of one planet, in one
//! report. It covers the planet's missions and their tasks, the conversations
//! they and the planet's characters use, the characters and objects its rooms
//! place, and the scripts its trigger volumes run.
//!
//! No record lists a planet's areas. A mission's name says which planet it
//! belongs to (`qst.location.tython.…`) and its tasks say which areas they are
//! in, so an area is taken to be a planet's when that planet's missions have
//! more tasks in it than any other's. `--area` adds one by hand.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use swtor_story::hydra;
use swtor_story::quests::{Mission, Missions};
use swtor_world::catalog::PrototypeCatalog;
use tor_vfs::Install;

use crate::content::{self, Content};
use crate::json;
use crate::reachability::{
    self, AreaRead, Areas, Evidence, Item, State, fingerprint, is_test, list_lines, of_kind,
    reasons, settle_ids, tally, tally_json,
};

/// The planet a mission's name puts it on.
fn folder(name: &str) -> Option<&str> {
    let parts: Vec<&str> = name.split('.').collect();
    let at = match parts.get(1) {
        Some(&"location" | &"daily_area" | &"dynamic_events") => 2,
        Some(&"exp") => 3,
        _ => return None,
    };
    // The last part is the mission itself, never a planet.
    parts.get(at).copied().filter(|_| parts.len() > at + 1)
}

/// The folders beside the planets' that hold missions of a kind and not of a
/// place.
const NOT_PLANETS: [&str; 23] = [
    "achievement",
    "breadcrumbs",
    "conquest",
    "data_holocron",
    "empire",
    "epilogue",
    "flashpoint",
    "forged_alliances",
    "galactic_events",
    "heroic_daily",
    "intro",
    "masters_of_the_force",
    "open_world",
    "open_worlds",
    "operations",
    "priority",
    "pvp",
    "republic",
    "support",
    "systems",
    "taxi",
    "universal",
    "uprising",
];

/// Whether a folder is a planet's, or that of another place such as the fleet.
/// The seasons' folders start with their number (`01_dailies`).
fn is_place(folder: &str) -> bool {
    !folder.starts_with(|c: char| c.is_ascii_digit()) && !NOT_PLANETS.contains(&folder)
}

/// `Ord Mantell` as the data writes it.
fn planet_name(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace([' ', '-'], "_")
}

/// The areas in which `planet`'s missions have more tasks than any other
/// planet's, or as many.
fn areas_of(missions: &Missions, planet: &str) -> BTreeSet<u64> {
    let mut tasks: BTreeMap<u64, BTreeMap<&str, usize>> = BTreeMap::new();
    for m in missions.iter().filter(|m| !is_test(&m.name)) {
        let Some(on) = folder(&m.name) else {
            continue;
        };
        for area in m
            .steps
            .iter()
            .flat_map(|s| &s.tasks)
            .filter_map(|t| t.area)
            .filter(|a| *a != 0)
        {
            *tasks.entry(area).or_default().entry(on).or_default() += 1;
        }
    }
    tasks
        .into_iter()
        .filter(|(_, planets)| {
            let most = planets.values().max().copied().unwrap_or(0);
            planets.get(planet).is_some_and(|n| *n == most)
        })
        .map(|(area, _)| area)
        .collect()
}

/// What an area's trigger volumes run: each script or phase by name, and how
/// many volumes carry it.
#[derive(Default)]
struct Volumes {
    scripts: BTreeMap<String, usize>,
    phases: BTreeMap<String, usize>,
}

/// Everything the report shows.
struct Report {
    planet: String,
    areas: Vec<AreaRead>,
    items: Vec<Item>,
    unreadable: usize,
}

/// The kinds of row, by the start of their ids, and what the table calls them.
const KINDS: [(&str, &str); 7] = [
    ("mission:", "missions"),
    ("task:", "tasks"),
    ("conversation:", "conversations"),
    ("creature:", "characters"),
    ("placeable:", "objects"),
    ("trigger:", "script triggers"),
    ("phase:", "phase gateways"),
];

/// One row for each different character or object an area places. Spawners that
/// share a name are one row, because their records come out the same.
fn spawner_items(area: u64, content: &Content) -> Vec<Item> {
    let mut found: BTreeMap<String, (usize, Item)> = BTreeMap::new();
    for row in &content.rows {
        let kind = if row.creature {
            "creature"
        } else {
            "placeable"
        };
        let id = format!("{kind}:{area}:{}", row.name);
        let (count, item) = found.entry(id.clone()).or_insert_with(|| {
            let mut item = Item::new(id, 0);
            item.area = Some(format!("area:{area}"));
            (0, item)
        });
        *count += 1;
        match &row.head {
            Ok(_) => {
                item.how.insert("head".into());
            }
            // Beasts and droids have no head of their own, so this alone does
            // not say that something is wrong.
            Err(_) if row.creature => {
                item.unknown.insert("no head was found".into());
            }
            Err(_) => {}
        }
        if let Some(name) = &row.conversation {
            item.how.insert(format!("talks: {name}"));
        }
    }
    found
        .into_values()
        .map(|(count, mut item)| {
            item.data = fingerprint(format!("{} {count}", item.id).as_bytes());
            if item.how.contains("head") {
                item.unknown.clear();
            }
            if !item.unknown.is_empty() {
                item.state = State::Unchecked;
            }
            item
        })
        .collect()
}

/// One row for each different script or phase the area's volumes name.
/// `has_record` tells whether there is a phase record of a full name.
fn volume_items(
    area: u64,
    volumes: &Volumes,
    ev: &Evidence,
    has_record: &dyn Fn(&str) -> bool,
) -> Vec<Item> {
    let new = |kind: &str, name: &str, count: usize| {
        let id = format!("{kind}:{area}:{name}");
        let data = fingerprint(format!("{id} {count}").as_bytes());
        let mut item = Item::new(id, data);
        item.area = Some(format!("area:{area}"));
        item
    };
    let scripts = volumes.scripts.iter().map(|(name, count)| {
        let mut item = new("trigger", name, *count);
        item.problems = ev.script_problems(name);
        item.state = if item
            .problems
            .iter()
            .any(|p| *p == format!("script missing: {name}"))
        {
            State::Missing
        } else if item.problems.is_empty() {
            State::Ok
        } else {
            State::Gap
        };
        item
    });
    let phases = volumes.phases.iter().map(|(name, count)| {
        let mut item = new("phase", name, *count);
        // A volume carries its phase's name without `phs.`.
        let full = name.starts_with("phs.");
        if has_record(name) || (!full && has_record(&format!("phs.{name}"))) {
            item.state = State::Ok;
        } else if full {
            item.state = State::Missing;
            item.problems.insert("phase has no record".into());
        } else {
            // Deadly falls, campfires and the like have volumes as well.
            item.state = State::Unchecked;
            item.unknown
                .insert("the volume names no phase record".into());
        }
        item
    });
    scripts.chain(phases).collect()
}

impl Report {
    fn lines(&self, limit: usize) -> Vec<String> {
        let mut out = vec![format!("{}: {} areas", self.planet, self.areas.len())];
        out.extend(self.areas.iter().map(|a| format!("  {}  {}", a.id, a.name)));
        out.push(format!(
            "{:<16}{:>8}{:>8}{:>8}{:>11}{:>9}",
            "", "total", "ok", "gap", "unchecked", "missing"
        ));
        for (kind, name) in KINDS {
            let [ok, gap, unchecked, missing] = tally(of_kind(&self.items, kind));
            out.push(format!(
                "{name:<16}{:>8}{ok:>8}{gap:>8}{unchecked:>11}{missing:>9}",
                ok + gap + unchecked + missing
            ));
        }
        out.push(
            "ok has all it needs; gap works with something missing; unchecked could not be told; \
             missing cannot be found or finished"
                .into(),
        );
        out.push("reasons, by the number of rows:".into());
        out.extend(
            reasons(self.items.iter().filter(|i| !i.id.starts_with("mission:")))
                .into_iter()
                .map(|(reason, n)| format!("  {n:>6}  {reason}")),
        );
        let missing: Vec<&Item> = of_kind(&self.items, "task:")
            .filter(|i| i.state == State::Missing)
            .collect();
        out.extend(list_lines("tasks that cannot be finished", &missing, limit));
        out
    }

    /// Names, ids and counts, in the shape `tor diff` reads.
    fn json(&self, head: &str) -> String {
        let areas: Vec<String> = self
            .areas
            .iter()
            .map(|a| format!("{{\"id\":\"{}\",\"name\":{}}}", a.id, json::str(&a.name)))
            .collect();
        let counts: Vec<String> = KINDS
            .iter()
            .map(|(kind, name)| {
                format!(
                    "{}:{}",
                    json::str(name),
                    tally_json(tally(of_kind(&self.items, kind)))
                )
            })
            .collect();
        let items: Vec<String> = self.items.iter().map(Item::json).collect();
        format!(
            "{{{head},\"unreadable\":{},\"areas\":[{}],\"counts\":{{{}}},\"items\":[{}]}}",
            self.unreadable,
            areas.join(","),
            counts.join(","),
            items.join(",\n")
        )
    }
}

fn collect(install: &Install, planet: &str, extra: &[u64], lang: &str) -> Result<Report, String> {
    let catalog = PrototypeCatalog::new(install);
    let missions = Missions::load(install, &catalog, reachability::RULES_LANG);
    let known: BTreeSet<&str> = missions
        .iter()
        .filter(|m| !is_test(&m.name))
        .filter_map(|m| folder(&m.name))
        .collect();
    if !known.contains(planet) {
        return Err(format!(
            "no mission is on a planet named {planet}; the missions name {}",
            known
                .into_iter()
                .filter(|folder| is_place(folder))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let own: BTreeSet<u64> = areas_of(&missions, planet)
        .into_iter()
        .filter(|a| reachability::area_is_here(install, *a))
        .chain(extra.iter().copied())
        .collect();
    let on_planet = |m: &Mission| {
        !is_test(&m.name)
            && (folder(&m.name) == Some(planet) || m.own_area().is_some_and(|a| own.contains(&a)))
    };
    // The areas its missions send the player on to are read as well, so that a
    // target on the fleet is found. Only the planet's own get rows.
    let wanted: BTreeSet<u64> = missions
        .iter()
        .filter(|m| on_planet(m))
        .flat_map(|m| m.steps.iter().flat_map(|s| &s.tasks))
        .filter_map(|t| t.area)
        .filter(|a| *a != 0)
        .chain(own.iter().copied())
        .collect();

    let index = swtor_world::appearance::head_index(install).ok();
    let mut contents: HashMap<u64, (Content, Volumes)> = HashMap::new();
    let gathered = reachability::gather(
        install,
        &catalog,
        &missions,
        lang,
        &Areas::Only(wanted),
        &mut |parsed| {
            let Some(id) = parsed
                .area_id
                .parse::<u64>()
                .ok()
                .filter(|id| own.contains(id))
            else {
                return;
            };
            let mut volumes = Volumes::default();
            for trigger in hydra::area_triggers(parsed) {
                *volumes.scripts.entry(trigger.script).or_default() += 1;
            }
            for phase in hydra::phase_triggers(parsed) {
                *volumes.phases.entry(phase.name).or_default() += 1;
            }
            let content = content::collect_from(install, &catalog, index.as_ref(), parsed);
            contents.insert(id, (content, volumes));
        },
    );
    let ev = &gathered.evidence;

    let mut items = reachability::mission_items(&missions, ev, on_planet);
    let quests: HashSet<u64> = missions
        .iter()
        .filter(|m| on_planet(m))
        .map(|m| m.id)
        .collect();
    let phases: HashSet<String> = catalog
        .names_starting_with("phs.")
        .into_iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let mut conversations = ev.talk.about(&quests);
    for (area, (content, volumes)) in &contents {
        conversations.extend(content.rows.iter().filter_map(|r| r.conversation.clone()));
        items.extend(spawner_items(*area, content));
        items.extend(volume_items(*area, volumes, ev, &|name| {
            phases.contains(&name.to_ascii_lowercase())
        }));
    }
    items.extend(conversations.iter().map(|name| ev.talk.item(name)));
    // Every area read gets a row: `tor diff` looks up the area of a task there.
    items.extend(gathered.areas.iter().map(AreaRead::item));
    settle_ids(&mut items);
    Ok(Report {
        planet: planet.to_string(),
        areas: gathered
            .areas
            .into_iter()
            .filter(|a| own.contains(&a.id))
            .collect(),
        items,
        unreadable: missions.unreadable,
    })
}

/// The report, printed; exits non-zero when no mission names the planet.
pub fn show(
    install: &Install,
    planet: &str,
    extra: &[u64],
    lang: &str,
    as_json: bool,
    limit: usize,
) {
    match collect(install, &planet_name(planet), extra, lang) {
        Ok(report) if as_json => println!(
            "{}",
            report.json(&reachability::head_json(
                install,
                "planet",
                Some(&report.planet),
                lang
            ))
        ),
        Ok(report) => {
            for line in report.lines(limit) {
                println!("{line}");
            }
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::Row;
    use swtor_story::quests::{MissionStep, MissionTask};

    fn mission(id: u64, name: &str, areas: &[u64]) -> Mission {
        Mission {
            id,
            name: name.into(),
            steps: vec![MissionStep {
                branch: 1,
                number: 1,
                tasks: areas
                    .iter()
                    .map(|area| MissionTask {
                        area: Some(*area),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_missions_name_gives_its_planet() {
        assert_eq!(folder("qst.location.tython.class.a.one"), Some("tython"));
        assert_eq!(folder("qst.exp.01.bothawui.one"), Some("bothawui"));
        assert_eq!(folder("qst.location.one"), None);
        assert_eq!(folder("qst.companion.republic.one"), None);
        assert_eq!(planet_name(" Ord Mantell"), "ord_mantell");
    }

    #[test]
    fn folders_of_other_kinds_are_no_places() {
        for name in ["tython", "ord_mantell", "fleet", "station_256"] {
            assert!(is_place(name), "{name}");
        }
        for name in ["01", "02_uprisings", "support", "universal"] {
            assert!(!is_place(name), "{name}");
        }
    }

    #[test]
    fn an_area_goes_to_the_planet_with_the_most_tasks_in_it() {
        let missions = Missions::from_list(vec![
            mission(1, "qst.location.tython.a", &[10, 10, 20]),
            mission(2, "qst.location.coruscant.b", &[20, 20, 10]),
            mission(3, "qst.test.tython.c", &[30]),
        ]);
        assert_eq!(areas_of(&missions, "tython"), BTreeSet::from([10]));
        assert_eq!(areas_of(&missions, "coruscant"), BTreeSet::from([20]));
    }

    fn row(name: &str, creature: bool, head: bool, conversation: Option<&str>) -> Row {
        Row {
            name: name.into(),
            creature,
            head: if head {
                Ok("head.gr2".into())
            } else {
                Err("no head resolved".into())
            },
            conversation: conversation.map(str::to_string),
            voiced: false,
        }
    }

    #[test]
    fn spawners_that_share_a_name_are_one_row() {
        let content = Content {
            area: "test".into(),
            rows: vec![
                row("guard", true, true, Some("cnv.guard")),
                row("guard", true, true, Some("cnv.guard")),
                row("beast", true, false, None),
                row("door", false, false, None),
            ],
            problems: BTreeSet::new(),
        };
        let items = spawner_items(7, &content);
        let states: Vec<(&str, State)> = items.iter().map(|i| (i.id.as_str(), i.state)).collect();
        assert_eq!(
            states,
            [
                ("creature:7:beast", State::Unchecked),
                ("creature:7:guard", State::Ok),
                ("placeable:7:door", State::Ok),
            ]
        );
        assert!(items[1].how.contains("talks: cnv.guard"));
    }

    #[test]
    fn a_volume_whose_script_or_phase_is_not_there_is_missing() {
        let volumes = Volumes {
            scripts: BTreeMap::from([("hyd.gone".to_string(), 2)]),
            phases: BTreeMap::from([
                ("a_door".to_string(), 1),
                ("campfire".to_string(), 1),
                ("phs.gone".to_string(), 1),
                ("phs.here".to_string(), 1),
            ]),
        };
        let items = volume_items(7, &volumes, &Evidence::default(), &|n| {
            n == "phs.here" || n == "phs.a_door"
        });
        let states: Vec<State> = items.iter().map(|i| i.state).collect();
        assert_eq!(
            states,
            [
                State::Missing,
                State::Ok,
                State::Unchecked,
                State::Missing,
                State::Ok
            ]
        );
    }

    #[test]
    fn the_table_and_the_json_hold_the_same_counts() {
        let mut item = Item::new("task:qst.a#1.1".into(), 1);
        item.state = State::Missing;
        item.problems.insert("target has no record: 1".into());
        let report = Report {
            planet: "tython".into(),
            areas: vec![],
            items: vec![item],
            unreadable: 0,
        };
        let lines = report.lines(10);
        assert!(
            lines
                .iter()
                .any(|l| l.split_whitespace().collect::<Vec<_>>()
                    == ["tasks", "1", "0", "0", "0", "1"]),
            "{lines:?}"
        );
        let json = report.json("\"report\":\"planet\"");
        assert!(
            json.contains(r#""tasks":{"ok":0,"gap":0,"unchecked":0,"missing":1}"#),
            "{json}"
        );
    }
}
