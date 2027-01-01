//! The records of items that addons add (`tor_vfs::items`).
//!
//! An addon describes an item in plain text. Here it becomes the item record
//! and the appearance record the rest of the game's code reads, so an item
//! from an addon goes through the same steps as one of the game's own. The
//! record catalog, the lists of worn models and the wardrobe ask this module
//! for them.

use fmt_swtor::appearance::{self, Index, IndexEntry, SkinGroup, Slot};
use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::known;
use tor_vfs::Install;
use tor_vfs::items::{Armor, NewItem, NewItems, Slot as Worn};

use crate::catalog::PrototypeCatalog;

/// The material number of a new model's own material, in its index entry and
/// in its appearance record.
const MATERIAL: u32 = 1;

// The type bytes of a record's fields.
const REF: u8 = 1;
const INT: u8 = 2;
const ENUM: u8 = 5;
const TEXT: u8 = 6;
const LIST: u8 = 7;

/// The equipment slot number an item record gives for a place on the body.
pub(crate) fn con_slot(slot: Worn) -> i64 {
    match slot {
        Worn::Wrists => 5,
        Worn::Waist => 6,
        Worn::Chest => 7,
        Worn::Head => 9,
        Worn::Feet => 10,
        Worn::Hands => 11,
        Worn::Legs => 13,
    }
}

fn armor_spec(armor: Armor) -> i64 {
    match armor {
        Armor::Adaptive => known::ARMOR_ADAPTIVE,
        Armor::Light => known::ARMOR_LIGHT,
        Armor::Medium => known::ARMOR_MEDIUM,
        Armor::Heavy => known::ARMOR_HEAVY,
    }
}

/// The name players see, when `record` is an item from an addon.
pub fn display_name(install: &Install, record: &str) -> Option<String> {
    install.new_item(record).map(|item| item.name.clone())
}

fn set(fields: &mut Vec<Field>, id: u64, kind: u8, value: Value) {
    match fields.iter_mut().find(|field| field.id == id) {
        Some(field) => (field.kind, field.value) = (kind, value),
        None => fields.push(Field { id, kind, value }),
    }
}

/// The id of the game item `item` starts from.
fn like_id(catalog: &PrototypeCatalog, install: &Install, like: &str) -> Result<u64, String> {
    match like.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).map_err(|e| e.to_string()),
        None => catalog
            .id_by_name(install, like)
            .ok_or_else(|| format!("no game item is named {like}")),
    }
}

/// The record of the game item `item` starts from, or an empty one.
fn like_fields(
    catalog: &PrototypeCatalog,
    install: &Install,
    item: &NewItem,
) -> Result<Fields, String> {
    let Some(like) = &item.like else {
        return Ok(Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![],
        });
    };
    let id = like_id(catalog, install, like)?;
    let (name, fields) = catalog.fields_and_name_by_id(install, id)?;
    if !name.starts_with("itm.") {
        return Err(format!("{name} is not an item"));
    }
    Ok(fields)
}

/// The record with `id`, which is `item`'s item record or its appearance.
pub(crate) fn record(
    catalog: &PrototypeCatalog,
    install: &Install,
    item: &NewItem,
    id: u64,
) -> Result<(String, Fields), String> {
    let made = like_fields(catalog, install, item).and_then(|like| {
        if id == item.look {
            let name = item.record.replacen("itm.", "ipp.", 1);
            Ok((name, look_record(catalog, install, item, &like)?))
        } else {
            Ok((item.record.clone(), item_record(item, like)))
        }
    });
    made.map_err(|e| format!("{}: {e}", item.record))
}

