//! Companion equipment containers, gear layering, and gear reclaim rules.
//!
//! Each companion row in `chrCompanionInfo_Prototype` names an
//! `_Equipment_Container` (`conSpec_companion_*`), a `BlockGearReclaim` flag,
//! and an optional `_Appearance_Class` / `_WeaponSpec`. When the player equips
//! items into those slots, armor pieces layer over the companion's dressed
//! base look (`npp.*` / `ipp.companion.*`) using the same slot-replacement and
//! dye-preserving rules as player gear.

use std::collections::{BTreeMap, HashMap};

use fmt_swtor::appearance::{Appearance, Slot};
use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::known::ItemRecord;
use tor_vfs::Install;

use swtor_world::catalog::PrototypeCatalog;

/// A companion's appearance from its NPC record, with any equipped gear
/// layered over its dressed base look (`npp.*` / `ipp.companion.*`).
pub fn appearance_for_companion(
    install: &Install,
    catalog: &PrototypeCatalog,
    npc_record: &str,
    container: Option<&EquipmentContainer>,
    equipped: &[(usize, u64)],
    class_id: Option<u64>,
    hide_helmet: bool,
) -> Result<(Appearance, Vec<EquippedSlotReport>), String> {
    let mut appearance = swtor_world::appearance::appearance_for_record(install, catalog, npc_record)?;
    let reports = match container {
        Some(c) if !equipped.is_empty() || hide_helmet => apply_companion_gear(
            install,
            catalog,
            &mut appearance,
            c,
            equipped,
            class_id,
            hide_helmet,
        ),
        _ => Vec::new(),
    };
    Ok((appearance, reports))
}

/// `chrCompanionInfo_Prototype` prototype name.
pub const INFO_TABLE: &str = "chrCompanionInfo_Prototype";
/// `chrCompanionInfoData`: map from companion spec id to row object.
pub const INFO_ROWS: u64 = 0x4000_000a_4e63_e822;

/// `_Equipment_Container` on a `chrCompanionInfo_Prototype` row.
pub const FIELD_EQUIPMENT_CONTAINER: u64 = 0x4000_000a_2d7b_8784;
/// `chrCompanionInfoBlockGearReclaim` (`bool`) on a `chrCompanionInfo_Prototype` row.
pub const FIELD_BLOCK_GEAR_RECLAIM: u64 = 0x4000_03d2_7e56_c860;
/// `_Appearance_Class` on a `chrCompanionInfo_Prototype` row.
pub const FIELD_APPEARANCE_CLASS: u64 = 0x4000_0033_1eb8_8878;
/// `_WeaponSpec` on a `chrCompanionInfo_Prototype` row.
pub const FIELD_WEAPON_SPEC: u64 = 0x4000_0042_9d74_9a30;

/// Slot count (`Int`) on a `conSpec_companion_*` container record.
pub const CONTAINER_SLOT_COUNT: u64 = 0x4000_004e_6fc2_aff8;
/// `slot_name -> slot_index` (`Map<Str, Int>`) on a `conSpec_companion_*` record.
pub const CONTAINER_NAME_TO_IDX: u64 = 0x4000_0030_5b6b_3250;
/// `slot_index -> slot_name` (`Map<Int, Str>`) on a `conSpec_companion_*` record.
pub const CONTAINER_IDX_TO_NAME: u64 = 0x4000_0030_5b6b_3251;
/// `conSlot_enum -> [slot_index]` (`Map<Enum|Int, List<Int>>`) on a `conSpec_companion_*` record.
pub const CONTAINER_ENUM_TO_IDXS: u64 = 0x4000_002f_5537_a180;

/// One slot in a companion's `_Equipment_Container`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipmentSlot {
    /// 1-based slot index within the container.
    pub index: usize,
    /// Slot name (for example `Chest`, `Outfit`, `MainHand`, `RangedPrimary`).
    pub name: String,
    /// Container slot enum values mapped to this index.
    pub enum_ids: Vec<i64>,
}

/// Decoded `conSpec_companion_*` equipment container layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipmentContainer {
    pub id: u64,
    pub name: String,
    pub slot_count: usize,
    pub slots: Vec<EquipmentSlot>,
}

impl EquipmentContainer {
    pub fn slot_by_index(&self, index: usize) -> Option<&EquipmentSlot> {
        self.slots.iter().find(|s| s.index == index)
    }

    pub fn slot_by_name(&self, name: &str) -> Option<&EquipmentSlot> {
        self.slots
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
    }

