//! Checks sight and walking routes between pairs of points on an area's real
//! walking collision. It prints whether each line is blocked, and the length
//! and cost of the walking route.
//!
//! cargo run --release -p cli --example sight_probe -- <area id> <max expansions> <x> <y> <z> <x> <y> <z> [more pairs]

use fmt_swtor::math::V3;
use swtor_story::placeables::{area_models_with_placeables, blocks_walking};
use swtor_world::areas::Placed;
use swtor_world::collision::{Body, Collision};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let id = &a[0];
    let cap: usize = a[1].parse().expect("max expansions");
    let n: Vec<f32> = a[2..]
        .iter()
        .map(|v| v.parse().expect("a number"))
        .collect();
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let (_, placed, _) = area_models_with_placeables(&install, id).expect("area");
    let mut passable: std::collections::HashSet<String> = Default::default();
    for pl in &placed {
        for name in &pl.model.materials {
            if swtor_world::materials::flags(&install, name).is_some_and(|f| !f.collides) {
                passable.insert(name.clone());
            }
        }
    }
    let walked: Vec<&Placed> = placed
        .iter()
        .filter(|p| blocks_walking(p))
        .filter(|p| {
            !swtor_world::areas::design_helper(&p.path) && !swtor_world::areas::fade_portal(&p.path)
        })
        .collect();
    let bare = Collision::from_placed_refs_skipping(&walked, &passable);
    let mut full = bare.clone();
    if let Ok((_, tiles, _)) = swtor_world::terrain::area_tiles(&install, id) {
        full.add_terrain_tiles(&tiles);
    }
    println!("{} terrain tiles", full.terrain_tile_count());
    let body = Body::default();
    for p in n.chunks_exact(6) {
        let (from, to) = (V3::new(p[0], p[1], p[2]), V3::new(p[3], p[4], p[5]));
        let eye = |v: V3| V3::new(v.x, v.y + 1.5, v.z);
        println!(
            "{from:?} -> {to:?} ({:.1} m): under terrain {} and {}, sight blocked {} (without terrain {})",
            (to - from).length(),
            full.under_terrain(eye(from)),
            full.under_terrain(eye(to)),
            full.segment_blocked(eye(from), eye(to)),
            bare.segment_blocked(eye(from), eye(to)),
        );
        let start = std::time::Instant::now();
        let route = full.find_path(&body, from, to, cap);
        let ms = start.elapsed().as_secs_f32() * 1000.0;
        match route {
            Some(r) => println!("  route of {} points in {ms:.1} ms: {r:?}", r.len()),
            None => println!("  no route within {cap} steps, {ms:.1} ms"),
        }
    }
}
