//! Pure offline outfit assembly on top of [`crate::designer_catalog::DesignerCatalog`].
//! Resolves origin/species/gender `pcs.*` sliders, armor and undersuit slots,
//! color schemes, unify-to-chest rules, single- and dual-channel dyes,
//! `testrules.rul` slot/attachment exclusions, weapons, crystals, tunings,
//! `.dyc` skeletons, and idle `.jba` clip paths without `bevy` or `looktool`.

use std::collections::{BTreeMap, HashMap, HashSet};

use fmt_swtor::appearance::{Appearance, Outfit, Slot, outfit_from, slot_name};
use fmt_swtor::gom::outfits::{AppColorDef, find_background};
use fmt_swtor::mat::SurfacePalette;
use tor_vfs::Install;

use crate::appearance::{saber_colour_from_name, weapon_color_bucket};
use crate::designer_catalog::{CatalogItem, CatalogSlot, DesignerCatalog};
use crate::pcs::{Draft, SLIDER_ORDER};

/// Outfit equipment slot keys supported by [`OutfitAssemblyRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OutfitSlot {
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

impl OutfitSlot {
    /// Appearance slot name (`appSlot` without prefix) for armor slots.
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

    pub fn from_catalog_slot(slot: CatalogSlot) -> Self {
        match slot {
            CatalogSlot::Head => Self::Head,
            CatalogSlot::Chest => Self::Chest,
            CatalogSlot::Hands => Self::Hands,
            CatalogSlot::Waist => Self::Waist,
            CatalogSlot::Legs => Self::Legs,
            CatalogSlot::Feet => Self::Feet,
            CatalogSlot::Wrists => Self::Wrists,
            CatalogSlot::MainHand => Self::MainHand,
            CatalogSlot::OffHand => Self::OffHand,
        }
    }

    pub fn is_armor(self) -> bool {
        !matches!(self, Self::MainHand | Self::OffHand)
    }

    /// All seven armor slots in canonical assembly order (chest first so unify
    /// colors resolve cleanly).
    pub const ARMOR_SLOTS: [OutfitSlot; 7] = [
        Self::Chest,
        Self::Head,
        Self::Hands,
        Self::Waist,
        Self::Legs,
        Self::Feet,
        Self::Wrists,
    ];
}

/// Character biological gender selecting `BG_MALE_PCS` or `BG_FEMALE_PCS`
/// and undersuit model polarity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Gender {
    Male,
    Female,
}

impl Gender {
    pub fn is_female(self) -> bool {
        matches!(self, Self::Female)
    }
}

/// Pure offline assembly request describing a character look, gear set or NPC
/// base, slot overrides, dyes, crystals, tunings, and display toggles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutfitAssemblyRequest {
    pub origin: String,
    pub species: String,
    pub gender: Gender,
    /// 1-based look indices: `[body, head, ...variable_sliders]`.
    pub look: Vec<u16>,
    /// Optional collection set ID (`colCollectionItemsPrototype`).
    pub set_id: Option<u64>,
    /// Optional NPC or NPP record ID.
    pub npc_id: Option<u64>,
    /// Optional wearer NPC/NPP override ID (takes precedence over `npc_id` for base body/look).
    pub wearer_npc: Option<u64>,
    /// Per-slot item overrides (`Some(0)` clears the slot; `Some(id)` equips item `id`).
    pub slots: BTreeMap<OutfitSlot, Option<u64>>,
    /// Per-slot dye overrides (`0` or absent leaves slot un-dyed).
    pub dyes: BTreeMap<OutfitSlot, u64>,
    pub mainhand_crystal: Option<u64>,
    pub offhand_crystal: Option<u64>,
    pub mainhand_tuning: Option<u64>,
    pub offhand_tuning: Option<u64>,
    pub hide_head: bool,
    pub unify_colors: bool,
    pub drawn: bool,
}

impl Default for OutfitAssemblyRequest {
    fn default() -> Self {
        Self {
            origin: "jedi_knight".to_string(),
            species: "human".to_string(),
            gender: Gender::Female,
            look: vec![2, 1],
            set_id: None,
            npc_id: None,
            wearer_npc: None,
            slots: BTreeMap::new(),
            dyes: BTreeMap::new(),
            mainhand_crystal: None,
            offhand_crystal: None,
            mainhand_tuning: None,
            offhand_tuning: None,
            hide_head: false,
            unify_colors: false,
            drawn: true,
        }
    }
}

