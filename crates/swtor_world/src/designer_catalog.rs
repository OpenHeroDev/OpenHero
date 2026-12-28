//! Compact, offline outfit-designer catalog loaded sequentially in a single
//! pass over SWTOR's GOM prototypes, GOM buckets, and `/resources/art/dynamic`
//! metadata. Never retains raw `Fields` for the 146,000+ `itm.*` records.

use std::collections::{BTreeMap, HashMap};

use fmt_swtor::appearance::{Appearance, Names, Slot, slot_record};
use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::known::{ItemAppearanceRecord, ItemRecord, surface_palette_from_fields};
use fmt_swtor::gom::outfits::{
    AppColorDef, AppColorsTable, BackgroundRow, CollectionCategory, CollectionSet, RgbaColor,
    WeaponAppearanceEntry, item_color_bit_index, item_enhancement_type, item_tuning_spec,
    parse_background_table, parse_collection_categories, parse_collection_sets,
    parse_collection_strings, parse_item_strings, parse_simple_strings, parse_weapon_datatable,
};
use fmt_swtor::gom::{Node, bucket, pack, prototype};
use fmt_swtor::mat::SurfacePalette;
use fmt_swtor::rules::{
    ColorSchemeIndex, DynamicCharacterSpec, SlotTagIndex, TestRules, parse_color_scheme_index,
    parse_dyc_spec, parse_test_rules,
};
use tor_vfs::Install;

use crate::clips::game_clip_names;
use crate::creator::{Undersuit, read_undersuit};
use crate::pcs::Sliders;

const ITEM_COLOUR: u64 = 0x4000_03d3_13ce_5520;
const NPC_EQUIPMENT: u64 = 0x4000_0008_2de6_de61;
const EQUIP_BODY: u64 = 0x4000_0008_2de6_de58;
const EQUIP_MELEE: u64 = 0x4000_0009_f512_9c77;
const EQUIP_MELEE_OFFHAND: u64 = 0x4000_0009_f512_9c78;
const EQUIP_RANGED: u64 = 0x4000_0009_f512_9c79;
const EQUIP_RANGED_OFFHAND: u64 = 0x4000_0009_f512_9c7a;

/// Enhancement-type constant observed on armor dye modules in `itm.*`.
const ENHANCEMENT_TYPE_DYE: i64 = 3_038_083_514_834_894_874;
/// Enhancement-type constant observed on weapon color crystals in `itm.*`.
const ENHANCEMENT_TYPE_CRYSTAL: i64 = -8_643_996_337_002_403_560;

/// Equipment / cosmetic slot derived from `itmSlotTypes` (`conSlot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CatalogSlot {
    Head,
    Chest,
    Hands,
    Waist,
    Legs,
    Feet,
    Wrists,
    MainHand,
    OffHand,
}

impl CatalogSlot {
    /// Map one `conSlot` enum integer (`itmSlotTypes`) to a wearable outfit slot.
    pub fn from_con_slot(con_slot: i64) -> Option<Self> {
        Some(match con_slot {
            3 | 29 | 34 | 38 | 39 => Self::MainHand,
            4 | 35 | 40 | 50 => Self::OffHand,
            5 => Self::Wrists,
            6 => Self::Waist,
            7 => Self::Chest,
            9 => Self::Head,
            10 => Self::Feet,
            11 => Self::Hands,
            13 => Self::Legs,
            _ => return None,
        })
    }

    /// Map a list of `itmSlotTypes` integers by taking the first recognized
    /// equipment slot.
    pub fn from_con_slots(con_slots: &[i64]) -> Option<Self> {
        con_slots.iter().copied().find_map(Self::from_con_slot)
    }

    /// Dynamic appearance slot name (`appSlot` without prefix) for armor slots.
    pub fn app_slot_name(self) -> Option<&'static str> {
        Some(match self {
            Self::Head => "face",
            Self::Chest => "chest",
            Self::Hands => "hand",
            Self::Waist => "waist",
            Self::Legs => "leg",
            Self::Feet => "boot",
            Self::Wrists => "bracer",
            Self::MainHand | Self::OffHand => return None,
        })
    }
}

/// Compact item descriptor extracted from an `itm.*` GOM bucket node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogItem {
    pub id: u64,
    pub fqn: String,
    pub name: String,
    pub icon: String,
    pub slot: Option<CatalogSlot>,
    pub con_slots: Vec<i64>,
    pub weapon_type: Option<i32>,
    pub quality: i8,
    pub appearance_spec: Option<u64>,
    pub appearance_by_class: Vec<(u64, u64)>,
    pub weapon_appearance_spec: Option<String>,
    pub fx_spec: Option<String>,
    pub bone_name: Option<String>,
    pub color_bit_index: Option<i32>,
    pub enhancement_type: Option<i64>,
    pub tuning_spec: Option<u64>,
    pub legacy_color: Option<i32>,
}

