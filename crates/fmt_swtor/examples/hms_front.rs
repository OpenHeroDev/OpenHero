//! Dumps the front table of the terrain tiles (`.hms` blobs) in a room
//! file: the part before the mesh that `hms::read` skips. Prints the
//! decompressed size, every printable string in the front, and its first
//! bytes as hex, to see what names a tile's texture layers.
//!
//! cargo run --release -p fmt_swtor --example hms_front -- <room.dat> [tile index] [hex bytes]

use fmt_swtor::area::{Prop, read_room};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bytes =
        std::fs::read(args.first().expect("usage: hms_front <room.dat> [n] [hex]")).expect("read");
    let want: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let hex: usize = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(256);
    let instances = read_room(&bytes).expect("room");
    let blobs: Vec<&[u8]> = instances
        .iter()
        .filter_map(|i| {
            i.props.iter().find_map(|(p, v)| match v {
                Prop::Blob(b) if *p == fmt_swtor::hms::HEIGHT_BLOB => Some(b.as_slice()),
                _ => None,
            })
        })
        .collect();
    println!("{} terrain blobs in the room", blobs.len());
    if args.iter().any(|a| a == "--layers-all") {
        // For every tile: the layer table `[n][n ids]` right before a run of
        // 127 x 127 records of n bytes that each sum to 255.
        let (mut ok, mut bad) = (0, 0);
        let mut counts = std::collections::BTreeMap::new();
        for (t, blob) in blobs.iter().enumerate() {
            let raw = if blob.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
                let mut out = Vec::new();
                let mut dec = zstd::stream::read::Decoder::with_buffer(*blob).unwrap();
                std::io::Read::read_to_end(&mut dec, &mut out).unwrap();
                out
            } else {
                miniz_oxide::inflate::decompress_to_vec_zlib(blob).unwrap()
            };
            let layers = fmt_swtor::hms::read(blob).map(|t| t.layers).unwrap_or(0);
            let records = 127 * 127;
            let found = (0..raw.len().saturating_sub(1)).find(|&o| {
                let n = raw[o] as usize;
                if n == 0 || n > 16 {
                    return false;
                }
                let w = o + 1 + n;
                let end = w + records * n;
                end <= raw.len()
                    && (0..records).step_by(97).chain([records - 1]).all(|r| {
                        raw[w + r * n..w + (r + 1) * n]
                            .iter()
                            .map(|b| u32::from(*b))
                            .sum::<u32>()
                            == 255
                    })
            });
            match found {
                Some(o) => {
                    let n = raw[o] as usize;
                    let ids = &raw[o + 1..o + 1 + n];
                    if t < 6 {
                        println!(
                            "  tile {t}: table at {o}, {n} layers (mesh says {layers}), ids {ids:?}"
                        );
                    }
                    *counts.entry((n == layers, n)).or_insert(0) += 1;
                    ok += 1;
                }
                None => {
                    println!(
                        "  tile {t}: no table found (mesh says {layers} layers, {} bytes)",
                        raw.len()
                    );
                    bad += 1;
                }
            }
        }
        println!(
            "{ok} tiles with a table, {bad} without; (matches mesh layer count, layers): {counts:?}"
        );
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--find-str") {
        let needle = args[i + 1].to_ascii_lowercase();
        let mut shown = 0;
        for inst in &instances {
            let hit = inst.props.iter().any(
                |(_, v)| matches!(v, Prop::Str(s) if s.to_ascii_lowercase().contains(&needle)),
            );
            if !hit || shown >= 3 {
                continue;
            }
            shown += 1;
            println!(
                "instance {:x}, asset {:x}, {} props:",
                inst.id,
                inst.asset,
                inst.props.len()
            );
            for (p, v) in &inst.props {
                match v {
                    Prop::Blob(b) => println!("  {p:08x} blob {} bytes", b.len()),
                    Prop::Word(w) => println!("  {p:08x} word = {:.4}", f32::from_le_bytes(*w)),
                    other => println!("  {p:08x} {other:?}"),
                }
            }
        }
        let total = instances
            .iter()
            .filter(|inst| {
                inst.props.iter().any(
                    |(_, v)| matches!(v, Prop::Str(s) if s.to_ascii_lowercase().contains(&needle)),
                )
            })
            .count();
        println!("{total} instances hold a string with {needle:?}");
        return;
    }
    if args.iter().any(|a| a == "--props") {
        let tiles: Vec<_> = instances
            .iter()
            .filter(|i| {
                i.props
                    .iter()
                    .any(|(p, _)| *p == fmt_swtor::hms::HEIGHT_BLOB)
            })
            .collect();
        if let Some(inst) = tiles.get(want) {
            println!(
                "instance {:x}, asset {:x}, {} props:",
                inst.id,
                inst.asset,
                inst.props.len()
            );
            for (p, v) in &inst.props {
                match v {
                    Prop::Blob(b) => println!("  {p:08x} blob {} bytes", b.len()),
                    Prop::Word(w) => {
                        println!("  {p:08x} word {:?} = {:.4}", w, f32::from_le_bytes(*w))
                    }
                    other => println!("  {p:08x} {other:?}"),
                }
            }
        }
        return;
    }
    let Some(blob) = blobs.get(want) else { return };
    // The blob is the zlib or zstd stream itself.
    let stream = *blob;
    let raw = if stream.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        let mut out = Vec::new();
        let mut dec = zstd::stream::read::Decoder::with_buffer(stream).expect("zstd");
        std::io::Read::read_to_end(&mut dec, &mut out).expect("zstd read");
        out
    } else {
        miniz_oxide::inflate::decompress_to_vec_zlib(stream).expect("zlib")
    };
    if let Some(i) = args.iter().position(|a| a == "--hex") {
        for spec in args[i + 1].split(',') {
            let (at, len) = spec.split_once(':').map_or((spec, "96"), |(a, l)| (a, l));
            let (at, len): (usize, usize) = (at.parse().unwrap(), len.parse().unwrap());
            println!("@{at}:");
            for (row, chunk) in raw[at..(at + len).min(raw.len())].chunks(32).enumerate() {
                let h: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
                println!("  {:7}: {}", at + row * 32, h.join(" "));
            }
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--weights") {
        // Runs of `n`-byte records whose bytes sum to 255: the start and
        // length of every run of at least 64 records.
        let n: usize = args[i + 1].parse().unwrap();
        let sums = |s: usize| raw[s..s + n].iter().map(|b| u32::from(*b)).sum::<u32>() == 255;
        let mut s = 0;
        while s + n <= raw.len() {
            if !sums(s) {
                s += 1;
                continue;
            }
            let mut e = s;
            while e + n <= raw.len() && sums(e) {
                e += n;
            }
            let records = (e - s) / n;
            if records >= 64 {
                println!("run of {records} records of {n} bytes: {s}..{e}");
                s = e;
            } else {
                s += 1;
            }
        }
        return;
    }
    if args.iter().any(|a| a == "--tail") {
        // The mesh header: the last offset whose counts place the tables at
        // the end, with the index count repeated 8 bytes before it.
        let u32_at = |o: usize| u32::from_le_bytes(raw[o..o + 4].try_into().unwrap());
        let mut found = None;
        for at in (8..=raw.len() - 24).rev() {
            let (s, n) = (u32_at(at), u32_at(at + 4));
            if s == 0 || s >= 65_536 || n == 0 || u32_at(at - 8) != n {
                continue;
            }
            let end = at as i64 + 16 + i64::from(s) * 16 + i64::from(n) * 2;
            if (end - raw.len() as i64).abs() <= 4 {
                found = Some(at);
                break;
            }
        }
        let at = found.expect("header");
        println!("header at {at} of {}", raw.len());
        // Every u32 pair (64, 64) in the front: grid blocks, by the look.
        let mut marks = vec![];
        for o in 0..at.saturating_sub(8) {
            if u32_at(o) == 64 && u32_at(o + 4) == 64 {
                marks.push(o);
            }
        }
        println!("(64, 64) at: {marks:?}");
        // The float run's character, block by block: min, max, and how many
        // are whole numbers or in 0..1.
        let f32_at = |o: usize| f32::from_le_bytes(raw[o..o + 4].try_into().unwrap());
        let block = 2048;
        let mut o = 10;
        while o + block <= marks.last().copied().unwrap_or(at) {
            let vals: Vec<f32> = (o..o + block).step_by(4).map(f32_at).collect();
            let finite: Vec<f32> = vals
                .iter()
                .copied()
                .filter(|v| v.is_finite() && v.abs() < 1e6)
                .collect();
            let (lo, hi) = finite
                .iter()
                .fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
            let unit = finite.iter().filter(|v| (0.0..=1.0).contains(*v)).count();
            let tiny = vals.len() - finite.len();
            println!(
                "  @{o:6}: floats {lo:9.3}..{hi:9.3}  in 0..1: {unit:3}/{}  not-float: {tiny:3}  first {:?}",
                vals.len(),
                &vals[..4]
            );
            o += block;
        }
        for &m in &marks {
            let before: Vec<String> = (m.saturating_sub(24)..m)
                .map(|o| format!("{:02x}", raw[o]))
                .collect();
            let after: Vec<String> = (m + 8..(m + 40).min(at))
                .map(|o| format!("{:02x}", raw[o]))
                .collect();
            println!(
                "  @{m}: before {}  after {}",
                before.join(""),
                after.join(" ")
            );
        }
        let from = at.saturating_sub(4 * 120);
        let words: Vec<String> = (from..at)
            .step_by(4)
            .map(|o| format!("{}", u32_at(o)))
            .collect();
        println!("u32s before the header:\n  {}", words.join(" "));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--write") {
        std::fs::write(&args[i + 1], &raw).expect("write raw");
        println!("wrote {} bytes to {}", raw.len(), args[i + 1]);
    }
    let tile = fmt_swtor::hms::read(blob).expect("hms");
    // The mesh sits at the end: samples*16 + indices*2 + header; find where.
    let mesh_bytes = tile.samples.len() * 16 + 16 + 2;
    println!(
        "decompressed {} bytes; {} samples, {} layers; mesh part ~{} bytes",
        raw.len(),
        tile.samples.len(),
        tile.layers,
        mesh_bytes
    );
    let front_end = raw
        .len()
        .saturating_sub(mesh_bytes + tile.triangles.len() * 6 * 4);
    let front = &raw[..front_end.min(raw.len())];
    println!("front (approx) {} bytes. Strings:", front.len());
    let mut run = String::new();
    for (i, &b) in front.iter().enumerate() {
        if b.is_ascii_graphic() || b == b' ' {
            run.push(b as char);
        } else {
            if run.len() >= 5 {
                println!("  @{:6} {run}", i - run.len());
            }
            run.clear();
        }
    }
    println!("first {hex} bytes:");
    for (row, chunk) in raw[..hex.min(raw.len())].chunks(16).enumerate() {
        let h: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
        let f: Vec<String> = chunk
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| format!("{:>10.4}", f32::from_le_bytes([w[0], w[1], w[2], w[3]])))
            .collect();
        println!("  {:5}: {}  | {}", row * 16, h.join(" "), f.join(" "));
    }
}
