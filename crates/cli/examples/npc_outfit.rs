//! An NPC's outfit: each slot's model and attachments, and every mesh each
//! of those files holds, with its vertex and face counts and whether the
//! garment code treats it as an anchor.
//!
//! cargo run --release -p cli --example npc_outfit -- <npc. or npp. name>
//! cargo run --release -p cli --example npc_outfit -- --survey [npc_limit]

fn main() {
    let arg = std::env::args().nth(1).expect("usage: npc_outfit <name> | --survey [npc_limit]");
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    if arg == "--survey" {
        let npc_limit = std::env::args()
            .nth(2)
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(250);
        run_survey(&install, &catalog, npc_limit);
        return;
    }
    let name = arg;
    let outfit =
        swtor_world::appearance::outfit_for_record(&install, &catalog, &name).expect("outfit");
    println!(
        "body {}; no index {:?}; unresolved {:?}",
        outfit.body_type, outfit.no_index, outfit.unresolved
    );
    for part in &outfit.parts {
        println!(
            "== {} model {} mesh {} material {:?}",
            part.slot, part.model, part.mesh, part.material
        );
        for path in std::iter::once(&part.mesh).chain(&part.attachments) {
            if path.is_empty() {
                continue;
            }
            let Some(Ok(bytes)) = install.read(path) else {
                println!("   {path}: missing");
                continue;
            };
            let model: fmt_swtor::gr2::Model = match fmt_swtor::gr2::read(&bytes) {
                Ok(m) => m,
                Err(e) => {
                    println!("   {path}: unreadable {e:?}");
                    continue;
                }
            };
            let clo = path.strip_suffix(".gr2").map(|s| format!("{s}.clo"));
            let has_clo = clo.as_deref().and_then(|c| install.read(c)).is_some();
            println!(
                "   {path}: {} bytes, kind {:?}, clo {has_clo}, anchor {}",
                bytes.len(),
                model.kind,
                is_anchor(&model)
            );
            for mesh in &model.meshes {
                println!(
                    "      mesh {} verts {} faces {}",
                    mesh.name,
                    mesh.vertices.len(),
                    mesh.indices.len() / 3
                );
                println!("         bones ({}) {:?}", mesh.bones.len(), mesh.bones);
                let mut bad = 0usize;
                let mut per_bone = vec![0usize; mesh.bones.len()];
                for v in &mesh.vertices {
                    for k in 0..4 {
                        if v.weights[k] > 0.0 {
                            match per_bone.get_mut(v.bones[k] as usize) {
                                Some(n) => *n += 1,
                                None => bad += 1,
                            }
                        }
                    }
                }
                println!(
                    "         weights on a bone index past the list: {bad}; unused listed bones: {:?}",
                    mesh.bones
                        .iter()
                        .zip(&per_bone)
                        .filter(|(_, n)| **n == 0)
                        .map(|(b, _)| b.as_str())
                        .collect::<Vec<_>>()
                );
                let parsed = clo.as_deref().and_then(|c| install.read(c)).map(|r| {
                    r.map_err(|e| format!("{e:?}")).and_then(|cb| {
                        fmt_swtor::clo::read(&cb).map_err(|e| format!("{e:?} ({} bytes)", cb.len()))
                    })
                });
                if let Some(Err(e)) = &parsed {
                    println!("         clo unreadable: {e}");
                }
                if let Some(Ok(cloth)) = parsed {
                    let names: std::collections::HashSet<String> = cloth
                        .bone_names
                        .iter()
                        .map(|n| n.to_ascii_lowercase())
                        .collect();
                    println!(
                        "         clo bones ({}): {:?}",
                        cloth.bone_names.len(),
                        cloth.bone_names
                    );
                    println!(
                        "         clo particles {}, cloth bones {}",
                        cloth.particles.len(),
                        cloth.cloth_bones.len()
                    );
                    println!(
                        "         mesh bones not in clo: {:?}",
                        mesh.bones
                            .iter()
                            .filter(|b| !names.contains(&b.to_ascii_lowercase()))
                            .collect::<Vec<_>>()
                    );
                }
            }
        }
    }
}

/// The same test as `viewer_bodies::is_anchor_model`.
fn is_anchor(model: &fmt_swtor::gr2::Model) -> bool {
    !model.meshes.is_empty()
        && model.meshes.iter().all(|mesh| {
            let name = mesh.name.to_ascii_lowercase();
            name.contains("_invisible_") && name.ends_with("_archetype")
        })
}

fn first_model_id(install: &tor_vfs::Install, slot: &str) -> Option<u32> {
    swtor_world::appearance::slot_index(install, slot)?
        .entries
        .first()
        .map(|e| e.model)
}

fn summarize_outfit(outfit: &swtor_world::appearance::Outfit) -> String {
    let mut parts: Vec<String> = outfit
        .parts
        .iter()
        .map(|p| {
            let mesh = p.mesh.rsplit('/').next().unwrap_or(&p.mesh);
            format!("{}:{}({}a)", p.slot, mesh, p.attachments.len())
        })
        .collect();
    parts.sort();
    parts.join(",")
}

fn run_survey(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    npc_limit: usize,
) {
    let (cat, _) = swtor_world::creator::Catalog::read(install);
    let mut creator = swtor_world::creator::Creator::new(cat, vec![]);
    let base_slots: Vec<fmt_swtor::appearance::Slot> = ["face", "hair", "chest", "leg", "hand", "boot"]
        .into_iter()
        .filter_map(|slot| {
            first_model_id(install, slot).map(|model| fmt_swtor::appearance::Slot {
                slot: slot.to_string(),
                model,
                material: None,
                attachments: vec![],
                hues: vec![],
            })
        })
        .collect();

    let mut creator_count = 0usize;
    for (sp_idx, sp) in swtor_world::creator::SPECIES.iter().enumerate() {
        creator.set_species(sp_idx);
        for (bt_idx, bt) in swtor_world::creator::BODY_TYPES.iter().enumerate() {
            creator.set_body(bt_idx);
            let head_count = creator.part_count(swtor_world::creator::Part::Head);
            for h_idx in 0..head_count {
                creator.set_pick(swtor_world::creator::Part::Head, h_idx);
                let head_name = creator
                    .chosen(swtor_world::creator::Part::Head)
                    .map(|a| a.name.as_str())
                    .unwrap_or("none");
                let rec = creator.record();
                let mut slots = rec.slots;
                for base in &base_slots {
                    if !slots.iter().any(|s| s.slot.eq_ignore_ascii_case(&base.slot)) {
                        slots.push(base.clone());
                    }
                }
                let app = fmt_swtor::appearance::Appearance {
                    body_type: rec.body.unwrap_or_else(|| bt.code.to_string()),
                    slots,
                };
                let outfit = swtor_world::appearance::outfit_for_appearance(install, &app);
                println!(
                    "CREATOR|{}|{}|{}|{}",
                    sp.label,
                    bt.code,
                    head_name,
                    summarize_outfit(&outfit)
                );
                creator_count += 1;
            }
        }
    }

    let mut npc_names = catalog.names_starting_with("npc.");
    npc_names.sort();
    let mut npc_count = 0usize;
    for name in npc_names {
        if npc_count >= npc_limit {
            break;
        }
        let Ok(outfit) = swtor_world::appearance::outfit_for_record(install, catalog, &name) else {
            continue;
        };
        if outfit.parts.is_empty() {
            continue;
        }
        println!("NPC|{}|{}", name, summarize_outfit(&outfit));
        npc_count += 1;
    }
    println!("SUMMARY|creator_heads={creator_count}|npcs={npc_count}");
}
