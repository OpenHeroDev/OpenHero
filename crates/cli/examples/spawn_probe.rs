//! Drops the player's capsule at an area's arrival point onto the same
//! collision the viewer builds (placed models that block walking, plus the
//! area's terrain tiles), and reports where it comes to rest, with the
//! terrain heights around the point.
//!
//! cargo run --release -p cli --example spawn_probe -- <area id>

use fmt_swtor::math::V3;
use swtor_story::placeables::{area_models_with_placeables, blocks_walking};
use swtor_world::collision::{Body, Collision, Motion};
use swtor_world::spawners::GR2_TO_METRES;

fn main() {
    let id = std::env::args()
        .nth(1)
        .expect("usage: spawn_probe <area id>");
    let root = tor_vfs::Install::find().expect("no install; set OPENHERO_GAME_DIR");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let (area, placed, _) = area_models_with_placeables(&install, &id).expect("area");
    let walked: Vec<_> = placed.into_iter().filter(blocks_walking).collect();
    let mut collision = Collision::from_placed(&walked);
    let tiles = match swtor_world::terrain::area_tiles(&install, &id) {
        Ok((_, tiles, problems)) => {
            println!(
                "terrain: {} tiles, {} problems",
                tiles.len(),
                problems.len()
            );
            tiles
        }
        Err(e) => {
            println!("terrain: {e}");
            vec![]
        }
    };
    collision.add_terrain_tiles(&tiles);
    println!(
        "collision: {} triangles, {} terrain tiles",
        collision.len(),
        collision.terrain_tile_count()
    );
    println!("paths:");
    for p in &area.paths {
        let first = p
            .points
            .first()
            .map(|pt| V3::from_array(pt.position) * GR2_TO_METRES);
        let ground = first.and_then(|f| {
            tiles.iter().find_map(|t| {
                let mesh = t.to_mesh_lod(0);
                mesh.indices.as_chunks::<3>().0.iter().find_map(|tri| {
                    let [a, b, c] = [0, 1, 2].map(|k| mesh.positions[tri[k] as usize]);
                    let d = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
                    if d.abs() < 1e-9 {
                        return None;
                    }
                    let w0 = ((b[2] - c[2]) * (f.x - c[0]) + (c[0] - b[0]) * (f.z - c[2])) / d;
                    let w1 = ((c[2] - a[2]) * (f.x - c[0]) + (a[0] - c[0]) * (f.z - c[2])) / d;
                    let w2 = 1.0 - w0 - w1;
                    (w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4)
                        .then(|| w0 * a[1] + w1 * b[1] + w2 * c[1])
                })
            })
        });
        println!(
            "  {:<40} {:<50} {} points, first {:?}, terrain {:?}",
            p.name,
            p.fqn,
            p.points.len(),
            first.map(|f| (f.x.round(), (f.y * 100.0).round() / 100.0, f.z.round())),
            ground.map(|g| (g * 100.0).round() / 100.0)
        );
    }
    let Some(point) = area.arrival().and_then(|p| p.points.first()) else {
        println!("no arrival point");
        return;
    };
    let start = V3::from_array(point.position) * GR2_TO_METRES;
    println!("arrival {:.2} {:.2} {:.2}", start.x, start.y, start.z);
    for t in &tiles {
        if let Some((lo, hi)) = t.bounds()
            && (lo.x..=hi.x).contains(&start.x)
            && (lo.z..=hi.z).contains(&start.z)
        {
            println!(
                "  under it: tile in {} bounds y {:.2}..{:.2} (x {:.1}..{:.1}, z {:.1}..{:.1})",
                t.room, lo.y, hi.y, lo.x, hi.x, lo.z, hi.z
            );
            // The drawn surface's height exactly under the point.
            let mesh = t.to_mesh_lod(0);
            for tri in mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] = [0, 1, 2].map(|k| mesh.positions[tri[k] as usize]);
                let d = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
                if d.abs() < 1e-9 {
                    continue;
                }
                let w0 = ((b[2] - c[2]) * (start.x - c[0]) + (c[0] - b[0]) * (start.z - c[2])) / d;
                let w1 = ((c[2] - a[2]) * (start.x - c[0]) + (a[0] - c[0]) * (start.z - c[2])) / d;
                let w2 = 1.0 - w0 - w1;
                if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                    let y = w0 * a[1] + w1 * b[1] + w2 * c[1];
                    println!(
                        "    terrain surface under the arrival: y {y:.2} ({:+.2} m from the arrival)",
                        y - start.y
                    );
                }
            }
        }
    }
    let body = Body::default();
    let settled = collision.spawn_feet(&body, start);
    if settled != start {
        println!("  spawn_feet lifts it to y {:.2}", settled.y);
    }
    let mut motion = Motion {
        feet: settled,
        ..Default::default()
    };
    for i in 0..200 {
        collision.step(&body, &mut motion, V3::ZERO, 0.025);
        if i == 0 || i == 199 {
            println!(
                "  after {:>3} ticks: feet y {:.2}, grounded {}",
                i + 1,
                motion.feet.y,
                motion.grounded
            );
        }
    }
}
