//! Every map page of an area with its world-map rectangle, its minimap
//! rectangle (`mapPageMiniMinCoord` / `mapPageMiniMaxCoord`, game units) and
//! the minimap tiles the install holds for it
//! (`minimaps/<mapName>_<x>_<z>_r.dds`).
//!
//! With `--orient <mapName>`, it also checks how the tiles lie: it samples
//! the page's world-map texture and the tile mosaic at the same world points
//! under each combination of tile order and in-tile flips, and prints the
//! brightness correlation of each, best first.
//!
//! Usage: `minimap_tiles_probe [<area id>] [--orient <mapName>]`. The default
//! area is Tython.
use fmt_swtor::gom::known::{MapPage, WorldAreaMeta};

fn tile_path(area: &str, name: &str, x: u32, z: u32) -> String {
    format!("/resources/world/areas/{area}/minimaps/{name}_{x:02}_{z:02}_r.dds")
}

fn grid(install: &tor_vfs::Install, area: &str, name: &str) -> (u32, u32, u32) {
    let (mut nx, mut nz, mut count) = (0u32, 0u32, 0u32);
    for x in 0..100u32 {
        let mut row = 0;
        for z in 0..100u32 {
            if install
                .read(&tile_path(area, name, x, z))
                .is_some_and(|r| r.is_ok())
            {
                row += 1;
                count += 1;
                nx = nx.max(x + 1);
                nz = nz.max(z + 1);
            }
        }
        if row == 0 && x > nx + 2 {
            break;
        }
    }
    (nx, nz, count)
}

fn luma(p: &[u8]) -> f64 {
    0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2])
}

fn orient(install: &tor_vfs::Install, area: &str, page: &MapPage) {
    let name = page.map_name.to_ascii_lowercase();
    let (nx, nz, _) = grid(install, area, &name);
    let (Some(mn), Some(mx), Some(mmn), Some(mmx)) = (
        page.min_coord,
        page.max_coord,
        page.mini_min_coord,
        page.mini_max_coord,
    ) else {
        println!("{name}: no rectangles");
        return;
    };
    let tex = install
        .read(&format!("/resources/world/areas/{area}/{name}_r.dds"))
        .and_then(|r| r.ok())
        .and_then(|b| fmt_swtor::dds::read(&b).ok())
        .expect("page texture");
    let mut tiles = std::collections::HashMap::new();
    for x in 0..nx {
        for z in 0..nz {
            if let Some(d) = install
                .read(&tile_path(area, &name, x, z))
                .and_then(|r| r.ok())
                .and_then(|b| fmt_swtor::dds::read(&b).ok())
            {
                tiles.insert((x, z), d);
            }
        }
    }
    println!(
        "{name}: page texture {}x{}, {} tiles of {}x{}",
        tex.width,
        tex.height,
        tiles.len(),
        tiles.values().next().map_or(0, |t| t.width),
        tiles.values().next().map_or(0, |t| t.height)
    );
    // The world points: a grid over the part of the minimap rectangle the
    // page texture also covers.
    let lo = [mmn[0].max(mn[0]), mmn[2].max(mn[2])];
    let hi = [mmx[0].min(mx[0]), mmx[2].min(mx[2])];
    let samples = 240;
    let mut results = Vec::new();
    for combo in 0..32u32 {
        let flip_tx = combo & 1 != 0;
        let flip_tz = combo & 2 != 0;
        let flip_u = combo & 4 != 0;
        let flip_v = combo & 8 != 0;
        let swap_uv = combo & 16 != 0;
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for sy in 0..samples {
            for sx in 0..samples {
                let wx = lo[0] + (hi[0] - lo[0]) * (sx as f32 + 0.5) / samples as f32;
                let wz = lo[1] + (hi[1] - lo[1]) * (sy as f32 + 0.5) / samples as f32;
                // The page texture: u follows +x, v follows +z.
                let pu = (wx - mn[0]) / (mx[0] - mn[0]);
                let pv = (wz - mn[2]) / (mx[2] - mn[2]);
                let px = ((pu * tex.width as f32) as u32).min(tex.width - 1);
                let py = ((pv * tex.height as f32) as u32).min(tex.height - 1);
                let pi = ((py * tex.width + px) * 4) as usize;
                if tex.rgba[pi + 3] < 128 {
                    continue;
                }
                // The mosaic.
                let fx = (wx - mmn[0]) / (mmx[0] - mmn[0]) * nx as f32;
                let fz = (wz - mmn[2]) / (mmx[2] - mmn[2]) * nz as f32;
                let (mut ti, mut tj) = (fx.floor() as u32, fz.floor() as u32);
                let (mut u, mut v) = (fx.fract(), fz.fract());
                if flip_tx {
                    ti = nx - 1 - ti.min(nx - 1);
                }
                if flip_tz {
                    tj = nz - 1 - tj.min(nz - 1);
                }
                if flip_u {
                    u = 1.0 - u;
                }
                if flip_v {
                    v = 1.0 - v;
                }
                if swap_uv {
                    std::mem::swap(&mut u, &mut v);
                }
                let Some(t) = tiles.get(&(ti, tj)) else {
                    continue;
                };
                let tx = ((u * t.width as f32) as u32).min(t.width - 1);
                let ty = ((v * t.height as f32) as u32).min(t.height - 1);
                let ti = ((ty * t.width + tx) * 4) as usize;
                a.push(luma(&tex.rgba[pi..pi + 4]));
                b.push(luma(&t.rgba[ti..ti + 4]));
            }
        }
        let n = a.len() as f64;
        if n < 10.0 {
            continue;
        }
        let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
        let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
        for (x, y) in a.iter().zip(&b) {
            sab += (x - ma) * (y - mb);
            saa += (x - ma) * (x - ma);
            sbb += (y - mb) * (y - mb);
        }
        let r = sab / (saa.sqrt() * sbb.sqrt()).max(1e-9);
        results.push((
            r,
            format!(
                "tile x reversed {flip_tx}, tile z reversed {flip_tz}, u flipped {flip_u}, v flipped {flip_v}, u and v swapped {swap_uv} ({} samples)",
                a.len()
            ),
        ));
    }
    results.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (r, what) in results.iter().take(6) {
        println!("  correlation {r:+.3}: {what}");
    }
}

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("install");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let area = args
        .first()
        .filter(|a| !a.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| "4611686019869492753".into());
    let orient_name = args
        .iter()
        .position(|a| a == "--orient")
        .and_then(|i| args.get(i + 1))
        .map(|s| s.to_ascii_lowercase());
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    let prefix = format!("world.areas.{area}.mapdata");
    for (_, _, fields) in catalog.records_starting_with(&install, &prefix) {
        let meta = WorldAreaMeta::from_fields(&fields);
        for p in &meta.pages {
            let name = p.map_name.to_ascii_lowercase();
            if let Some(want) = &orient_name {
                if *want == name {
                    orient(&install, &area, p);
                }
                continue;
            }
            let (nx, nz, count) = grid(&install, &area, &name);
            let size = |a: Option<[f32; 3]>, b: Option<[f32; 3]>| {
                a.zip(b).map(|(a, b)| (b[0] - a[0], b[2] - a[2]))
            };
            println!(
                "{name}: map {:?}..{:?} mini {:?}..{:?} mini size {:?} parent {:?} id {:?} tiles {nx}x{nz} ({count} present)",
                p.min_coord,
                p.max_coord,
                p.mini_min_coord,
                p.mini_max_coord,
                size(p.mini_min_coord, p.mini_max_coord),
                p.parent,
                p.id,
            );
        }
    }
}
