//! Counts the bone the weapon appearance table (`itmAppearanceDatatable`)
//! names for each weapon type and model family. With a skeleton path it also prints the sockets' places
//! in the rest pose.
//!
//! cargo run --release -p cli --example holster_census -- [skeleton.gr2 path]

use std::collections::BTreeMap;

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    if let Some(path) = std::env::args().nth(1) {
        let bytes = install.read(&path).expect("skeleton").expect("read");
        let model = fmt_swtor::gr2::read(&bytes).expect("gr2");
        for b in model.skeleton.iter().filter(|b| b.name.contains("socket")) {
            println!("{} parent {:?}: {:?}", b.name, b.parent, b.local);
        }
    }
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let table = catalog
        .fields_by_name(&install, "itmAppearanceDatatable")
        .expect("the weapon appearance table");
    let mut counts: BTreeMap<(Option<i64>, String, String, String), (usize, String)> =
        BTreeMap::new();
    for (key, e) in fmt_swtor::gom::outfits::parse_weapon_datatable(&table) {
        let model = e.model.unwrap_or_default().to_ascii_lowercase();
        let file = model.rsplit(['/', '\\']).next().unwrap_or_default();
        let family = file.split('_').next().unwrap_or_default().to_string();
        let n = counts
            .entry((
                e.weapon_type,
                e.bone_name.unwrap_or_default(),
                e.combat_stance.unwrap_or_default(),
                family,
            ))
            .or_insert((0, key));
        n.0 += 1;
    }
    for ((kind, bone, stance, family), (n, example)) in counts {
        println!("{n}\ttype {kind:?}\t{bone}\t{stance}\t{family}\t{example}");
    }
}
