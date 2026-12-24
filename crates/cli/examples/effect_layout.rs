//! Prints each effect of an ability, sub-effect by sub-effect: its
//! triggers, its conditions and its actions.
//!
//! cargo run --release -p cli --example effect_layout -- abl.some.ability ...
//!
//! A condition prints as its kind number, its label and, when bool 146 is
//! set, a leading `!`. An action prints as its kind number with its
//! appearance script (string 8), the effect it calls (int 15, a position in
//! the ability's effect list) and the results it needs (list 141).

use fmt_swtor::gom::fields::{Field, Value};

const SUB_EFFECTS: u64 = 0x4000_0004_e251_d1b2;
const ACTIONS: u64 = 0x4000_0004_e251_d1bb;
const ACTION_KIND: u64 = 0x4000_0004_e251_d1cc;
const BOOLS: u64 = 0x4000_0004_e251_d1d3;
const STRS: u64 = 0x4000_0004_e251_d1d4;
const INTS: u64 = 0x4000_0004_e251_d1d5;
const FLOATS: u64 = 0x4000_0004_e251_d1d6;
const LISTS: u64 = 0x4000_0007_8c98_9d91;
const COND_MAP: u64 = 0x4000_0040_f104_0f75;
const COND_KIND: u64 = 0x4000_0004_e251_d1cd;
const TRIGGERS: u64 = 0x4000_0004_e251_d1c3;
const TRIGGER_NAME: u64 = 0x4000_0004_e251_d1ce;

fn get<'a>(o: &'a [Field], id: u64) -> Option<&'a Value> {
    o.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn param<'a>(o: &'a [Field], id: u64, key: i64) -> Option<&'a Value> {
    match get(o, id) {
        Some(Value::Map(m)) => m.iter().find_map(|(k, v)| match k {
            Value::Enum(x) | Value::Int(x) if *x == key => Some(v),
            _ => None,
        }),
        _ => None,
    }
}

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    for name in std::env::args().skip(1) {
        let Ok(fields) = catalog.fields_by_name(&install, &name) else {
            println!("== {name}: not found");
            continue;
        };
        let ab = fmt_swtor::gom::known::Ability::from_fields(&fields);
        println!("== {name}");
        for (n, id) in ab.effect_ids.iter().enumerate() {
            let Ok((ename, ef)) = catalog.fields_and_name_by_id(&install, *id) else {
                continue;
            };
            println!(" effect {n} {ename}");
            let Some(Value::List(subs)) = get(&ef.fields, SUB_EFFECTS) else {
                continue;
            };
            for (i, sub) in subs.iter().enumerate() {
                let Value::Object(sub) = sub else { continue };
                let triggers: Vec<String> = match get(sub, TRIGGERS) {
                    Some(Value::List(l)) => l
                        .iter()
                        .filter_map(|t| match t {
                            Value::Object(o) => get(o, TRIGGER_NAME).map(|v| format!("{v:?}")),
                            _ => None,
                        })
                        .collect(),
                    _ => vec![],
                };
                let conds: Vec<String> = match get(sub, COND_MAP) {
                    Some(Value::Map(m)) => m
                        .iter()
                        .filter_map(|(_, c)| match c {
                            Value::Object(c) => {
                                let not = matches!(param(c, BOOLS, 146), Some(Value::Bool(true)));
                                let label = match param(c, STRS, 54) {
                                    Some(Value::Str(s)) => s.trim().to_string(),
                                    _ => String::new(),
                                };
                                let fl: Vec<String> = match get(c, FLOATS) {
                                    Some(Value::Map(m)) => {
                                        m.iter().map(|(k, v)| format!("{k:?}={v:?}")).collect()
                                    }
                                    _ => vec![],
                                };
                                Some(format!(
                                    "{}{:?} {label} {}",
                                    if not { "!" } else { "" },
                                    get(c, COND_KIND),
                                    fl.join(",")
                                ))
                            }
                            _ => None,
                        })
                        .collect(),
                    _ => vec![],
                };
                println!(
                    "  sub {i} triggers [{}] conds [{}]",
                    triggers.join(","),
                    conds.join("; ")
                );
                if let Some(Value::List(actions)) = get(sub, ACTIONS) {
                    for a in actions {
                        let Value::Object(a) = a else { continue };
                        let mut line = format!("    action {:?}", get(a, ACTION_KIND));
                        if let Some(Value::Str(s)) = param(a, STRS, 8) {
                            line += &format!(" epp {s}");
                        }
                        if let Some(v) = param(a, INTS, 15) {
                            line += &format!(" calls effect {v:?}");
                        }
                        if let Some(v) = param(a, LISTS, 141) {
                            line += &format!(" results {v:?}");
                        }
                        println!("{line}");
                    }
                }
            }
        }
    }
}