/// Resolved primary/secondary dye & color-scheme state for one appearance slot.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResolvedSlotColor {
    pub color_scheme_id: Option<u32>,
    pub dye_item_id: Option<u64>,
    pub unified_from_chest: bool,
    pub primary_hue: Option<u32>,
    pub secondary_hue: Option<u32>,
    pub primary_palette: Option<SurfacePalette>,
    pub secondary_palette: Option<SurfacePalette>,
    pub primary_rep: Option<[f32; 3]>,
    pub secondary_rep: Option<[f32; 3]>,
}

/// Resolved appearance slot after item/undersuit/NPC/dye/`testrules.rul` evaluation.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSlotPart {
    pub app_slot: String,
    pub outfit_slot: Option<OutfitSlot>,
    pub source_item_id: Option<u64>,
    pub model: u32,
    pub material: Option<u32>,
    pub attachments: Vec<u32>,
    pub mesh_path: Option<String>,
    pub material_path: Option<String>,
    pub overrides: Vec<(i32, String)>,
    pub attachment_paths: Vec<String>,
    pub color: ResolvedSlotColor,
}

/// Resolved weapon mesh, FX, stance, crystal color, and tuning FX spec.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResolvedWeapon {
    pub slot: OutfitSlot,
    pub item_id: u64,
    pub name: String,
    pub mesh_path: Option<String>,
    pub fx_spec: Option<String>,
    pub bone_name: Option<String>,
    pub combat_stance: Option<String>,
    pub default_color: Option<String>,
    pub crystal_item_id: Option<u64>,
    pub crystal_color_name: Option<String>,
    pub crystal_rgb: Option<[f32; 3]>,
    pub crystal_bucket: Option<String>,
    pub tuning_item_id: Option<u64>,
    pub tuning_epp_id: Option<u64>,
    pub tuning_fx_spec: Option<String>,
}

impl Default for OutfitSlot {
    fn default() -> Self {
        Self::MainHand
    }
}

/// Slider pick metadata after clamping `look` against `pcs::Draft::sliders()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSliderPick {
    pub slot: String,
    pub requested_one_based: Option<u16>,
    pub applied_zero_based: usize,
    pub count: usize,
}

/// Complete offline resolved outfit produced by [`assemble_outfit`].
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedOutfit {
    pub origin: String,
    pub species: String,
    pub gender: Gender,
    pub body_type: String,
    pub head_model_id: Option<u32>,
    pub pcs_id: Option<u64>,
    pub skeleton: Option<String>,
    pub skeleton_path: Option<String>,
    pub idle_clip_path: Option<String>,
    pub slider_picks: Vec<ResolvedSliderPick>,
    pub appearance: Appearance,
    pub outfit: Outfit,
    pub slots: Vec<ResolvedSlotPart>,
    pub mainhand: Option<ResolvedWeapon>,
    pub offhand: Option<ResolvedWeapon>,
    pub hidden_slots: HashSet<String>,
    pub hidden_attachments: HashSet<(String, String)>,
    pub active_tags: HashSet<String>,
    pub excluded_tags: HashSet<String>,
}

/// Normalize user/URL origin aliases into canonical `chrBackgroundTablePrototype` origin keys.
pub fn normalize_origin(raw: &str) -> String {
    match raw
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_")
        .as_str()
    {
        "jedi_consular" | "consular" | "jedi_wizard" | "sage" | "shadow" => "jedi_wizard",
        "jedi_knight" | "knight" | "guardian" | "sentinel" => "jedi_knight",
        "smuggler" | "scoundrel" | "gunslinger" => "smuggler",
        "trooper" | "commando" | "vanguard" => "trooper",
        "sith_warrior" | "warrior" | "juggernaut" | "marauder" => "sith_warrior",
        "sith_inquisitor" | "sith_sorcerer" | "inquisitor" | "sorcerer" | "assassin" => {
            "sith_inquisitor"
        }
        "bounty_hunter" | "hunter" | "mercenary" | "powertech" => "bounty_hunter",
        "agent" | "imperial_agent" | "spy" | "operative" | "sniper" => "agent",
        other => return other.to_string(),
    }
    .to_string()
}

/// Normalize user/URL species aliases.
pub fn normalize_species(raw: &str) -> String {
    match raw
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' ', '\''], "_")
        .as_str()
    {
        "twilek" | "twi_lek" => "twilek".to_string(),
        "sith" | "sith_pureblood" | "pureblood" => "sith".to_string(),
        other => other.to_string(),
    }
}

