//! Prints what can change the look of a lightsaber's blade: every weapon
//! tuning with the effects its script plays, and every blade effect of the
//! weapon table with the sabers that have it.
//!
//! cargo run --release -p cli --example saber_looks

use std::collections::BTreeMap;

use fmt_swtor::gom::fields::Value;

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let protos = swtor_world::catalog::PrototypeCatalog::new(&install);
    let catalog =
        swtor_world::designer_catalog::DesignerCatalog::load(&install).expect("the item catalog");

    let mut tunings: BTreeMap<u64, Vec<_>> = BTreeMap::new();
    for t in catalog.tunings.values() {
        tunings.entry(t.epp_id).or_default().push(t);
    }
    println!("{} tunings", tunings.len());
    let fields = protos
        .fields_by_name(&install, "wpnAppearanceTuningFxPrototype")
        .expect("the tuning table");
    let mut table = BTreeMap::new();
    for field in &fields.fields {
        if let Value::Map(rows) = &field.value {
            for (key, row) in rows {
                if let Value::Int(key) = key {
                    table.insert(*key, row);
                }
            }
        }
    }
    for (epp_id, mut items) in tunings {
        items.sort_by_key(|t| t.item_id);
        println!("tuning {epp_id} {:?}", items[0].epp_name);
        for t in &items {
            println!(
                "  item {} {:?} {} icon {}",
                t.item_id, t.name, t.fqn, t.icon
            );
        }
        println!("  {:?}", table.get(&(epp_id as i64)));
    }

    let mut effects: BTreeMap<String, BTreeMap<&str, Option<&str>>> = BTreeMap::new();
    for (name, row) in &catalog.weapon_datatable {
        let model = row
            .model
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if let Some(fx) = row.fx_spec.as_deref().filter(|_| model.contains("saber")) {
            effects
                .entry(fx.to_ascii_lowercase())
                .or_default()
                .insert(name, row.default_color.as_deref());
        }
    }
    println!("{} blade effects", effects.len());
    for (fx, rows) in effects {
        let readable = swtor_combat_data::fx::resolve(&install, &fx, true).is_some();
        println!("blade {fx} rows {} readable {readable}", rows.len());
        let mut names: Vec<&str> = catalog
            .items
            .values()
            .filter(|i| {
                i.weapon_appearance_spec
                    .as_deref()
                    .is_some_and(|s| rows.keys().any(|r| r.eq_ignore_ascii_case(s)))
            })
            .map(|i| i.name.as_str())
            .collect();
        names.sort_unstable();
        names.dedup();
        for (row, colour) in rows.iter().take(4) {
            println!("  row {row} {colour:?}");
        }
        println!(
            "  {} item names: {:?}",
            names.len(),
            &names[..names.len().min(8)]
        );
    }
}
