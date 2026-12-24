//! What a new character of each combat style starts with: the package its
//! class record names, looked up in the game's table of item sets.
//!
//! cargo run --release -p cli --example starting_items

use swtor_world::appearance::{
    weapon_mesh_from_item, weapon_sound_type_from_item, weapon_stow_from_item,
};
use swtor_world::catalog::PrototypeCatalog;

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = std::sync::Arc::new(tor_vfs::Install::open(&root).expect("open install"));
    let catalog = PrototypeCatalog::new(&install);
    for style in swtor_world::starting_items::STYLES {
        println!("{style}");
        for (id, count) in swtor_world::starting_items::package(&install, &catalog, style) {
            let name = catalog.fields_and_name_by_id(&install, id).map(|(n, _)| n);
            println!(
                "  {count} x {} mesh {:?} sound {:?} socket {:?}",
                name.unwrap_or_else(|e| e),
                weapon_mesh_from_item(&install, &catalog, id).map(|p| p
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .to_string()),
                weapon_sound_type_from_item(&install, &catalog, id),
                weapon_stow_from_item(&install, &catalog, id, false)
                    .map(|s| (s.socket.clone(), s.hidden())),
            );
        }
    }
}
