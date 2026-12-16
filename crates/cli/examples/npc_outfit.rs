//! An NPC's outfit: each slot's model and attachments, and every mesh each
//! of those files holds, with its vertex and face counts and whether the
//! garment code treats it as an anchor.
//!
//! cargo run --release -p cli --example npc_outfit -- <npc. or npp. name>

fn main() {
    let name = std::env::args().nth(1).expect("usage: npc_outfit <name>");
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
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
                Ok(m) => m.into(),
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
