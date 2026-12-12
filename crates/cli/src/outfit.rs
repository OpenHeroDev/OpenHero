//! `tor outfit <npc.…|npp.…>`: the whole look a record assembles to — body,
//! head, hair and gear — each slot resolved through its own
//! `resources/art/dynamic/<slot>/index.xml`. It is the chain the viewer
//! draws from, checked on a real install before anything is drawn, and it
//! names every slot the install cannot resolve rather than dropping it.
//! No window and no GPU.

use swtor_world::appearance::{Outfit, outfit_for_record};
use swtor_world::catalog::PrototypeCatalog;
use tor_vfs::Install;

use crate::json;

/// The file name of an install path, for a report line.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn show(install: &Install, spec: &str, as_json: bool) {
    let catalog = PrototypeCatalog::new(install);
    let outfit = match outfit_for_record(install, &catalog, spec) {
        Ok(outfit) => outfit,
        Err(e) => {
            eprintln!("{spec}: {e}");
            std::process::exit(1);
        }
    };
    if as_json {
        println!("{}", json_report(spec, &outfit));
    } else {
        print!("{}", report(spec, &outfit));
    }
}

/// The look as lines: each part's slot, model id, mesh, material and
/// attachment count, then the slots that resolved to nothing and why.
fn report(spec: &str, outfit: &Outfit) -> String {
    let mut out = format!(
        "{spec}: body {}, {} parts\n",
        outfit.body_type,
        outfit.parts.len()
    );
    for part in &outfit.parts {
        out.push_str(&format!(
            "  {:<12} {:<8} {}  {}",
            part.slot,
            part.model,
            file_name(&part.mesh),
            part.material
                .as_deref()
                .map(file_name)
                .unwrap_or("no material")
        ));
        if !part.attachments.is_empty() {
            out.push_str(&format!(
                "  +{} attachment{}",
                part.attachments.len(),
                if part.attachments.len() == 1 { "" } else { "s" }
            ));
        }
        out.push('\n');
    }
    if !outfit.no_index.is_empty() {
        out.push_str(&format!(
            "slots with no mesh index: {}\n",
            outfit.no_index.join(", ")
        ));
    }
    if !outfit.unresolved.is_empty() {
        out.push_str(&format!(
            "slots that did not resolve: {}\n",
            outfit.unresolved.join("; ")
        ));
    }
    out
}

/// The same numbers for a script or a patch diff.
fn json_report(spec: &str, outfit: &Outfit) -> String {
    let list = |items: &[String]| -> String {
        let items: Vec<String> = items.iter().map(|item| json::str(item)).collect();
        format!("[{}]", items.join(","))
    };
    let parts: Vec<String> = outfit
        .parts
        .iter()
        .map(|part| {
            format!(
                "{{\"slot\":{},\"model\":{},\"mesh\":{},\"material\":{},\"attachments\":{}}}",
                json::str(&part.slot),
                part.model,
                json::str(&part.mesh),
                part.material
                    .as_deref()
                    .map_or_else(|| "null".to_string(), json::str),
                list(&part.attachments)
            )
        })
        .collect();
    format!(
        "{{\"name\":{},\"body_type\":{},\"parts\":[{}],\"no_index\":{},\"unresolved\":{}}}",
        json::str(spec),
        json::str(&outfit.body_type),
        parts.join(","),
        list(&outfit.no_index),
        list(&outfit.unresolved)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::appearance::Part;

    fn look() -> Outfit {
        Outfit {
            body_type: "bfn".into(),
            parts: vec![
                Part {
                    slot: "head".into(),
                    model: 1_000_970,
                    mesh: "resources/art/dynamic/head/head_human_bfn_asian_a02.gr2".into(),
                    material: Some(
                        "resources/art/dynamic/head/head_human_asian_a02c01_f.mat".into(),
                    ),
                    overrides: vec![(
                        1,
                        "resources/art/shaders/materials/eye_human_a01.mat".into(),
                    )],
                    attachments: vec!["resources/art/dynamic/head/hair_human_bfn_a01.gr2".into()],
                    skin_group: None,
                },
                Part {
                    slot: "chest".into(),
                    model: 4_001,
                    mesh: "resources/art/dynamic/chest/chest_human_bfn_a01.gr2".into(),
                    material: None,
                    overrides: vec![],
                    attachments: vec![],
                    skin_group: None,
                },
            ],
            no_index: vec!["skincolor".into()],
            unresolved: vec!["legs: model 9 is not in its index".into()],
            player: false,
        }
    }

    #[test]
    fn the_report_names_every_part_and_each_slot_that_did_not_resolve() {
        let text = report("npp.test", &look());
        assert!(text.starts_with("npp.test: body bfn, 2 parts\n"), "{text}");
        assert!(
            text.contains(
                "head_human_bfn_asian_a02.gr2  head_human_asian_a02c01_f.mat  +1 attachment"
            ),
            "{text}"
        );
        assert!(
            text.contains("chest_human_bfn_a01.gr2  no material"),
            "{text}"
        );
        assert!(text.contains("1000970") && text.contains("4001"), "{text}");
        assert!(
            text.contains("slots with no mesh index: skincolor"),
            "{text}"
        );
        assert!(
            text.contains("slots that did not resolve: legs: model 9 is not in its index"),
            "{text}"
        );
    }

    #[test]
    fn the_json_report_carries_the_same_parts() {
        let text = json_report("npp.test", &look());
        assert!(text.contains("\"body_type\":\"bfn\",\"parts\":["), "{text}");
        assert!(
            text.contains("\"slot\":\"head\",\"model\":1000970"),
            "{text}"
        );
        assert!(text.contains("\"material\":null"), "{text}");
        assert!(text.contains("\"no_index\":[\"skincolor\"]"), "{text}");
    }
}
