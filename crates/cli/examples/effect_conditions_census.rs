//! Counts the condition names that gate the sub-effects which play an
//! appearance script, over every effect record the abilities name.
//!
//! cargo run --release -p cli --example effect_conditions_census -- [--examples]
//!
//! A sub-effect plays a script through an appearance action (action kind 3,
//! string parameter 8) or through its key in the effect's appearance list.
//! Each condition sits in the sub-effect's condition map, named by its
//! string parameter 54. The tool prints each condition name with the number
//! of sub-effects it gates, the parameters it carries, and, with
//! `--examples`, three effects that use it.

use fmt_swtor::gom::fields::{Field, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};

const SUB_EFFECTS: u64 = 0x4000_0004_e251_d1b2;
const ACTIONS: u64 = 0x4000_0004_e251_d1bb;
const ACTION_KIND: u64 = 0x4000_0004_e251_d1cc;
const STR_PARAMS: u64 = 0x4000_0004_e251_d1d4;
const COND_MAP: u64 = 0x4000_0040_f104_0f75;
const EPP_DETAILS: u64 = 0x4000_0002_f5e6_dc5c;
const BOOL_PARAMS: u64 = 0x4000_0004_e251_d1d3;
const INT_PARAMS: u64 = 0x4000_0004_e251_d1d5;
const FLOAT_PARAMS: u64 = 0x4000_0004_e251_d1d6;
const COND_KIND: u64 = 0x4000_0004_e251_d1cd;
const TRIGGERS: u64 = 0x4000_0004_e251_d1c3;
const TRIGGER_NAME: u64 = 0x4000_0004_e251_d1ce;

fn get(o: &[Field], id: u64) -> Option<&Value> {
    o.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn map_keys(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Map(m)) => m.iter().map(|(k, _)| format!("{k:?}")).collect(),
        _ => vec![],
    }
}

fn plays_script(sub: &[Field]) -> bool {
    let Some(Value::List(actions)) = get(sub, ACTIONS) else {
        return false;
    };
    actions.iter().any(|a| {
        let Value::Object(a) = a else { return false };
        matches!(get(a, ACTION_KIND), Some(Value::Enum(3)))
            && matches!(get(a, STR_PARAMS), Some(Value::Map(m))
                if m.iter().any(|(_, v)| matches!(v, Value::Str(s) if s.starts_with("epp."))))
    })
}

fn main() {
    let examples = std::env::args().any(|a| a == "--examples");
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    let mut seen = HashSet::new();
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    let mut params: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut where_: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let (mut subs_with_script, mut gated) = (0usize, 0usize);
    let mut trig_count: BTreeMap<String, usize> = BTreeMap::new();
    for name in catalog.names_starting_with("abl.") {
        let Ok(fields) = catalog.fields_by_name(&install, &name) else {
            continue;
        };
        let ab = fmt_swtor::gom::known::Ability::from_fields(&fields);
        for id in ab.effect_ids {
            if !seen.insert(id) {
                continue;
            }
            let Ok((ename, ef)) = catalog.fields_and_name_by_id(&install, id) else {
                continue;
            };
            let list_keys: HashSet<i64> = match get(&ef.fields, EPP_DETAILS) {
                Some(Value::Map(m)) => m
                    .iter()
                    .filter_map(|(k, _)| match k {
                        Value::Int(x) | Value::Enum(x) => Some(*x),
                        _ => None,
                    })
                    .collect(),
                _ => HashSet::new(),
            };
            let Some(Value::List(subs)) = get(&ef.fields, SUB_EFFECTS) else {
                continue;
            };
            for (i, sub) in subs.iter().enumerate() {
                let Value::Object(sub) = sub else { continue };
                // The list key is the sub-effect's position, counted from 0.
                let listed = list_keys.contains(&(i as i64));
                if !plays_script(sub) && !listed {
                    continue;
                }
                subs_with_script += 1;
                let triggers: Vec<i64> = match get(sub, TRIGGERS) {
                    Some(Value::List(l)) => l
                        .iter()
                        .filter_map(|t| match t {
                            Value::Object(o) => match get(o, TRIGGER_NAME) {
                                Some(Value::Enum(x)) | Some(Value::Int(x)) => Some(*x),
                                _ => None,
                            },
                            _ => None,
                        })
                        .collect(),
                    _ => vec![],
                };
                *trig_count.entry(format!("{triggers:?}")).or_default() += 1;
                let Some(Value::Map(conds)) = get(sub, COND_MAP) else {
                    continue;
                };
                if !conds.is_empty() {
                    gated += 1;
                }
                for (_, c) in conds {
                    let Value::Object(c) = c else { continue };
                    let cname = match get(c, STR_PARAMS) {
                        Some(Value::Map(m)) => m
                            .iter()
                            .find_map(|(k, v)| match (k, v) {
                                (Value::Enum(54), Value::Str(s)) => Some(s.clone()),
                                _ => None,
                            })
                            .unwrap_or_else(|| "?".into()),
                        _ => "?".into(),
                    };
                    let kind = match get(c, COND_KIND) {
                        Some(Value::Enum(k)) | Some(Value::Int(k)) => *k,
                        _ => 0,
                    };
                    let cname = format!("kind {kind:3} ({cname})");
                    *count.entry(cname.clone()).or_default() += 1;
                    let p = params.entry(cname.clone()).or_default();
                    for (label, fid) in [
                        ("b", BOOL_PARAMS),
                        ("i", INT_PARAMS),
                        ("f", FLOAT_PARAMS),
                        ("s", STR_PARAMS),
                    ] {
                        for k in map_keys(get(c, fid)) {
                            p.insert(format!("{label}{k}"));
                        }
                    }
                    let w = where_.entry(cname).or_default();
                    if w.len() < 3 {
                        w.push(format!("{ename} sub-effect {i}"));
                    }
                }
            }
        }
    }
    println!(
        "{} effect records, {subs_with_script} sub-effects play a script, {gated} of them have conditions",
        seen.len()
    );
    println!("sub-effects that play a script, by trigger list:");
    let mut t: Vec<_> = trig_count.into_iter().collect();
    t.sort_by_key(|x| std::cmp::Reverse(x.1));
    for (k, v) in &t {
        println!("  {v:7}  {k}");
    }
    let mut by: Vec<_> = count.into_iter().collect();
    by.sort_by_key(|x| std::cmp::Reverse(x.1));
    for (n, c) in by {
        println!("{c:7}  {n}  params {:?}", params.get(&n).unwrap());
        if examples {
            for w in &where_[&n] {
                println!("           {w}");
            }
        }
    }
}
