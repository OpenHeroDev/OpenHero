//! How many NPCs choose their look from a pool. It counts the `npc.` records
//! that list several whole looks, and the `npp.` records that list several
//! entries for one body slot.
//!
//! cargo run --release -p cli --example npc_look_pools [-- <name prefix>]

use std::collections::BTreeMap;

use fmt_swtor::appearance::{SLOT_LIST, SLOT_MAP, SLOT_MODEL, SLOT_TYPES};
use fmt_swtor::gom::fields::{Field, Value};

const LOOKS: u64 = 0x4000_0008_2de6_de61;
const LOOK_BODY: u64 = 0x4000_0008_2de6_de58;

fn find(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn main() {
    let prefix = std::env::args().nth(1).unwrap_or_default();
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);

    let (mut npcs, mut several, mut bodies_differ) = (0, 0, 0);
    let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
    let mut shown = 0;
    for (_, name, fields) in catalog.records_starting_with(&install, "npc.") {
        if !name.contains(&prefix) {
            continue;
        }
        npcs += 1;
        let Some(Value::List(looks)) = find(&fields.fields, LOOKS) else {
            continue;
        };
        *counts.entry(looks.len()).or_default() += 1;
        if looks.len() < 2 {
            continue;
        }
        several += 1;
        let bodies: Vec<String> = looks
            .iter()
            .map(|look| match look {
                Value::Object(f) => match find(f, LOOK_BODY) {
                    Some(Value::Str(body)) => body.to_string(),
                    _ => "-".into(),
                },
                _ => "?".into(),
            })
            .collect();
        bodies_differ += usize::from(bodies.iter().any(|b| *b != bodies[0]));
        if shown < 25 && several % 97 == 1 || !prefix.is_empty() {
            shown += 1;
            println!("{name}: {}", bodies.join(" "));
        }
    }
    println!(
        "{npcs} npc records, {several} list several looks, {bodies_differ} of them with different bodies"
    );
    println!("looks per record: {counts:?}");

    let (mut npps, mut listed, mut pooled, mut with_nothing) = (0, 0, 0, 0);
    let mut by_slot: BTreeMap<String, usize> = BTreeMap::new();
    for (_, name, fields) in catalog.records_starting_with(&install, "npp.") {
        if !name.contains(&prefix) {
            continue;
        }
        npps += 1;
        listed += usize::from(find(&fields.fields, SLOT_LIST).is_some());
        let Some(Value::Map(map)) = find(&fields.fields, SLOT_MAP) else {
            continue;
        };
        let (mut any, mut nothing) = (false, false);
        for (key, value) in map {
            let Value::List(entries) = value else {
                continue;
            };
            if entries.len() < 2 {
                continue;
            }
            any = true;
            let slot = match key {
                Value::Enum(n) | Value::Int(n) => usize::try_from(*n - 1)
                    .ok()
                    .and_then(|i| SLOT_TYPES.get(i))
                    .map_or_else(|| format!("{key:?}"), |s| s.to_string()),
                _ => format!("{key:?}"),
            };
            *by_slot.entry(slot).or_default() += 1;
            nothing |= entries.iter().any(|entry| match entry {
                Value::Object(f) => !matches!(find(f, SLOT_MODEL), Some(Value::Int(n)) if *n != 0),
                _ => false,
            });
        }
        pooled += usize::from(any);
        with_nothing += usize::from(nothing);
    }
    println!(
        "{npps} npp records, {listed} with the old slot list, {pooled} with a pool in a slot, {with_nothing} where an entry of a pool is empty"
    );
    println!("pools by slot: {by_slot:?}");
}
