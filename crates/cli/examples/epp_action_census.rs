//! Lists every action that appearance scripts (`epp.`) make the caster or the
//! target play, with how many scripts play it, and the combat results that
//! gate the steps that play it.
//!
//! cargo run --release -p cli --example epp_action_census -- [word ...]
//!
//! With words, it also prints every script that plays an action whose name
//! holds one of them, step by step.

use std::collections::{BTreeMap, BTreeSet};

use fmt_swtor::gom::epp;

/// `effAppCondition` 17 is `IfEffResult`; key 59 holds its results.
const IF_EFF_RESULT: i64 = 17;
const KEY_RESULTS: i64 = 59;

fn results_of(conds: &[epp::StepCondition]) -> Vec<String> {
    let mut out = Vec::new();
    for c in conds {
        let mut vals: Vec<i64> = c.int_values.clone();
        for (k, list) in &c.int_lists {
            if *k == KEY_RESULTS {
                vals.extend(list.iter().copied());
            }
        }
        let label = if c.kind == IF_EFF_RESULT {
            "result"
        } else {
            "cond"
        };
        out.push(format!(
            "{label}{}:{vals:?}",
            if c.kind == IF_EFF_RESULT {
                String::new()
            } else {
                c.kind.to_string()
            }
        ));
    }
    out
}

fn main() {
    let words: Vec<String> = std::env::args()
        .skip(1)
        .map(|w| w.to_ascii_lowercase())
        .collect();
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    let names = catalog.names_starting_with("epp.");
    // (who, overlay, action) -> (script count, gate labels with counts)
    let mut tally: BTreeMap<(String, bool, String), (usize, BTreeMap<String, usize>)> =
        BTreeMap::new();
    let mut scripts = 0usize;
    let mut detail = Vec::new();
    for name in &names {
        let Ok(fields) = catalog.fields_by_name(&install, name) else {
            continue;
        };
        let s = epp::read(&fields.fields);
        scripts += 1;
        let conds: BTreeMap<usize, &Vec<epp::StepCondition>> =
            s.step_conditions.iter().map(|(k, v)| (*k, v)).collect();
        let mut seen = BTreeSet::new();
        let mut hit = false;
        for a in &s.actions {
            let who = format!("{:?}", a.who);
            let key = (who.clone(), a.overlay, a.action.clone());
            let gate = conds
                .get(&a.step)
                .map(|c| results_of(c).join(" "))
                .unwrap_or_default();
            let e = tally.entry(key.clone()).or_default();
            if seen.insert(key) {
                e.0 += 1;
            }
            *e.1.entry(gate).or_default() += 1;
            if words
                .iter()
                .any(|w| a.action.to_ascii_lowercase().contains(w.as_str()))
            {
                hit = true;
            }
        }
        if hit {
            let mut lines = vec![format!("{name}")];
            for a in &s.actions {
                let gate = conds
                    .get(&a.step)
                    .map(|c| results_of(c).join(" "))
                    .unwrap_or_default();
                lines.push(format!(
                    "    step {} {:?}{} {} trigger {:?} {gate}",
                    a.step,
                    a.who,
                    if a.overlay { " overlay" } else { "" },
                    a.action,
                    a.trigger
                ));
            }
            detail.push(lines.join("\n"));
        }
    }
    println!(
        "{scripts} scripts, {} distinct (who, overlay, action)",
        tally.len()
    );
    for ((who, overlay, action), (n, gates)) in &tally {
        let g: Vec<String> = gates
            .iter()
            .map(|(k, v)| {
                if k.is_empty() {
                    format!("ungated x{v}")
                } else {
                    format!("[{k}] x{v}")
                }
            })
            .collect();
        println!(
            "{n:6}  {who}{} {action}  {}",
            if *overlay { " overlay" } else { "" },
            g.join(", ")
        );
    }
    if !detail.is_empty() {
        println!("\n=== scripts matching {words:?}: {} ===", detail.len());
        for d in detail {
            println!("{d}");
        }
    }
}
