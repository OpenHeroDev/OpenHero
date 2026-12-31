//! Offline GOM decoders for outfit assembly: collection sets and categories,
//! dye and crystal appearance colour definitions, weapon appearance datatables,
//! tuning references, character background tables, and string-table lookups.

use std::collections::HashMap;

use super::fields::{Field, Fields, Value};
use crate::stb;

// --- Collection prototypes (`colCollectionItemsPrototype`, `colCollectionCategoriesPrototype`) ---

pub const COL_MTX_ITEM_ID_TO_COLLECTION_ITEM: u64 = 0x4000_0041_0344_aaf8;
pub const COL_ITEM_STRING_ID: u64 = 0x4000_0041_0344_aaf2;
pub const COL_ITEM_IMAGE: u64 = 0x4000_0041_0344_aaf4;
pub const COL_ITEM_MTX_ID: u64 = 0x4000_004c_a218_0ab9;
pub const COL_ITEM_ASSOCIATED_ITEM_IDS: u64 = 0x4000_004c_a218_0abd;
pub const COL_ITEM_DISPLAY_ITEM_IDS: u64 = 0x4000_004c_e412_9b18;
pub const COL_ITEM_COLLECTION_TAGS: u64 = 0x4000_004c_a2c5_139c;
pub const COL_ITEM_VISIBLE: u64 = 0x4000_0041_c886_b708;
pub const COL_ITEM_RECLAIMABLE: u64 = 0x4000_0041_0f80_88c0;

pub const COL_COLLECTION_ID_TO_CATEGORY: u64 = 0x4000_0041_033e_b785;
pub const COL_CATEGORY_STRING_ID: u64 = 0x4000_0041_033e_b784;
pub const COL_CATEGORY_PARENT: u64 = 0x4000_0041_1112_9a72;
pub const COL_CATEGORY_ORDINAL: u64 = 0x4000_0041_1428_b410;
pub const COL_CATEGORY_DISPLAY_TYPE: u64 = 0x4000_0041_2138_d1d1;
pub const COL_CATEGORY_DISPLAY_FANCY: u64 = 0x4000_0041_2138_d1d2;
pub const COL_CATEGORY_IMAGE: u64 = 0x4000_0041_2138_d1d3;
pub const COL_CATEGORY_COLLECTION_ITEMS: u64 = 0x4000_0041_215e_a950;

// --- Dyes, crystals & tunings (`itmAppearanceColorsPrototype`, `itm.*`) ---

pub const ITM_APP_COLORS_DEFS: u64 = 0x4000_004c_c32f_6a98;
pub const ITM_APP_COLORS_DEFS_BY_ID: u64 = 0x4000_004c_c32f_6a99;
pub const ITM_APP_COLOR_ID: u64 = 0x4000_0041_276a_d18a;
pub const ITM_APP_COLOR_BIT_INDEX: u64 = 0x4000_0041_2624_47b1;
pub const ITM_APP_COLOR_DISPLAY_STRING: u64 = 0x4000_0041_2381_d773;
pub const ITM_APP_COLOR_PRIMARY_REP: u64 = 0x4000_0041_2381_d774;
pub const ITM_APP_COLOR_SECONDARY_REP: u64 = 0x4000_0041_2381_d775;
pub const ITM_APP_COLOR_DISABLE_PRIMARY: u64 = 0x4000_0041_2381_d776;
pub const ITM_APP_COLOR_DISABLE_SECONDARY: u64 = 0x4000_0041_2381_d777;
pub const ITM_APP_COLOR_ARMOR_SCHEME: u64 = 0x4000_0041_23fa_d805;
pub const ITM_APP_COLOR_DEF_WEAPON_COLOR: u64 = 0x4000_004c_9e49_c4ab;

pub const ITM_ENHANCEMENT_TYPE: u64 = 0x4000_000f_7348_60f1;
pub const ITM_APPEARANCE_TUNING_SPEC: u64 = 0x4000_0042_e1b0_dd30;

const RGBA_R: u64 = 0x0000_0000_e101_edda;
const RGBA_G: u64 = 0x0000_0000_e101_eddb;
const RGBA_B: u64 = 0x0000_0000_e101_eddc;
const RGBA_A: u64 = 0x0000_0000_e101_eddd;

// --- Weapon appearance datatable (`itmAppearanceDatatable`) ---

