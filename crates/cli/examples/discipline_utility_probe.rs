//! Prints one discipline's Ability Tree utility data: the three choices at
//! each unlock level, the default bit, the ability each bit grants, and the
//! entries of the advanced class's utility package.
//!
//! cargo run --release -p cli --example discipline_utility_probe -- [dis.fqn ...]

use swtor_world::catalog::{InstallSource, PrototypeCatalog, PrototypeSource};

fn main() {
    let filter: Vec<String> = std::env::args().skip(1).collect();
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = PrototypeCatalog::with_abilities(&install);
    let source = InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let roster = swtor_combat_data::classes::ClassRoster::load(&install, &catalog, "en-us");
    for d in &roster.disciplines {
        if !filter.is_empty() && !filter.iter().any(|f| d.fqn == *f) {
            continue;
        }
        println!("== {} ({}) role {:?}", d.fqn, d.display_name, d.role);
        println!(
            "  packages {:?}",
            d.ability_package_ids
                .iter()
                .filter_map(|id| source.fields_and_name_by_id(*id).ok().map(|(n, _)| n))
                .collect::<Vec<_>>()
        );
        for (level, bits) in &d.unlock_level_to_utility_choices {
            println!(
                "  level {level}: bits {bits:?} default {:?}",
                d.unlock_level_to_default_utility_bit.get(level)
            );
            for bit in bits {
                let asset = d.utility_bit_to_unlocked_asset.get(bit).copied();
                let name = asset.and_then(|a| source.fields_and_name_by_id(a).ok().map(|(n, _)| n));
                println!(
                    "    bit {bit} -> asset {asset:?} {name:?} unlock level {:?}",
                    d.utility_bit_to_unlock_level.get(bit)
                );
            }
        }
        let adv = d.fqn.split('.').nth(1).unwrap_or("");
        let fqn = swtor_combat_data::conditions::discipline_record(adv, d.key.as_str());
        println!("  record key {fqn}");
        let ut = catalog.names_starting_with("apc.");
        let utility: Vec<_> = ut
            .iter()
            .filter(|n| n.ends_with(".utility"))
            .filter(|n| {
                let adv_name = d.fqn.split('.').nth(1).unwrap_or("");
                let _ = adv_name;
                n.contains(adv)
            })
            .collect();
        for u in utility {
            if let Ok(fields) = source.fields_by_name(u) {
                let entries = swtor_combat_data::loadout::entries(&fields);
                println!("  utility package {u}: {} entries", entries.len());
                for e in entries.iter().take(30) {
                    let name = source.fields_and_name_by_id(e.id).ok().map(|(n, _)| n);
                    println!("    id {} level {:?} {:?}", e.id, e.level, name);
                }
            }
        }
    }
}
