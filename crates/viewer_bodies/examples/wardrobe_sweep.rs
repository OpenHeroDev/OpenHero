//! Every piece of armour an item can put on the player, checked on every
//! body the player can have: does its slot resolve, does its model hold
//! faces the game draws, and does its material resolve and leave any of them
//! uncut?
//!
//! cargo run --release -p viewer_bodies --example wardrobe_sweep -- [name part]

use std::collections::{BTreeMap, HashMap, HashSet};

use fmt_swtor::appearance::{Appearance, Slot};
use fmt_swtor::gom::{bucket, known::ItemRecord, pack, prototype};
use swtor_world::materials::{Alpha, Library, Maps, Resolved};

/// The slots a garment goes in.
const SLOTS: [&str; 7] = ["boot", "bracer", "chest", "face", "hand", "leg", "waist"];
/// The player's body types.
const BODIES: [&str; 8] = ["bfa", "bfb", "bfn", "bfs", "bma", "bmf", "bmn", "bms"];

type Look = (String, u32, Option<u32>, Vec<u32>);

fn main() {
    let filter = std::env::args()
        .nth(1)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let read = |path: &str| install.read(path).and_then(|r| r.ok()).map(|b| b.to_vec());

    // Every item and item appearance, from the buckets and the loose files.
    let mut items: Vec<(String, ItemRecord)> = vec![];
    let mut looks: HashMap<u64, Slot> = HashMap::new();
    let mut take = |node: &fmt_swtor::gom::Node| match node.kind() {
        "itm" => {
            if let Ok(f) = node.decode() {
                items.push((node.name.to_string(), ItemRecord::from_fields(&f)));
            }
        }
        "ipp" => {
            if let Ok(f) = node.decode()
                && let Some(slot) = fmt_swtor::appearance::slot_record(&f)
            {
                looks.insert(node.id, slot);
            }
        }
        _ => {}
    };
    let buckets = read("/resources/systemgenerated/buckets.info").expect("bucket list");
    for name in pack::buckets(&buckets).expect("buckets") {
        if let Some(bytes) = read(&format!(
            "/{}",
            pack::bucket_path(&name).trim_start_matches('/')
        )) && let Ok(nodes) = bucket::read(&bytes)
        {
            nodes.iter().for_each(&mut take);
        }
    }
    let objects = read("/resources/systemgenerated/prototypes.info").expect("prototype list");
    for object in pack::objects(&objects).expect("objects") {
        if object.is_prototype()
            && let Some(bytes) = read(&format!(
                "/{}",
                pack::prototype_path(object.id).trim_start_matches('/')
            ))
            && let Ok(node) = prototype::read(&bytes)
        {
            take(&node);
        }
    }
    println!(
        "{} items, {} item appearances with a model",
        items.len(),
        looks.len()
    );

    // The looks an item can put in an armour slot, and who wears each.
    let mut worn: BTreeMap<Look, Vec<String>> = BTreeMap::new();
    let mut armour = HashSet::new();
    for (name, item) in &items {
        if !name.to_ascii_lowercase().contains(&filter) {
            continue;
        }
        let specs = item.appearance_spec.iter().copied();
        let specs: HashSet<u64> = specs
            .chain(item.appearance_by_class.iter().map(|c| c.1))
            .collect();
        for ipp in specs {
            if let Some(s) = looks.get(&ipp)
                && SLOTS.contains(&s.slot.as_str())
            {
                armour.insert(name);
                worn.entry((s.slot.clone(), s.model, s.material, s.attachments.clone()))
                    .or_default()
                    .push(name.clone());
            }
        }
    }
    println!("{} wearable items share {} looks", armour.len(), worn.len());

    let indexes: Vec<_> = SLOTS
        .iter()
        .chain(&["head"])
        .filter_map(|slot| swtor_world::appearance::slot_index(&install, slot))
        .collect();
    // Each core takes every nth look.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let looks: Vec<(&Look, &Vec<String>)> = worn.iter().collect();
    let parts: Vec<(Found, HashSet<&String>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..cores)
            .map(|at| {
                let share: Vec<_> = looks.iter().skip(at).step_by(cores).copied().collect();
                let (install, indexes) = (&install, &indexes);
                scope.spawn(move || check(install, indexes, &share))
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().expect("a worker"))
            .collect()
    });
    let mut found = Found::new();
    let mut anchored = HashSet::new();
    for (more, hung) in parts {
        anchored.extend(hung);
        for (problem, (looks, items, examples)) in more {
            let entry = found.entry(problem).or_default();
            entry.0 += looks;
            entry.1.extend(items);
            entry.2.extend(examples);
        }
    }
    println!("{} items hang their art on an anchor model", anchored.len());
    for (problem, (looks, items, examples)) in &found {
        println!(
            "\n== {problem}: {looks} looks on a body, {} items",
            items.len()
        );
        examples.iter().for_each(|e| println!("  {e}"));
    }
    println!("\n{} problems", found.values().map(|f| f.0).sum::<usize>());
}

