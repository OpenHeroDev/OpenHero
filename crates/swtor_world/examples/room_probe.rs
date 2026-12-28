//! Prints which room OpenHero places a camera in, that room's doorways, and
//! its own visible-room list.
//!
//! `cargo run -p swtor_world --example room_probe -- <area id> x,y,z ...`
use swtor_world::lighting;

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let area = args.next().ok_or("an area id is needed")?;
    let root = tor_vfs::Install::find().ok_or("no SWTOR install was found")?;
    let install = tor_vfs::Install::open(&root).map_err(|e| e.to_string())?;
    let parsed = swtor_world::areas::ParsedArea::read(&install, &area)?;
    let zones = lighting::room_zones_from(&parsed)?;
    let quads = lighting::room_portal_quads_from(&parsed);
    println!(
        "{} zones, {} outdoor; {} doorways with a target",
        zones.len(),
        zones.iter().filter(|z| z.lighting.outdoor).count(),
        quads.len()
    );
    let assets = parsed.area.asset_map();
    let mut untargeted = 0;
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        let all = instances
            .iter()
            .filter(|i| {
                assets
                    .get(&i.asset)
                    .is_some_and(|a| a.eq_ignore_ascii_case("\\engine\\portal.p"))
            })
            .count();
        let named = quads
            .iter()
            .filter(|q| q.from.eq_ignore_ascii_case(room))
            .count();
        if all != named {
            untargeted += all - named;
            println!("  {room}: {all} doorways, {named} with a target");
        }
    }
    println!("{untargeted} doorways without a target");
    for at in args {
        let v: Vec<f32> = at.split(',').filter_map(|n| n.parse().ok()).collect();
        let [x, y, z] = v[..] else { continue };
        let eye = [x, y, z];
        println!("\nat {eye:?}");
        let mut near: Vec<_> = zones.iter().map(|q| (q.distance(eye), q)).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (d, q) in near.iter().take(8) {
            println!(
                "  {d:.1} m {} outdoor {} box {:.0?} to {:.0?}",
                q.room, q.lighting.outdoor, q.min, q.max
            );
        }
        let Some(i) = lighting::zone_at_iter(zones.iter(), eye) else {
            continue;
        };
        let room = zones[i].room.to_ascii_lowercase();
        println!("  chosen: {room}");
        for q in &quads {
            if q.from == room || q.to == room {
                println!("    doorway {} -> {} at {:.0?}", q.from, q.to, q.center);
            }
        }
        let dir = swtor_world::areas::area_folder(&area);
        if let Some(Ok(bytes)) = install.read(&format!("{dir}/{room}.dat"))
            && let Ok(meta) = fmt_swtor::area::read_room_meta(&bytes)
        {
            println!(
                "    lists {:?}, scheme {:?}",
                meta.visible_rooms, meta.scheme
            );
            println!("    first bytes {:02x?}", &bytes[..bytes.len().min(64)]);
        }
    }
    Ok(())
}
