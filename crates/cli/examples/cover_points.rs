//! The cover points an area places (`\engine\cover_point.cvr` room
//! instances): how many each room holds, every property of the first few
//! with the spot each becomes, and the spots the game loads.
//!
//! cargo run --release -p cli --example cover_points -- <area id> [shown]

use std::collections::BTreeMap;

use fmt_swtor::area::{self, Prop};
use swtor_world::areas::ParsedArea;
use swtor_world::cover::{CoverKind, CoverNode, cover_nodes, spots_of};

/// The name of a property whose meaning is known, or `-`.
fn property_name(id: u32) -> &'static str {
    match id {
        area::POSITION => "position",
        area::ROTATION => "rotation",
        area::SCALE => "scale",
        area::PARENT => "parent",
        area::COVER_TYPE => "cover type",
        area::COVER_EDGE_POINT => "edge point",
        area::COVER_EDGE_LENGTH => "edge length",
        // These two are only named here. Nothing reads them.
        0x7d9c_b993 => "changed flag",
        0x1373_8cc3 => "edge direction",
        _ => "-",
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let id = &args[0];
    let shown: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(4);
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let parsed = ParsedArea::read(&install, id).expect("read area");
    let cover: Vec<(u64, String)> = parsed
        .area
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
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        for inst in instances {
            let Some((_, path)) = cover.iter().find(|(a, _)| *a == inst.asset) else {
                continue;
            };
            if !path.to_ascii_lowercase().ends_with(".cvr") {
                continue;
            }
            *per_room.entry(room.clone()).or_insert(0usize) += 1;
            for (p, v) in &inst.props {
                let e = census.entry(*p).or_default();
                e.0 += 1;
                let shown = match v {
                    Prop::Word(w) => format!("{:.3}", f32::from_le_bytes(*w)),
                    Prop::Vec3(x) if *p != area::POSITION => {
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
                    let name = property_name(*p);
                    match v {
                        Prop::Word(w) => {
                            println!("    {p:08x} {name} = {:.4}", f32::from_le_bytes(*w));
                        }
                        other => println!("    {p:08x} {name} {other:?}"),
                    }
                }
                match CoverNode::read(inst) {
                    Some(node) => match node.spot() {
                        Some(spot) => println!("    {:?} spot: {spot:?}", node.kind),
                        None => println!("    {:?}: not a spot", node.kind),
                    },
                    None => println!("    left out: a value is missing or not finite"),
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
            "  {p:08x} {} on {n}: {} distinct; {}",
            property_name(*p),
            values.len(),
            top.join(" | ")
        );
    }
    let nodes = cover_nodes(&parsed);
    let of = |kind: CoverKind| nodes.iter().filter(|n| n.kind == kind).count();
    let spots = spots_of(&nodes);
    println!(
        "{} automatic, {} manual, {} exclusions; {} spots after exclusions and duplicates",
        of(CoverKind::Automatic),
        of(CoverKind::Manual),
        of(CoverKind::Exclusion),
        spots.len()
    );
    for (i, spot) in spots.iter().take(shown).enumerate() {
        println!(
            "  spot {i}: position {:?} cm, facing {} degrees, half length {} cm, height {} cm",
            spot.position, spot.facing_deg, spot.half_length_cm, spot.height_cm
        );
    }
}
