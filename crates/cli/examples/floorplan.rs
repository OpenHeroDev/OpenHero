//! Draws an area's walkable floors top-down over a map page's minimap square,
//! optionally blended with the page's map texture, to check how a map lines
//! up with the world.
//!
//! cargo run --release -p cli --example floorplan -- <area id> <min_x> <min_z> <max_x> <max_z>
//!     <out.png> [--y lo,hi] [--map page.dds] [--flip-u] [--flip-v] [--swap]
//!
//! The square is in the game's map units (metres / 10), as `mapPageMiniMinCoord`
//! and `mapPageMiniMaxCoord` hold it. By default u follows +x and v follows +z.

use fmt_swtor::math::V3;
use swtor_story::placeables::{area_models_with_placeables, blocks_walking};
use swtor_world::collision::from_model;
use swtor_world::spawners::{GR2_TO_METRES, placement_turn};

const SIZE: usize = 1024;

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn write_png(path: &str, rgba: &[u8], w: usize, h: usize) {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    let mut raw = Vec::with_capacity((w * 4 + 1) * h);
    for row in rgba.chunks_exact(w * 4) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    // zlib with stored (uncompressed) deflate blocks: no dependency needed.
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, block) in blocks.iter().enumerate() {
        z.push(u8::from(i + 1 == blocks.len()));
        let len = block.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(block);
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for &b in &raw {
        s1 = (s1 + u32::from(b)) % 65_521;
        s2 = (s2 + s1) % 65_521;
    }
    z.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png).expect("write png");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 6 {
        eprintln!(
            "usage: floorplan <area> <min_x> <min_z> <max_x> <max_z> <out.png> [--y lo,hi] [--map f.dds] [--flip-u] [--flip-v] [--swap]"
        );
        std::process::exit(2);
    }
    let num = |i: usize| args[i].parse::<f32>().expect("number") * GR2_TO_METRES;
    let (min_x, min_z, max_x, max_z) = (num(1), num(2), num(3), num(4));
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .map(|i| args[i + 1].clone())
    };
    let has = |name: &str| args.iter().any(|a| a == name);
    let y_range = flag("--y").map(|s| {
        let v: Vec<f32> = s.split(',').map(|x| x.parse().unwrap()).collect();
        (v[0], v[1])
    });
    let (flip_u, flip_v, swap) = (has("--flip-u"), has("--flip-v"), has("--swap"));

    let root = tor_vfs::Install::find().expect("no install; set OPENHERO_GAME_DIR");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let (area, placed, _) = area_models_with_placeables(&install, &args[0]).expect("area");
    if let Some(p) = area.arrival().and_then(|a| a.points.first()) {
        let s = V3::from_array(p.position) * GR2_TO_METRES;
        println!("arrival point (metres): {:.2} {:.2} {:.2}", s.x, s.y, s.z);
    }

    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    if let Some(map) = flag("--map") {
        let img = fmt_swtor::dds::read(&std::fs::read(map).expect("read map")).expect("dds");
        assert_eq!((img.width as usize, img.height as usize), (SIZE, SIZE));
        for (i, px) in img.rgba.as_chunks::<4>().0.iter().enumerate() {
            let a = u32::from(px[3]);
            for c in 0..3 {
                rgba[i * 4 + c] = (u32::from(px[c]) * a / 255 / 2) as u8;
            }
            rgba[i * 4 + 3] = 255;
        }
    }

    let to_px = |p: V3| -> (f32, f32) {
        let mut u = (p.x - min_x) / (max_x - min_x);
        let mut v = (p.z - min_z) / (max_z - min_z);
        if swap {
            std::mem::swap(&mut u, &mut v);
        }
        if flip_u {
            u = 1.0 - u;
        }
        if flip_v {
            v = 1.0 - v;
        }
        (u * SIZE as f32, v * SIZE as f32)
    };

    let mut heights: std::collections::BTreeMap<i32, usize> = Default::default();
    let mut drawn = 0usize;
    for p in placed.iter().filter(|p| blocks_walking(p)) {
        let at = V3::from_array(p.position);
        let turn = placement_turn(p.rotation);
        let scale = V3::from_array(p.scale);
        for t in from_model(&p.model) {
            let t = t.placed(at, turn, scale);
            if t.normal().y.abs() < 0.7 {
                continue;
            }
            let y = (t.a.y + t.b.y + t.c.y) / 3.0;
            *heights.entry((y * 2.0).round() as i32).or_default() += 1;
            if let Some((lo, hi)) = y_range
                && (y < lo || y > hi)
            {
                continue;
            }
            drawn += 1;
            // Colour by height: low = red, high = green.
            let k = ((y - 0.0) / 30.0).clamp(0.0, 1.0);
            let colour = [(255.0 * (1.0 - k)) as u8, (255.0 * k) as u8, 80, 255];
            let (a, b, c) = (to_px(t.a), to_px(t.b), to_px(t.c));
            let (x0, x1) = (
                a.0.min(b.0).min(c.0).floor() as i32,
                a.0.max(b.0).max(c.0).ceil() as i32,
            );
            let (y0, y1) = (
                a.1.min(b.1).min(c.1).floor() as i32,
                a.1.max(b.1).max(c.1).ceil() as i32,
            );
            let edge = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| {
                (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
            };
            for py in y0.max(0)..=y1.min(SIZE as i32 - 1) {
                for px in x0.max(0)..=x1.min(SIZE as i32 - 1) {
                    let s = (px as f32 + 0.5, py as f32 + 0.5);
                    let (e0, e1, e2) = (edge(a, b, s), edge(b, c, s), edge(c, a, s));
                    if (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0)
                        || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0)
                    {
                        let i = (py as usize * SIZE + px as usize) * 4;
                        for ch in 0..4 {
                            rgba[i + ch] =
                                ((u16::from(rgba[i + ch]) + u16::from(colour[ch])) / 2) as u8;
                        }
                    }
                }
            }
        }
    }
    println!("{drawn} floor triangles drawn; floor heights (m, count):");
    for (h, n) in heights.iter().filter(|(_, n)| **n > 20) {
        println!("  {:5.1}  {n}", *h as f32 / 2.0);
    }
    write_png(&args[5], &rgba, SIZE, SIZE);
}
