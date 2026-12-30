//! Counts the bolt colours that guns resolve to, and says which effects of two
//! gun scripts take the gun's colour.
//!
//! cargo run --release -p cli --example gun_colors

use std::collections::BTreeMap;

use fmt_swtor::gom::epp;
use swtor_combat_data::appearance_script::{Context, Run};
use swtor_world::appearance::{weapon_fx_from_item, weapon_meshes_for_record};

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    let hues = swtor_combat_data::fx_hue::FxHueTable::load(&install);
    let print = |what: &str, counts: BTreeMap<String, (usize, String)>| {
        println!("== {what}");
        let mut rows: Vec<_> = counts.into_iter().collect();
        rows.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
        for (hue, (n, example)) in rows {
            let known = hues.get(&hue).is_some();
            println!("{n}\t{hue}\tin the table: {known}\t{example}");
        }
    };

    let mut counts = BTreeMap::new();
    let guns: Vec<String> = catalog
        .names_starting_with("itm.")
        .into_iter()
        .filter(|n| {
            ["blaster", "rifle", "cannon", "pistol"]
                .iter()
                .any(|w| n.contains(w))
        })
        .collect();
    for name in guns.iter().step_by(guns.len() / 1500 + 1) {
        let Some(id) = catalog.id_by_name(&install, name) else {
            continue;
        };
        let hue = weapon_fx_from_item(&install, &catalog, id, false).1;
        let entry = counts
            .entry(hue.unwrap_or("none".into()))
            .or_insert((0, name.clone()));
        entry.0 += 1;
    }
    print(&format!("a sample of {} items", guns.len()), counts);

    let mut counts = BTreeMap::new();
    let npcs = catalog.names_starting_with("npc.");
    for name in npcs.iter().step_by(npcs.len() / 1500 + 1) {
        let Ok(record) = catalog.fields_by_name(&install, name) else {
            continue;
        };
        let w = weapon_meshes_for_record(&install, &catalog, &record, "bmn");
        if w.ranged.is_none() && w.ranged_offhand.is_none() {
            continue;
        }
        let entry = counts
            .entry(w.ranged_hue.unwrap_or("none".into()))
            .or_insert((0, name.clone()));
        entry.0 += 1;
    }
    print(
        &format!("a sample of {} characters, those with guns", npcs.len()),
        counts,
    );

    let ctx = Context {
        caster_primary_ranged_hue: Some("RED".into()),
        caster_secondary_ranged_hue: Some("RED".into()),
        ..Default::default()
    };
    for name in [
        "epp.flurry.ranged.fob_2018",
        "epp.trooper.hammer_shot_optimize.cast_regular",
        "epp.flurry.npc.ranged",
    ] {
        println!("== {name}");
        let Ok(fields) = catalog.fields_by_name(&install, name) else {
            println!("not found");
            continue;
        };
        let script = epp::read(&fields.fields);
        let run = Run::new(&script);
        for cmd in &script.effects {
            println!("{}\t{:?}", cmd.fx, run.resolve_play_fx_hue(cmd, &ctx));
        }
    }

    println!("== nodes that take a colour and have a ramp of their own");
    for name in [
        "all_lightsaber_dynamic",
        "abilities/blasterfire/dynamic_standard_blaster_muzzle_flash",
        "abilities/blasterfire/dynamic_standard_blaster_bolt",
        "abilities/blasterfire/dynamic_standard_blaster_bolt_trail",
        "233",
        "349",
    ] {
        let Some(fx) = swtor_combat_data::fx::resolve(&install, name, true) else {
            println!("{name}: not found");
            continue;
        };
        for e in &fx.emitters {
            println!(
                "{name}: {} takes {} ramp {} sparks {} attach {:?}",
                e.name,
                e.emitter_use_hue,
                e.hue_ramp.is_some(),
                e.is_sparks(),
                e.place.attach
            );
        }
        for z in fx.lightning.iter().filter(|z| z.use_hue) {
            println!(
                "{name}: lightning {} ramp {}",
                z.name,
                z.spec.hue_ramp.is_some()
            );
        }
    }
}