impl CatalogItem {
    /// Returns the `ipp.*` reference for `class_id` when present, otherwise
    /// `appearance_spec`.
    pub fn appearance_for_class(&self, class_id: Option<u64>) -> Option<u64> {
        if let Some(cls) = class_id
            && let Some((_, ipp)) = self.appearance_by_class.iter().find(|(c, _)| *c == cls)
        {
            return Some(*ipp);
        }
        self.appearance_spec
    }
}

/// Compact dye entry indexed from `itm.*` + `itmAppearanceColorsPrototype`.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogDye {
    pub item_id: u64,
    pub fqn: String,
    pub name: String,
    pub icon: String,
    pub bit_index: i64,
    pub armor_scheme: Option<u32>,
    pub primary_rep: Option<RgbaColor>,
    pub secondary_rep: Option<RgbaColor>,
    pub disable_primary: bool,
    pub disable_secondary: bool,
}

/// Compact weapon crystal entry indexed from `itm.*` + `itmAppearanceColorsPrototype`.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogCrystal {
    pub item_id: u64,
    pub fqn: String,
    pub name: String,
    pub icon: String,
    pub bit_index: Option<i64>,
    pub weapon_color: Option<String>,
    pub primary_rep: Option<RgbaColor>,
    pub legacy_color: Option<i32>,
}

/// Compact weapon tuning entry indexed from `itm.*` (`0x4000_0042_e1b0_dd30`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogTuning {
    pub item_id: u64,
    pub fqn: String,
    pub name: String,
    pub icon: String,
    pub epp_id: u64,
    pub epp_name: Option<String>,
}

/// Compact `ipp.*` item appearance descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogAppearance {
    pub id: u64,
    pub fqn: String,
    pub slot: Option<Slot>,
    pub color_scheme: Option<u32>,
    pub fx_spec: Option<String>,
    pub fx_default_color: Option<String>,
}

/// Weapon equipment row extracted from an `npc.*` record.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NpcEquipmentEntry {
    pub body_type: Option<String>,
    pub melee: Option<u64>,
    pub melee_offhand: Option<u64>,
    pub ranged: Option<u64>,
    pub ranged_offhand: Option<u64>,
}

/// Candidate `npp.*` appearance link extracted from an `npc.*` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NppCandidate {
    Id(u64),
    Name(String),
}

/// Compact NPC / NPP descriptor extracted during the single-pass bucket scan.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogNpc {
    pub id: u64,
    pub fqn: String,
    pub is_npp: bool,
    pub npp_candidates: Vec<NppCandidate>,
    pub appearance: Option<Box<Appearance>>,
    pub equipment: Vec<NpcEquipmentEntry>,
}

/// Localized static string tables retained by [`DesignerCatalog`].
#[derive(Debug, Clone, Default)]
pub struct CatalogStrings {
    pub collection: HashMap<u64, String>,
    pub backgroundnames: HashMap<u64, String>,
    pub pcs: HashMap<u64, String>,
}

/// Offline catalog of collections, armor/weapon items, dyes, crystals, tunings,
/// NPC looks, dynamic rules, color schemes, and character creator options.
#[derive(Debug, Clone, Default)]
pub struct DesignerCatalog {
    pub sets: Vec<CollectionSet>,
    pub sets_by_id: HashMap<u64, usize>,
    pub categories: Vec<CollectionCategory>,
    pub set_categories: HashMap<u64, Vec<u64>>,
    pub items: HashMap<u64, CatalogItem>,
    pub dyes: HashMap<u64, CatalogDye>,
    pub crystals: HashMap<u64, CatalogCrystal>,
    pub tunings: HashMap<u64, CatalogTuning>,
    pub appearances: HashMap<u64, CatalogAppearance>,
    pub npcs: HashMap<u64, CatalogNpc>,
    pub npc_by_name: HashMap<String, u64>,
    pub variants_by_model: HashMap<(String, u32), Vec<u64>>,
    pub variants_by_appearance: HashMap<u64, Vec<u64>>,
    pub app_colors: AppColorsTable,
    pub weapon_datatable: HashMap<String, WeaponAppearanceEntry>,
    pub colorschemes: ColorSchemeIndex,
    pub testrules: TestRules,
    pub slot_tags: HashMap<String, SlotTagIndex>,
    pub dyc_specs: HashMap<String, DynamicCharacterSpec>,
    pub backgrounds: Vec<BackgroundRow>,
    pub pcs_sliders: HashMap<u64, Sliders>,
    pub epp_names: HashMap<u64, String>,
    pub class_ids: HashMap<String, u64>,
    pub undersuit: Vec<Undersuit>,
    pub dynamic_palettes: HashMap<String, SurfacePalette>,
    pub garment_colours: Option<fmt_swtor::appearance::Colours>,
    pub slot_indexes: HashMap<String, fmt_swtor::appearance::Index>,
    pub clip_names_text: String,
    pub strings: CatalogStrings,
}