    /// Maps a container slot name to the corresponding `Appearance` slot name.
    pub fn appearance_slot_name(slot_name: &str) -> Option<&'static str> {
        match slot_name {
            "Chest" => Some("chest"),
            "Face" => Some("face"),
            "Glove" => Some("hand"),
            "Belt" => Some("waist"),
            "Leg" => Some("leg"),
            "Foot" => Some("boot"),
            "Wrist" => Some("bracer"),
            _ => None,
        }
    }

    /// True when the container slot holds a main-hand or off-hand weapon/offhand item.
    pub fn is_weapon_slot(slot_name: &str) -> bool {
        Self::is_mainhand_slot(slot_name) || Self::is_offhand_slot(slot_name)
    }

    pub fn is_mainhand_slot(slot_name: &str) -> bool {
        matches!(slot_name, "MainHand" | "RangedPrimary")
    }

    pub fn is_offhand_slot(slot_name: &str) -> bool {
        matches!(
            slot_name,
            "OffHand" | "RangedSecondary" | "Focus" | "Shield" | "CustomMelee" | "CustomRanged"
        )
    }
}

/// Per-companion gear metadata from `chrCompanionInfo_Prototype`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompanionGearInfo {
    pub spec_id: u64,
    pub equipment_container_id: Option<u64>,
    pub block_gear_reclaim: bool,
    pub appearance_class: Option<u64>,
    pub weapon_spec: Option<u64>,
}

/// What one companion appearance slot shows when layering gear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompanionLookSlot {
    /// Keep the companion's dressed base look slot untouched.
    Keep,
    /// Clear to the body's undersuit (or nothing for `face`).
    Bare,
    /// Layer an item's `ipp.*` appearance slot over the base look.
    Slot(Slot),
}

/// Per-slot resolution report for `tor companion --outfit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquippedSlotReport {
    pub index: usize,
    pub slot_name: String,
    pub appearance_slot: Option<&'static str>,
    pub item_id: Option<u64>,
    pub item_record: Option<String>,
    pub ipp_record: Option<String>,
    pub appearance_resolved: bool,
}

fn ref_id(value: &Value) -> Option<u64> {
    match value {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        _ => None,
    }
}

fn int_value(value: &Value) -> Option<i64> {
    match value {
        Value::Int(n) | Value::Enum(n) => Some(*n),
        _ => None,
    }
}

/// Decodes a single `chrCompanionInfo_Prototype` row's gear metadata.
pub fn read_companion_gear_info_from_fields(spec_id: u64, row_fields: &[Field]) -> CompanionGearInfo {
    let mut info = CompanionGearInfo {
        spec_id,
        ..Default::default()
    };
    for field in row_fields {
        match (field.id, &field.value) {
            (FIELD_EQUIPMENT_CONTAINER, v) => info.equipment_container_id = ref_id(v),
            (FIELD_BLOCK_GEAR_RECLAIM, Value::Bool(b)) => info.block_gear_reclaim = *b,
            (FIELD_APPEARANCE_CLASS, v) => info.appearance_class = ref_id(v),
            (FIELD_WEAPON_SPEC, v) => info.weapon_spec = ref_id(v),
            _ => {}
        }
    }
    info
}

/// Reads all companions' gear metadata from `chrCompanionInfo_Prototype`.
pub fn read_all_companion_gear_info(
    install: &Install,
    catalog: &PrototypeCatalog,
) -> Result<HashMap<u64, CompanionGearInfo>, String> {
    let info = catalog.fields_by_name(install, INFO_TABLE)?;
    let Some(Value::Map(rows)) = info
        .fields
        .iter()
        .find(|f| f.id == INFO_ROWS)
        .map(|f| &f.value)
    else {
        return Err(format!("{INFO_TABLE} has no chrCompanionInfoData map"));
    };

    let mut out = HashMap::with_capacity(rows.len());
    for (key, value) in rows {
        let (Some(spec_id), Value::Object(row_fields)) = (ref_id(key), value) else {
            continue;
        };
        out.insert(
            spec_id,
            read_companion_gear_info_from_fields(spec_id, row_fields),
        );
    }
    Ok(out)
}

/// Reads one companion's gear metadata by `spec_id`.
pub fn read_companion_gear_info(
    install: &Install,
    catalog: &PrototypeCatalog,
    spec_id: u64,
) -> Result<CompanionGearInfo, String> {
    let all = read_all_companion_gear_info(install, catalog)?;
    all.get(&spec_id)
        .cloned()
        .ok_or_else(|| format!("companion {spec_id:#018x} not found in {INFO_TABLE}"))
}