/// Assemble an outfit completely offline using `catalog` and `install`.
pub fn assemble_outfit(
    install: &Install,
    catalog: &DesignerCatalog,
    req: &OutfitAssemblyRequest,
) -> Result<ResolvedOutfit, String> {
    let origin = normalize_origin(&req.origin);
    let species = normalize_species(&req.species);
    let class_id = catalog.class_id(&origin);

    // 1. Resolve character body/head/sliders via `chrBackgroundTablePrototype` + `pcs.*`,
    //    or replace the wearer's entire base look when `req.wearer_npc` is set.
    let bg_row = find_background(&catalog.backgrounds, &origin, &species);
    let pcs_id = bg_row.and_then(|r| match req.gender {
        Gender::Male => r.male_pcs,
        Gender::Female => r.female_pcs,
    });

    let mut base_slots: Vec<Slot> = Vec::new();
    let mut slider_picks: Vec<ResolvedSliderPick> = Vec::new();
    let mut body_type = default_body_code(req.gender, req.look.first().copied()).to_string();
    let mut head_model_id = None;

    if let Some(wearer_id) = req.wearer_npc
        && let Some((npc_app, _)) = catalog.npc_appearance(wearer_id)
    {
        body_type = npc_app.body_type.clone();
        base_slots = npc_app.slots.clone();
        head_model_id = base_slots
            .iter()
            .find(|s| s.slot == "head")
            .map(|s| s.model);
    } else if let Some(pid) = pcs_id
        && let Some(sliders) = catalog.pcs_sliders.get(&pid)
    {
        let mut draft = Draft::new(sliders.clone());
        let body_req = req.look.first().copied();
        let body_pick = body_req.unwrap_or(2).saturating_sub(1) as usize;
        draft.set("body", body_pick);
        if let Some(b) = draft.body() {
            body_type = b.code.to_ascii_lowercase();
        }
        let body_count = sliders.bodies.len();
        slider_picks.push(ResolvedSliderPick {
            slot: "body".to_string(),
            requested_one_based: body_req,
            applied_zero_based: body_pick.min(body_count.saturating_sub(1)),
            count: body_count,
        });

        let head_req = req.look.get(1).copied();
        let head_pick = head_req.unwrap_or(1).saturating_sub(1) as usize;
        draft.set("head", head_pick);
        let head_count = draft.body().map_or(0, |b| b.heads.len());
        slider_picks.push(ResolvedSliderPick {
            slot: "head".to_string(),
            requested_one_based: head_req,
            applied_zero_based: head_pick.min(head_count.saturating_sub(1)),
            count: head_count,
        });

        // Resolve variable `count > 1` sliders in `Draft::sliders()` order.
        let variable_sliders: Vec<_> = draft
            .sliders()
            .into_iter()
            .filter(|s| s.slot != "body" && s.slot != "head")
            .collect();
        for (idx, slider) in variable_sliders.iter().enumerate() {
            let val_req = req.look.get(2 + idx).copied();
            let pick = val_req.unwrap_or(1).saturating_sub(1) as usize;
            let clamped = pick.min(slider.count.saturating_sub(1));
            draft.set(&slider.slot, clamped);
            slider_picks.push(ResolvedSliderPick {
                slot: slider.slot.clone(),
                requested_one_based: val_req,
                applied_zero_based: clamped,
                count: slider.count,
            });
        }
        let _ = SLIDER_ORDER; // reference order matches `pcs::Draft::sliders()`
        let rec = draft.record(&[]);
        base_slots = rec.slots;
        head_model_id = base_slots
            .iter()
            .find(|s| s.slot == "head")
            .map(|s| s.model);
    }

    // 2. Collect set / NPC / explicit slot item IDs.
    let mut equipped_items: BTreeMap<OutfitSlot, u64> = BTreeMap::new();
    if let Some(set_id) = req.set_id
        && let Some(set) = catalog.collection_set(set_id)
    {
        let piece_ids = if !set.associated_item_ids.is_empty() {
            &set.associated_item_ids
        } else {
            &set.display_item_ids
        };
        for &item_id in piece_ids {
            if let Some(item) = catalog.item(item_id)
                && let Some(cslot) = item.slot
            {
                equipped_items
                    .entry(OutfitSlot::from_catalog_slot(cslot))
                    .or_insert(item_id);
            }
        }
    }

    for (&slot, &override_id) in &req.slots {
        match override_id {
            Some(0) => {
                equipped_items.remove(&slot);
            }
            Some(item_id) => {
                equipped_items.insert(slot, item_id);
            }
            None => {}
        }
    }

    // 3. Build appearance slot map (`slot_name -> (Slot, Option<OutfitSlot>, Option<u64>, Option<u32>)`).
    #[derive(Clone)]
    struct WorkingSlot {
        slot: Slot,
        outfit_slot: Option<OutfitSlot>,
        item_id: Option<u64>,
        color_scheme: Option<u32>,
        has_equipped_gear: bool,
    }

    let mut working: HashMap<String, WorkingSlot> = HashMap::new();
    for s in base_slots {
        let name = slot_name(&s.slot);
        working.insert(
            name.clone(),
            WorkingSlot {
                slot: Slot { slot: name, ..s },
                outfit_slot: None,
                item_id: None,
                color_scheme: None,
                has_equipped_gear: false,
            },
        );
    }

    // Extract NPC gear-slot overlays when `req.npc_id` is set without `wearer_npc`
    // (or when both are set, allow `npc_id` gear to overlay the wearer).
    let mut npc_gear_slots: HashMap<String, Slot> = HashMap::new();
    if let Some(npc_id) = req.npc_id
        && let Some((npc_app, _)) = catalog.npc_appearance(npc_id)
    {
        for s in &npc_app.slots {
            let name = slot_name(&s.slot);
            if matches!(
                name.as_str(),
                "face" | "chest" | "hand" | "bracer" | "waist" | "leg" | "boot"
            ) {
                npc_gear_slots.insert(
                    name.clone(),
                    Slot {
                        slot: name,
                        ..s.clone()
                    },
                );
            }
        }
    }

    // Apply armor items, NPC gear overlays, and undersuit fallbacks.
    for outfit_slot in OutfitSlot::ARMOR_SLOTS {
        let Some(app_name) = outfit_slot.app_slot_name() else {
            continue;
        };
        let explicit_cleared = matches!(req.slots.get(&outfit_slot), Some(Some(0)));
        if let Some(&item_id) = equipped_items.get(&outfit_slot) {
            if let Some(app) = catalog.item_appearance(item_id, class_id)
                && let Some(mut slot_rec) = app.slot.clone()
            {
                // Headgear (`Head` / `conSlot 9`) maps to `"face"` (`appSlot 8`),
                // leaving biological `"head"` (`appSlot 14`) intact.
                slot_rec.slot = app_name.to_string();
                working.insert(
                    app_name.to_string(),
                    WorkingSlot {
                        slot: slot_rec,
                        outfit_slot: Some(outfit_slot),
                        item_id: Some(item_id),
                        color_scheme: app.color_scheme,
                        has_equipped_gear: true,
                    },
                );
            }
        } else if !explicit_cleared && let Some(npc_slot) = npc_gear_slots.get(app_name) {
            working.insert(
                app_name.to_string(),
                WorkingSlot {
                    slot: npc_slot.clone(),
                    outfit_slot: Some(outfit_slot),
                    item_id: None,
                    color_scheme: None,
                    has_equipped_gear: true,
                },
            );
        } else if explicit_cleared || !working.contains_key(app_name) {
            // Fill empty bare body armor slots (`chest`, `hand`, `leg`, `boot`)
            // from `appdefaultparts`, and remove cleared slots with no undersuit.
            working.remove(app_name);
            if matches!(app_name, "chest" | "hand" | "leg" | "boot")
                && let Some(under) = catalog
                    .undersuit
                    .iter()
                    .find(|u| u.slot.eq_ignore_ascii_case(app_name))
            {
                let (model, material) = if req.gender.is_female() {
                    under.female
                } else {
                    under.male
                };
                working.insert(
                    app_name.to_string(),
                    WorkingSlot {
                        slot: Slot {
                            slot: app_name.to_string(),
                            model,
                            material,
                            attachments: Vec::new(),
                            hues: Vec::new(),
                        },
                        outfit_slot: Some(outfit_slot),
                        item_id: None,
                        color_scheme: None,
                        has_equipped_gear: false,
                    },
                );
            }
        } else if let Some(existing) = working.get_mut(app_name) {
            existing.outfit_slot = Some(outfit_slot);
        }
    }

    if req.hide_head {
        working.remove("face");
    }

    // 4. Resolve colors: base `colorScheme` -> chest dye -> `unify_colors` -> per-slot dyes
    //    (explicitly preserving natural/colorScheme/unified half on single-channel dyes).
    let mut slot_colors: HashMap<String, ResolvedSlotColor> = HashMap::new();
    let mut chest_final = ResolvedSlotColor::default();
    let has_chest = working.get("chest").is_some_and(|w| w.has_equipped_gear);

    for outfit_slot in OutfitSlot::ARMOR_SLOTS {
        let Some(app_name) = outfit_slot.app_slot_name() else {
            continue;
        };
        let Some(ws) = working.get_mut(app_name) else {
            continue;
        };

        let mut col = initial_slot_color(catalog, app_name, ws.color_scheme, &ws.slot.hues);
        let slot_dye = req.dyes.get(&outfit_slot).copied().filter(|&id| id != 0);

        if outfit_slot == OutfitSlot::Chest {
            if let Some(dye_id) = slot_dye {
                apply_dye_to_color(catalog, app_name, dye_id, &mut col);
            }
            chest_final = col.clone();
        } else {
            if req.unify_colors && has_chest {
                col.primary_hue = chest_final.primary_hue;
                col.secondary_hue = chest_final.secondary_hue;
                col.primary_rep = chest_final.primary_rep;
                col.secondary_rep = chest_final.secondary_rep;
                col.unified_from_chest = true;
            }
            if let Some(dye_id) = slot_dye {
                apply_dye_to_color(catalog, app_name, dye_id, &mut col);
            }
        }

        // Write resolved hues back into `Slot.hues` and resolve `SurfacePalette`.
        ws.slot.hues.clear();
        if let Some(p) = col.primary_hue {
            ws.slot.hues.push(p);
            col.primary_palette = catalog.garment_hue_palette(install, p);
        }
        if let Some(s) = col.secondary_hue {
            if ws.slot.hues.is_empty() {
                ws.slot.hues.push(0);
            }
            ws.slot.hues.push(s);
            col.secondary_palette = catalog.garment_hue_palette(install, s);
        }

        slot_colors.insert(app_name.to_string(), col);
    }

    // 5. Evaluate `testrules.rul` exclusions against equipped slot art names, tags,
    //    attachment names, and character species.
    let mut initial_tags = HashSet::new();
    // The bare names are the rubber NPC heads', which hide hands and helmets.
    if !matches!(species.as_str(), "togruta" | "nautolan") {
        initial_tags.insert(species.clone());
    }
    match species.as_str() {
        "togruta" => {
            initial_tags.insert("pctogruta".to_string());
        }
        "nautolan" => {
            initial_tags.insert("pcnautolan".to_string());
        }
        "zabrak_rep" | "zabrak_imp" => {
            initial_tags.insert("zabrak".to_string());
        }
        _ => {}
    }

    for (app_name, ws) in &working {
        if let Some(tag_idx) = catalog.slot_tags.get(app_name) {
            if let Some(info) = tag_idx.by_model.get(&ws.slot.model) {
                if !info.art_name.is_empty() {
                    initial_tags.extend(fmt_swtor::rules::file_words(&info.art_name));
                }
                for t in &info.tags {
                    initial_tags.insert(t.clone());
                }
            }
            for att_id in &ws.slot.attachments {
                if let Some(att_name) = tag_idx.attachment_names.get(att_id) {
                    initial_tags.extend(fmt_swtor::rules::file_words(att_name));
                }
            }
        }
    }

    let rules_eval = catalog.testrules.evaluate(&initial_tags, Some(&species));
    for hidden_slot in &rules_eval.hidden_slots {
        working.remove(hidden_slot);
    }
    for (app_name, ws) in working.iter_mut() {
        if let Some(tag_idx) = catalog.slot_tags.get(app_name) {
            ws.slot.attachments.retain(|att_id| {
                tag_idx
                    .attachment_names
                    .get(att_id)
                    .and_then(|name| fmt_swtor::rules::file_words(name).pop())
                    .is_none_or(|last| !rules_eval.is_attachment_hidden(app_name, &last))
            });
        }
    }

    // 6. Build final `Appearance` + `Outfit` (meshes & materials via `slot_indexes`).
    let mut final_slots: Vec<Slot> = working.values().map(|ws| ws.slot.clone()).collect();
    final_slots.sort_by(|a, b| a.slot.cmp(&b.slot));

    let appearance = Appearance {
        body_type: body_type.clone(),
        slots: final_slots,
    };

    let mut indexes: Vec<fmt_swtor::appearance::Index> = Vec::new();
    for s in &appearance.slots {
        if let Some(idx) = catalog.slot_indexes.get(&s.slot)
            && !indexes.iter().any(|existing| existing.folder == idx.folder)
        {
            indexes.push(idx.clone());
        }
    }
    let outfit = outfit_from(&appearance, &indexes);

    let mut resolved_parts = Vec::with_capacity(appearance.slots.len());
    for s in &appearance.slots {
        let ws = working.get(&s.slot);
        let part_match = outfit.parts.iter().find(|p| p.slot == s.slot);
        resolved_parts.push(ResolvedSlotPart {
            app_slot: s.slot.clone(),
            outfit_slot: ws.and_then(|w| w.outfit_slot),
            source_item_id: ws.and_then(|w| w.item_id),
            model: s.model,
            material: s.material,
            attachments: s.attachments.clone(),
            mesh_path: part_match.map(|p| p.mesh.clone()),
            material_path: part_match.and_then(|p| p.material.clone()),
            overrides: part_match.map(|p| p.overrides.clone()).unwrap_or_default(),
            attachment_paths: part_match
                .map(|p| p.attachments.clone())
                .unwrap_or_default(),
            color: slot_colors.get(&s.slot).cloned().unwrap_or_default(),
        });
    }

    // 7. Resolve weapons, crystals, and tunings.
    let weapon_npc_id = req.npc_id.or(req.wearer_npc);
    let (npc_main, npc_off) = weapon_npc_id
        .and_then(|nid| catalog.npc_appearance(nid))
        .map(|(_, equip)| pick_npc_weapons(equip, &body_type))
        .unwrap_or((None, None));

    let mainhand_id = match req.slots.get(&OutfitSlot::MainHand) {
        Some(Some(0)) => None,
        Some(Some(id)) => Some(*id),
        _ => equipped_items
            .get(&OutfitSlot::MainHand)
            .copied()
            .or(npc_main),
    };
    let offhand_id = match req.slots.get(&OutfitSlot::OffHand) {
        Some(Some(0)) => None,
        Some(Some(id)) => Some(*id),
        _ => equipped_items
            .get(&OutfitSlot::OffHand)
            .copied()
            .or(npc_off),
    };

    let mainhand = mainhand_id.and_then(|id| {
        resolve_weapon(
            install,
            catalog,
            OutfitSlot::MainHand,
            id,
            req.mainhand_crystal,
            req.mainhand_tuning,
        )
    });
    let offhand = offhand_id.and_then(|id| {
        resolve_weapon(
            install,
            catalog,
            OutfitSlot::OffHand,
            id,
            req.offhand_crystal,
            req.offhand_tuning,
        )
    });

    // 8. Resolve `.dyc` skeleton and offline `.jba` idle clip path.
    let skeleton = catalog
        .dyc_specs
        .get(&body_type)
        .and_then(|dyc| dyc.skeleton.clone());
    let skeleton_path = skeleton.as_deref().and_then(|sk| {
        let candidates = [
            format!("/resources/art/dynamic/spec/{sk}"),
            format!("/resources/art/dynamic/character/humanoid/{body_type}new/{sk}"),
            format!("/resources/art/dynamic/character/humanoid/{body_type}/{sk}"),
        ];
        candidates
            .iter()
            .find(|p| install.locate(p).is_some())
            .cloned()
            .or_else(|| Some(candidates[0].clone()))
    });

    let idle_clip_path = resolve_idle_clip(
        install,
        catalog,
        &body_type,
        mainhand.as_ref(),
        offhand.as_ref(),
        req.drawn,
    );

    Ok(ResolvedOutfit {
        origin,
        species,
        gender: req.gender,
        body_type,
        head_model_id,
        pcs_id,
        skeleton,
        skeleton_path,
        idle_clip_path,
        slider_picks,
        appearance,
        outfit,
        slots: resolved_parts,
        mainhand,
        offhand,
        hidden_slots: rules_eval.hidden_slots,
        hidden_attachments: rules_eval.hidden_attachments,
        active_tags: rules_eval.effective_tags,
        excluded_tags: rules_eval.excluded_tags,
    })
}

