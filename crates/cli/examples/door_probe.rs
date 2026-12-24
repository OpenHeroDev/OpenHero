//! What walking collision keeps near a doorway: every placed model whose box
//! reaches within a radius of a point (metres), with its room, path,
//! materials, triangle count and whether the viewer's walking collision
//! keeps it, and why not when it does not.
//!
//! cargo run --release -p cli --example door_probe -- <area id> <x> <y> <z> [radius] [path filter]

use swtor_story::placeables::{area_models_with_placeables, blocks_walking};

/// A material's `PolyType`, `Visibility`, `GeometryType` and `AlphaMode`.
fn meta(install: &tor_vfs::Install, name: &str) -> String {
    let Some(path) = fmt_swtor::mat::install_path(name) else {
        return String::new();
    };
    let Some(Ok(bytes)) = install.read(&path) else {
        return "?".into();
    };
    let text = String::from_utf8_lossy(&bytes);
    let tag = |t: &str| {
        text.split(&format!("<{t}>"))
            .nth(1)
            .and_then(|r| r.split('<').next())
            .unwrap_or("")
            .to_string()
    };
    format!(
        "{{{}/{}/{}/{}}}",
        tag("PolyType"),
        tag("Visibility"),
        tag("GeometryType"),
        tag("AlphaMode")
    )
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let id = &a[0];
    let p: [f32; 3] = [
        a[1].parse().unwrap(),
        a[2].parse().unwrap(),
        a[3].parse().unwrap(),
    ];
    let radius: f32 = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(3.0);
    let filter = a.get(5).map(|f| f.to_ascii_lowercase());
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let (_, placed, _) = area_models_with_placeables(&install, id).expect("area");
    let parts = swtor_world::areas::placed_parts(&install, &placed);
    let mut hits = Vec::new();
    for (i, pl) in placed.iter().enumerate() {
        let tris: usize = pl.model.meshes.iter().map(|m| m.indices.len() / 3).sum();
        let mut near = false;
        let mut mats = Vec::new();
        for part in parts.iter().filter(|q| q.placement == i) {
            let b = &part.bounds;
            let inside = (0..3).all(|k| p[k] >= b.min[k] - radius && p[k] <= b.max[k] + radius);
            if inside {
                near = true;
            }
            mats.push(format!(
                "{}{}{}",
                part.material.clone().unwrap_or_default(),
                part.material
                    .as_deref()
                    .map(|m| meta(&install, m))
                    .unwrap_or_default(),
                if part.occluder.is_some() {
                    "[solid]"
                } else {
                    "[nosolid]"
                }
            ));
        }
        if !near {
            continue;
        }
        if let Some(f) = &filter {
            if !pl.path.to_ascii_lowercase().contains(f) {
                continue;
            }
        }
        let lower = pl.path.to_ascii_lowercase();
        let why = if !blocks_walking(pl) {
            "NOT: placeable dyn"
        } else if swtor_world::areas::design_helper(&pl.path)
            || swtor_world::areas::fade_portal(&pl.path)
        {
            "NOT: helper"
        } else if ["phase", "barrier", "forcefield", "blocker", "story_gate"]
            .iter()
            .any(|w| lower.contains(w))
        {
            "NOT: name"
        } else if !mats.is_empty() && !mats.iter().any(|m| m.ends_with("[solid]")) {
            "NOT: translucent"
        } else {
            "BLOCKS"
        };
        hits.push((why, pl, tris, mats));
    }
    if radius > 500.0 && a.get(6).is_none() {
        // A whole-area census: one line per distinct model and materials.
        let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
        for (why, pl, tris, mats) in &hits {
            *seen
                .entry(format!(
                    "{why:18} {tris} tris {} :: {}",
                    pl.path,
                    mats.join(" | ")
                ))
                .or_default() += 1;
        }
        for (line, n) in seen {
            println!("{n:5}x {line}");
        }
        return;
    }
    for (why, pl, tris, mats) in hits {
        println!(
            "{why:18} {} tris  [{}] ({:.1},{:.1},{:.1}) rot({:.0},{:.0},{:.0}) {}\n    {}",
            tris,
            pl.room,
            pl.position[0],
            pl.position[1],
            pl.position[2],
            pl.rotation[0],
            pl.rotation[1],
            pl.rotation[2],
            pl.path,
            mats.join(" | ")
        );
    }
}