pub const ITM_APPEARANCES_MAP: u64 = 0x4000_0005_de89_74cc;
pub const ITM_WEAPON_TYPE: u64 = 0x4000_0005_de89_74be;
pub const ITM_MODEL: u64 = 0x4000_0005_de89_74c0;
pub const ITM_FX_SPEC: u64 = 0x4000_0005_de89_74c1;
pub const ITM_BONE_NAME: u64 = 0x4000_0005_de89_74c2;
pub const ITM_STOWED_OFFSET: u64 = 0x4000_0005_de89_74c3;
pub const ITM_STOWED_ROTATION: u64 = 0x4000_0005_de89_74c4;
pub const ITM_STOWED_SCALE: u64 = 0x4000_0005_de89_74c5;
pub const ITM_OFFHAND_BONE_NAME: u64 = 0x4000_0043_1189_3f20;
/// The effect a body wears while it has the weapon equipped, such as a holster,
/// and the bone it goes on. The main hand and the off hand have their own.
pub const ITM_WORN_FX_SPEC: u64 = 0x4000_0043_71d8_8d25;
pub const ITM_WORN_FX_BONE: u64 = 0x4000_0043_71d8_8d27;
pub const ITM_OFFHAND_WORN_FX_SPEC: u64 = 0x4000_0043_71d8_8d2a;
pub const ITM_OFFHAND_WORN_FX_BONE: u64 = 0x4000_0043_71d8_8d28;
pub const ITM_DYNAMIC_DATA: u64 = 0x4000_0005_de89_74ca;
pub const ITM_COMBAT_STANCE: u64 = 0x4000_0005_f197_9f14;

// --- Character background table (`chrBackgroundTablePrototype`) ---

pub const BG_SPEC_MAP: u64 = 0x4000_000a_a784_5fbc;
pub const BG_NAME: u64 = 0x4000_000a_cd1d_9e37;
pub const BG_IMAGE: u64 = 0x4000_000d_6ec8_4fff;
pub const BG_ORDER: u64 = 0x4000_000f_cc98_c617;
pub const BG_MALE_PCS: u64 = 0x4000_000a_a784_5fbe;
pub const BG_FEMALE_PCS: u64 = 0x4000_000a_a784_5fbf;
pub const BG_LABEL: u64 = 0x4000_000a_a784_5fc2;
pub const BG_UNLOCK: u64 = 0x4000_004c_3da1_db40;

fn int_val(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) | Value::Enum(n) => Some(*n),
        _ => None,
    }
}

fn u64_val(v: &Value) -> Option<u64> {
    match v {
        Value::Int(n) | Value::Enum(n) => Some(*n as u64),
        Value::Ref(r) | Value::Ref2(r) => Some(*r),
        _ => None,
    }
}

fn ref_val(v: &Value) -> Option<u64> {
    match v {
        Value::Ref(r) | Value::Ref2(r) => Some(*r),
        _ => None,
    }
}

