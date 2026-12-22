//! Each playable class's and advanced class's name and interface icon, as
//! character select shows them.
//!
//! cargo run --release -p cli --example class_icons

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let roster = swtor_combat_data::classes::ClassRoster::load(&install, &catalog, "en-us");
    for c in &roster.base_classes {
        println!("base {c:?}");
    }
    for c in &roster.advanced_classes {
        println!("advanced {} {:?}", c.fqn, c.display_name);
    }
}
