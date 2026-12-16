//! Reads the heightfield at the front of each `.hms` blob in a room file
//! (flag, size, holes, border floats, inner u16 heights x 1/512, per the
//! layout STE2's notes give), then the layer table and weights after it, and
//! compares the heights with the trailing mesh's samples, both ways round.
//!
//! cargo run --release -p fmt_swtor --example hms_field -- <room.dat> [tiles]

use fmt_swtor::area::{Prop, read_room};

struct Field {
    w: usize,
    d: usize,
    flag: u8,
    holes: bool,
    /// heights[y * w + x], game units.
    h: Vec<f32>,
    end: usize,
}

fn field(raw: &[u8]) -> Option<Field> {
    let u32_at = |o: usize| -> Option<usize> {
        Some(u32::from_le_bytes(raw.get(o..o + 4)?.try_into().ok()?) as usize)
    };
    let flag = raw[0];
    let w = u32_at(1)?;
    let d = u32_at(5)?;
    let mut o = 9;
    if flag & 8 != 0 {
        o += 12;
    }
    let holes = raw[o] != 0;
    o += 1;
    if holes {
        o += (w * d + 7) >> 3;
    }
    let f = |o: usize| f32::from_le_bytes(raw[o..o + 4].try_into().unwrap());
    let mut h = vec![f32::NAN; w * d];
    for x in 0..w {
        h[x] = f(o);
        h[(d - 1) * w + x] = f(o + 4);
        o += 8;
    }
    for y in 1..d - 1 {
        h[y * w] = f(o);
        h[y * w + w - 1] = f(o + 4);
        o += 8;
    }
    for x in 1..w - 1 {
        for y in 1..d - 1 {
            let v = u16::from_le_bytes([raw[o], raw[o + 1]]);
            h[y * w + x] = f32::from(v) * 0.001_953_154_8;
            o += 2;
        }
    }
    Some(Field {
        w,
        d,
        flag,
        holes,
        h,
        end: o,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&args[0]).expect("read");
    let count: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(5);
    let instances = read_room(&bytes).expect("room");
    let blobs: Vec<&Vec<u8>> = instances
        .iter()
        .filter_map(|i| {
            i.props.iter().find_map(|(p, v)| match v {
                Prop::Blob(b) if *p == fmt_swtor::hms::HEIGHT_BLOB => Some(b),
                _ => None,
            })
        })
        .collect();
    let (mut all_ok, mut table_ok) = (0, 0);
    for (t, blob) in blobs.iter().enumerate() {
        let raw = if blob.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
            let mut out = Vec::new();
            let mut dec = zstd::stream::read::Decoder::with_buffer(blob.as_slice()).unwrap();
            std::io::Read::read_to_end(&mut dec, &mut out).unwrap();
            out
        } else {
            miniz_oxide::inflate::decompress_to_vec_zlib(blob).unwrap()
        };
        let Some(fd) = field(&raw) else { continue };
        let tile = fmt_swtor::hms::read(blob).ok();
        // Layer table right after the heights.
        let n = raw[fd.end] as usize;
        let ids = &raw[fd.end + 1..fd.end + 1 + n.min(16)];
        let (gw, gd) = (2 * fd.w - 1, 2 * fd.d - 1);
        let wstart = fd.end + 1 + n;
        let weights_ok = n > 0
            && n <= 16
            && wstart + gw * gd * n <= raw.len()
            && (0..gw * gd).step_by(53).all(|r| {
                raw[wstart + r * n..wstart + (r + 1) * n]
                    .iter()
                    .map(|b| u32::from(*b))
                    .sum::<u32>()
                    == 255
            });
        if weights_ok {
            table_ok += 1;
        }
        // Compare with the trailing mesh: sample (i, j) against h at
        // (x=i, y=j) and at (x=j, y=i).
        let (mut same, mut swapped, mut n_s) = (0usize, 0usize, 0usize);
        if let Some(tile) = &tile {
            for s in &tile.samples {
                let (i, j) = (s.i as usize, s.j as usize);
                if i < fd.w && j < fd.d && (s.height - fd.h[j * fd.w + i]).abs() < 0.01 {
                    same += 1;
                }
                if j < fd.w && i < fd.d && (s.height - fd.h[i * fd.w + j]).abs() < 0.01 {
                    swapped += 1;
                }
                n_s += 1;
            }
        }
        // Spikes in the field itself.
        let mut spikes = 0;
        for y in 1..fd.d - 1 {
            for x in 1..fd.w - 1 {
                let c = fd.h[y * fd.w + x];
                let near = [
                    fd.h[y * fd.w + x - 1],
                    fd.h[y * fd.w + x + 1],
                    fd.h[(y - 1) * fd.w + x],
                    fd.h[(y + 1) * fd.w + x],
                ];
                if near.iter().all(|v| (c - v).abs() * 10.0 > 3.0) {
                    spikes += 1;
                }
            }
        }
        // The same inner block read the other way round: y outer, x inner.
        let mut alt = fd.h.clone();
        {
            let inner_at = fd.end - (fd.w - 2) * (fd.d - 2) * 2;
            let mut k = inner_at;
            for y in 1..fd.d - 1 {
                for x in 1..fd.w - 1 {
                    alt[y * fd.w + x] =
                        f32::from(u16::from_le_bytes([raw[k], raw[k + 1]])) * 0.001_953_154_8;
                    k += 2;
                }
            }
        }
        let mut alt_spikes = 0;
        for y in 1..fd.d - 1 {
            for x in 1..fd.w - 1 {
                let c = alt[y * fd.w + x];
                let near = [
                    alt[y * fd.w + x - 1],
                    alt[y * fd.w + x + 1],
                    alt[(y - 1) * fd.w + x],
                    alt[(y + 1) * fd.w + x],
                ];
                if near.iter().all(|v| (c - v).abs() * 10.0 > 3.0) {
                    alt_spikes += 1;
                }
            }
        }
        if t < count {
            // Seams against the float borders: how far row/column 1 sits from
            // row/column 0, in each order (a transposed inner block jumps).
            let seam = |h: &Vec<f32>| -> f32 {
                let mut s = 0.0;
                for x in 1..fd.w - 1 {
                    s += (h[fd.w + x] - h[x]).abs()
                        + (h[(fd.d - 2) * fd.w + x] - h[(fd.d - 1) * fd.w + x]).abs();
                }
                for y in 1..fd.d - 1 {
                    s += (h[y * fd.w + 1] - h[y * fd.w]).abs()
                        + (h[y * fd.w + fd.w - 2] - h[y * fd.w + fd.w - 1]).abs();
                }
                s * 10.0 / (4.0 * (fd.w as f32 - 2.0))
            };
            println!(
                "    y-outer order: spikes {alt_spikes}; mean border seam: x-outer {:.2} m, y-outer {:.2} m",
                seam(&fd.h),
                seam(&alt)
            );
            if let Some(target) = args.get(2).and_then(|a| a.parse::<usize>().ok())
                && target == t
            {
                // The first spike's neighbourhood, metres.
                'find: for y in 3..fd.d - 3 {
                    for x in 3..fd.w - 3 {
                        let c = fd.h[y * fd.w + x];
                        let near = [
                            fd.h[y * fd.w + x - 1],
                            fd.h[y * fd.w + x + 1],
                            fd.h[(y - 1) * fd.w + x],
                            fd.h[(y + 1) * fd.w + x],
                        ];
                        if near.iter().all(|v| (c - v).abs() * 10.0 > 3.0) {
                            println!("    spike at x {x} y {y}; 7x7 heights in metres:");
                            for yy in y - 3..=y + 3 {
                                let row: Vec<String> = (x - 3..=x + 3)
                                    .map(|xx| format!("{:7.2}", fd.h[yy * fd.w + xx] * 10.0))
                                    .collect();
                                println!("      {}", row.join(" "));
                            }
                            let raw_at = fd.end - (fd.w - 2) * (fd.d - 2) * 2
                                + ((x - 1) * (fd.d - 2) + (y - 1)) * 2;
                            println!(
                                "      raw u16 at the spike: {:02x} {:02x}",
                                raw[raw_at],
                                raw[raw_at + 1]
                            );
                            break 'find;
                        }
                    }
                }
            }
        }
        if weights_ok && spikes == 0 {
            all_ok += 1;
        }
        if t < count {
            println!(
                "tile {t}: flag {:#04x} {}x{} holes {} heights end {} | layers {n} ids {ids:?} weights {} | mesh samples {n_s}: same {same}, swapped {swapped} | field spikes {spikes}",
                fd.flag,
                fd.w,
                fd.d,
                fd.holes,
                fd.end,
                if weights_ok { "ok" } else { "BAD" }
            );
        }
    }
    println!(
        "{} tiles: layer table + weights found right after the heights in {table_ok}; no spikes and table ok in {all_ok}",
        blobs.len()
    );
}