fn str_val(v: &Value) -> Option<&str> {
    match v {
        Value::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn bool_val(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

/// A three-number field, zero when the object does not have it.
fn vec3_field(fields: &[Field], id: u64) -> [f32; 3] {
    match find_field(fields, id) {
        Some(Value::Vec3(v)) => *v,
        _ => [0.0; 3],
    }
}

fn find_field(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn refs_list(fields: &[Field], id: u64) -> Vec<u64> {
    match find_field(fields, id) {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(ref_val)
            .filter(|&id| id != 0)
            .collect(),
        _ => Vec::new(),
    }
}

fn rgba_from_fields(fields: &[Field]) -> RgbaColor {
    let mut c = RgbaColor::default();
    for f in fields {
        if let Value::Float(v) = f.value {
            match f.id {
                RGBA_R => c.r = v,
                RGBA_G => c.g = v,
                RGBA_B => c.b = v,
                RGBA_A => c.a = v,
                _ => {}
            }
        }
    }
    c
}

/// One collection set decoded from `colCollectionItemsPrototype`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CollectionSet {
    pub set_id: u64,
    pub string_id: u64,
    pub mtx_id: u32,
    pub image: String,
    pub associated_item_ids: Vec<u64>,
    pub display_item_ids: Vec<u64>,
    pub collection_tags: Vec<i64>,
    pub visible: bool,
    pub reclaimable: bool,
}

/// One collection category decoded from `colCollectionCategoriesPrototype`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CollectionCategory {
    pub category_id: u64,
    pub parent_id: Option<u64>,
    pub string_id: u64,
    pub ordinal: i64,
    pub display_type: i64,
    pub fancy: bool,
    pub image: String,
    pub set_ids: Vec<u64>,
}

/// Collection sets and categories parsed together, with cross-references.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CollectionData {
    pub sets: Vec<CollectionSet>,
    pub categories: Vec<CollectionCategory>,
    pub set_categories: HashMap<u64, Vec<u64>>,
}

/// Parse all collection sets from `colCollectionItemsPrototype`.
pub fn parse_collection_sets(fields: &Fields) -> Vec<CollectionSet> {
    let mut out = Vec::new();
    let Some(Value::Map(entries)) = find_field(&fields.fields, COL_MTX_ITEM_ID_TO_COLLECTION_ITEM)
    else {
        return out;
    };
    for (k, v) in entries {
        let (Some(set_id), Value::Object(obj)) = (u64_val(k), v) else {
            continue;
        };
        let string_id = find_field(obj, COL_ITEM_STRING_ID)
            .and_then(u64_val)
            .unwrap_or(0);
        let mtx_id = find_field(obj, COL_ITEM_MTX_ID)
            .and_then(int_val)
            .filter(|&n| n > 0)
            .unwrap_or(0) as u32;
        let image = find_field(obj, COL_ITEM_IMAGE)
            .and_then(str_val)
            .unwrap_or("")
            .to_string();
        let associated_item_ids = refs_list(obj, COL_ITEM_ASSOCIATED_ITEM_IDS);
        let display_item_ids = refs_list(obj, COL_ITEM_DISPLAY_ITEM_IDS);
        let collection_tags = match find_field(obj, COL_ITEM_COLLECTION_TAGS) {
            Some(Value::Map(m)) => m.iter().filter_map(|(tk, _)| int_val(tk)).collect(),
            Some(Value::List(l)) => l.iter().filter_map(int_val).collect(),
            _ => Vec::new(),
        };
        let visible = find_field(obj, COL_ITEM_VISIBLE)
            .and_then(bool_val)
            .unwrap_or(true);
        let reclaimable = find_field(obj, COL_ITEM_RECLAIMABLE)
            .and_then(bool_val)
            .unwrap_or(false);

        out.push(CollectionSet {
            set_id,
            string_id,
            mtx_id,
            image,
            associated_item_ids,
            display_item_ids,
            collection_tags,
            visible,
            reclaimable,
        });
    }
    out
}

/// Parse all collection categories from `colCollectionCategoriesPrototype`.
pub fn parse_collection_categories(fields: &Fields) -> Vec<CollectionCategory> {
    let mut out = Vec::new();
    let Some(Value::Map(entries)) = find_field(&fields.fields, COL_COLLECTION_ID_TO_CATEGORY)
    else {
        return out;
    };
    for (k, v) in entries {
        let (Some(category_id), Value::Object(obj)) = (u64_val(k), v) else {
            continue;
        };
        let parent_id = find_field(obj, COL_CATEGORY_PARENT).and_then(u64_val);
        let string_id = find_field(obj, COL_CATEGORY_STRING_ID)
            .and_then(u64_val)
            .unwrap_or(0);
        let ordinal = find_field(obj, COL_CATEGORY_ORDINAL)
            .and_then(int_val)
            .unwrap_or(i64::MAX);
        let display_type = find_field(obj, COL_CATEGORY_DISPLAY_TYPE)
            .and_then(int_val)
            .unwrap_or(0);
        let fancy = find_field(obj, COL_CATEGORY_DISPLAY_FANCY)
            .and_then(bool_val)
            .unwrap_or(false);
        let image = find_field(obj, COL_CATEGORY_IMAGE)
            .and_then(str_val)
            .unwrap_or("")
            .to_string();
        let set_ids = match find_field(obj, COL_CATEGORY_COLLECTION_ITEMS) {
            Some(Value::List(list)) => list.iter().filter_map(u64_val).collect(),
            _ => Vec::new(),
        };
        out.push(CollectionCategory {
            category_id,
            parent_id,
            string_id,
            ordinal,
            display_type,
            fancy,
            image,
            set_ids,
        });
    }
    out
}

/// Parse both `colCollectionItemsPrototype` and `colCollectionCategoriesPrototype`
/// and build the reverse map from `set_id` to category IDs.
pub fn parse_collections(items_proto: &Fields, categories_proto: &Fields) -> CollectionData {
    let sets = parse_collection_sets(items_proto);
    let categories = parse_collection_categories(categories_proto);
    let mut set_categories: HashMap<u64, Vec<u64>> = HashMap::new();
    for cat in &categories {
        for &set_id in &cat.set_ids {
            set_categories
                .entry(set_id)
                .or_default()
                .push(cat.category_id);
        }
    }
    CollectionData {
        sets,
        categories,
        set_categories,
    }
}

/// Linear RGBA colour extracted from GOM colour objects.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RgbaColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl RgbaColor {
    pub fn as_rgb(self) -> [f32; 3] {
        [self.r, self.g, self.b]
    }
}