struct ProtoNames<'a> {
    by_id: &'a HashMap<u64, (String, Vec<Field>)>,
}

impl Names for ProtoNames<'_> {
    fn name(&self, id: u64) -> Option<String> {
        self.by_id.get(&id).map(|(name, _)| name.clone())
    }

    fn fields(&self, id: u64) -> Option<Vec<Field>> {
        self.by_id.get(&id).map(|(_, fields)| fields.clone())
    }
}

fn decode_node(install: &Install, node: &Node<'_>) -> Result<Fields, String> {
    if install.has_node_overrides()
        && let Some(res) = install.read_node_override(node.name)
    {
        let bytes = res.map_err(|e| e.to_string())?;
        return fmt_swtor::gom::decode_node_override(&bytes).map_err(|e| e.to_string());
    }
    node.decode().map_err(|e| e.to_string())
}

impl DesignerCatalog {
    /// Load the complete offline designer catalog from `install` using a
    /// sequential single-pass prototype + bucket scan.
    pub fn load(install: &Install) -> Result<Self, String> {
        let mut catalog = Self::default();

        // 1. Load localized string tables. Drop `str.itm` right after `items`
        //    so we do not duplicate 146k strings across two maps.
        let item_strings: HashMap<u64, (String, String)> = install
            .read(&fmt_swtor::stb::path("en-us", "itm"))
            .and_then(Result::ok)
            .map(|b| parse_item_strings(&b))
            .unwrap_or_default();

        if let Some(Ok(b)) = install.read(&fmt_swtor::stb::path("en-us", "gui.collection")) {
            catalog.strings.collection = parse_collection_strings(&b);
        }
        if let Some(Ok(b)) = install.read(&fmt_swtor::stb::path("en-us", "gui.backgroundnames")) {
            catalog.strings.backgroundnames = parse_simple_strings(&b);
        }
        if let Some(Ok(b)) = install.read(&fmt_swtor::stb::path("en-us", "pcs")) {
            catalog.strings.pcs = parse_simple_strings(&b);
        }

        // 2. Load `/resources/art/dynamic/` rule, color-scheme, .dyc, and slot indices.
        if let Some(Ok(b)) = install.read("/resources/art/dynamic/testrules.rul") {
            catalog.testrules = parse_test_rules(&b).unwrap_or_default();
        }
        if let Some(Ok(b)) = install.read("/resources/art/dynamic/colorscheme/index.xml") {
            catalog.colorschemes = parse_color_scheme_index(&b);
        }
        for bt in ["bms", "bmn", "bma", "bmf", "bfs", "bfn", "bfa", "bfb"] {
            let path = format!("/resources/art/dynamic/spec/{bt}.dyc");
            if let Some(Ok(b)) = install.read(&path) {
                catalog.dyc_specs.insert(bt.to_string(), parse_dyc_spec(&b));
            }
        }
        for slot in [
            "face", "head", "hair", "facehair", "chest", "hand", "waist", "leg", "boot", "bracer",
        ] {
            let folder = format!("resources/art/dynamic/{slot}");
            let index_path = format!("/{folder}/index.xml");
            if let Some(Ok(b)) = install.read(&index_path) {
                catalog
                    .slot_tags
                    .insert(slot.to_string(), SlotTagIndex::parse(&b));
                if let Ok(text) = fmt_swtor::mat::decode_text(&b)
                    && let Ok(idx) = fmt_swtor::appearance::Index::read(&folder, &text)
                {
                    catalog.slot_indexes.insert(slot.to_string(), idx);
                }
            }
        }
        if let Some(Ok(b)) = install.read("/resources/art/dynamic/garmenthue/index.xml")
            && let Ok(text) = fmt_swtor::mat::decode_text(&b)
            && let Ok(colours) =
                fmt_swtor::appearance::Colours::read("resources/art/dynamic/garmenthue", &text)
        {
            catalog.garment_colours = Some(colours);
        }

        // 3. Discover GOM prototypes & buckets via PINF/PBCK (with synthetic fallback).
        let (proto_hashes, bucket_hashes) = discover_sources(install);

        // Temporary prototype field table for `Appearance::read` on `npp.*` records.
        let mut temp_dynamic_protos: HashMap<u64, (String, Vec<Field>)> = HashMap::new();

        // 4. Sequential single pass over prototype blobs.
        for hash in proto_hashes {
            let Some(Ok(bytes)) = install.read_hash(hash) else {
                continue;
            };
            let Ok(node) = prototype::read(&bytes) else {
                continue;
            };
            if !is_singleton_or_dynamic(node.name) {
                continue;
            }
            let Ok(fields) = decode_node(install, &node) else {
                continue;
            };
            ingest_singleton_or_dynamic(
                &mut catalog,
                &mut temp_dynamic_protos,
                node.id,
                node.name,
                fields,
            );
        }

        // Track item color bits, tunings, and deferred `npp.*` records so
        // bucket-hosted `itmAppearanceColorsPrototype` and `dynamic.*` entries
        // are available before classifying dyes/crystals or reading `npp.*`.
        let mut raw_color_items: Vec<(u64, Option<i32>, Option<i32>)> = Vec::new();
        let mut raw_tunings: Vec<(u64, u64)> = Vec::new();
        let mut raw_npps: Vec<(u64, String, Fields)> = Vec::new();

        // 5. Sequential single pass over GOM buckets: extract compact descriptors
        //    and discard raw `Fields` immediately.
        for hash in bucket_hashes {
            let Some(Ok(bytes)) = install.read_hash(hash) else {
                continue;
            };
            let Ok(nodes) = bucket::read(&bytes) else {
                continue;
            };
            for node in nodes {
                if is_singleton_or_dynamic(node.name) {
                    if let Ok(fields) = decode_node(install, &node) {
                        ingest_singleton_or_dynamic(
                            &mut catalog,
                            &mut temp_dynamic_protos,
                            node.id,
                            node.name,
                            fields,
                        );
                    }
                    continue;
                }
                match node.kind() {
                    "itm" => {
                        let Ok(fields) = decode_node(install, &node) else {
                            continue;
                        };
                        let item = extract_catalog_item(&node, &fields, &item_strings);
                        if item.color_bit_index.is_some() || item.legacy_color.is_some() {
                            raw_color_items.push((
                                item.id,
                                item.color_bit_index,
                                item.legacy_color,
                            ));
                        }
                        if let Some(epp_id) = item.tuning_spec {
                            raw_tunings.push((item.id, epp_id));
                        }
                        catalog.items.insert(item.id, item);
                    }
                    "ipp" => {
                        let Ok(fields) = decode_node(install, &node) else {
                            continue;
                        };
                        let app_rec = ItemAppearanceRecord::from_fields(&fields);
                        let slot = slot_record(&fields);
                        let color_scheme =
                            app_rec.color_scheme.filter(|&v| v > 0).map(|v| v as u32);
                        catalog.appearances.insert(
                            node.id,
                            CatalogAppearance {
                                id: node.id,
                                fqn: node.name.to_string(),
                                slot,
                                color_scheme,
                                fx_spec: app_rec.fx_spec,
                                fx_default_color: app_rec.fx_default_color,
                            },
                        );
                    }
                    "epp" => {
                        catalog.epp_names.insert(node.id, node.name.to_string());
                    }
                    "class" => {
                        catalog.class_ids.insert(node.name.to_string(), node.id);
                    }
                    "pcs" => {
                        if let Ok(fields) = decode_node(install, &node) {
                            catalog.pcs_sliders.insert(node.id, Sliders::read(&fields));
                        }
                    }
                    "npp" => {
                        if let Ok(fields) = decode_node(install, &node) {
                            raw_npps.push((node.id, node.name.to_string(), fields));
                        }
                    }
                    "npc" => {
                        if let Ok(fields) = decode_node(install, &node) {
                            let npp_candidates = extract_npc_npp_candidates(&fields);
                            let equipment = extract_npc_equipment(&fields);
                            let fqn = node.name.to_string();
                            catalog.npc_by_name.insert(fqn.clone(), node.id);
                            catalog.npcs.insert(
                                node.id,
                                CatalogNpc {
                                    id: node.id,
                                    fqn,
                                    is_npp: false,
                                    npp_candidates,
                                    appearance: None,
                                    equipment,
                                },
                            );
                        }
                    }
                    _ => {}
                }
            }
        }

        // Decode deferred `npp.*` appearances now that all `dynamic.*` prototypes
        // (both standalone and bucket-hosted) have been collected.
        let proto_names = ProtoNames {
            by_id: &temp_dynamic_protos,
        };
        for (id, fqn, fields) in raw_npps {
            let appearance = Appearance::read(&fields, &proto_names).ok().map(Box::new);
            catalog.npc_by_name.insert(fqn.clone(), id);
            catalog.npcs.insert(
                id,
                CatalogNpc {
                    id,
                    fqn,
                    is_npp: true,
                    npp_candidates: Vec::new(),
                    appearance,
                    equipment: Vec::new(),
                },
            );
        }

        // Drop temporary dynamic prototype raw fields and `str.itm`.
        drop(temp_dynamic_protos);
        drop(item_strings);

        // 6. Populate dye, crystal, tuning, and similar-variant indices.
        for (item_id, bit_opt, legacy_color) in raw_color_items {
            let Some(item) = catalog.items.get(&item_id) else {
                continue;
            };
            if let Some(bit_idx) = bit_opt {
                let bit = bit_idx as i64;
                let def = catalog.app_colors.by_bit(bit);
                let is_crystal = item.enhancement_type == Some(ENHANCEMENT_TYPE_CRYSTAL)
                    || def.is_some_and(|d| d.weapon_color.is_some() && d.armor_scheme.is_none());
                let is_dye = item.enhancement_type == Some(ENHANCEMENT_TYPE_DYE)
                    || def.is_some_and(|d| d.armor_scheme.is_some());
                if is_dye {
                    catalog.dyes.insert(
                        item_id,
                        CatalogDye {
                            item_id,
                            fqn: item.fqn.clone(),
                            name: item.name.clone(),
                            icon: item.icon.clone(),
                            bit_index: bit,
                            armor_scheme: def.and_then(|d| d.armor_scheme),
                            primary_rep: def.and_then(|d| d.primary_rep),
                            secondary_rep: def.and_then(|d| d.secondary_rep),
                            disable_primary: def.is_some_and(|d| d.disable_primary),
                            disable_secondary: def.is_some_and(|d| d.disable_secondary),
                        },
                    );
                }
                if is_crystal {
                    catalog.crystals.insert(
                        item_id,
                        CatalogCrystal {
                            item_id,
                            fqn: item.fqn.clone(),
                            name: item.name.clone(),
                            icon: item.icon.clone(),
                            bit_index: Some(bit),
                            weapon_color: def.and_then(|d| d.weapon_color.clone()),
                            primary_rep: def.and_then(|d| d.primary_rep),
                            legacy_color,
                        },
                    );
                }
            } else if legacy_color.is_some() {
                catalog.crystals.insert(
                    item_id,
                    CatalogCrystal {
                        item_id,
                        fqn: item.fqn.clone(),
                        name: item.name.clone(),
                        icon: item.icon.clone(),
                        bit_index: None,
                        weapon_color: None,
                        primary_rep: None,
                        legacy_color,
                    },
                );
            }
        }

        for (item_id, epp_id) in raw_tunings {
            let Some(item) = catalog.items.get(&item_id) else {
                continue;
            };
            let epp_name = catalog.epp_names.get(&epp_id).cloned();
            catalog.tunings.insert(
                item_id,
                CatalogTuning {
                    item_id,
                    fqn: item.fqn.clone(),
                    name: item.name.clone(),
                    icon: item.icon.clone(),
                    epp_id,
                    epp_name,
                },
            );
        }

        // Build similar-appearance indices (`variants_by_appearance` and `variants_by_model`).
        for item in catalog.items.values() {
            if let Some(ipp_id) = item.appearance_spec {
                catalog
                    .variants_by_appearance
                    .entry(ipp_id)
                    .or_default()
                    .push(item.id);
                if let Some(app) = catalog.appearances.get(&ipp_id)
                    && let Some(slot) = &app.slot
                {
                    catalog
                        .variants_by_model
                        .entry((slot.slot.clone(), slot.model))
                        .or_default()
                        .push(item.id);
                }
            }
        }
        for list in catalog.variants_by_appearance.values_mut() {
            list.sort_unstable();
        }
        for list in catalog.variants_by_model.values_mut() {
            list.sort_unstable();
        }

        // 7. Cache animation clip filename dictionary text (graceful empty string if absent).
        catalog.clip_names_text = game_clip_names(install);

        Ok(catalog)
    }

