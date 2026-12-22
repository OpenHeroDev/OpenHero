//! Placeable models (from `plc.` spawners) nearest a point, in metres, with
//! the room they report and their scale: to find a usable or animated
//! object the room files do not place.
//!
//! cargo run --release -p cli --example near_placeables -- <area id> <x> <z> [count]

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let id = &a[0];
    let (x, z): (f32, f32) = (a[1].parse().unwrap(), a[2].parse().unwrap());
    let count: usize = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(10);
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let (_, placed, _) =
        swtor_story::placeables::area_models_with_placeables(&install, id).expect("area");
    let mut hits: Vec<(f32, &swtor_world::areas::Placed)> = placed
        .iter()
        .filter(|p| p.room.starts_with("placeables"))
        .map(|p| {
            (
                ((p.position[0] - x).powi(2) + (p.position[2] - z).powi(2)).sqrt(),
                p,
            )
        })
        .collect();
    hits.sort_by(|l, r| l.0.total_cmp(&r.0));
    for (d, p) in hits.into_iter().take(count) {
        println!(
            "{d:6.1} m  ({:.1}, {:.1}, {:.1})  rot {:?} scale {:?}  {}",
            p.position[0], p.position[1], p.position[2], p.rotation, p.scale, p.path
        );
    }
}
