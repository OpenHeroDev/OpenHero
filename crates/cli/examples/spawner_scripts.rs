//! What the scripts attached to spawners do: how many spawners carry one,
//! where the record keeps it, and which commands run under each event.
//!
//! cargo run --release -p cli --example spawner_scripts

use std::collections::{BTreeMap, BTreeSet};

use fmt_swtor::gom::fields::{Field, Value};
use fmt_swtor::gom::known::SPN_HYDRA_SCRIPT;

fn deep(fields: &[Field], depth: usize, out: &mut Vec<(usize, u64)>) {
    for f in fields {
        if f.id == SPN_HYDRA_SCRIPT
            && let Value::Ref(id) | Value::Ref2(id) = f.value
            && id != 0
        {
            out.push((depth, id));
        }
        match &f.value {
            Value::Object(inner) => deep(inner, depth + 1, out),
            Value::List(items) => {
                for item in items {
                    if let Value::Object(inner) = item {
                        deep(inner, depth + 1, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let mut scripts: BTreeMap<u64, usize> = BTreeMap::new();
    let mut depths: BTreeMap<usize, usize> = BTreeMap::new();
    let mut spawners = 0;
    for (_, _, fields) in catalog.records_starting_with(&install, "spn.") {
        let mut found = vec![];
        deep(&fields.fields, 0, &mut found);
        spawners += usize::from(!found.is_empty());
        for (depth, id) in found {
            *depths.entry(depth).or_default() += 1;
            *scripts.entry(id).or_default() += 1;
        }
    }
    println!(
        "{spawners} spawners carry a script; depth of the field: {depths:?}; {} scripts",
        scripts.len()
    );
    let mut by_event: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut spelled: BTreeMap<String, usize> = BTreeMap::new();
    let mut scopes: BTreeMap<String, usize> = BTreeMap::new();
    let mut staged = BTreeSet::new();
    for (_, name, fields) in catalog.records_starting_with(&install, "hyd.") {
        let Some(id) = catalog.id_by_name(&install, &name) else {
            continue;
        };
        if !scripts.contains_key(&id) {
            continue;
        }
        let script = swtor_story::hydra::read(&name, &fields.fields);
        for event in &script.events {
            for action in &event.actions {
                *by_event
                    .entry(event.name.clone())
                    .or_default()
                    .entry(action.name.clone())
                    .or_default() += 1;
                if action.name == "Set Target" {
                    *spelled
                        .entry(
                            if action.arg.contains("npc.") {
                                "record"
                            } else {
                                "name"
                            }
                            .into(),
                        )
                        .or_default() += 1;
                }
                if action.name == "Play Appearance" {
                    staged.insert(name.clone());
                }
            }
        }
        for term in &script.toolbox {
            *scopes
                .entry(format!("{:?} {:?}", term.actor_type, term.search_scope))
                .or_default() += 1;
        }
    }
    for (event, actions) in &by_event {
        let mut list: Vec<_> = actions.iter().collect();
        list.sort_by(|a, b| b.1.cmp(a.1));
        println!(
            "{event}: {}",
            list.iter()
                .take(30)
                .map(|(a, n)| format!("{a} {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    shows(&install, &catalog, &scripts);
    println!(
        "set target by {spelled:?}\nplay appearance in {} scripts\n{scopes:?}",
        staged.len()
    );
}

/// The groups that only stage something to look at, and what they ask for.
fn shows(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    scripts: &BTreeMap<u64, usize>,
) {
    let core = [
        "set target",
        "play appearance",
        "set callback timer",
        "wait",
        "clear actions",
    ];
    let mut other: BTreeMap<String, usize> = BTreeMap::new();
    let mut tests: BTreeMap<String, usize> = BTreeMap::new();
    let mut args: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut weights: BTreeMap<String, usize> = BTreeMap::new();
    let (mut groups, mut plain) = (0, 0);
    let mut good = BTreeSet::new();
    for id in scripts.keys() {
        let Ok((name, fields)) = catalog.fields_and_name_by_id(install, *id) else {
            continue;
        };
        let script = swtor_story::hydra::read(&name, &fields.fields);
        for event in &script.events {
            for group in &event.groups {
                if !group
                    .actions
                    .iter()
                    .any(|a| !a.ignored && a.name == "Play Appearance")
                {
                    continue;
                }
                groups += 1;
                let mut only = true;
                for a in group.actions.iter().filter(|a| !a.ignored) {
                    let lower = a.name.to_ascii_lowercase();
                    if !core.contains(&lower.trim()) {
                        only = false;
                        *other.entry(a.name.clone()).or_default() += 1;
                    }
                    let form: String = if a.name == "Set Target" {
                        match (a.arg.contains('.'), &a.subject) {
                            (_, _) if a.arg.eq_ignore_ascii_case("object self") => {
                                "object self".into()
                            }
                            (true, _) => format!("{}.", a.arg.split('.').next().unwrap()),
                            _ => "name".into(),
                        }
                    } else if a.name == "Play Appearance" {
                        a.arg.split('.').take(3).collect::<Vec<_>>().join(".")
                    } else {
                        a.arg.clone()
                    };
                    *args
                        .entry(format!(
                            "{} subject:{}",
                            a.name,
                            a.subject
                                .as_ref()
                                .map_or(String::new(), |t| format!("{:?}", t.actor_type))
                        ))
                        .or_default()
                        .entry(form)
                        .or_default() += 1;
                }
                for c in group.conditions.iter().filter(|c| !c.ignored) {
                    let who = c
                        .subject
                        .as_ref()
                        .map_or("-".into(), |t| format!("{:?}", t.actor_type));
                    *tests
                        .entry(format!(
                            "{} {} {} not:{}",
                            who,
                            c.op,
                            if c.op.starts_with("Is In Combat") {
                                &c.value
                            } else {
                                ""
                            },
                            c.negated
                        ))
                        .or_default() += 1;
                    if !c.op.eq_ignore_ascii_case("is in combat") {
                        only = false;
                    }
                }
                *weights
                    .entry(format!(
                        "{} of {} groups: {:?}",
                        event.name,
                        event.groups.len(),
                        group.weight
                    ))
                    .or_default() += 1;
                if only {
                    plain += 1;
                    good.insert(name.clone());
                }
            }
        }
    }
    println!(
        "{groups} groups play an appearance, {plain} do nothing else, in {} scripts",
        good.len()
    );
    let top = |m: &BTreeMap<String, usize>, n: usize| {
        let mut l: Vec<_> = m.iter().collect();
        l.sort_by(|a, b| b.1.cmp(a.1));
        l.iter()
            .take(n)
            .map(|(a, n)| format!("{a} = {n}"))
            .collect::<Vec<_>>()
            .join("; ")
    };
    println!(
        "others: {}\ntests: {}\nweights: {}",
        top(&other, 25),
        top(&tests, 20),
        top(&weights, 25)
    );
    for (k, m) in &args {
        println!("{k}: {}", top(m, 14));
    }
}
