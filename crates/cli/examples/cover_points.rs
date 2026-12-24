//! The cover points an area places (`\engine\cover_point.cvr` room
//! instances): how many each room holds, and every property of the first
//! few, so the properties' meaning can be read off their values.
//!
//! cargo run --release -p cli --example cover_points -- <area id> [shown]

use std::collections::BTreeMap;

use fmt_swtor::area::{Prop, read_area, read_room};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let id = &args[0];
    let shown: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(4);
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let dir = format!("/resources/world/areas/{id}");
    let area = read_area(&install.read(&format!("{dir}/area.dat")).unwrap().unwrap()).unwrap();
    let cover: Vec<(u64, String)> = area
        .assets
        .iter()
        .filter(|(_, p)| p.to_ascii_lowercase().contains("cover"))
        .cloned()
        .collect();
    for (aid, path) in &cover {
        println!("asset {aid:016x} {path}");
    }
    let mut per_room = BTreeMap::new();
    let mut printed = 0;
    // Each property id, the kinds it is stored as, and its values' range.
    let mut census: BTreeMap<u32, (usize, BTreeMap<String, usize>)> = BTreeMap::new();
    for room in &area.rooms {
        let Some(Ok(bytes)) = install.read(&format!("{dir}/{room}.dat")) else {
            continue;
        };
        let Ok(instances) = read_room(&bytes) else {
            continue;
        };
        for inst in &instances {
            let Some((_, path)) = cover.iter().find(|(a, _)| *a == inst.asset) else {
                continue;
            };
            if !path.ends_with(".cvr") {
                continue;
            }
            *per_room.entry(room.clone()).or_insert(0usize) += 1;
            for (p, v) in &inst.props {
                let e = census.entry(*p).or_default();
                e.0 += 1;
                let shown = match v {
                    Prop::Word(w) => format!("{:.3}", f32::from_le_bytes(*w)),
                    Prop::Vec3(x) if *p != fmt_swtor::area::POSITION => {
                        format!("[{:.2},{:.2},{:.2}]", x[0], x[1], x[2])
                    }
                    Prop::Vec3(_) => "position".into(),
                    other => format!("{other:?}"),
                };
                *e.1.entry(shown).or_default() += 1;
            }
            if printed < shown {
                printed += 1;
                println!("{room}: instance {:x}", inst.id);
                for (p, v) in &inst.props {
                    match v {
                        Prop::Word(w) => println!("    {p:08x} = {:.4}", f32::from_le_bytes(*w)),
                        other => println!("    {p:08x} {other:?}"),
                    }
                }
            }
        }
    }
    let total: usize = per_room.values().sum();
    println!("{total} cover points in {} rooms", per_room.len());
    for (room, n) in &per_room {
        println!("  {room}: {n}");
    }
    println!("properties:");
    for (p, (n, values)) in &census {
        let mut top: Vec<_> = values.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1));
        let top: Vec<String> = top
            .iter()
            .take(6)
            .map(|(v, c)| format!("{v} x{c}"))
            .collect();
        println!(
            "  {p:08x} on {n}: {} distinct; {}",
            values.len(),
            top.join(" | ")
        );
    }
}