fn item_record(item: &NewItem, mut record: Fields) -> Fields {
    let fields = &mut record.fields;
    // The name in the game's string tables is the other item's.
    fields.retain(|f| f.id != known::ITM_NAME_ENCODED && f.id != fmt_swtor::cnv::LINE);
    let alone = item.like.is_none();
    let or = |value: Option<i64>, plain: i64| value.or(alone.then_some(plain));
    if let Some(slot) = item.slot {
        let slots = Value::List(vec![Value::Enum(con_slot(slot))]);
        set(fields, known::ITM_SLOT_TYPES, LIST, slots);
    }
    if let Some(icon) = &item.icon {
        set(fields, known::ITM_ICON, TEXT, Value::Str(icon.clone()));
    }
    let armor = item.armor.map(armor_spec);
    for (id, kind, value) in [
        (known::ITM_BASE_QUALITY, ENUM, or(item.quality, 2)),
        (known::ITM_BASE_LEVEL, INT, or(item.level, 1)),
        (known::ITM_MINIMUM_LEVEL, INT, or(item.level, 1)),
        (known::ITM_EFFECTIVE_RATING, INT, or(item.rating, 1)),
        (known::ITM_VALUE, INT, item.value),
        (
            known::ITM_ARMOR_SPEC,
            ENUM,
            or(armor, known::ARMOR_ADAPTIVE),
        ),
    ] {
        if let Some(n) = value {
            let value = if kind == ENUM {
                Value::Enum(n)
            } else {
                Value::Int(n)
            };
            set(fields, id, kind, value);
        }
    }
    if item.has_look() {
        fields.retain(|f| f.id != known::ITM_APPEARANCE_SPEC_BY_CLASS);
        set(
            fields,
            known::ITM_APPEARANCE_SPEC,
            REF,
            Value::Ref(item.look),
        );
    }
    if item.weapon.is_some() {
        // `PrototypeCatalog::weapon_row` answers for the item's own name.
        let spec = Value::Str(item.record.clone());
        set(fields, known::CBT_WEAPON_APPEARANCE_SPEC, TEXT, spec);
    }
    record
}

fn look_record(
    catalog: &PrototypeCatalog,
    install: &Install,
    item: &NewItem,
    like: &Fields,
) -> Result<Fields, String> {
    let mut record = Fields {
        header_ids: vec![],
        class: 0,
        fields: vec![],
    };
    let mut base = None;
    // Meshes worn over the other item's own look.
    if item.model.is_none() {
        let id = known::ItemRecord::from_fields(like)
            .appearance_for_class(None)
            .ok_or("the item it is like has no look of its own")?;
        record = catalog.fields_and_name_by_id(install, id)?.1;
        base = appearance::slot_record(&record);
    }
    let slot = look_slot(item, base.as_ref()).ok_or("it has nothing to wear")?;
    appearance::write_slot(&mut record.fields, &slot);
    Ok(record)
}

/// What a new item puts on: its own model, or `base` (the look of the item it
/// is like) with its attachments added.
pub(crate) fn look_slot(item: &NewItem, base: Option<&Slot>) -> Option<Slot> {
    let mut slot = match (&item.model, base) {
        (Some(_), _) => Slot {
            slot: item.slot?.art().to_string(),
            model: item.model_id,
            material: item.material.is_some().then_some(MATERIAL),
            attachments: vec![],
            hues: vec![],
        },
        (None, Some(base)) => base.clone(),
        (None, None) => return None,
    };
    slot.attachments
        .extend(item.attachments.iter().map(|(id, _)| *id));
    Some(slot)
}