    /// Look up a collection set by its GOM set ID (or `mtx_id`).
    pub fn collection_set(&self, set_id: u64) -> Option<&CollectionSet> {
        self.sets_by_id
            .get(&set_id)
            .and_then(|&idx| self.sets.get(idx))
            .or_else(|| self.sets.iter().find(|s| s.mtx_id as u64 == set_id))
    }

    /// Localized display name for a [`CollectionSet`] from `str.gui.collection`,
    /// falling back to the set's display/associated item name from `str.itm`.
    pub fn collection_set_name<'a>(&'a self, set: &'a CollectionSet) -> Option<&'a str> {
        self.strings
            .collection
            .get(&set.string_id)
            .or_else(|| self.strings.collection.get(&(set.string_id << 32)))
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                set.display_item_ids
                    .iter()
                    .chain(&set.associated_item_ids)
                    .filter_map(|id| self.items.get(id))
                    .map(|item| item.name.as_str())
                    .find(|n| !n.is_empty())
            })
            .or_else(|| (!set.image.is_empty()).then_some(set.image.as_str()))
    }

    /// Look up an item descriptor by ID.
    pub fn item(&self, item_id: u64) -> Option<&CatalogItem> {
        self.items.get(&item_id)
    }

    /// Look up a dye descriptor by `itm.*` item ID. Use [`Self::color_def_for_item_or_id`]
    /// to resolve by `AppColorDef::color_id` or `itmAppColorBitIndex` directly.
    pub fn dye(&self, id: u64) -> Option<&CatalogDye> {
        self.dyes.get(&id)
    }

    /// Resolve a `color_bit_index` or `AppColorDef` directly when given an `AppColorDef` ID.
    pub fn color_def_for_item_or_id(&self, id: u64) -> Option<&AppColorDef> {
        if let Some(item) = self.items.get(&id)
            && let Some(bit) = item.color_bit_index
        {
            return self.app_colors.by_bit(bit as i64);
        }
        self.app_colors
            .by_id(id as i64)
            .or_else(|| self.app_colors.by_bit(id as i64))
    }

    /// Look up an `ipp.*` appearance descriptor for an item and optional player class.
    pub fn item_appearance(
        &self,
        item_id: u64,
        class_id: Option<u64>,
    ) -> Option<&CatalogAppearance> {
        let item = self.items.get(&item_id)?;
        let ipp_id = item.appearance_for_class(class_id)?;
        self.appearances.get(&ipp_id)
    }

    /// Return other item IDs sharing the same appearance model (or `ipp.*`) as `item_id`.
    pub fn similar_items(&self, item_id: u64, class_id: Option<u64>) -> Vec<u64> {
        let Some(item) = self.items.get(&item_id) else {
            return Vec::new();
        };
        let Some(ipp_id) = item.appearance_for_class(class_id) else {
            return Vec::new();
        };
        let mut out: BTreeMap<u64, ()> = BTreeMap::new();
        if let Some(app) = self.appearances.get(&ipp_id)
            && let Some(slot) = &app.slot
            && let Some(ids) = self.variants_by_model.get(&(slot.slot.clone(), slot.model))
        {
            for &id in ids {
                if id != item_id {
                    out.insert(id, ());
                }
            }
        }
        if let Some(ids) = self.variants_by_appearance.get(&ipp_id) {
            for &id in ids {
                if id != item_id {
                    out.insert(id, ());
                }
            }
        }
        out.into_keys().collect()
    }

    /// Look up an NPC or NPP appearance + weapons by NPC/NPP ID.
    pub fn npc(&self, id: u64) -> Option<&CatalogNpc> {
        self.npcs.get(&id)
    }

    /// Resolve an NPC or NPP ID to its [`Appearance`] and equipment rows.
    pub fn npc_appearance(&self, id: u64) -> Option<(&Appearance, &[NpcEquipmentEntry])> {
        let entry = self.npcs.get(&id)?;
        if let Some(app) = &entry.appearance {
            return Some((app.as_ref(), &entry.equipment));
        }
        for cand in &entry.npp_candidates {
            let target = match cand {
                NppCandidate::Id(nid) => self.npcs.get(nid),
                NppCandidate::Name(name) => self
                    .npc_by_name
                    .get(name)
                    .and_then(|nid| self.npcs.get(nid)),
            };
            if let Some(npp) = target
                && npp.is_npp
                && let Some(app) = &npp.appearance
            {
                return Some((app.as_ref(), entry.equipment.as_slice()));
            }
        }
        None
    }

    /// Look up the GOM ID for `class.pc.<origin>`, mapping background origin
    /// keys (`sith_inquisitor` -> `sith_sorcerer`, `agent` -> `spy`,
    /// `jedi_consular` -> `jedi_wizard`).
    pub fn class_id(&self, origin: &str) -> Option<u64> {
        let norm = origin.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        let mapped = match norm.as_str() {
            "sith_inquisitor" => "sith_sorcerer",
            "agent" | "imperial_agent" => "spy",
            "jedi_consular" => "jedi_wizard",
            other => other,
        };
        self.class_ids
            .get(&format!("class.pc.{mapped}"))
            .or_else(|| self.class_ids.get(&format!("class.pc.{norm}")))
            .copied()
    }

    /// Resolve a `dynamic.garmenthue.*` prototype palette by hue ID using
    /// `garment_colours` (`resources/art/dynamic/garmenthue/index.xml`) or disk XML fallback.
    pub fn garment_hue_palette(&self, install: &Install, hue_id: u32) -> Option<SurfacePalette> {
        let colours = self.garment_colours.as_ref()?;
        if let Some((_, file)) = colours.files.iter().find(|(id, _)| *id == hue_id)
            && let Some(Ok(bytes)) = install.read(&format!("/{file}"))
            && let Ok(text) = fmt_swtor::mat::decode_text(&bytes)
            && let Some(pal) = fmt_swtor::appearance::read_dye_palette(&text)
        {
            return Some(pal);
        }
        if let Some((_, stem)) = colours.names.iter().find(|(id, _)| *id == hue_id) {
            let key = format!("dynamic.garmenthue.{stem}");
            if let Some(pal) = self.dynamic_palettes.get(&key) {
                return Some(*pal);
            }
        }
        None
    }
}