fn default_body_code(gender: Gender, body_one_based: Option<u16>) -> &'static str {
    let idx = body_one_based.unwrap_or(2).saturating_sub(1).min(3) as usize;
    match gender {
        Gender::Male => ["bms", "bmn", "bma", "bmf"][idx],
        Gender::Female => ["bfs", "bfn", "bfa", "bfb"][idx],
    }
}

fn initial_slot_color(
    catalog: &DesignerCatalog,
    app_name: &str,
    color_scheme_id: Option<u32>,
    fallback_hues: &[u32],
) -> ResolvedSlotColor {
    let mut out = ResolvedSlotColor {
        color_scheme_id,
        ..Default::default()
    };
    if let Some(cs_id) = color_scheme_id
        && let Some(scheme) = catalog.colorschemes.get(cs_id)
        && let Some(slot_cs) = scheme.slot(app_name)
    {
        out.primary_hue = slot_cs.primary;
        out.secondary_hue = slot_cs.secondary;
        return out;
    }
    if let Some(&p) = fallback_hues.first().filter(|&&h| h != 0) {
        out.primary_hue = Some(p);
    }
    if let Some(&s) = fallback_hues.get(1).filter(|&&h| h != 0) {
        out.secondary_hue = Some(s);
    }
    out
}

fn apply_dye_to_color(
    catalog: &DesignerCatalog,
    app_name: &str,
    dye_id: u64,
    target: &mut ResolvedSlotColor,
) {
    let def: Option<&AppColorDef> = catalog.color_def_for_item_or_id(dye_id);
    let Some(def) = def else {
        return;
    };
    target.dye_item_id = Some(dye_id);
    target.unified_from_chest = false;

    let (scheme_id, disable_primary, disable_secondary, pri_rep, sec_rep) = (
        def.armor_scheme,
        def.disable_primary,
        def.disable_secondary,
        def.primary_rep,
        def.secondary_rep,
    );

    let slot_cs = scheme_id
        .and_then(|id| catalog.colorschemes.get(id))
        .and_then(|cs| {
            cs.slot(app_name)
                .or_else(|| cs.slot("chest"))
                .or_else(|| cs.slots.first())
        });

    if !disable_primary {
        if let Some(p) = slot_cs.and_then(|s| s.primary) {
            target.primary_hue = Some(p);
        }
        if let Some(rep) = pri_rep {
            target.primary_rep = Some(rep.as_rgb());
        }
    }
    if !disable_secondary {
        if let Some(s) = slot_cs.and_then(|s| s.secondary) {
            target.secondary_hue = Some(s);
        }
        if let Some(rep) = sec_rep {
            target.secondary_rep = Some(rep.as_rgb());
        }
    }
}