/// One entry in `itmAppearanceColorsPrototype` (`itmAppColorsDefs`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AppColorDef {
    pub list_index: usize,
    pub color_id: i64,
    pub bit_index: Option<i64>,
    pub display_string_id: u64,
    pub armor_scheme: Option<u32>,
    pub primary_rep: Option<RgbaColor>,
    pub secondary_rep: Option<RgbaColor>,
    pub disable_primary: bool,
    pub disable_secondary: bool,
    pub weapon_color: Option<String>,
}

/// Full parsed `itmAppearanceColorsPrototype` table with lookup indices by
/// `itmAppColorBitIndex`, `itmAppColorId`, and list position.
#[derive(Debug, Clone, Default)]
pub struct AppColorsTable {
    pub defs: Vec<AppColorDef>,
    pub by_bit_index: HashMap<i64, usize>,
    pub by_color_id: HashMap<i64, usize>,
}

impl AppColorsTable {
    /// Decode `itmAppearanceColorsPrototype` fields.
    pub fn from_fields(fields: &Fields) -> Self {
        let mut defs = Vec::new();
        let mut by_bit_index = HashMap::new();
        let mut by_color_id = HashMap::new();

        if let Some(Value::List(items)) = find_field(&fields.fields, ITM_APP_COLORS_DEFS) {
            for (list_index, item) in items.iter().enumerate() {
                let Value::Object(obj) = item else {
                    continue;
                };
                let color_id = find_field(obj, ITM_APP_COLOR_ID)
                    .and_then(int_val)
                    .unwrap_or(0);
                let bit_index = find_field(obj, ITM_APP_COLOR_BIT_INDEX).and_then(int_val);
                let display_string_id = find_field(obj, ITM_APP_COLOR_DISPLAY_STRING)
                    .and_then(u64_val)
                    .unwrap_or(0);
                let armor_scheme = find_field(obj, ITM_APP_COLOR_ARMOR_SCHEME)
                    .and_then(int_val)
                    .filter(|&v| v > 0)
                    .map(|v| v as u32);
                let primary_rep = match find_field(obj, ITM_APP_COLOR_PRIMARY_REP) {
                    Some(Value::Object(inner)) => Some(rgba_from_fields(inner)),
                    _ => None,
                };
                let secondary_rep = match find_field(obj, ITM_APP_COLOR_SECONDARY_REP) {
                    Some(Value::Object(inner)) => Some(rgba_from_fields(inner)),
                    _ => None,
                };
                let disable_primary = find_field(obj, ITM_APP_COLOR_DISABLE_PRIMARY)
                    .and_then(bool_val)
                    .unwrap_or(false);
                let disable_secondary = find_field(obj, ITM_APP_COLOR_DISABLE_SECONDARY)
                    .and_then(bool_val)
                    .unwrap_or(false);
                let weapon_color = find_field(obj, ITM_APP_COLOR_DEF_WEAPON_COLOR)
                    .and_then(str_val)
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("NONE"))
                    .map(str::to_string);

                let idx = defs.len();
                if let Some(bit) = bit_index {
                    by_bit_index.insert(bit, idx);
                }
                if color_id != 0 {
                    by_color_id.insert(color_id, idx);
                }
                defs.push(AppColorDef {
                    list_index,
                    color_id,
                    bit_index,
                    display_string_id,
                    armor_scheme,
                    primary_rep,
                    secondary_rep,
                    disable_primary,
                    disable_secondary,
                    weapon_color,
                });
            }
        }

        if let Some(Value::Map(entries)) = find_field(&fields.fields, ITM_APP_COLORS_DEFS_BY_ID) {
            for (k, v) in entries {
                if let (Some(color_id), Some(idx)) = (int_val(k), int_val(v))
                    && idx >= 0
                    && (idx as usize) < defs.len()
                {
                    by_color_id.entry(color_id).or_insert(idx as usize);
                }
            }
        }