/// Adds the models new items wear in `folder` to that folder's `index`.
/// Returns whether there were any.
pub(crate) fn add_models(index: &mut Index, folder: &str, items: &NewItems) -> bool {
    let mut any = false;
    for item in items.iter() {
        if !item.slot.is_some_and(|slot| slot.art() == folder) {
            continue;
        }
        if let Some(mesh) = &item.model {
            any = true;
            index.entries.push(IndexEntry {
                model: item.model_id,
                mesh: mesh.clone(),
                materials: item
                    .material
                    .iter()
                    .map(|m| (MATERIAL, m.clone()))
                    .collect(),
                overrides: item
                    .groups
                    .iter()
                    .map(|(group, file)| (*group as i32, file.clone()))
                    .collect(),
                skin_material: item.skin.map(SkinGroup::both),
                skin_materials: vec![],
            });
        }
        for (id, file) in &item.attachments {
            any = true;
            // Two items can share an attachment.
            if index.attachments.iter().all(|(at, _)| at != id) {
                index.attachments.push((*id, file.clone()));
            }
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn item(text: &str) -> NewItem {
        let mut read = tor_vfs::items::parse(Path::new("a.txt"), "set", text);
        assert!(read.problems.is_empty(), "{:?}", read.problems);
        read.items.remove(0).1
    }

    const CHEST: &str = "item chest\nname Test Chest\nslot chest\narmor heavy\nlevel 20\n\
        model art/dynamic/chest/model/chest_test_[bt].gr2\n\
        material art/shaders/materials/chest_test.mat\n\
        material 2 art/shaders/materials/chest_trim.mat\nskin 1\n\
        attach art/dynamic/chest/model/cape_test_[bt].gr2\n";

    fn empty() -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: vec![],
        }
    }

    #[test]
    fn an_item_of_its_own_reads_as_an_armour_piece() {
        let item = item(CHEST);
        let rec = known::ItemRecord::from_fields(&item_record(&item, empty()));
        assert_eq!(rec.slot_types, [7]);
        assert_eq!(rec.armor_spec, Some(known::ARMOR_HEAVY));
        assert_eq!((rec.base_level, rec.minimum_level), (Some(20), Some(20)));
        assert_eq!(rec.base_quality, Some(2));
        assert_eq!(rec.appearance_for_class(Some(5)), Some(item.look));
    }

    #[test]
    fn an_item_like_another_keeps_what_it_does_not_name() {
        let mut base = empty();
        for (id, kind, value) in [
            (
                known::ITM_NAME_ENCODED,
                TEXT,
                Value::Str("str.itm:5".into()),
            ),
            (known::ITM_ICON, TEXT, Value::Str("old".into())),
            (known::ITM_BASE_QUALITY, ENUM, Value::Enum(5)),
            (known::ITM_BASE_LEVEL, INT, Value::Int(70)),
            (
                known::CBT_WEAPON_APPEARANCE_SPEC,
                TEXT,
                Value::Str("saber".into()),
            ),
        ] {
            set(&mut base.fields, id, kind, value);
        }
        let item = item(
            "item saber\nlike itm.gen.saber\nlevel 60\nweapon art/dynamic/weapon/model/saber_new.gr2",
        );
        let rec = known::ItemRecord::from_fields(&item_record(&item, base));
        assert_eq!(rec.name_encoded, None);
        assert_eq!(rec.icon.as_deref(), Some("old"));
        assert_eq!((rec.base_quality, rec.base_level), (Some(5), Some(60)));
        assert_eq!(rec.armor_spec, None);
        assert_eq!(
            rec.weapon_appearance_spec,
            Some("itm.addon.set.saber".into())
        );
    }

    #[test]
    fn a_new_model_is_worn_through_its_slots_index() {
        let item = item(CHEST);
        let slot = look_slot(&item, None).unwrap();
        let mut look = empty();
        appearance::write_slot(&mut look.fields, &slot);
        // The record written is the one the game's reader reads back.
        assert_eq!(appearance::slot_record(&look), Some(slot.clone()));

        let mut all = NewItems::default();
        all.add(item).unwrap();
        let mut index = Index {
            folder: "resources/art/dynamic/chest".into(),
            ..Default::default()
        };
        assert!(add_models(&mut index, "chest", &all));
        assert!(!add_models(&mut index, "leg", &all));
        let worn = appearance::Appearance {
            body_type: "bmn".into(),
            slots: vec![slot],
        };
        let outfit = appearance::outfit_from(&worn, &[index]);
        assert!(outfit.unresolved.is_empty(), "{:?}", outfit.unresolved);
        let part = &outfit.parts[0];
        assert_eq!(
            part.mesh,
            "resources/art/dynamic/chest/model/chest_test_bmn.gr2"
        );
        assert_eq!(
            part.material.as_deref(),
            Some("resources/art/shaders/materials/chest_test.mat")
        );
        assert_eq!(
            part.overrides,
            [(
                2,
                "resources/art/shaders/materials/chest_trim.mat".to_string()
            )]
        );
        assert_eq!(
            part.attachments,
            ["resources/art/dynamic/chest/model/cape_test_bmn.gr2"]
        );
    }

    #[test]
    fn attachments_alone_go_over_the_other_items_look() {
        let item = item(
            "item cape\nlike itm.gen.robe\nslot chest\nattach art/dynamic/chest/model/cape_[bt].gr2",
        );
        let base = Slot {
            slot: "chest".into(),
            model: 10,
            material: Some(3),
            attachments: vec![4],
            hues: vec![7, 8],
        };
        let slot = look_slot(&item, Some(&base)).unwrap();
        assert_eq!((slot.model, slot.material), (10, Some(3)));
        assert_eq!(slot.attachments, [4, item.attachments[0].0]);
        assert_eq!(slot.hues, base.hues);
        assert_eq!(look_slot(&item, None), None);
    }
}
