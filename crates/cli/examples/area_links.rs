//! The ways out of each area that its map notes mark: notes whose `mpn.*`
//! record holds a map link (`mapLinkAreaId`) to another area. For each link
//! it prints where the note is, the area it leads to, whether that area has
//! a folder in the install, and whether the destination has a link back.
//!
//! cargo run --release -p cli --example area_links -- [area id ...]
//! With no ids it walks every area the GOM lists.

use std::collections::HashMap;

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let all = swtor_world::arealist::discover_from_gom(&install, &catalog);
    let names: HashMap<String, String> =
        all.iter().map(|a| (a.id.clone(), a.name.clone())).collect();
    let name_of = |id: &str| {
        names
            .get(id)
            .cloned()
            .or_else(|| swtor_world::arealist::read_area(&install, id).map(|a| a.name))
            .unwrap_or_else(|| "?".into())
    };
    let mut ids: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("--"))
        .collect();
    let icons = std::env::args().any(|a| a == "--icons");
    if std::env::args().any(|a| a == "--notes") {
        for id in &ids {
            for n in swtor_world::map_notes::load(&install, &catalog, id) {
                if n.icon == "QuestCircle" || n.icon.is_empty() {
                    continue;
                }
                println!(
                    "{id} [{}]: {} {} at ({:.1}, {:.1}, {:.1}) link {:?} [{}] text {:?}",
                    name_of(id),
                    n.icon,
                    n.record,
                    n.at[0],
                    n.at[1],
                    n.at[2],
                    n.link_area,
                    n.link_area
                        .map(|l| name_of(&l.to_string()))
                        .unwrap_or_default(),
                    n.text
                );
            }
        }
        return;
    }
    if ids.is_empty() {
        ids = all.iter().map(|a| a.id.clone()).collect();
    }
    let mut cache: HashMap<String, Vec<swtor_world::map_notes::AreaNote>> = HashMap::new();
    let mut notes_of = |id: &str| -> Vec<swtor_world::map_notes::AreaNote> {
        cache
            .entry(id.to_string())
            .or_insert_with(|| swtor_world::map_notes::load(&install, &catalog, id))
            .clone()
    };
    if icons {
        let mut count: std::collections::BTreeMap<String, (usize, Vec<String>)> =
            Default::default();
        for id in &ids {
            for n in swtor_world::map_notes::load(&install, &catalog, id) {
                let e = count.entry(n.icon.clone()).or_default();
                e.0 += 1;
                if e.1.len() < 6 && !e.1.contains(&n.record) {
                    e.1.push(n.record.clone());
                }
            }
        }
        for (icon, (n, ex)) in count {
            println!("{icon:?} {n}: {}", ex.join(" | "));
        }
        return;
    }
    let page_ids = |id: &str| -> Vec<u64> {
        catalog
            .records_starting_with(&install, &format!("world.areas.{id}.mapdata"))
            .into_iter()
            .flat_map(|(_, _, f)| fmt_swtor::gom::known::WorldAreaMeta::from_fields(&f).pages)
            .filter_map(|p| p.id)
            .collect()
    };
    let (mut own_page, mut dest_page, mut neither) = (0, 0, 0);
    let (mut links, mut other_area, mut has_folder, mut has_back, mut areas_with) = (0, 0, 0, 0, 0);
    for id in &ids {
        let notes = notes_of(id);
        let own: u64 = id.parse().unwrap_or(0);
        let mut any = false;
        for n in notes.iter().filter(|n| n.link_area.is_some()) {
            links += 1;
            let dest = n.link_area.unwrap();
            if dest == own {
                continue;
            }
            other_area += 1;
            any = true;
            let dest_s = dest.to_string();
            let folder = install
                .read(&format!(
                    "{}/area.dat",
                    swtor_world::areas::area_folder(&dest_s)
                ))
                .is_some_and(|r| r.is_ok());
            has_folder += usize::from(folder);
            let back = if folder {
                notes_of(&dest_s)
                    .iter()
                    .find(|b| b.link_area == Some(own))
                    .map(|b| {
                        format!(
                            "back at ({:.1}, {:.1}, {:.1}) {}",
                            b.at[0], b.at[1], b.at[2], b.record
                        )
                    })
            } else {
                None
            };
            has_back += usize::from(back.is_some());
            let (in_own, in_dest) = match n.link_map {
                Some(m) => (page_ids(id).contains(&m), page_ids(&dest_s).contains(&m)),
                None => (false, false),
            };
            own_page += usize::from(in_own);
            dest_page += usize::from(in_dest && !in_own);
            neither += usize::from(!in_own && !in_dest);
            println!(
                "{id} [{}] ({} pages) -> [{}]: page {:?} own {in_own} dest {in_dest}: {} at ({:.1}, {:.1}, {:.1}) icon {} hidden {} -> {dest} folder {folder} {}",
                name_of(id),
                page_ids(id).len(),
                name_of(&dest_s),
                n.link_map,
                n.record,
                n.at[0],
                n.at[1],
                n.at[2],
                n.icon,
                n.hidden,
                back.unwrap_or_else(|| "no link back".into())
            );
        }
        areas_with += usize::from(any);
    }
    println!(
        "{} areas, {areas_with} with links out; {links} link notes, {other_area} to another area, {has_folder} to an area in the install, {has_back} with a link back",
        ids.len()
    );
    println!(
        "of those: page in the source area {own_page}, page only in the destination {dest_page}, page in neither {neither}"
    );
}