        Self {
            defs,
            by_bit_index,
            by_color_id,
        }
    }

    /// Look up a colour definition by an item's `ITM_APP_COLOR_BIT_INDEX`.
    /// A row that has an index of its own is found by it. No row in the shipped
    /// table has one, and an item's index is then the number of its row,
    /// counted from 1. Crystals and dyes count the same way: a red crystal has
    /// 2, and the second row is red.
    pub fn by_bit(&self, bit_index: i64) -> Option<&AppColorDef> {
        if let Some(&idx) = self.by_bit_index.get(&bit_index) {
            return self.defs.get(idx);
        }
        let row = usize::try_from(bit_index).ok()?.checked_sub(1)?;
        self.defs.get(row).filter(|def| def.bit_index.is_none())
    }

    /// Look up a colour definition by `itmAppColorId` / `itmAppColorsDefsById`.
    pub fn by_id(&self, color_id: i64) -> Option<&AppColorDef> {
        self.by_color_id
            .get(&color_id)
            .and_then(|&idx| self.defs.get(idx))
    }
}

/// Extract `ITM_APP_COLOR_BIT_INDEX` from an `itm.*` record.
pub fn item_color_bit_index(fields: &Fields) -> Option<i64> {
    find_field(&fields.fields, ITM_APP_COLOR_BIT_INDEX).and_then(int_val)
}

/// Extract `ITM_ENHANCEMENT_TYPE` from an `itm.*` record.
pub fn item_enhancement_type(fields: &Fields) -> Option<i64> {
    find_field(&fields.fields, ITM_ENHANCEMENT_TYPE).and_then(int_val)
}

/// Extract `ITM_APPEARANCE_TUNING_SPEC` (`0x4000_0042_e1b0_dd30`) from an `itm.*`
/// record as a GOM reference ID (typically pointing to an `epp.*` FX spec).
pub fn item_tuning_spec(fields: &Fields) -> Option<u64> {
    find_field(&fields.fields, ITM_APPEARANCE_TUNING_SPEC).and_then(ref_val)
}

/// One row of `itmAppearanceDatatable` (`0x4000_0005_de89_74cc`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WeaponAppearanceEntry {
    pub key: String,
    pub weapon_type: Option<i64>,
    pub model: Option<String>,
    pub fx_spec: Option<String>,
    pub bone_name: Option<String>,
    /// `itmOffhandBoneName`: the socket an off-hand weapon is stowed on, when
    /// it is not `bone_name`'s other side.
    pub offhand_bone_name: Option<String>,
    /// `itmStowedOffset`, in the socket's frame and in the model's units.
    pub stowed_offset: [f32; 3],
    /// `itmStowedRotation`, in degrees.
    pub stowed_rotation: [f32; 3],
    /// `itmStowedScale`: what is added to the weapon's normal size of 1 while
    /// it is stowed.
    pub stowed_scale: [f32; 3],
    pub default_color: Option<String>,
    pub combat_stance: Option<String>,
    /// The effect of a holster or a scabbard and the bone it is worn on, for a
    /// weapon in the main hand.
    pub worn_fx: Option<(String, String)>,
    /// The same for a weapon in the off hand.
    pub offhand_worn_fx: Option<(String, String)>,
}

/// Parse `itmAppearanceDatatable` keyed by `cbtWeaponAppearanceSpec` string.
pub fn parse_weapon_datatable(fields: &Fields) -> HashMap<String, WeaponAppearanceEntry> {
    let mut out = HashMap::new();
    let Some(Value::Map(entries)) = find_field(&fields.fields, ITM_APPEARANCES_MAP) else {
        return out;
    };
    for (k, v) in entries {
        let (Some(key), Value::Object(obj)) = (str_val(k), v) else {
            continue;
        };
        let text = |id: u64| {
            find_field(obj, id)
                .and_then(str_val)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
        };
        let entry = WeaponAppearanceEntry {
            // Such an effect is worn only when both of its fields are filled.
            worn_fx: text(ITM_WORN_FX_SPEC).zip(text(ITM_WORN_FX_BONE)),
            offhand_worn_fx: text(ITM_OFFHAND_WORN_FX_SPEC).zip(text(ITM_OFFHAND_WORN_FX_BONE)),
            key: key.to_string(),
            weapon_type: find_field(obj, ITM_WEAPON_TYPE).and_then(int_val),
            model: find_field(obj, ITM_MODEL)
                .and_then(str_val)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            fx_spec: find_field(obj, ITM_FX_SPEC)
                .and_then(str_val)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            bone_name: find_field(obj, ITM_BONE_NAME)
                .and_then(str_val)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            offhand_bone_name: find_field(obj, ITM_OFFHAND_BONE_NAME)
                .and_then(str_val)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            stowed_offset: vec3_field(obj, ITM_STOWED_OFFSET),
            stowed_rotation: vec3_field(obj, ITM_STOWED_ROTATION),
            stowed_scale: vec3_field(obj, ITM_STOWED_SCALE),
            default_color: find_field(obj, ITM_DYNAMIC_DATA)
                .and_then(str_val)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            combat_stance: find_field(obj, ITM_COMBAT_STANCE)
                .and_then(str_val)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        };
        out.insert(key.to_string(), entry);
    }
    out
}