fn is_singleton_or_dynamic(name: &str) -> bool {
    matches!(
        name,
        "colCollectionItemsPrototype"
            | "colCollectionCategoriesPrototype"
            | "itmAppearanceColorsPrototype"
            | "itmAppearanceDatatable"
            | "chrBackgroundTablePrototype"
            | "appdefaultparts"
    ) || name.starts_with("dynamic.")
}

fn ingest_singleton_or_dynamic(
    catalog: &mut DesignerCatalog,
    temp_dynamic_protos: &mut HashMap<u64, (String, Vec<Field>)>,
    id: u64,
    name: &str,
    fields: Fields,
) {
    match name {
        "colCollectionItemsPrototype" => {
            catalog.sets = parse_collection_sets(&fields);
            catalog.sets_by_id.clear();
            for (idx, set) in catalog.sets.iter().enumerate() {
                catalog.sets_by_id.insert(set.set_id, idx);
            }
        }
        "colCollectionCategoriesPrototype" => {
            catalog.categories = parse_collection_categories(&fields);
            catalog.set_categories.clear();
            for cat in &catalog.categories {
                for &set_id in &cat.set_ids {
                    catalog
                        .set_categories
                        .entry(set_id)
                        .or_default()
                        .push(cat.category_id);
                }
            }
        }
        "itmAppearanceColorsPrototype" => {
            catalog.app_colors = AppColorsTable::from_fields(&fields);
        }
        "itmAppearanceDatatable" => {
            catalog.weapon_datatable = parse_weapon_datatable(&fields);
        }
        "chrBackgroundTablePrototype" => {
            catalog.backgrounds = parse_background_table(&fields);
        }
        "appdefaultparts" => {
            catalog.undersuit = read_undersuit(&fields);
        }
        dynamic_name if dynamic_name.starts_with("dynamic.") => {
            if let Some(pal) = surface_palette_from_fields(&fields) {
                catalog
                    .dynamic_palettes
                    .insert(dynamic_name.to_string(), pal);
            }
            temp_dynamic_protos.insert(id, (dynamic_name.to_string(), fields.fields));
        }
        _ => {}
    }
}

