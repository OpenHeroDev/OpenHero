//! Prints Hydra condition terms beside their compiled postfix programs, a
//! few per operator, so the program's opcodes can be read off real data.
//!
//! cargo run --release -p cli --example hyd_programs [-- <per-operator> <name-prefix>]

use std::collections::BTreeMap;

use fmt_swtor::gom::fields::{Field, Value};
use swtor_world::catalog::PrototypeCatalog;

const SCRIPT_MAP: u64 = 0x40000001e389e2e3;
const GROUPS: u64 = 0x40000001e52e3b17;
const CONDITION: u64 = 0x40000001e52e4395;
const ACTION: u64 = 0x40000001e5346fa0;
const VALUE: u64 = 0x40000001e5346faf;
const OBJECT: u64 = 0x4000001ced10e6a4;
const IGNORE: u64 = 0x40000003b970d7ce;
const TERMS: u64 = 0x400000029e1f7013;
const OPERATOR: u64 = 0x400000029e1f7025;
const EXTRA: u64 = 0x40000002a9189c1a;
const COMPILED: u64 = 0x40000034bc126750;
const TOOLBOX: u64 = 0x4000001ced10e6a0;
const FQN: u64 = 0x40000002080ce2d2;
const HINT: u64 = 0x40000002080ce2f1;
const OBJECT_TYPE: u64 = 0x40000002f21c80b6;

fn get(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn objects(v: Option<&Value>) -> Vec<&[Field]> {
    match v {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|i| match i {
                Value::Object(f) => Some(f.as_slice()),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

fn s(v: Option<&Value>) -> String {
    match v {
        Some(Value::Str(x)) => x.clone(),
        Some(Value::Int(i)) => i.to_string(),
        Some(other) => format!("{other:?}"),
        None => "-".into(),
    }
}

fn token(v: &Value, hints: &BTreeMap<u64, String>) -> String {
    match v {
        Value::Ref(x) | Value::Ref2(x) if *x < 0x1000 => format!("{x}"),
        Value::Ref(x) | Value::Ref2(x) => match hints.get(x) {
            Some(n) => format!("<{n}>"),
            None => format!("#{x:016x}"),
        },
        other => format!("{other:?}"),
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let per: usize = args.next().and_then(|a| a.parse().ok()).unwrap_or(4);
    let prefix = args.next().unwrap_or_else(|| "hyd.".into());
    let root = tor_vfs::Install::find().expect("no SWTOR install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = PrototypeCatalog::new(&install);
    let mut shown: BTreeMap<String, usize> = BTreeMap::new();
    for (_, name, fields) in catalog.records_starting_with(&install, &prefix) {
        // Variable key -> (name, hint id); hint id -> name.
        let mut vars: BTreeMap<i64, (String, Option<u64>, i64)> = BTreeMap::new();
        let mut hints: BTreeMap<u64, String> = BTreeMap::new();
        if let Some(Value::Map(m)) = get(&fields.fields, TOOLBOX) {
            for (k, v) in m {
                let (Value::Int(k), Value::Object(vf)) = (k, v) else {
                    continue;
                };
                let fqn = s(get(vf, FQN));
                let hint = match get(vf, HINT) {
                    Some(Value::Ref(h)) | Some(Value::Ref2(h)) => Some(*h),
                    _ => None,
                };
                let t = match get(vf, OBJECT_TYPE) {
                    Some(Value::Enum(t)) => *t,
                    _ => 0,
                };
                if let Some(h) = hint {
                    hints.insert(h, fqn.clone());
                }
                vars.insert(*k, (fqn, hint, t));
            }
        }
        let Some(Value::Map(events)) = get(&fields.fields, SCRIPT_MAP) else {
            continue;
        };
        for (ek, ev) in events {
            let Value::Object(ev) = ev else { continue };
            for g in objects(get(ev, GROUPS)) {
                let Some(Value::Object(c)) = get(g, CONDITION) else {
                    continue;
                };
                let terms = objects(get(c, TERMS));
                if terms.is_empty() {
                    continue;
                }
                let logic = s(get(c, OPERATOR));
                let key = if terms.len() == 1 {
                    format!("1 {} {}", logic, s(get(terms[0], ACTION)))
                } else {
                    format!("{} {}", terms.len().min(3), logic)
                };
                let n = shown.entry(key.clone()).or_default();
                if *n >= per {
                    continue;
                }
                *n += 1;
                println!("== {key}   [{name} / {}]", s(Some(ek)));
                for t in &terms {
                    let actor = match get(t, OBJECT) {
                        Some(Value::Int(a)) => match vars.get(a) {
                            Some((f, h, ty)) => format!(
                                "var {f} (type {ty}, hint {})",
                                h.map(|h| format!("{h:016x}")).unwrap_or("-".into())
                            ),
                            None => format!("actor {a}"),
                        },
                        _ => "-".into(),
                    };
                    let ignore = if get(t, IGNORE).is_some() {
                        " IGNORED"
                    } else {
                        ""
                    };
                    println!(
                        "   term {:?} {:?} on {actor}{ignore}",
                        s(get(t, ACTION)),
                        s(get(t, VALUE))
                    );
                }
                if let Some(Value::List(x)) = get(c, EXTRA) {
                    if !x.is_empty() {
                        println!("   extra {x:?}");
                    }
                }
                if let Some(Value::List(p)) = get(c, COMPILED) {
                    let toks: Vec<String> = p.iter().map(|t| token(t, &hints)).collect();
                    println!("   prog [{}]", toks.join(" "));
                }
            }
        }
    }
}
