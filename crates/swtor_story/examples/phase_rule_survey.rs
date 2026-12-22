//! Two readings of a mission step's spawner list (`0x4000_000a_731c_d8be`),
//! compared over every mission in the install:
//! - carried: a record keeps the flag of the last step up to the current one
//!   that names it;
//! - step: the current step's flag, else the record's own default
//!   (`spnAutoStart`; an encounter: any of its slots' spawners auto-starts).
//!
//! For each it counts the steps where a spawner the step's own task targets
//! is hidden, and where two shown spawners of one mission place the same
//! NPC. Prints the records where the two differ for missions named on the
//! command line.
//!
//! Run: `OPENHERO_GAME_DIR=<install> cargo run -p swtor_world --release
//! --example phase_rule_survey -- [qst name part]...`

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use fmt_swtor::gom::fields::{Fields, Value};
use swtor_world::catalog::PrototypeCatalog;
use swtor_story::quests::{MapTarget, Mission, Missions};
use tor_vfs::Install;

const AUTO_START: u64 = 0x4000_0000_293d_be27;
const ENTITY_LIST: u64 = 0x4000_0002_aa61_0ec0;
const ENTITY_FQN: u64 = 0x4000_0049_b78d_6eec;
const ENCOUNTER_SLOT_PROTO: u64 = 0x4000_0006_5f88_74e4;

fn get(f: &[fmt_swtor::gom::fields::Field], id: u64) -> Option<&Value> {
    f.iter().find(|x| x.id == id).map(|x| &x.value)
}

struct Record {
    name: String,
    default: Option<bool>,
    npc: Option<String>,
}