fn pick_npc_weapons(
    equipment: &[crate::designer_catalog::NpcEquipmentEntry],
    body_type: &str,
) -> (Option<u64>, Option<u64>) {
    let entry = equipment
        .iter()
        .find(|e| {
            e.body_type
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case(body_type))
        })
        .or_else(|| equipment.first());
    let Some(e) = entry else {
        return (None, None);
    };
    let main = e.melee.or(e.ranged);
    let off = e.melee_offhand.or(e.ranged_offhand);
    (main, off)
}

fn resolve_weapon(
    install: &Install,
    catalog: &DesignerCatalog,
    slot: OutfitSlot,
    item_id: u64,
    crystal_override: Option<u64>,
    tuning_override: Option<u64>,
) -> Option<ResolvedWeapon> {
    let item = catalog.item(item_id)?;
    let dt_entry = item.weapon_appearance_spec.as_deref().and_then(|spec| {
        catalog.weapon_datatable.get(spec).or_else(|| {
            catalog
                .weapon_datatable
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(spec))
                .map(|(_, v)| v)
        })
    });

    let mesh_path =
        resolve_weapon_mesh_path(install, item, dt_entry.and_then(|e| e.model.as_deref()));
    let ipp = catalog.item_appearance(item_id, None);
    let fx_spec = item
        .fx_spec
        .clone()
        .or_else(|| dt_entry.and_then(|e| e.fx_spec.clone()))
        .or_else(|| ipp.and_then(|i| i.fx_spec.clone()));
    let bone_name = item
        .bone_name
        .clone()
        .or_else(|| dt_entry.and_then(|e| e.bone_name.clone()));
    let combat_stance = dt_entry.and_then(|e| e.combat_stance.clone());
    let default_color = dt_entry
        .and_then(|e| e.default_color.clone())
        .or_else(|| ipp.and_then(|i| i.fx_default_color.clone()));

    let mut crystal_item_id = None;
    let mut crystal_color_name = default_color.clone();
    let mut crystal_rgb = default_color.as_deref().and_then(saber_colour_from_name);

    if let Some(cid) = crystal_override.filter(|&id| id != 0) {
        crystal_item_id = Some(cid);
        if let Some(crystal) = catalog.crystals.get(&cid) {
            if let Some(name) = &crystal.weapon_color {
                crystal_color_name = Some(name.clone());
                crystal_rgb = saber_colour_from_name(name)
                    .or_else(|| crystal.primary_rep.map(|c| c.as_rgb()));
            } else if let Some(rep) = crystal.primary_rep {
                crystal_rgb = Some(rep.as_rgb());
            }
        } else if let Some(def) = catalog.color_def_for_item_or_id(cid) {
            if let Some(name) = &def.weapon_color {
                crystal_color_name = Some(name.clone());
                crystal_rgb =
                    saber_colour_from_name(name).or_else(|| def.primary_rep.map(|c| c.as_rgb()));
            }
        }
    }
    let crystal_bucket = crystal_color_name
        .as_deref()
        .map(|n| weapon_color_bucket(n).to_string());

    let mut tuning_item_id = None;
    let mut tuning_epp_id = None;
    let mut tuning_fx_spec = None;
    if let Some(tid) = tuning_override.filter(|&id| id != 0) {
        tuning_item_id = Some(tid);
        if let Some(tuning) = catalog.tunings.get(&tid) {
            tuning_epp_id = Some(tuning.epp_id);
            tuning_fx_spec = tuning.epp_name.clone();
        } else if let Some(t_item) = catalog.item(tid)
            && let Some(epp_id) = t_item.tuning_spec
        {
            tuning_epp_id = Some(epp_id);
            tuning_fx_spec = catalog.epp_names.get(&epp_id).cloned();
        }
    }

    Some(ResolvedWeapon {
        slot,
        item_id,
        name: item.name.clone(),
        mesh_path,
        fx_spec,
        bone_name,
        combat_stance,
        default_color,
        crystal_item_id,
        crystal_color_name,
        crystal_rgb,
        crystal_bucket,
        tuning_item_id,
        tuning_epp_id,
        tuning_fx_spec,
    })
}