fn extract_catalog_item(
    node: &Node,
    fields: &Fields,
    item_strings: &HashMap<u64, (String, String)>,
) -> CatalogItem {
    let rec = ItemRecord::from_fields(fields);
    let color_bit_index = item_color_bit_index(fields).map(|v| v as i32);
    let enhancement_type = item_enhancement_type(fields);
    let tuning_spec = item_tuning_spec(fields);
    let legacy_color = fields
        .fields
        .iter()
        .find(|f| f.id == ITEM_COLOUR)
        .and_then(|f| match f.value {
            Value::Int(v) | Value::Enum(v) => Some(v as i32),
            _ => None,
        });
    let weapon_type = fields
        .fields
        .iter()
        .find(|f| f.id == fmt_swtor::gom::outfits::ITM_WEAPON_TYPE)
        .and_then(|f| match f.value {
            Value::Int(v) | Value::Enum(v) => Some(v as i32),
            _ => None,
        });

    let name = rec
        .name_encoded
        .as_deref()
        .and_then(|enc| fmt_swtor::gom::outfits::resolve_item_text(item_strings, enc))
        .map(|(n, _)| n.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| node.name.to_string());

    let slot = CatalogSlot::from_con_slots(&rec.slot_types);

    CatalogItem {
        id: node.id,
        fqn: node.name.to_string(),
        name,
        icon: rec.icon.unwrap_or_default(),
        slot,
        con_slots: rec.slot_types,
        weapon_type,
        quality: rec.base_quality.unwrap_or(1).clamp(-128, 127) as i8,
        appearance_spec: rec.appearance_spec,
        appearance_by_class: rec.appearance_by_class,
        weapon_appearance_spec: rec.weapon_appearance_spec,
        fx_spec: rec.fx_spec,
        bone_name: rec.bone_name,
        color_bit_index,
        enhancement_type,
        tuning_spec,
        legacy_color,
    }
}

