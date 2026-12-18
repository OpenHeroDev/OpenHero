//! Every player-class ability's effect records written out whole, one
//! record per block: each sub-effect's initializers, conditions, triggers,
//! target filters and actions with every parameter, named from the schema's
//! own enums (`client.gom`), and record ids named (a `HasAbility`'s ability,
//! a `Dispel`'s effect). A text file to search when deciding how a handler
//! plays; `combat_census` counts the same things.
//!
//! Usage:
//!   OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example effect_tree -- <out.txt> [prefix...]
//!
//! With no prefix it writes the player classes' abilities (`abl.<class>.`,
//! `abl.player.`); a prefix such as `abl.jedi_knight.slash` narrows it.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use fmt_swtor::gom::fields::{Field, Value};
use fmt_swtor::gom::schema;
use tor_vfs::Install;

const PLAYER: &[&str] = &[
    "abl.jedi_knight.",
    "abl.sith_warrior.",
    "abl.jedi_consular.",
    "abl.sith_inquisitor.",
    "abl.trooper.",
    "abl.bounty_hunter.",
    "abl.smuggler.",
    "abl.imperial_agent.",
    // The Agent's abilities are named `abl.agent.`, not `abl.imperial_agent.`.
    "abl.agent.",
    "abl.player.",
    "abl.jedi_wizard.",
    "abl.sith_sorcerer.",
    "abl.spy.",
];

/// The fields this file names, and the enum family each one's value is in.
fn field_label(id: u64) -> (String, Option<&'static str>) {
    let (label, family) = match id & 0xffff_ffff {
        0xe251_d1b2 => ("subs", None),
        0xe251_d1bb => ("actions", None),
        0xe251_d1cc => ("action", Some("effAction")),
        0xe251_d1d3 => ("bool", None),
        0xe251_d1d4 => ("str", None),
        0xe251_d1d5 => ("int", None),
        0xe251_d1d6 => ("float", None),
        0xe27e_11d1 => ("time", None),
        0xf104_0f75 => ("conds", None),
        0xe251_d1cd => ("cond", Some("effCondition")),
        0xe251_d1c1 => ("filters", None),
        0xe251_d1cf => ("filter", Some("effTargetOverride")),
        0xe251_d1c3 => ("triggers", None),
        0xe251_d1ce => ("trigger", Some("effTrigger")),
        0xe251_d1c6 => ("inits", None),
        0xe251_d1d0 => ("init", Some("effInitializer")),
        _ => return (format!("f{:08x}", id & 0xffff_ffff), None),
    };
    (label.to_string(), family)
}

struct Names {
    enums: BTreeMap<String, Vec<String>>,
    ids: HashMap<u64, String>,
}

impl Names {
    fn enum_name(&self, family: &str, value: i64) -> String {
        self.enums
            .get(family)
            .and_then(|v| v.get((value - 1) as usize))
            .map(|s| {
                s.strip_prefix(&format!("{family}_"))
                    .unwrap_or(s)
                    .to_string()
            })
            .unwrap_or_else(|| format!("{family}#{value}"))
    }

    fn id(&self, x: u64) -> Option<&str> {
        self.ids.get(&x).map(|s| s.as_str())
    }
}

fn show(v: &Value, family: Option<&str>, n: &Names, out: &mut String) {
    match v {
        Value::Int(x) => match n.id(*x as u64) {
            Some(name) => {
                let _ = write!(out, "{name}");
            }
            None => {
                let _ = write!(out, "{x}");
            }
        },
        Value::Enum(x) => match family {
            Some(f) => out.push_str(&n.enum_name(f, *x)),
            None => {
                let _ = write!(out, "E{x}");
            }
        },
        Value::Float(x) => {
            let _ = write!(out, "{x}");
        }
        Value::Bool(b) => {
            let _ = write!(out, "{b}");
        }
        Value::Time(t) => {
            let _ = write!(out, "{t}ms");
        }
        Value::Str(s) => {
            let _ = write!(out, "{s:?}");
        }
        Value::Ref(x) | Value::Ref2(x) => match n.id(*x) {
            Some(name) => {
                let _ = write!(out, "@{name}");
            }
            None => {
                let _ = write!(out, "@{x:016x}");
            }
        },
        Value::Vec3(p) => {
            let _ = write!(out, "{p:?}");
        }
        Value::List(items) => {
            out.push('[');
            for (i, x) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                show(x, family, n, out);
            }
            out.push(']');
        }
        Value::Map(entries) => {
            out.push('{');
            for (i, (k, x)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                match k {
                    Value::Enum(k) | Value::Int(k) => out.push_str(&n.enum_name("effParam", *k)),
                    other => show(other, None, n, out),
                }
                out.push('=');
                show(x, None, n, out);
            }
            out.push('}');
        }
        Value::Object(fields) => {
            out.push('{');
            object(fields, n, out);
            out.push('}');
        }
    }
}