fn resolve_weapon_mesh_path(
    install: &Install,
    item: &CatalogItem,
    dt_model: Option<&str>,
) -> Option<String> {
    if let Some(raw) = dt_model {
        let normalized = normalize_asset_path(raw);
        if install.locate(&normalized).is_some() {
            return Some(normalized);
        }
        // Always return the datatable's normalized path even if install lacks loose check.
        if !normalized.is_empty() {
            return Some(normalized);
        }
    }
    if let Some(spec) = &item.weapon_appearance_spec {
        let stem = spec.trim().to_ascii_lowercase();
        for cand in [
            format!("/resources/art/dynamic/weapon/model/{stem}.gr2"),
            format!("/resources/art/dynamic/weapon/model/{stem}_v01.gr2"),
        ] {
            if install.locate(&cand).is_some() {
                return Some(cand);
            }
        }
    }
    None
}

fn normalize_asset_path(raw: &str) -> String {
    let clean = raw.trim().replace('\\', "/").to_ascii_lowercase();
    if clean.starts_with("/resources/") {
        clean
    } else if clean.starts_with("resources/") {
        format!("/{clean}")
    } else if clean.starts_with('/') {
        format!("/resources{clean}")
    } else {
        format!("/resources/{clean}")
    }
}

fn resolve_idle_clip(
    install: &Install,
    catalog: &DesignerCatalog,
    body_type: &str,
    mainhand: Option<&ResolvedWeapon>,
    offhand: Option<&ResolvedWeapon>,
    drawn: bool,
) -> Option<String> {
    let stance_token = if !drawn || mainhand.is_none() {
        "unarmed"
    } else {
        let stance = mainhand
            .and_then(|w| w.combat_stance.as_deref())
            .unwrap_or("")
            .to_ascii_lowercase();
        let has_offhand = offhand.is_some();
        if stance.contains("dualsaber") || (stance.contains("saber") && has_offhand) {
            "2saber"
        } else if stance.contains("pole") || stance.contains("staff") {
            "pole"
        } else if stance.contains("saber") {
            "saber"
        } else if stance.contains("bfg") || stance.contains("cannon") {
            "bfg"
        } else if stance.contains("rifle") {
            "rifle"
        } else if stance.contains("dualpistol") || (stance.contains("pistol") && has_offhand) {
            "2pistol"
        } else if stance.contains("pistol") {
            "pistol"
        } else {
            "unarmed"
        }
    };

    let folder_prefix = format!("/resources/anim/humanoid/{body_type}new/");
    let direct_candidates = [
        format!("{folder_prefix}cb_{stance_token}_idle.jba"),
        format!("{folder_prefix}am_{stance_token}_idle.jba"),
        format!("{folder_prefix}cb_unarmed_idle.jba"),
        format!("{folder_prefix}am_unarmed_idle.jba"),
    ];
    for cand in &direct_candidates {
        if install.locate(cand).is_some() {
            return Some(cand.clone());
        }
    }

    // Search cached `game_clip_names` dictionary if available.
    if !catalog.clip_names_text.is_empty() {
        let needle_folder = format!("humanoid/{body_type}new/");
        let token_needle = format!("_{stance_token}_idle");
        let mut fallback = None;
        for line in catalog.clip_names_text.lines() {
            let trimmed = line.trim();
            let lower = trimmed.to_ascii_lowercase();
            if !lower.contains(&needle_folder) || !lower.ends_with(".jba") {
                continue;
            }
            if lower.contains(&token_needle) {
                return Some(if trimmed.starts_with("/resources/") {
                    trimmed.to_string()
                } else {
                    format!("/resources/{}", trimmed.trim_start_matches('/'))
                });
            }
            if fallback.is_none() && lower.contains("_idle") {
                fallback = Some(if trimmed.starts_with("/resources/") {
                    trimmed.to_string()
                } else {
                    format!("/resources/{}", trimmed.trim_start_matches('/'))
                });
            }
        }
        return fallback;
    }

    None
}
