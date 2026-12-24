//! Every doorway between two rooms of an area, with the room that owns it, the
//! room it leads to, its middle and its size in metres.
//!
//! Usage: `portal_dump <area id> [<part of a room name>]`
fn main() {
    let mut args = std::env::args().skip(1);
    let area = args.next().expect("usage: portal_dump <area id> [<room>]");
    let want = args.next().unwrap_or_default().to_ascii_lowercase();
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("install");
    let parsed = swtor_world::areas::ParsedArea::read(&install, &area).expect("area");
    for p in swtor_world::lighting::room_portal_quads_from(&parsed) {
        if p.from.contains(&want) || p.to.contains(&want) {
            let [x, y, z] = p.center;
            let [u, v] = p.half_extents_xz.map(|h| h * 2.0);
            println!(
                "{} -> {} at [{x:.1} {y:.1} {z:.1}], {u:.1} by {v:.1}",
                p.from, p.to
            );
        }
    }
}
