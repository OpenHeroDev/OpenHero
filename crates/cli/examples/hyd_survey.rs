//! Counts what the install's Hydra scripts (`hyd.` records) use: their
//! events, commands, condition operators, compiled condition tokens, actor
//! types and option keys, so the reader and runtime cover what is there.
//!
//! cargo run --release -p cli --example hyd_survey [-- <name-prefix>]

use std::collections::BTreeMap;

use fmt_swtor::gom::fields::{Field, Value};
use swtor_world::catalog::PrototypeCatalog;

const SCRIPT_MAP: u64 = 0x40000001e389e2e3;
const HOOK: u64 = 0x40000001e3c45ddd;
const GROUPS: u64 = 0x40000001e52e3b17;
const TRIGGER: u64 = 0x40000002c13aaad0;
const BLOCKS: u64 = 0x40000001e52e42ef;
const CONDITION: u64 = 0x40000001e52e4395;
const COMMANDS: u64 = 0x40000001e534715a;
const ACTION: u64 = 0x40000001e5346fa0;
const VALUE: u64 = 0x40000001e5346faf;
const TERMS: u64 = 0x400000029e1f7013;
const OPERATOR: u64 = 0x400000029e1f7025;
const COMPILED: u64 = 0x40000034bc126750;
const TOOLBOX: u64 = 0x4000001ced10e6a0;
const OBJECT_TYPE: u64 = 0x40000002f21c80b6;

type Tally = BTreeMap<String, usize>;

fn add(t: &mut Tally, k: impl Into<String>) {
    *t.entry(k.into()).or_default() += 1;
}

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
        Some(other) => format!("{other:?}"),
        None => "<none>".into(),
    }
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Ref(_) => "ref",
        Value::Int(_) => "int",
        Value::Bool(_) => "bool",
        Value::Float(_) => "float",
        Value::Enum(_) => "enum",
        Value::Str(_) => "str",
        Value::List(_) => "list",
        Value::Map(_) => "map",
        Value::Object(_) => "object",
        Value::Ref2(_) => "ref2",
        Value::Vec3(_) => "vec3",
        Value::Time(_) => "time",
    }
}

#[derive(Default)]
struct Survey {
    top: Tally,
    event_fields: Tally,
    events: Tally,
    group_fields: Tally,
    block_fields: Tally,
    command_fields: Tally,
    commands: Tally,
    command_examples: BTreeMap<String, Vec<String>>,
    options_by_command: BTreeMap<String, Tally>,
    condition_fields: Tally,
    operators: Tally,
    operator_values: BTreeMap<String, Tally>,
    logic: Tally,
    tokens: Tally,
    program_lengths: Tally,
    trigger_fields: Tally,
    trigger_values: BTreeMap<String, Tally>,
    object_types: Tally,
    nested_conditions: Tally,
    groups_per_event: Tally,
}

fn condition(sv: &mut Survey, c: &[Field], depth: usize) {
    for f in c {
        add(
            &mut sv.condition_fields,
            format!("{:016x} {}", f.id, kind(&f.value)),
        );
    }
    add(&mut sv.logic, s(get(c, OPERATOR)));
    for t in objects(get(c, TERMS)) {
        let op = s(get(t, ACTION));
        add(&mut sv.operators, op.clone());
        let e = sv.operator_values.entry(op).or_default();
        if e.len() < 12 {
            add(e, s(get(t, VALUE)));
        }
    }
    // Any list of objects other than the terms is a nested condition.
    for f in c {
        if f.id == TERMS {
            continue;
        }
        if let Value::List(items) = &f.value {
            for i in items {
                if let Value::Object(inner) = i {
                    add(
                        &mut sv.nested_conditions,
                        format!("{:016x} depth {}", f.id, depth),
                    );
                    condition(sv, inner, depth + 1);
                }
            }
        }
    }
    if let Some(Value::List(prog)) = get(c, COMPILED) {
        add(&mut sv.program_lengths, format!("{:03}", prog.len()));
        for t in prog {
            match t {
                Value::Ref(x) | Value::Ref2(x) if *x < 0x1000 => {
                    add(&mut sv.tokens, format!("small {x}"))
                }
                Value::Ref(x) | Value::Ref2(x) => {
                    add(&mut sv.tokens, format!("id high {:04x}", x >> 48))
                }
                other => add(&mut sv.tokens, format!("{} value", kind(other))),
            }
        }
    }
}