pub fn extract_npc_npp_candidates(fields: &Fields) -> Vec<NppCandidate> {
    const MIN_GOM_OBJECT_ID: u64 = 0xe000_0000_0000_0000;
    let mut out = Vec::new();
    for f in &fields.fields {
        match &f.value {
            Value::Str(s) if s.starts_with("npp.") => {
                out.push(NppCandidate::Name(s.clone()));
            }
            Value::Ref(id) | Value::Ref2(id) if *id >= MIN_GOM_OBJECT_ID => {
                out.push(NppCandidate::Id(*id));
            }
            _ => {}
        }
    }
    for f in &fields.fields {
        collect_nested_npp_candidates(&f.value, 0, &mut out);
    }
    out
}

fn collect_nested_npp_candidates(value: &Value, depth: usize, out: &mut Vec<NppCandidate>) {
    const MIN_GOM_OBJECT_ID: u64 = 0xe000_0000_0000_0000;
    if depth > 4 {
        return;
    }
    let mut visit = |inner: &Value| {
        match inner {
            Value::Str(name) if name.starts_with("npp.") => {
                out.push(NppCandidate::Name(name.clone()));
            }
            Value::Ref(id) | Value::Ref2(id) if *id >= MIN_GOM_OBJECT_ID => {
                out.push(NppCandidate::Id(*id));
            }
            _ => {}
        }
        collect_nested_npp_candidates(inner, depth + 1, out);
    };
    match value {
        Value::List(items) => items.iter().for_each(&mut visit),
        Value::Object(fields) => fields.iter().for_each(|f| visit(&f.value)),
        Value::Map(entries) => entries.iter().for_each(|(_, v)| visit(v)),
        _ => {}
    }
}