/// Decodes a `conSpec_companion_*` container from its GOM fields.
pub fn read_equipment_container_from_fields(
    id: u64,
    name: &str,
    fields: &Fields,
) -> Result<EquipmentContainer, String> {
    let mut declared_count: Option<usize> = None;
    let mut idx_to_name: BTreeMap<usize, String> = BTreeMap::new();
    let mut enum_by_idx: BTreeMap<usize, Vec<i64>> = BTreeMap::new();

    for field in &fields.fields {
        match (field.id, &field.value) {
            (CONTAINER_SLOT_COUNT, v) => {
                if let Some(n) = int_value(v).and_then(|n| usize::try_from(n).ok()) {
                    declared_count = Some(n);
                }
            }
            (CONTAINER_IDX_TO_NAME, Value::Map(entries)) => {
                for (k, v) in entries {
                    if let (Some(idx), Value::Str(slot_name)) =
                        (int_value(k).and_then(|n| usize::try_from(n).ok()), v)
                    {
                        idx_to_name.insert(idx, slot_name.clone());
                    }
                }
            }
            (CONTAINER_NAME_TO_IDX, Value::Map(entries)) => {
                for (k, v) in entries {
                    if let (Value::Str(slot_name), Some(idx)) =
                        (k, int_value(v).and_then(|n| usize::try_from(n).ok()))
                    {
                        idx_to_name.entry(idx).or_insert_with(|| slot_name.clone());
                    }
                }
            }
            (CONTAINER_ENUM_TO_IDXS, Value::Map(entries)) => {
                for (k, v) in entries {
                    let Some(enum_id) = int_value(k) else {
                        continue;
                    };
                    if let Value::List(indices) = v {
                        for item in indices {
                            if let Some(idx) = int_value(item).and_then(|n| usize::try_from(n).ok())
                            {
                                enum_by_idx.entry(idx).or_default().push(enum_id);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut slots: Vec<EquipmentSlot> = idx_to_name
        .into_iter()
        .map(|(index, slot_name)| {
            let mut enum_ids = enum_by_idx.remove(&index).unwrap_or_default();
            enum_ids.sort_unstable();
            enum_ids.dedup();
            EquipmentSlot {
                index,
                name: slot_name,
                enum_ids,
            }
        })
        .collect();
    slots.sort_by_key(|s| s.index);

    let slot_count = declared_count.unwrap_or(slots.len());
    if slots.is_empty() && slot_count == 0 {
        return Err(format!("{name}: container has no equipment slots"));
    }

    Ok(EquipmentContainer {
        id,
        name: name.to_string(),
        slot_count,
        slots,
    })
}

/// Reads a `conSpec_companion_*` equipment container from the catalog by GOM id.
pub fn read_equipment_container(
    install: &Install,
    catalog: &PrototypeCatalog,
    container_id: u64,
) -> Result<EquipmentContainer, String> {
    let (name, fields) = catalog.fields_and_name_by_id(install, container_id)?;
    read_equipment_container_from_fields(container_id, &name, &fields)
}

/// Resolves an `itm.*` record's `ipp.*` appearance slot for an optional class id.
///
/// Returns `Some((ipp_name, Some(slot)))` when the item's `ipp.*` resolves to a
/// drawable mesh slot, `Some((ipp_name, None))` when the `ipp.*` record exists
/// with no mesh slot, or `None` when the item or `ipp.*` record cannot be read.
pub fn resolve_item_slot(
    install: &Install,
    catalog: &PrototypeCatalog,
    item_id: u64,
    class_id: Option<u64>,
) -> Option<(String, Option<Slot>)> {
    let (_, item_fields) = catalog.fields_and_name_by_id(install, item_id).ok()?;
    let item = ItemRecord::from_fields(&item_fields);
    let ipp_id = item.appearance_for_class(class_id)?;
    let (ipp_name, ipp_fields) = catalog.fields_and_name_by_id(install, ipp_id).ok()?;
    let slot = fmt_swtor::appearance::slot_record(&ipp_fields);
    Some((ipp_name, slot))
}

/// Layers worn gear slots over a companion's dressed base `Appearance`.
///
/// Matches the player layering rules (`worn_look::dress_in`):
/// - `Keep` preserves the companion's base look slot (`npp.*` / `ipp.companion.*`).
/// - `Slot(piece)` keeps the base look's dyes when both `model` and `material`
///   match, otherwise replaces the slot with `piece`.
/// - `Bare` replaces the slot with the matching `undersuit` entry (or removes it).
/// - `hide_helmet` removes the `"face"` slot.
pub fn dress_companion_in(
    appearance: &mut Appearance,
    looks: &[(&str, CompanionLookSlot)],
    undersuit: &[Slot],
    hide_helmet: bool,
) {
    for (name, look) in looks {
        let at = appearance.slots.iter().position(|s| s.slot == *name);
        match look {
            CompanionLookSlot::Keep => {}
            CompanionLookSlot::Slot(piece) => {
                if at.is_some_and(|i| {
                    let s = &appearance.slots[i];
                    s.model == piece.model && s.material == piece.material
                }) {
                    continue;
                }
                if let Some(i) = at {
                    appearance.slots.remove(i);
                }
                let mut piece = piece.clone();
                piece.slot = (*name).to_string();
                appearance.slots.push(piece);
            }
            CompanionLookSlot::Bare => {
                if let Some(i) = at {
                    appearance.slots.remove(i);
                }
                if let Some(under) = undersuit.iter().find(|s| s.slot == *name) {
                    appearance.slots.push(under.clone());
                }
            }
        }
    }
    if hide_helmet {
        appearance.slots.retain(|s| s.slot != "face");
    }
}

fn load_undersuit(install: &Install, catalog: &PrototypeCatalog, female: bool) -> Vec<Slot> {
    let Ok(fields) = catalog.fields_by_name(install, "appdefaultparts") else {
        return Vec::new();
    };
    swtor_world::creator::read_undersuit(&fields)
        .into_iter()
        .map(|r| {
            let (model, material) = if female { r.female } else { r.male };
            Slot {
                slot: r.slot,
                model,
                material,
                attachments: Vec::new(),
                hues: Vec::new(),
            }
        })
        .collect()
}

/// Resolves equipped items against `container`, layers any armor pieces over
/// `appearance`, and returns a per-slot resolution report.
pub fn apply_companion_gear(
    install: &Install,
    catalog: &PrototypeCatalog,
    appearance: &mut Appearance,
    container: &EquipmentContainer,
    equipped: &[(usize, u64)],
    class_id: Option<u64>,
    hide_helmet: bool,
) -> Vec<EquippedSlotReport> {
    let mut equipped_map: HashMap<usize, u64> = HashMap::new();
    for &(idx, item_id) in equipped {
        equipped_map.insert(idx, item_id);
    }

    let mut looks: Vec<(&'static str, CompanionLookSlot)> = Vec::new();
    let mut reports = Vec::with_capacity(container.slots.len());
    let mut needs_undersuit = false;

    for slot in &container.slots {
        let app_slot = EquipmentContainer::appearance_slot_name(&slot.name);
        let item_id = equipped_map.get(&slot.index).copied();
        let item_record = item_id.and_then(|id| catalog.name_by_id(install, id));

        let (ipp_record, appearance_resolved) = match (item_id, app_slot) {
            (Some(id), Some(app_name)) => match resolve_item_slot(install, catalog, id, class_id) {
                Some((ipp_name, Some(resolved_slot))) => {
                    looks.push((app_name, CompanionLookSlot::Slot(resolved_slot)));
                    (Some(ipp_name), true)
                }
                Some((ipp_name, None)) => {
                    looks.push((app_name, CompanionLookSlot::Bare));
                    needs_undersuit = true;
                    (Some(ipp_name), false)
                }
                None => {
                    looks.push((app_name, CompanionLookSlot::Keep));
                    (None, false)
                }
            },
            (Some(id), None) => {
                // Non-armor slots (weapon or Outfit customization): check if item/ipp exists.
                let resolved = resolve_item_slot(install, catalog, id, class_id);
                let ipp_name = resolved.as_ref().map(|(n, _)| n.clone());
                let ok = ipp_name.is_some()
                    || swtor_world::appearance::weapon_mesh_from_item(install, catalog, id).is_some();
                (ipp_name, ok)
            }
            (None, _) => (None, false),
        };

        reports.push(EquippedSlotReport {
            index: slot.index,
            slot_name: slot.name.clone(),
            appearance_slot: app_slot,
            item_id,
            item_record,
            ipp_record,
            appearance_resolved,
        });
    }

    let undersuit = if needs_undersuit {
        let female = appearance.body_type.starts_with("bf");
        load_undersuit(install, catalog, female)
    } else {
        Vec::new()
    };

    dress_companion_in(appearance, &looks, &undersuit, hide_helmet);
    reports
}

/// Reclaims all equipped gear from a companion.
///
/// When `block_gear_reclaim` is `true` (`chrCompanionInfoBlockGearReclaim`),
/// items are removed from the companion and discarded rather than returned.
/// When `false`, the removed item IDs are returned to the caller.
pub fn reclaim_companion_gear(
    block_gear_reclaim: bool,
    equipped: &mut Vec<(usize, u64)>,
) -> Vec<u64> {
    let drained: Vec<(usize, u64)> = equipped.drain(..).collect();
    if block_gear_reclaim {
        Vec::new()
    } else {
        drained.into_iter().map(|(_, item_id)| item_id).collect()
    }
}

/// Reclaims one equipped slot from a companion.
///
/// When `block_gear_reclaim` is `true`, the item is removed and `None` is
/// returned rather than returning the item to the player.
pub fn reclaim_companion_slot(
    block_gear_reclaim: bool,
    equipped: &mut Vec<(usize, u64)>,
    slot_index: usize,
) -> Option<u64> {
    let pos = equipped.iter().position(|(idx, _)| *idx == slot_index)?;
    let (_, item_id) = equipped.remove(pos);
    if block_gear_reclaim {
        None
    } else {
        Some(item_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_slot(slot: &str, model: u32, material: u32) -> Slot {
        Slot {
            slot: slot.to_string(),
            model,
            material: Some(material),
            attachments: Vec::new(),
            hues: Vec::new(),
        }
    }

    fn make_field(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn make_container_fields(slot_names: &[&str]) -> Fields {
        let mut name_to_idx = Vec::new();
        let mut idx_to_name = Vec::new();
        let mut enum_to_idxs = Vec::new();

        for (i, &name) in slot_names.iter().enumerate() {
            let idx = (i + 1) as i64;
            name_to_idx.push((Value::Str(name.to_string()), Value::Int(idx)));
            idx_to_name.push((Value::Int(idx), Value::Str(name.to_string())));
            enum_to_idxs.push((Value::Enum(idx), Value::List(vec![Value::Int(idx)])));
        }

        Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: vec![
                make_field(CONTAINER_SLOT_COUNT, Value::Int(slot_names.len() as i64)),
                make_field(CONTAINER_NAME_TO_IDX, Value::Map(name_to_idx)),
                make_field(CONTAINER_IDX_TO_NAME, Value::Map(idx_to_name)),
                make_field(CONTAINER_ENUM_TO_IDXS, Value::Map(enum_to_idxs)),
            ],
        }
    }

    #[test]
    fn reads_all_15_equipment_containers_by_slot_count() {
        let containers: &[(&str, usize, &[&str])] = &[
            (
                "conSpec_companion_equip_ranged",
                10,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "RangedPrimary",
                    "RangedSecondary",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                    "Face",
                ],
            ),
            (
                "conSpec_companion_equip_ranged_generator",
                10,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "RangedPrimary",
                    "Shield",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                    "Face",
                ],
            ),
            (
                "conSpec_companion_equip_ranged_shotgun",
                10,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "RangedPrimary",
                    "CustomRanged",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                    "Face",
                ],
            ),
            (
                "conSpec_companion_equip_melee",
                10,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "MainHand",
                    "OffHand",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                    "Face",
                ],
            ),
            (
                "conSpec_companion_equip_melee_focus",
                10,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "MainHand",
                    "Focus",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                    "Face",
                ],
            ),
            (
                "conSpec_companion_equip_melee_generator",
                10,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "MainHand",
                    "Shield",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                    "Face",
                ],
            ),
            (
                "conSpec_companion_equip_ranged_single_weapon",
                9,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "RangedPrimary",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                    "Face",
                ],
            ),
            (
                "conSpec_companion_equip_melee_single_weapon",
                9,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "MainHand",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                    "Face",
                ],
            ),
            (
                "conSpec_companion_no_helm_equip_melee",
                9,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "MainHand",
                    "OffHand",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                ],
            ),
            (
                "conSpec_companion_no_helm_equip_ranged",
                9,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "RangedPrimary",
                    "RangedSecondary",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                ],
            ),
            (
                "conSpec_companion_no_helm_equip_ranged_knife",
                9,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "RangedPrimary",
                    "CustomMelee",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                ],
            ),
            (
                "conSpec_companion_no_helm_equip_melee_single_weapon",
                8,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "MainHand",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                ],
            ),
            (
                "conSpec_companion_no_helm_equip_ranged_single_weapon",
                8,
                &[
                    "Chest",
                    "Outfit",
                    "Leg",
                    "RangedPrimary",
                    "Foot",
                    "Wrist",
                    "Belt",
                    "Glove",
                ],
            ),
            (
                "conSpec_companion_no_gear_equip_melee_focus",
                3,
                &["Outfit", "MainHand", "Focus"],
            ),
            (
                "conSpec_companion_no_gear_equip_melee_single_weapon",
                2,
                &["Outfit", "MainHand"],
            ),
        ];

        assert_eq!(containers.len(), 15);
        for (i, &(name, expected_count, slot_names)) in containers.iter().enumerate() {
            let fields = make_container_fields(slot_names);
            let parsed = read_equipment_container_from_fields(1000 + i as u64, name, &fields)
                .expect("container parses");
            assert_eq!(parsed.slot_count, expected_count, "{name}");
            assert_eq!(parsed.slots.len(), expected_count, "{name}");
            assert_eq!(parsed.slots[0].index, 1);
            assert_eq!(parsed.slots[0].name, slot_names[0]);
        }
    }

    #[test]
    fn no_gear_companion_keeps_ipp_companion_base_look() {
        let base_chest = Slot {
            slot: "chest".to_string(),
            model: 410,
            material: Some(2),
            attachments: vec![1],
            hues: vec![11, 22],
        };
        let mut appearance = Appearance {
            body_type: "bfn".to_string(),
            slots: vec![
                make_slot("head", 10, 0),
                base_chest.clone(),
                make_slot("leg", 411, 1),
            ],
        };

        dress_companion_in(&mut appearance, &[("chest", CompanionLookSlot::Keep)], &[], false);

        assert_eq!(appearance.slot("chest"), Some(&base_chest));
        assert_eq!(appearance.slot("leg"), Some(&make_slot("leg", 411, 1)));
    }

    #[test]
    fn chest_item_overrides_companion_base_look() {
        let base_chest = Slot {
            slot: "chest".to_string(),
            model: 410,
            material: Some(2),
            attachments: vec![],
            hues: vec![11, 22],
        };
        let mut appearance = Appearance {
            body_type: "bfn".to_string(),
            slots: vec![make_slot("head", 10, 0), base_chest, make_slot("leg", 411, 1)],
        };

        let equipped_chest = Slot {
            slot: "chest".to_string(),
            model: 999,
            material: Some(5),
            attachments: vec![3],
            hues: vec![33, 44],
        };

        dress_companion_in(
            &mut appearance,
            &[("chest", CompanionLookSlot::Slot(equipped_chest.clone()))],
            &[],
            false,
        );

        assert_eq!(appearance.slot("chest"), Some(&equipped_chest));
        assert_eq!(appearance.slot("leg"), Some(&make_slot("leg", 411, 1)));
    }

    #[test]
    fn block_gear_reclaim_reads_verified_field_and_discards_items() {
        let row_blocked = vec![
            make_field(FIELD_EQUIPMENT_CONTAINER, Value::Ref(0x1111)),
            make_field(FIELD_BLOCK_GEAR_RECLAIM, Value::Bool(true)),
        ];
        let info = read_companion_gear_info_from_fields(42, &row_blocked);
        assert!(info.block_gear_reclaim);
        assert_eq!(info.equipment_container_id, Some(0x1111));

        // Ensure the misprinted field id is ignored.
        let row_wrong_field = vec![make_field(0x4000_0042_bee8_71f0, Value::Bool(true))];
        let info_wrong = read_companion_gear_info_from_fields(43, &row_wrong_field);
        assert!(!info_wrong.block_gear_reclaim);

        let mut blocked_gear = vec![(1, 5001), (3, 5002)];
        let returned = reclaim_companion_gear(true, &mut blocked_gear);
        assert!(blocked_gear.is_empty());
        assert!(returned.is_empty());

        let mut normal_gear = vec![(1, 5001), (3, 5002)];
        let returned_normal = reclaim_companion_gear(false, &mut normal_gear);
        assert!(normal_gear.is_empty());
        assert_eq!(returned_normal, vec![5001, 5002]);

        let mut slot_gear = vec![(1, 5001), (3, 5002)];
        assert_eq!(reclaim_companion_slot(true, &mut slot_gear, 1), None);
        assert_eq!(slot_gear, vec![(3, 5002)]);
        assert_eq!(reclaim_companion_slot(false, &mut slot_gear, 3), Some(5002));
        assert!(slot_gear.is_empty());
    }
}
