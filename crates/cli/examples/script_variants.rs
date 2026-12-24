//! Shows where an ability's appearance script variants are named, to learn
//! what picks a variant (range, weapon, class or ammunition) for a cast.
//!
//! cargo run --release -p cli --example script_variants -- [word ...] [--all]
//!
//! For every ability whose scripts hold one of the words (default: the
//! variant words OpenHero's armory tests), it prints each script with where
//! it is named: the ability's own record, an effect record outside any
//! sub-effect, or a sub-effect, with the sub-effect's triggers and the raw
//! values of its conditions. Without `--all` it stops after 25 abilities.

use fmt_swtor::gom::fields::{Field, Value};
use std::collections::BTreeMap;

const SUB_EFFECTS: u64 = 0x4000_0004_e251_d1b2;
const CONDITIONS: u64 = 0x4000_0004_e251_d1be;
const TRIGGERS: u64 = 0x4000_0004_e251_d1c3;
const TRIGGER_NAME: u64 = 0x4000_0004_e251_d1ce;
const EPP_DETAILS: u64 = 0x4000_0002_f5e6_dc5c;

fn short(v: &Value) -> String {
    let s = format!("{v:?}");
    if s.len() > 400 {
        format!("{}…", &s[..400])
    } else {
        s
    }
}

fn scripts_in(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Str(s) if s.starts_with("epp.") => out.push(s.clone()),
        Value::List(l) => l.iter().for_each(|x| scripts_in(x, out)),
        Value::Map(m) => m.iter().for_each(|(k, x)| {
            scripts_in(k, out);
            scripts_in(x, out);
        }),
        Value::Object(o) => o.iter().for_each(|f| scripts_in(&f.value, out)),
        _ => {}
    }
}

/// Every script in an effect record, with a description of where it sits.
fn effect_sources(fields: &[Field], out: &mut BTreeMap<String, Vec<String>>) {
    for f in fields {
        if f.id == SUB_EFFECTS
            && let Value::List(subs) = &f.value
        {
            for (i, sub) in subs.iter().enumerate() {
                let Value::Object(o) = sub else { continue };
                let mut trig = Vec::new();
                let mut cond = String::from("none");
                for g in o {
                    if g.id == TRIGGERS
                        && let Value::List(l) = &g.value
                    {
                        for t in l {
                            if let Value::Object(t) = t {
                                for h in t {
                                    if h.id == TRIGGER_NAME {
                                        trig.push(format!("{:?}", h.value));
                                    }
                                }
                            }
                        }
                    }
                    if g.id == CONDITIONS {
                        cond = short(&g.value);
                    }
                }
                let mut s = Vec::new();
                scripts_in(sub, &mut s);
                for name in s {
                    out.entry(name).or_default().push(format!(
                        "sub-effect {i}, triggers [{}], conditions {cond}",
                        trig.join(",")
                    ));
                }
            }
        } else if f.id == EPP_DETAILS {
            let mut s = Vec::new();
            scripts_in(&f.value, &mut s);
            for name in s {
                out.entry(name)
                    .or_default()
                    .push(format!("appearance list {}", short(&f.value)));
            }
        } else {
            let mut s = Vec::new();
            scripts_in(&f.value, &mut s);
            for name in s {
                out.entry(name)
                    .or_default()
                    .push(format!("effect field {:#x}", f.id));
            }
        }
    }
}

fn main() {
    let mut words: Vec<String> = std::env::args().skip(1).filter(|a| a != "--all").collect();
    let all = std::env::args().any(|a| a == "--all");
    if words.is_empty() {
        words = [
            "mid_range",
            "long_range",
            "short_range",
            "_double",
            "plasmaclip",
            "armorpiercing",
            "marauder",
            "sentinel",
            "_lod",
            "no_charge",
            "_real",
            "_burst",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
    }
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    let mut shown = 0;
    for name in catalog.names_starting_with("abl.") {
        let Ok(fields) = catalog.fields_by_name(&install, &name) else {
            continue;
        };
        let mut sources: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for f in &fields.fields {
            let mut s = Vec::new();
            scripts_in(&f.value, &mut s);
            for n in s {
                sources
                    .entry(n)
                    .or_default()
                    .push(format!("ability field {:#x}", f.id));
            }
        }
        let ab = fmt_swtor::gom::known::Ability::from_fields(&fields);
        for id in &ab.effect_ids {
            if let Ok((_, ef)) = catalog.fields_and_name_by_id(&install, *id) {
                let mut m = BTreeMap::new();
                effect_sources(&ef.fields, &mut m);
                for (k, v) in m {
                    let e = sources.entry(k).or_default();
                    e.extend(v.into_iter().map(|x| format!("effect {id:#x}: {x}")));
                }
            }
        }
        if !sources
            .keys()
            .any(|s| words.iter().any(|w| s.contains(w.as_str())))
        {
            continue;
        }
        println!("{name}");
        for (s, w) in &sources {
            println!("  {s}");
            for x in w {
                println!("    {x}");
            }
        }
        shown += 1;
        if !all && shown >= 25 {
            break;
        }
    }
}
