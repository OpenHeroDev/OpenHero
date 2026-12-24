//! Walks the player's capsule from a point along a heading on the viewer's
//! walking collision and, when it stops short, names the placement that
//! stops it by leaving each candidate out in turn.
//!
//! cargo run --release -p cli --example walk_from -- <area id> <x> <y> <z> <heading deg> [steps]

use fmt_swtor::math::{Quat, V3};
use swtor_story::placeables::{area_models_with_placeables, blocks_walking};
use swtor_world::areas::Placed;
use swtor_world::collision::{Body, Collision, Motion};

fn collision(placed: &[&Placed], passable: &std::collections::HashSet<String>) -> Collision {
    let mut c = Collision::from_placed_refs_skipping(placed, passable);
    if let Some(tiles) = TILES.get() {
        c.add_terrain_tiles(tiles);
    }
    c
}

static TILES: std::sync::OnceLock<Vec<swtor_world::terrain::PlacedTile>> =
    std::sync::OnceLock::new();

fn walk(c: &Collision, start: V3, forward: V3, steps: usize) -> V3 {
    let body = Body::default();
    let mut motion = Motion {
        feet: start,
        ..Default::default()
    };
    for _ in 0..steps {
        c.step(&body, &mut motion, forward * 0.08, 0.025);
    }
    motion.feet
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let id = &a[0];
    let p: Vec<f32> = a[1..4].iter().map(|v| v.parse().unwrap()).collect();
    let heading: f32 = a[4].parse().unwrap();
    let steps: usize = a.get(5).and_then(|v| v.parse().ok()).unwrap_or(120);
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let (_, placed, _) = area_models_with_placeables(&install, id).expect("area");
    if std::env::var("WALK_NOTERRAIN").is_err()
        && let Ok((_, tiles, _)) = swtor_world::terrain::area_tiles(&install, id)
    {
        let _ = TILES.set(tiles);
    }
    let mut passable: std::collections::HashSet<String> = Default::default();
    for pl in &placed {
        for name in &pl.model.materials {
            if swtor_world::materials::flags(&install, name).is_some_and(|f| !f.collides) {
                passable.insert(name.clone());
            }
        }
    }
    if std::env::var("WALK_NOPASS").is_ok() {
        passable.clear();
    }
    let walked: Vec<&Placed> = placed
        .iter()
        .filter(|p| blocks_walking(p))
        .filter(|p| {
            !swtor_world::areas::design_helper(&p.path) && !swtor_world::areas::fade_portal(&p.path)
        })
        .filter(|p| {
            let l = p.path.to_ascii_lowercase();
            !["phase", "barrier", "forcefield", "blocker", "story_gate"]
                .iter()
                .any(|w| l.contains(w))
        })
        .collect();
    let start = V3::new(p[0], p[1], p[2]);
    let forward = Quat::from_axis_degrees(V3::Y, heading).rotate(V3::new(0.0, 0.0, -1.0));
    let all = collision(&walked, &passable);
    let end = walk(&all, start, forward, steps);
    println!(
        "start {start:?} -> end {end:?} ({:.2} m of {:.2})",
        (end - start).length(),
        steps as f32 * 0.08
    );
    let near: Vec<usize> = walked
        .iter()
        .enumerate()
        .filter(|(_, pl)| {
            let d = ((pl.position[0] - end.x).powi(2) + (pl.position[2] - end.z).powi(2)).sqrt();
            d < 40.0
        })
        .map(|(i, _)| i)
        .collect();
    for i in near {
        let rest: Vec<&Placed> = walked
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, p)| *p)
            .collect();
        let c = collision(&rest, &passable);
        let e2 = walk(&c, start, forward, steps);
        if (e2 - end).length() > 0.5 {
            println!(
                "removing [{}] {} at ({:.1},{:.1},{:.1}) -> end {e2:?}",
                walked[i].room,
                walked[i].path,
                walked[i].position[0],
                walked[i].position[1],
                walked[i].position[2]
            );
        }
    }
}