fn main() {
    let prefix = std::env::args().nth(1).unwrap_or_else(|| "hyd.".into());
    let root = tor_vfs::Install::find().expect("no SWTOR install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = PrototypeCatalog::new(&install);
    let records = catalog.records_starting_with(&install, &prefix);
    let mut sv = Survey::default();
    for (_, _name, fields) in &records {
        for f in &fields.fields {
            add(&mut sv.top, format!("{:016x} {}", f.id, kind(&f.value)));
        }
        if let Some(Value::Map(vars)) = get(&fields.fields, TOOLBOX) {
            for (_, v) in vars {
                if let Value::Object(vf) = v {
                    if let Some(Value::Enum(t)) = get(vf, OBJECT_TYPE) {
                        add(&mut sv.object_types, format!("{t:02}"));
                    }
                }
            }
        }
        let Some(Value::Map(events)) = get(&fields.fields, SCRIPT_MAP) else {
            continue;
        };
        for (_, ev) in events {
            let Value::Object(ev) = ev else { continue };
            for f in ev {
                add(
                    &mut sv.event_fields,
                    format!("{:016x} {}", f.id, kind(&f.value)),
                );
            }
            let name = s(get(ev, HOOK));
            let base = match name.split_once(':') {
                Some((a, _)) => format!("{a}:*"),
                None => name.clone(),
            };
            add(&mut sv.events, base);
            if let Some(Value::Object(tb)) = get(ev, TRIGGER) {
                for f in tb {
                    add(
                        &mut sv.trigger_fields,
                        format!("{:016x} {}", f.id, kind(&f.value)),
                    );
                    let e = sv
                        .trigger_values
                        .entry(format!("{:016x}", f.id))
                        .or_default();
                    if e.len() < 16 {
                        add(
                            e,
                            format!("{:?}", f.value)
                                .chars()
                                .take(60)
                                .collect::<String>(),
                        );
                    }
                }
            }
            let groups = objects(get(ev, GROUPS));
            add(&mut sv.groups_per_event, format!("{:03}", groups.len()));
            for g in groups {
                for f in g {
                    add(
                        &mut sv.group_fields,
                        format!("{:016x} {}", f.id, kind(&f.value)),
                    );
                }
                if let Some(Value::Object(c)) = get(g, CONDITION) {
                    condition(&mut sv, c, 0);
                }
                for b in objects(get(g, BLOCKS)) {
                    for f in b {
                        add(
                            &mut sv.block_fields,
                            format!("{:016x} {}", f.id, kind(&f.value)),
                        );
                    }
                    for c in objects(get(b, COMMANDS)) {
                        let cmd = s(get(c, ACTION));
                        add(&mut sv.commands, cmd.clone());
                        let ex = sv.command_examples.entry(cmd.clone()).or_default();
                        if ex.len() < 3 {
                            ex.push(s(get(c, VALUE)).chars().take(70).collect());
                        }
                        for f in c {
                            add(
                                &mut sv.command_fields,
                                format!("{:016x} {}", f.id, kind(&f.value)),
                            );
                            if let Value::Map(m) = &f.value {
                                for (k, v) in m {
                                    let key = match k {
                                        Value::Int(i) => format!("{:016x}", *i as u64),
                                        other => format!("{other:?}"),
                                    };
                                    add(
                                        sv.options_by_command.entry(cmd.clone()).or_default(),
                                        format!(
                                            "{:016x}[{}] {} -> {}",
                                            f.id,
                                            key,
                                            kind(k),
                                            kind(v)
                                        ),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    println!("records {}", records.len());
    let dump = |title: &str, t: &Tally| {
        println!("\n## {title} ({} distinct)", t.len());
        let mut v: Vec<_> = t.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        for (k, n) in v {
            println!("{n:>8}  {k}");
        }
    };
    dump("record fields", &sv.top);
    dump("event fields", &sv.event_fields);
    dump("events", &sv.events);
    dump("groups per event", &sv.groups_per_event);
    dump("trigger block fields", &sv.trigger_fields);
    for (k, t) in &sv.trigger_values {
        dump(&format!("trigger values {k}"), t);
    }
    dump("group fields", &sv.group_fields);
    dump("block fields", &sv.block_fields);
    dump("command fields", &sv.command_fields);
    dump("commands", &sv.commands);
    println!("\n## command examples");
    for (k, v) in &sv.command_examples {
        println!("{k}: {v:?}");
    }
    println!("\n## options by command");
    for (k, t) in &sv.options_by_command {
        println!("{k}:");
        for (o, n) in t {
            println!("    {n:>6}  {o}");
        }
    }
    dump("condition fields", &sv.condition_fields);
    dump("nested conditions", &sv.nested_conditions);
    dump("logic", &sv.logic);
    dump("operators", &sv.operators);
    for (k, t) in &sv.operator_values {
        dump(&format!("operator values {k}"), t);
    }
    dump("compiled tokens", &sv.tokens);
    dump("compiled lengths", &sv.program_lengths);
    dump("actor types", &sv.object_types);
}