/// One row from `chrBackgroundTablePrototype` (`bgd.<origin>.<species>`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BackgroundRow {
    pub id: u32,
    pub name: String,
    pub origin: String,
    pub species: String,
    pub image: String,
    pub order: i64,
    pub male_pcs: Option<u64>,
    pub female_pcs: Option<u64>,
    pub label_id: u64,
    pub unlock_gated: bool,
}

/// Parse all `bgd.<origin>.<species>` entries from `chrBackgroundTablePrototype`.
pub fn parse_background_table(fields: &Fields) -> Vec<BackgroundRow> {
    let mut out = Vec::new();
    let Some(Value::Map(rows)) = find_field(&fields.fields, BG_SPEC_MAP) else {
        return out;
    };
    for (k, v) in rows {
        let (Some(id), Value::Object(obj)) = (int_val(k), v) else {
            continue;
        };
        let name = find_field(obj, BG_NAME)
            .and_then(str_val)
            .unwrap_or("")
            .to_string();
        let mut parts = name.splitn(3, '.');
        let (Some("bgd"), Some(origin), Some(species)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        out.push(BackgroundRow {
            id: id as u32,
            name: name.clone(),
            origin: origin.to_string(),
            species: species.to_string(),
            image: find_field(obj, BG_IMAGE)
                .and_then(str_val)
                .unwrap_or("")
                .to_string(),
            order: find_field(obj, BG_ORDER).and_then(int_val).unwrap_or(99),
            male_pcs: find_field(obj, BG_MALE_PCS)
                .and_then(ref_val)
                .filter(|&id| id != 0),
            female_pcs: find_field(obj, BG_FEMALE_PCS)
                .and_then(ref_val)
                .filter(|&id| id != 0),
            label_id: find_field(obj, BG_LABEL).and_then(u64_val).unwrap_or(0),
            unlock_gated: find_field(obj, BG_UNLOCK).is_some(),
        });
    }
    out.sort_by_key(|r| (r.order, r.id));
    out
}

/// Returns whether a class/origin key belongs to the Galactic Republic.
pub fn is_republic_origin(origin: &str) -> bool {
    matches!(
        origin,
        "jedi_knight" | "jedi_wizard" | "smuggler" | "trooper"
    )
}

/// Look up a `BackgroundRow` by origin and species, resolving `zabrak` to
/// `zabrak_rep` or `zabrak_imp` based on the origin's faction and normalizing
/// common aliases (case/hyphens/spaces).
pub fn find_background<'a>(
    rows: &'a [BackgroundRow],
    origin: &str,
    species: &str,
) -> Option<&'a BackgroundRow> {
    let origin_norm = normalize_key(origin);
    let mut species_norm = normalize_key(species);
    if species_norm == "zabrak" {
        species_norm = if is_republic_origin(&origin_norm) {
            "zabrak_rep".to_string()
        } else {
            "zabrak_imp".to_string()
        };
    } else if species_norm == "twilek" {
        // Archive background rows use `twi_lek` or `twilek`; check exact first below.
        if let Some(hit) = rows
            .iter()
            .find(|r| r.origin == origin_norm && normalize_key(&r.species) == "twilek")
        {
            return Some(hit);
        }
        if let Some(hit) = rows
            .iter()
            .find(|r| r.origin == origin_norm && normalize_key(&r.species) == "twi_lek")
        {
            return Some(hit);
        }
    }

    if let Some(hit) = rows
        .iter()
        .find(|r| r.origin == origin_norm && normalize_key(&r.species) == species_norm)
    {
        return Some(hit);
    }
    rows.iter()
        .find(|r| normalize_key(&r.species) == species_norm)
}

fn normalize_key(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .replace(['-', ' ', '\''], "_")
}

/// Parse `str.gui.collection` (`stb` binary) into `id -> text`.
pub fn parse_collection_strings(bytes: &[u8]) -> HashMap<u64, String> {
    parse_simple_strings(bytes)
}