fn object(fields: &[Field], n: &Names, out: &mut String) {
    let mut first = true;
    for f in fields {
        // Empty lists and maps say nothing.
        if matches!(&f.value, Value::List(v) if v.is_empty())
            || matches!(&f.value, Value::Map(v) if v.is_empty())
        {
            continue;
        }
        if !first {
            out.push_str(", ");
        }
        first = false;
        let (label, family) = field_label(f.id);
        out.push_str(&label);
        out.push(':');
        show(&f.value, family, n, out);
    }
}

/// One record: its top fields on a line, then each sub-effect on its own.
fn record(name: &str, fields: &[Field], n: &Names, out: &mut String) {
    let _ = writeln!(out, "== {name}");
    for f in fields {
        if f.id & 0xffff_ffff == 0xe251_d1b2 {
            if let Value::List(subs) = &f.value {
                for (i, s) in subs.iter().enumerate() {
                    let _ = write!(out, "  sub {i}: ");
                    show(s, None, n, out);
                    out.push('\n');
                }
            }
        } else {
            let (label, family) = field_label(f.id);
            let _ = write!(out, "  {label}: ");
            show(&f.value, family, n, out);
            out.push('\n');
        }
    }
}

fn enum_names(install: &Install) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    let Some(Ok(bytes)) = install.read("/resources/systemgenerated/client.gom") else {
        return out;
    };
    let Ok(recs) = schema::read(&bytes) else {
        return out;
    };
    for r in &recs {
        if schema::kind(r) != schema::Kind::Enum {
            continue;
        }
        let Ok(vals) = schema::enum_values(r) else {
            continue;
        };
        let Some(prefix) = vals
            .iter()
            .find_map(|v| v.split_once('_').map(|(p, _)| p.to_string()))
        else {
            continue;
        };
        let vals: Vec<String> = vals.iter().map(|s| s.to_string()).collect();
        let e = out.entry(prefix).or_insert_with(Vec::new);
        if vals.len() > e.len() {
            *e = vals;
        }
    }
    out
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out_path = args.next().unwrap_or_else(|| "effect_tree.txt".into());
    let prefixes: Vec<String> = args.collect();
    let game_dir = std::env::var("OPENHERO_GAME_DIR").expect("OPENHERO_GAME_DIR");
    let install = Install::open(std::path::Path::new(&game_dir)).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    let mut records = catalog.records_starting_with(&install, "abl.");
    // Talents (`tal.…`) and packages (`apc.…`) name abilities too.
    records.extend(catalog.records_starting_with(&install, "tal."));
    records.extend(catalog.records_starting_with(&install, "apc."));
    let names = Names {
        enums: enum_names(&install),
        ids: records
            .iter()
            .map(|(id, name, _)| (*id, name.clone()))
            .collect(),
    };
    let wanted = |name: &str| {
        if prefixes.is_empty() {
            PLAYER.iter().any(|p| name.starts_with(p)) || name.starts_with("tal.")
        } else {
            prefixes.iter().any(|p| name.starts_with(p.as_str()))
        }
    };
    let mut out = String::new();
    let mut count = 0;
    for (_, name, fields) in &records {
        if !wanted(name) {
            continue;
        }
        count += 1;
        record(name, &fields.fields, &names, &mut out);
    }
    std::fs::write(&out_path, out).expect("write tree");
    eprintln!("wrote {count} records to {out_path}");
}