/// Problem -> (looks on a body, items, examples).
type Found<'a> = BTreeMap<&'static str, (usize, HashSet<&'a String>, Vec<String>)>;

/// What is wrong with each of `looks`, and the items whose art hangs on an
/// anchor model.
fn check<'a>(
    install: &tor_vfs::Install,
    indexes: &[fmt_swtor::appearance::Index],
    looks: &[(&'a Look, &'a Vec<String>)],
) -> (Found<'a>, HashSet<&'a String>) {
    let read = |path: &str| install.read(path).and_then(|r| r.ok()).map(|b| b.to_vec());
    let mut library = Library::with_budget(96 * 1024 * 1024);
    let mut models: HashMap<String, Option<std::sync::Arc<fmt_swtor::gr2::Model>>> = HashMap::new();
    let mut found = Found::new();
    let mut anchored = HashSet::new();
    for ((slot, model, material, attachments), names) in looks {
        for body in BODIES {
            let appearance = Appearance {
                body_type: body.into(),
                slots: vec![Slot {
                    slot: slot.clone(),
                    model: *model,
                    material: *material,
                    attachments: attachments.clone(),
                    hues: vec![],
                }],
            };
            let mut add = |problem, what: String| {
                let entry = found.entry(problem).or_default();
                entry.0 += 1;
                entry.1.extend(names.iter());
                if entry.2.len() < 400 {
                    entry.2.push(format!(
                        "{body} {slot} {model} {what} ({} items, {})",
                        names.len(),
                        names[0]
                    ));
                }
            };
            let outfit = fmt_swtor::appearance::outfit_from(&appearance, indexes);
            let Some(part) = outfit.parts.first() else {
                add("slot does not resolve", format!("{:?}", outfit.unresolved));
                continue;
            };
            let (mut faces, mut shown) = (0usize, 0usize);
            let mut bad_material = None;
            for path in std::iter::once(&part.mesh).chain(&part.attachments) {
                if path.is_empty() {
                    continue;
                }
                let file = models
                    .entry(path.clone())
                    .or_insert_with(|| fmt_swtor::gr2::read(&read(path)?).ok().map(Into::into));
                let Some(file) = file else {
                    add("a model is missing", path.clone());
                    continue;
                };
                if viewer_bodies::is_anchor_model(file) {
                    anchored.extend(names.iter());
                    continue;
                }
                for mesh in &file.meshes {
                    for piece in mesh.submeshes() {
                        faces += piece.indices.len() / 3;
                        let group = piece.material;
                        // A bare-skin group wears the head's own skin.
                        let skin = indexes
                            .iter()
                            .find(|i| i.slot() == slot)
                            .and_then(|i| i.entry(*model)?.skin_material?.material);
                        if skin.is_some() && Some(group.unwrap_or(0)) == skin {
                            shown += piece.indices.len() / 3;
                            continue;
                        }
                        let mat = viewer::appearance::chosen_material(
                            group,
                            &part.overrides,
                            part.material.as_deref(),
                        );
                        let Some(mat) =
                            mat.and_then(|m| library.capped_maps(install, m, 512, Maps::Diffuse))
                        else {
                            bad_material = Some(format!("{mat:?}"));
                            continue;
                        };
                        if mat.diffuse.is_none() && mat.diffuse_gpu.is_none() {
                            bad_material = Some(format!("{} has no colour map", mat.path));
                        }
                        // The bodies of one sex share a garment's texture.
                        shown += match body {
                            "bfn" | "bmn" => uncut(&mat, mesh, &piece.indices),
                            _ => piece.indices.len() / 3,
                        };
                    }
                }
            }
            if let Some(why) = bad_material {
                add("a material does not resolve", why);
            }
            if faces == 0 {
                add("nothing to draw", part.mesh.clone());
            } else if shown == 0 {
                add("fully cut out", format!("{:?}", part.material));
            }
        }
    }
    (found, anchored)
}

/// How many of a piece's faces keep a texel: one sampled at each corner and
/// at the middle, against the material's own cut.
fn uncut(mat: &Resolved, mesh: &fmt_swtor::gr2::Mesh, indices: &[u16]) -> usize {
    let cut = match mat.alpha {
        Alpha::Mask(cut) => (cut * 255.0) as u8,
        Alpha::Blend => 1,
        _ => return indices.len() / 3,
    };
    let Some(map) = &mat.diffuse else {
        return indices.len() / 3;
    };
    let alpha = |uv: [f32; 2]| {
        let at = |v: f32, size: u32| ((v.rem_euclid(1.0) * size as f32) as u32).min(size - 1);
        map.rgba[((at(uv[1], map.height) * map.width + at(uv[0], map.width)) * 4 + 3) as usize]
    };
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|face| {
            let uv = face.map(|i| mesh.vertices[i as usize].uv[0]);
            let middle = [0, 1].map(|a| (uv[0][a] + uv[1][a] + uv[2][a]) / 3.0);
            [uv[0], uv[1], uv[2], middle]
                .into_iter()
                .any(|uv| alpha(uv) >= cut)
        })
        .count()
}