/// Parse `str.itm` (`stb` binary) keyed by `(entry.id >> 32) -> (name, description)`.
pub fn parse_item_strings(bytes: &[u8]) -> HashMap<u64, (String, String)> {
    let mut out: HashMap<u64, (String, String)> = HashMap::new();
    let Ok(entries) = stb::read(bytes) else {
        return out;
    };
    for e in entries {
        let slot = out.entry(e.id >> 32).or_default();
        match e.id & 0xffff_ffff {
            0 => slot.0 = e.text.to_string(),
            1 => slot.1 = e.text.to_string(),
            _ => {}
        }
    }
    out
}

/// Parse an `.stb` string table keyed by exact entry ID.
pub fn parse_simple_strings(bytes: &[u8]) -> HashMap<u64, String> {
    let Ok(entries) = stb::read(bytes) else {
        return HashMap::new();
    };
    entries
        .into_iter()
        .map(|e| (e.id, e.text.to_string()))
        .collect()
}

/// Resolve a `str.itm#<id>` encoded string reference against a map produced by
/// [`parse_item_strings`].
pub fn resolve_item_text<'a>(
    item_strings: &'a HashMap<u64, (String, String)>,
    encoded: &str,
) -> Option<&'a (String, String)> {
    let (_, id) = stb::parse_ref(encoded)?;
    item_strings
        .get(&(id >> 32))
        .or_else(|| item_strings.get(&id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn fields(list: Vec<Field>) -> Fields {
        Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: list,
        }
    }

    #[test]
    fn collections_decode_and_cross_reference() {
        let set_id_i64: i64 = -985346404738421508;
        let set_id_u64 = set_id_i64 as u64;
        assert_eq!(set_id_u64, 17461397668971130108);

        let items = fields(vec![f(
            COL_MTX_ITEM_ID_TO_COLLECTION_ITEM,
            Value::Map(vec![(
                Value::Int(set_id_i64),
                Value::Object(vec![
                    f(COL_ITEM_STRING_ID, Value::Int(3042172580400001)),
                    f(COL_ITEM_IMAGE, Value::Str("Mtx.Valiant".into())),
                    f(
                        COL_ITEM_ASSOCIATED_ITEM_IDS,
                        Value::List(vec![Value::Ref(1001), Value::Ref(1002)]),
                    ),
                    f(
                        COL_ITEM_DISPLAY_ITEM_IDS,
                        Value::List(vec![Value::Ref(1001)]),
                    ),
                    f(
                        COL_ITEM_COLLECTION_TAGS,
                        Value::Map(vec![(Value::Int(42), Value::Bool(true))]),
                    ),
                ]),
            )]),
        )]);

        let categories = fields(vec![f(
            COL_COLLECTION_ID_TO_CATEGORY,
            Value::Map(vec![(
                Value::Int(77),
                Value::Object(vec![
                    f(COL_CATEGORY_STRING_ID, Value::Int(3214469488443654)),
                    f(
                        COL_CATEGORY_COLLECTION_ITEMS,
                        Value::List(vec![Value::Int(set_id_i64)]),
                    ),
                ]),
            )]),
        )]);

        let data = parse_collections(&items, &categories);
        assert_eq!(data.sets.len(), 1);
        assert_eq!(data.sets[0].set_id, 17461397668971130108);
        assert_eq!(data.sets[0].associated_item_ids, vec![1001, 1002]);
        assert_eq!(data.sets[0].display_item_ids, vec![1001]);
        assert_eq!(data.sets[0].collection_tags, vec![42]);
        assert_eq!(
            data.set_categories.get(&17461397668971130108),
            Some(&vec![77])
        );
    }

    #[test]
    fn app_colors_decode_dyes_and_crystals() {
        let proto = fields(vec![
            f(
                ITM_APP_COLORS_DEFS,
                Value::List(vec![
                    Value::Object(vec![
                        f(ITM_APP_COLOR_ID, Value::Int(100)),
                        f(ITM_APP_COLOR_BIT_INDEX, Value::Int(1)),
                        f(ITM_APP_COLOR_DEF_WEAPON_COLOR, Value::Str("RED".into())),
                    ]),
                    Value::Object(vec![
                        f(ITM_APP_COLOR_ID, Value::Int(200)),
                        f(ITM_APP_COLOR_BIT_INDEX, Value::Int(413)),
                        f(ITM_APP_COLOR_ARMOR_SCHEME, Value::Int(1717999)),
                        f(
                            ITM_APP_COLOR_PRIMARY_REP,
                            Value::Object(vec![f(RGBA_R, Value::Float(0.05))]),
                        ),
                        f(ITM_APP_COLOR_DISABLE_SECONDARY, Value::Bool(true)),
                    ]),
                ]),
            ),
            f(
                ITM_APP_COLORS_DEFS_BY_ID,
                Value::Map(vec![
                    (Value::Int(100), Value::Int(0)),
                    (Value::Int(200), Value::Int(1)),
                ]),
            ),
        ]);

        let table = AppColorsTable::from_fields(&proto);
        let crystal = table.by_bit(1).unwrap();
        assert_eq!(crystal.weapon_color.as_deref(), Some("RED"));
        let dye = table.by_bit(413).unwrap();
        assert_eq!(dye.armor_scheme, Some(1717999));
        assert!(!dye.disable_primary);
        assert!(dye.disable_secondary);
        assert_eq!(dye.primary_rep.unwrap().r, 0.05);
        assert_eq!(dye.primary_rep.unwrap().g, 0.0);
        assert_eq!(table.by_id(200).unwrap().bit_index, Some(413));
        // A row with an index of its own answers to nothing else.
        assert_eq!(table.by_bit(2), None);
    }

    #[test]
    fn a_colour_without_an_index_is_found_by_its_row_counted_from_1() {
        let row = |colour: &str| {
            Value::Object(vec![f(
                ITM_APP_COLOR_DEF_WEAPON_COLOR,
                Value::Str(colour.into()),
            )])
        };
        let table = AppColorsTable::from_fields(&fields(vec![f(
            ITM_APP_COLORS_DEFS,
            Value::List(vec![row("NONE"), row("RED"), row("BLUE")]),
        )]));
        let colour = |bit| table.by_bit(bit).and_then(|d| d.weapon_color.as_deref());
        assert_eq!(colour(2), Some("RED"));
        assert_eq!(colour(3), Some("BLUE"));
        assert!(table.by_bit(1).is_some_and(|d| d.weapon_color.is_none()));
        for none in [-1, 0, 4] {
            assert_eq!(table.by_bit(none), None, "{none}");
        }
    }

    #[test]
    fn a_weapons_row_names_the_effect_worn_for_each_hand() {
        let text = |id, s: &str| f(id, Value::Str(s.into()));
        let table = parse_weapon_datatable(&fields(vec![f(
            ITM_APPEARANCES_MAP,
            Value::Map(vec![
                (
                    Value::Str("both".into()),
                    Value::Object(vec![
                        text(ITM_WORN_FX_SPEC, "mtx/right_holster"),
                        text(ITM_WORN_FX_BONE, "socket_pistol_right"),
                        text(ITM_OFFHAND_WORN_FX_SPEC, "mtx/left_holster"),
                        text(ITM_OFFHAND_WORN_FX_BONE, "socket_pistol_left"),
                    ]),
                ),
                (
                    Value::Str("no bone".into()),
                    Value::Object(vec![text(ITM_WORN_FX_SPEC, "mtx/right_holster")]),
                ),
            ]),
        )]));
        let pair = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        let both = &table["both"];
        assert_eq!(
            both.worn_fx,
            pair("mtx/right_holster", "socket_pistol_right")
        );
        assert_eq!(
            both.offhand_worn_fx,
            pair("mtx/left_holster", "socket_pistol_left")
        );
        assert_eq!(table["no bone"].worn_fx, None);
        assert_eq!(table["no bone"].offhand_worn_fx, None);
    }

    #[test]
    fn background_table_resolves_zabrak_by_faction() {
        let proto = fields(vec![f(
            BG_SPEC_MAP,
            Value::Map(vec![
                (
                    Value::Int(1),
                    Value::Object(vec![
                        f(BG_NAME, Value::Str("bgd.jedi_knight.zabrak_rep".into())),
                        f(BG_MALE_PCS, Value::Ref(10)),
                        f(BG_FEMALE_PCS, Value::Ref(11)),
                    ]),
                ),
                (
                    Value::Int(2),
                    Value::Object(vec![
                        f(BG_NAME, Value::Str("bgd.sith_warrior.zabrak_imp".into())),
                        f(BG_MALE_PCS, Value::Ref(20)),
                        f(BG_FEMALE_PCS, Value::Ref(21)),
                    ]),
                ),
            ]),
        )]);

        let rows = parse_background_table(&proto);
        assert_eq!(
            find_background(&rows, "jedi_knight", "zabrak").and_then(|r| r.female_pcs),
            Some(11)
        );
        assert_eq!(
            find_background(&rows, "sith_warrior", "zabrak").and_then(|r| r.male_pcs),
            Some(20)
        );
    }
}
