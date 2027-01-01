//! Every new item of the addons that are on, taken through the whole chain a
//! worn item goes through: its record, its look, the wardrobe, and the
//! meshes, cloth and materials it is drawn with, on all eight body types.
//! Needs a SWTOR install and an addon with items.

use fmt_swtor::appearance::{Appearance, Slot};
use fmt_swtor::gom::known::ItemRecord;
use fmt_swtor::gr2::{self, Kind};
use swtor_world::appearance::{chosen_material, item_appearance_slot, outfit_for_appearance};
use swtor_world::catalog::PrototypeCatalog;
use swtor_world::materials::Library;
use swtor_world::wardrobe::Wardrobe;

const BODIES: [&str; 8] = ["bma", "bmf", "bmn", "bms", "bfa", "bfb", "bfn", "bfs"];

fn first_model(install: &tor_vfs::Install, slot: &str, word: &str) -> Slot {
    let index = swtor_world::appearance::slot_index(install, slot).unwrap();
    let entry = index
        .entries
        .iter()
        .find(|e| {
            fmt_swtor::rules::file_words(&e.mesh)
                .iter()
                .any(|w| w == word)
        })
        .unwrap();
    Slot {
        slot: slot.into(),
        model: entry.model,
        material: None,
        attachments: vec![],
        hues: vec![],
    }
}

#[test]
#[ignore = "needs a SWTOR install and an addon with items"]
fn every_new_item_can_be_worn() {
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).unwrap();
    let broken: Vec<String> = install
        .override_notices()
        .iter()
        .filter(|n| matches!(n, tor_vfs::Notice::ItemBroken { .. }))
        .map(tor_vfs::Notice::describe)
        .collect();
    assert!(broken.is_empty(), "{broken:#?}");
    let items = install.new_items().expect("no addon with items is on");
    let catalog = PrototypeCatalog::new(&install);
    let wardrobe = Wardrobe::scan(&install);
    let text = wardrobe.to_text();
    let wardrobe = Wardrobe::from_text(&text).expect("the wardrobe's text reads back");
    let mut library = Library::default();
    let mut wrong: Vec<String> = vec![];
    let (mut meshes, mut cloths, mut groups) = (0, 0, 0);
    for item in items.iter().filter(|item| item.has_look()) {
        let (name, fields) = catalog.fields_and_name_by_id(&install, item.id).unwrap();
        assert_eq!(name, item.record);
        assert_eq!(catalog.id_by_name(&install, &name), Some(item.id));
        let record = ItemRecord::from_fields(&fields);
        let look = record.appearance_for_class(None).unwrap();
        let (_, fields) = catalog.fields_and_name_by_id(&install, look).unwrap();
        let slot = item_appearance_slot(&install, &fields).unwrap();
        assert!(
            wardrobe.styles_of(&name).count() > 0,
            "{name}: no wardrobe look"
        );
        if let Some(icon) = &record.icon {
            let icon = format!("/resources/gfx/icons/{icon}.dds");
            if !matches!(install.read(&icon), Some(Ok(_))) {
                wrong.push(format!("{name}: no picture {icon}"));
            }
        }
        for body in BODIES {
            let worn = Appearance {
                body_type: body.into(),
                slots: vec![slot.clone()],
            };
            let outfit = outfit_for_appearance(&install, &worn);
            let Some(part) = outfit.parts.iter().find(|p| p.slot == slot.slot) else {
                wrong.push(format!("{name} {body}: {:?}", outfit.unresolved));
                continue;
            };
            if part.attachments.len() != slot.attachments.len() {
                wrong.push(format!("{name} {body}: an attachment is missing"));
            }
            for file in std::iter::once(&part.mesh).chain(&part.attachments) {
                let Some(Ok(bytes)) = install.read(file) else {
                    wrong.push(format!("{file}: not found"));
                    continue;
                };
                let model = match gr2::read(&bytes) {
                    Ok(model) => model,
                    Err(e) => {
                        wrong.push(format!("{file}: {e}"));
                        continue;
                    }
                };
                meshes += 1;
                if model.kind == Kind::Cloth {
                    let clo = file.replace(".gr2", ".clo");
                    match install.read(&clo) {
                        Some(Ok(bytes)) if fmt_swtor::clo::read(&bytes).is_ok() => cloths += 1,
                        _ => wrong.push(format!("{clo}: no cloth")),
                    }
                }
                for sub in model.meshes.iter().flat_map(|m| m.submeshes()) {
                    groups += 1;
                    let chosen =
                        chosen_material(sub.material, &part.overrides, part.material.as_deref());
                    let Some(path) = chosen else {
                        wrong.push(format!("{file}: group {:?} is drawn plain", sub.material));
                        continue;
                    };
                    if library.at(&install, path).is_none() {
                        wrong.push(format!("{file}: {path} does not resolve"));
                    }
                }
            }
        }
    }
    eprintln!(
        "{} items, {meshes} meshes, {cloths} cloths, {groups} groups",
        items.len()
    );
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(library.missing.is_empty(), "{:#?}", library.missing);
    assert!(library.failed.is_empty(), "{:#?}", library.failed);

    // A helmet named after a closed one takes the head and the hair.
    for item in items.iter() {
        let Some(mesh) = item
            .model
            .as_deref()
            .filter(|m| m.contains("_helmetclosed_"))
        else {
            continue;
        };
        let (_, fields) = catalog.fields_and_name_by_id(&install, item.look).unwrap();
        let look = Appearance {
            body_type: "bfn".into(),
            slots: vec![
                first_model(&install, "head", "human"),
                first_model(&install, "hair", "human"),
                item_appearance_slot(&install, &fields).unwrap(),
            ],
        };
        let outfit = outfit_for_appearance(&install, &look);
        let left: Vec<&str> = outfit.parts.iter().map(|p| p.slot.as_str()).collect();
        assert_eq!(left, ["face"], "{mesh}");
    }
}
