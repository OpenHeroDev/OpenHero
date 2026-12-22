//! The models each placeable spawner of an area shows, and the spawners
//! whose model cannot be had. Usage: placeables_dump <area id>
use swtor_world::catalog::{InstallSource, PrototypeCatalog, spawned_records_from};
use swtor_story::placeables::{placeable_models, placeable_visuals};
use swtor_world::spawners::{SpawnerKind, area_spawners};

fn main() {
    let id = std::env::args().nth(1).expect("area id");
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("install");
    let catalog = PrototypeCatalog::new(&install);
    let source = InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let spawners = area_spawners(&install, &id).expect("spawners");
    for s in spawners.iter().filter(|s| s.kind == SpawnerKind::Placeable) {
        let Ok(records) = spawned_records_from(&source, s) else {
            continue;
        };
        let Some((name, record)) = records.first() else {
            continue;
        };
        match placeable_visuals(&source, record) {
            Ok(v) => {
                println!(
                    "{} ({name}) at {:?}: {} visual(s)",
                    s.name,
                    s.position,
                    v.len()
                );
                for v in v {
                    println!(
                        "    {} offset {:?} rot {:?} scale {:?}",
                        v.path, v.offset, v.rotation, v.scale
                    );
                }
            }
            Err(e) => println!("{} ({name}): {e}", s.name),
        }
    }
    let (placed, problems) = placeable_models(&install, &source, &spawners);
    println!(
        "{} placed model(s); {} problem(s)",
        placed.len(),
        problems.len()
    );
    for p in problems {
        println!("  problem: {p}");
    }
    let (_, rooms, _) = swtor_world::areas::area_models(&install, &id).expect("rooms");
    let mut helpers: Vec<String> = rooms
        .iter()
        .map(|p| p.path.to_ascii_lowercase())
        .filter(|p| p.contains("designblockout"))
        .collect();
    helpers.sort();
    helpers.dedup();
    println!("room models under designblockout: {helpers:?}");
}