fn extract_npc_equipment(fields: &Fields) -> Vec<NpcEquipmentEntry> {
    let mut out = Vec::new();
    let Some(list) = fields
        .fields
        .iter()
        .find(|f| f.id == NPC_EQUIPMENT)
        .and_then(|f| match &f.value {
            Value::List(items) => Some(items),
            _ => None,
        })
    else {
        return out;
    };
    for item in list {
        let Value::Object(obj) = item else {
            continue;
        };
        let mut entry = NpcEquipmentEntry::default();
        for f in obj {
            match (f.id, &f.value) {
                (EQUIP_BODY, Value::Str(s)) => entry.body_type = Some(s.clone()),
                (EQUIP_MELEE, Value::Ref(id) | Value::Ref2(id)) if *id != 0 => {
                    entry.melee = Some(*id);
                }
                (EQUIP_MELEE_OFFHAND, Value::Ref(id) | Value::Ref2(id)) if *id != 0 => {
                    entry.melee_offhand = Some(*id);
                }
                (EQUIP_RANGED, Value::Ref(id) | Value::Ref2(id)) if *id != 0 => {
                    entry.ranged = Some(*id);
                }
                (EQUIP_RANGED_OFFHAND, Value::Ref(id) | Value::Ref2(id)) if *id != 0 => {
                    entry.ranged_offhand = Some(*id);
                }
                _ => {}
            }
        }
        out.push(entry);
    }
    out
}

pub(crate) fn discover_sources(install: &Install) -> (Vec<u64>, Vec<u64>) {
    let mut pinf = None;
    let mut pbck = None;
    for path in [
        "/resources/systemgenerated/prototypes.info",
        "/resources/systemgenerated/client.gom.pinf",
    ] {
        let h = tor_vfs::hash::game_path_hash(path);
        if let Some(Ok(p)) = install.read_prefix(path, 4)
            && p.starts_with(pack::PINF_MAGIC)
        {
            pinf = Some(h);
            break;
        }
    }
    for path in [
        "/resources/systemgenerated/buckets.info",
        "/resources/systemgenerated/client.gom.pbck",
    ] {
        let h = tor_vfs::hash::game_path_hash(path);
        if let Some(Ok(p)) = install.read_prefix(path, 4)
            && p.starts_with(pack::PBCK_MAGIC)
        {
            pbck = Some(h);
            break;
        }
    }
    if pinf.is_none() || pbck.is_none() {
        for (h, l) in install.iter() {
            let name = install
                .archive_path(l.archive)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if !name.starts_with("swtor_main_global") {
                continue;
            }
            match install.read_hash_prefix(*h, 4) {
                Some(Ok(p)) if p.starts_with(pack::PINF_MAGIC) => pinf = Some(*h),
                Some(Ok(p)) if p.starts_with(pack::PBCK_MAGIC) => pbck = Some(*h),
                _ => {}
            }
            if pinf.is_some() && pbck.is_some() {
                break;
            }
        }
    }
    if let (Some(p), Some(b)) = (pinf, pbck)
        && let Some(Ok(objects_bytes)) = install.read_hash(p)
        && let Some(Ok(buckets_bytes)) = install.read_hash(b)
        && let Ok(objects) = pack::objects(&objects_bytes)
        && let Ok(buckets) = pack::buckets(&buckets_bytes)
    {
        let bucket_hashes: Vec<u64> = buckets
            .iter()
            .map(|name| tor_vfs::hash::game_path_hash(&pack::bucket_path(name)))
            .collect();
        let proto_hashes: Vec<u64> = objects
            .iter()
            .filter(|o| o.is_prototype())
            .map(|o| tor_vfs::hash::game_path_hash(&pack::prototype_path(o.id)))
            .collect();
        return (proto_hashes, bucket_hashes);
    }

    let mut proto_hashes = Vec::new();
    let mut bucket_hashes = Vec::new();
    for hash in install.sweep_order() {
        let Some(Ok(head)) = install.read_hash_prefix(hash, 4) else {
            continue;
        };
        if &head[..] == prototype::MAGIC {
            proto_hashes.push(hash);
        } else if &head[..] == bucket::MAGIC {
            bucket_hashes.push(hash);
        }
    }
    (proto_hashes, bucket_hashes)
}
