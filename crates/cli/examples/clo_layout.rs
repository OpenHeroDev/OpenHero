//! Checks the table layout of every version 4 cloth file the appearance
//! indexes reach: for each table, the record size its count and the next
//! table's offset imply, and which bytes of the particle records are ever
//! non-zero.
//!
//! cargo run --release -p cli --example clo_layout

use std::collections::{BTreeMap, BTreeSet};

const SLOTS: [&str; 10] = [
    "boot", "bracer", "chest", "face", "hand", "leg", "waist", "head", "hair", "facehair",
];
const TABLES: [&str; 9] = [
    "bone_names",
    "cloth_bones",
    "particles",
    "init_positions",
    "collidable_particles",
    "edges",
    "colliders",
    "angle_constraints",
    "triangles",
];

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn main() {
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let mut clos = BTreeSet::new();
    for slot in SLOTS {
        let Some(index) = swtor_world::appearance::slot_index(&install, slot) else {
            continue;
        };
        let ids = index.entries.iter().map(|e| e.model);
        let paths: Vec<String> = ids
            .filter_map(|id| index.mesh(id))
            .chain(
                index
                    .attachments
                    .iter()
                    .filter_map(|(id, _)| index.attachment(*id)),
            )
            .collect();
        for m in paths {
            if let Some(stem) = m.to_ascii_lowercase().strip_suffix(".gr2") {
                clos.insert(format!("{stem}.clo"));
            }
        }
    }
    // table -> implied record size -> files
    let mut sizes: BTreeMap<&str, BTreeMap<String, usize>> = BTreeMap::new();
    let mut particle_bytes = [0usize; 40];
    let mut particle_values: BTreeMap<usize, BTreeSet<u32>> = BTreeMap::new();
    let (mut files, mut flags_seen) = (0usize, BTreeMap::<u32, usize>::new());
    let mut size_ok = 0usize;
    for clo in &clos {
        let Some(Ok(b)) = install.read(clo) else {
            continue;
        };
        if b.len() < 16 || &b[0..4] != b"OLCB" || u32_at(&b, 4) != 4 {
            continue;
        }
        files += 1;
        let d = u32_at(&b, 8) as usize;
        if d + u32_at(&b, 12) as usize == b.len() {
            size_ok += 1;
        }
        *flags_seen.entry(u32_at(&b, d + 0x10)).or_default() += 1;
        let counts: Vec<usize> = (0..8)
            .map(|i| u32_at(&b, d + 0x28 + 4 * i) as usize)
            .collect();
        // init_positions uses the particle count.
        let count_of = [
            counts[0], counts[1], counts[2], counts[2], counts[3], counts[4], counts[5], counts[6],
            counts[7],
        ];
        let offs: Vec<usize> = (0..9)
            .map(|i| {
                u64::from_le_bytes(b[d + 0x48 + 8 * i..d + 0x50 + 8 * i].try_into().unwrap())
                    as usize
            })
            .collect();
        let payload_end = b.len() - d;
        for (t, name) in TABLES.iter().enumerate() {
            if offs[t] == 0 || count_of[t] == 0 {
                continue;
            }
            // The next table that starts after this one, or the payload's end.
            let next = offs
                .iter()
                .copied()
                .filter(|&o| o > offs[t])
                .min()
                .unwrap_or(payload_end);
            let span = next - offs[t];
            let exact = span.is_multiple_of(count_of[t]);
            let key = if exact {
                format!("{} exact", span / count_of[t])
            } else {
                format!(
                    "{}..{} (span {span}, count {})",
                    span / count_of[t],
                    span.div_ceil(count_of[t]),
                    count_of[t]
                )
            };
            *sizes.entry(name).or_default().entry(key).or_default() += 1;
        }
        if counts[2] > 0 && offs[2] != 0 {
            for p in 0..counts[2] {
                let o = d + offs[2] + p * 40;
                if o + 40 > b.len() {
                    break;
                }
                for (i, byte) in b[o..o + 40].iter().enumerate() {
                    if *byte != 0 {
                        particle_bytes[i] += 1;
                    }
                }
                for w in [0x14, 0x18, 0x1c, 0x20, 0x24] {
                    let set = particle_values.entry(w).or_default();
                    if set.len() < 12 {
                        set.insert(u32_at(&b, o + w));
                    }
                }
            }
        }
    }
    println!(
        "{files} version 4 files; {size_ok} whose header size matches the file; flags {flags_seen:?}"
    );
    for (table, by) in &sizes {
        println!("{table}: {by:?}");
    }
    println!("particle bytes ever non-zero (offset: particles):");
    for (i, n) in particle_bytes.iter().enumerate() {
        if *n > 0 {
            print!(" +{i:#04x}:{n}");
        }
    }
    println!();
    for (w, vals) in &particle_values {
        println!("particle u32 at +{w:#04x}: {:x?}", vals);
    }
}