fn main() {
    let root = std::env::var("OPENHERO_GAME_DIR")
        .ok()
        .map(PathBuf::from)
        .or_else(Install::find)
        .expect("set OPENHERO_GAME_DIR");
    let install = Install::open(&root).expect("install");
    let catalog = PrototypeCatalog::new(&install);
    let missions = Missions::load(&install, &catalog, "en-us");
    let wanted: Vec<String> = std::env::args().skip(1).collect();
    let ids: HashSet<u64> = (0..)
        .map_while(|i| missions.by_index(i))
        .flat_map(|m| m.steps.iter())
        .flat_map(|s| s.phases.iter().map(|p| p.0))
        .collect();
    let mut records: HashMap<u64, Record> = HashMap::new();
    let fields_of =
        |id: u64| -> Option<(String, Fields)> { catalog.fields_and_name_by_id(&install, id).ok() };
    let spawner_auto = |f: &Fields| -> bool {
        get(&f.fields, AUTO_START).is_some_and(|v| matches!(v, Value::Bool(true)))
    };
    let spawner_npc = |f: &Fields| -> Option<String> {
        match get(&f.fields, ENTITY_LIST)? {
            Value::List(items) => items.iter().find_map(|i| match i {
                Value::Object(o) => match get(o, ENTITY_FQN) {
                    Some(Value::Str(s)) => Some(s.clone()),
                    _ => None,
                },
                _ => None,
            }),
            _ => None,
        }
    };
    for &id in &ids {
        let Some((name, f)) = fields_of(id) else {
            continue;
        };
        let (default, npc) = if name.starts_with("enc.") {
            let slots: Vec<u64> = match get(&f.fields, ENCOUNTER_SLOT_PROTO) {
                Some(Value::Map(m)) => m
                    .iter()
                    .filter_map(|(_, v)| match v {
                        Value::Ref(r) | Value::Ref2(r) => Some(*r),
                        _ => None,
                    })
                    .collect(),
                _ => vec![],
            };
            let autos: Vec<bool> = slots
                .iter()
                .filter_map(|s| fields_of(*s).map(|(_, f)| spawner_auto(&f)))
                .collect();
            ((!autos.is_empty()).then(|| autos.iter().any(|a| *a)), None)
        } else if name.starts_with("spn.") {
            (Some(spawner_auto(&f)), spawner_npc(&f))
        } else {
            (None, None)
        };
        records.insert(id, Record { name, default, npc });
    }
    let mut totals: BTreeMap<String, usize> = BTreeMap::new();
    let mut bump = |k: String| *totals.entry(k).or_default() += 1;
    for m in (0..).map_while(|i| missions.by_index(i)) {
        let named: HashSet<u64> = m
            .steps
            .iter()
            .flat_map(|s| s.phases.iter().map(|p| p.0))
            .collect();
        if named.is_empty() {
            continue;
        }
        let show = wanted.iter().any(|w| m.name.contains(w.as_str()));
        if show {
            println!("== {} ({})", m.name, m.label());
        }
        if show {
            for s in &m.steps {
                let list: Vec<String> = s
                    .phases
                    .iter()
                    .map(|(id, on)| {
                        let r = records.get(id);
                        format!(
                            "{}{}{}",
                            if *on { "+" } else { "-" },
                            r.map_or("?", |r| r.name.rsplit('.').next().unwrap_or("")),
                            match r.and_then(|r| r.default) {
                                Some(true) => "(auto)",
                                _ => "",
                            }
                        )
                    })
                    .collect();
                println!("  step b{} s{}: {}", s.branch, s.number, list.join(" "));
            }
        }
        for (i, s) in m.steps.iter().enumerate() {
            // Branch 1 only for the carried reading: a simple walk.
            let carried = |id: u64| -> Option<bool> {
                if s.branch != 1 {
                    return None;
                }
                m.steps[..=i]
                    .iter()
                    .filter(|x| x.branch == 1)
                    .rev()
                    .find_map(|x| x.phases.iter().find(|p| p.0 == id).map(|p| p.1))
            };
            let here = |id: u64| s.phases.iter().find(|p| p.0 == id).map(|p| p.1);
            let by_step = |id: u64| -> Option<bool> {
                here(id).or_else(|| records.get(&id).and_then(|r| r.default))
            };
            // Sticky hides: the current step's flag, else hidden if an
            // earlier step (branch 1) last named it hidden, else the default.
            let sticky = |id: u64| -> Option<bool> {
                here(id)
                    .or_else(|| (s.branch == 1 && carried(id) == Some(false)).then_some(false))
                    .or_else(|| records.get(&id).and_then(|r| r.default))
            };
            let mut diffs = vec![];
            for &id in &named {
                let (c, n) = (carried(id), by_step(id));
                if s.branch == 1 && c.unwrap_or(true) != n.unwrap_or(true) {
                    bump(format!(
                        "differ: carried {} / step {}",
                        c.map_or("-", |b| if b { "show" } else { "hide" }),
                        n.map_or("-", |b| if b { "show" } else { "hide" })
                    ));
                    diffs.push((id, c, n));
                }
            }
            // Targets hidden at their own step.
            for t in s.tasks.iter().flat_map(|t| &t.map_targets) {
                let MapTarget::Spawner { spawner, .. } = t else {
                    continue;
                };
                let Some((&id, _)) = records.iter().find(|(_, r)| &r.name == spawner) else {
                    continue;
                };
                if s.branch == 1 && carried(id) == Some(false) {
                    bump("target hidden, carried".into());
                    if show {
                        println!("  s{} target {spawner} hidden (carried)", s.number);
                    }
                }
                if s.branch == 1 && sticky(id) == Some(false) {
                    bump("target hidden, sticky".into());
                    if carried(id) != Some(false) && !m.name.starts_with("qst.test") {
                        println!("  STICKY {} s{} target {spawner} hidden", m.name, s.number);
                    }
                }
                if s.branch == 1 && by_step(id) == Some(false) {
                    bump("target hidden, step, branch 1".into());
                }
                if by_step(id) == Some(false) {
                    bump("target hidden, step".into());
                    if show || !m.name.starts_with("qst.test") && carried(id) != Some(false) {
                        println!("  s{} target {spawner} hidden (step)", s.number);
                    }
                }
            }
            // Two shown spawners placing one NPC.
            for (label, rule) in [("carried", 0), ("step", 1), ("sticky", 2)] {
                if rule != 1 && s.branch != 1 {
                    continue;
                }
                let mut by_npc: HashMap<&str, Vec<&str>> = HashMap::new();
                for &id in &named {
                    let shown = match rule {
                        0 => carried(id),
                        1 => by_step(id),
                        _ => sticky(id),
                    };
                    if shown != Some(true) {
                        continue;
                    }
                    if let Some(r) = records.get(&id)
                        && let Some(npc) = &r.npc
                    {
                        by_npc.entry(npc).or_default().push(&r.name);
                    }
                }
                for (npc, spawners) in by_npc.iter().filter(|(_, v)| v.len() > 1) {
                    bump(format!("two of one npc shown, {label}"));
                    if s.branch == 1 {
                        bump(format!("two of one npc shown, {label}, branch 1"));
                    }
                    let new_here = label == "sticky"
                        && !spawners.iter().all(|sp| {
                            records
                                .iter()
                                .find(|(_, r)| r.name == *sp)
                                .is_some_and(|(id, _)| carried(*id) == Some(true))
                        });
                    if show || (new_here && !m.name.starts_with("qst.test")) {
                        println!(
                            "  {} s{} {label}: {npc} x{}: {}",
                            m.name,
                            s.number,
                            spawners.len(),
                            spawners.join(", ")
                        );
                    }
                }
            }
            if show {
                for (id, c, n) in diffs {
                    let r = &records[&id];
                    println!(
                        "  s{} {}: carried {:?} step {:?} (default {:?})",
                        s.number, r.name, c, n, r.default
                    );
                }
            }
        }
    }
    let defaults = records.values().fold([0usize; 3], |mut a, r| {
        a[match r.default {
            Some(true) => 0,
            Some(false) => 1,
            None => 2,
        }] += 1;
        a
    });
    println!(
        "\nrecords phased: {} (auto-start {}, not {}, unknown {})",
        records.len(),
        defaults[0],
        defaults[1],
        defaults[2]
    );
    for (k, v) in &totals {
        println!("{v:7}  {k}");
    }
    let _ = Mission::default;
}
