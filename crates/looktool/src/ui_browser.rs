//! Right-column virtualized catalog browser and bounded thumbnail worker.
//!
//! Pre-indexes `DesignerCatalog` into per-tab index lists so 146k+ `itm.*`
//! entries filter quickly and scroll smoothly via `egui::ScrollArea::show_rows`.
//! Visible item thumbnails decode asynchronously on a background worker thread
//! using `thumbcache` and a bounded in-memory texture LRU.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Arc;

use eframe::egui;
use fmt_swtor::appearance::for_body_type;
use fmt_swtor::gom::outfits::RgbaColor;
use swtor_world::appearance::saber_colour_from_name;
use swtor_world::designer_catalog::{CatalogItem, CatalogSlot, DesignerCatalog};
use swtor_world::materials::Library;
use tor_vfs::Install;

use looktool::designer_state::{BasePreset, DesignerState, PreviewOverride};
use looktool::thumbcache;
use looktool::thumbs;
use looktool::url::{BrowseMode, OutfitSlot};

const MAX_TEXTURE_CACHE: usize = 512;
const MAX_PENDING_THUMBS: usize = 48;
const THUMB_SIDE: f32 = 40.0;

struct ThumbJob {
    key: String,
    mesh: String,
    material: Option<String>,
    overrides: Vec<(i32, String)>,
}

struct ThumbResult {
    key: String,
    image: Option<egui::ColorImage>,
}

/// Manages bounded in-memory thumbnail textures and background 3D item rasterization.
pub struct ThumbnailManager {
    textures: HashMap<String, egui::TextureHandle>,
    lru: VecDeque<String>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    job_tx: Option<Sender<ThumbJob>>,
    res_rx: Option<Receiver<ThumbResult>>,
}

impl Default for ThumbnailManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ThumbnailManager {
    pub fn new() -> Self {
        Self {
            textures: HashMap::new(),
            lru: VecDeque::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            job_tx: None,
            res_rx: None,
        }
    }

    /// Starts or resets the background thumbnail worker for a newly opened install and catalog.
    pub fn reset_for_install(&mut self, install: Arc<Install>) {
        self.textures.clear();
        self.lru.clear();
        self.pending.clear();
        self.failed.clear();

        let (job_tx, job_rx) = std::sync::mpsc::channel::<ThumbJob>();
        let (res_tx, res_rx) = std::sync::mpsc::channel::<ThumbResult>();

        std::thread::spawn(move || {
            let mut library = Library::default();
            while let Ok(job) = job_rx.recv() {
                let image = if let Some(cached) = thumbcache::read(&job.key) {
                    Some(cached)
                } else {
                    let img = thumbs::image_at(
                        &install,
                        &job.mesh,
                        job.material.as_deref(),
                        &job.overrides,
                        &mut library,
                        thumbs::CAP,
                    );
                    if let Some(ref rendered) = img {
                        thumbcache::write(&job.key, rendered);
                    }
                    img
                };
                if res_tx
                    .send(ThumbResult {
                        key: job.key,
                        image,
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        self.job_tx = Some(job_tx);
        self.res_rx = Some(res_rx);
    }

    /// Drains finished background thumbnail renders and uploads them to egui textures.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.res_rx.take() else {
            return;
        };
        let mut results = Vec::new();
        let mut disconnected = false;
        for _ in 0..32 {
            match rx.try_recv() {
                Ok(res) => results.push(res),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if !disconnected {
            self.res_rx = Some(rx);
        } else {
            self.job_tx = None;
        }
        let updated = !results.is_empty();
        for res in results {
            self.pending.remove(&res.key);
            if let Some(image) = res.image {
                let handle = ctx.load_texture(
                    format!("designer_thumb_{}", res.key),
                    image,
                    egui::TextureOptions::LINEAR,
                );
                self.insert_texture(res.key, handle);
            } else {
                if self.failed.len() > 4096 {
                    self.failed.clear();
                }
                self.failed.insert(res.key);
            }
        }
        if updated || !self.pending.is_empty() {
            ctx.request_repaint();
        }
    }

    fn insert_texture(&mut self, key: String, handle: egui::TextureHandle) {
        if self.textures.contains_key(&key) {
            self.textures.insert(key, handle);
            return;
        }
        while self.lru.len() >= MAX_TEXTURE_CACHE {
            if let Some(oldest) = self.lru.pop_front() {
                self.textures.remove(&oldest);
            }
        }
        self.lru.push_back(key.clone());
        self.textures.insert(key, handle);
    }

    /// Returns a cached or freshly rendered dye split-diagonal swatch texture.
    pub fn dye_texture(
        &mut self,
        ctx: &egui::Context,
        key_suffix: &str,
        primary: [u8; 3],
        secondary: [u8; 3],
    ) -> egui::TextureHandle {
        let key = format!(
            "dye:{key_suffix}:{:02x}{:02x}{:02x}:{:02x}{:02x}{:02x}",
            primary[0], primary[1], primary[2], secondary[0], secondary[1], secondary[2]
        );
        if let Some(handle) = self.textures.get(&key) {
            return handle.clone();
        }
        let img = thumbs::dye_swatch(primary, secondary, THUMB_SIDE as usize);
        let handle = ctx.load_texture(key.clone(), img, egui::TextureOptions::LINEAR);
        self.insert_texture(key, handle.clone());
        handle
    }

    /// Returns a cached or freshly rendered crystal glow swatch texture.
    pub fn crystal_texture(
        &mut self,
        ctx: &egui::Context,
        key_suffix: &str,
        core: [u8; 3],
        glow: [u8; 3],
    ) -> egui::TextureHandle {
        let key = format!(
            "cry:{key_suffix}:{:02x}{:02x}{:02x}:{:02x}{:02x}{:02x}",
            core[0], core[1], core[2], glow[0], glow[1], glow[2]
        );
        if let Some(handle) = self.textures.get(&key) {
            return handle.clone();
        }
        let img = thumbs::crystal_swatch(core, glow, THUMB_SIDE as usize);
        let handle = ctx.load_texture(key.clone(), img, egui::TextureOptions::LINEAR);
        self.insert_texture(key, handle.clone());
        handle
    }

    /// Returns a cached item thumbnail texture or schedules asynchronous rendering.
    pub fn item_texture(
        &mut self,
        ctx: &egui::Context,
        catalog: &DesignerCatalog,
        body_type: &str,
        class_id: Option<u64>,
        item_id: u64,
    ) -> Option<egui::TextureHandle> {
        let (mesh, material, overrides) =
            resolve_item_thumb_spec(catalog, body_type, class_id, item_id)?;
        let key = thumbcache::key(&mesh, material.as_deref(), &overrides);
        if let Some(handle) = self.textures.get(&key) {
            return Some(handle.clone());
        }
        if self.failed.contains(&key) {
            return None;
        }
        if let Some(cached) = thumbcache::read(&key) {
            let handle = ctx.load_texture(
                format!("designer_thumb_{key}"),
                cached,
                egui::TextureOptions::LINEAR,
            );
            self.insert_texture(key, handle.clone());
            return Some(handle);
        }
        if !self.pending.contains(&key) && self.pending.len() < MAX_PENDING_THUMBS {
            if let Some(tx) = &self.job_tx {
                let job = ThumbJob {
                    key: key.clone(),
                    mesh,
                    material,
                    overrides,
                };
                if tx.send(job).is_ok() {
                    self.pending.insert(key);
                }
            }
        }
        None
    }
}

fn resolve_item_thumb_spec(
    catalog: &DesignerCatalog,
    body_type: &str,
    class_id: Option<u64>,
    item_id: u64,
) -> Option<(String, Option<String>, Vec<(i32, String)>)> {
    let item = catalog.item(item_id)?;
    if let Some(ipp_id) = item.appearance_for_class(class_id)
        && let Some(app) = catalog.appearances.get(&ipp_id)
        && let Some(slot_rec) = &app.slot
        && let Some(index) = catalog.slot_indexes.get(&slot_rec.slot)
    {
        let mesh = index.mesh(slot_rec.model)?;
        let mesh = for_body_type(&mesh, body_type);
        let material = index
            .material(slot_rec.model, slot_rec.material)
            .map(|p| for_body_type(&p, body_type));
        let overrides = index
            .overrides(slot_rec.model)
            .into_iter()
            .map(|(at, p)| (at, for_body_type(&p, body_type)))
            .collect();
        return Some((mesh, material, overrides));
    }

    if let Some(spec) = &item.weapon_appearance_spec {
        if let Some(dt) = catalog.weapon_datatable.get(spec).or_else(|| {
            catalog
                .weapon_datatable
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(spec))
                .map(|(_, v)| v)
        }) && let Some(raw_model) = &dt.model
        {
            let clean = raw_model.trim().replace('\\', "/").to_ascii_lowercase();
            let path = if clean.starts_with("/resources/") {
                clean
            } else if clean.starts_with("resources/") {
                format!("/{clean}")
            } else if clean.starts_with('/') {
                format!("/resources{clean}")
            } else {
                format!("/resources/{clean}")
            };
            return Some((path, None, Vec::new()));
        }
    }

    None
}

/// Compact pre-indexed entry for a Collections armor set.
#[derive(Debug, Clone)]
pub struct BrowserSet {
    pub set_id: u64,
    pub name: String,
    pub name_lower: String,
    pub categories: Vec<u64>,
    pub item_count: usize,
    pub preview_item_id: Option<u64>,
}

/// Compact pre-indexed entry for an equippable `itm.*` gear piece.
#[derive(Debug, Clone)]
pub struct BrowserItem {
    pub id: u64,
    pub name: String,
    pub name_lower: String,
    pub weapon_kind: &'static str,
    pub has_visual: bool,
}

/// Compact pre-indexed entry for an armor dye module.
#[derive(Debug, Clone)]
pub struct BrowserDye {
    pub item_id: u64,
    pub name: String,
    pub name_lower: String,
    pub primary: [u8; 3],
    pub secondary: [u8; 3],
    pub tint_family: &'static str,
    pub disable_primary: bool,
    pub disable_secondary: bool,
}

/// Compact pre-indexed entry for a weapon color crystal.
#[derive(Debug, Clone)]
pub struct BrowserCrystal {
    pub item_id: u64,
    pub name: String,
    pub name_lower: String,
    pub core: [u8; 3],
    pub glow: [u8; 3],
    pub tint_family: &'static str,
}

/// Compact pre-indexed entry for a weapon tuning.
#[derive(Debug, Clone)]
pub struct BrowserTuning {
    pub item_id: u64,
    pub name: String,
    pub name_lower: String,
    pub fx_label: String,
}

/// Compact pre-indexed entry for an NPC or NPP preset.
#[derive(Debug, Clone)]
pub struct BrowserNpc {
    pub id: u64,
    pub fqn: String,
    pub fqn_lower: String,
    pub is_npp: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FilterKey {
    browse: BrowseMode,
    slot: OutfitSlot,
    filter: String,
    weapon_type: String,
    tint: String,
    group: String,
    active_item_id: Option<u64>,
}

/// Pre-sorted catalog lists and cached filter output for the browser column.
pub struct BrowserIndex {
    pub sets: Vec<BrowserSet>,
    pub categories: Vec<(u64, String)>,
    pub items_by_slot: BTreeMap<OutfitSlot, Vec<BrowserItem>>,
    pub dyes: Vec<BrowserDye>,
    pub crystals: Vec<BrowserCrystal>,
    pub tunings: Vec<BrowserTuning>,
    pub npcs: Vec<BrowserNpc>,
    pub weapon_type: Option<String>,
    pub tint: Option<String>,
    pub group: Option<String>,
    variant_ids: Vec<u64>,
    similar_ids: Vec<u64>,
    filter_key: Option<FilterKey>,
    filtered_indices: Vec<usize>,
    hover_set_by_browser: bool,
}

impl Default for BrowserIndex {
    fn default() -> Self {
        Self {
            sets: Vec::new(),
            categories: Vec::new(),
            items_by_slot: BTreeMap::new(),
            dyes: Vec::new(),
            crystals: Vec::new(),
            tunings: Vec::new(),
            npcs: Vec::new(),
            weapon_type: None,
            tint: None,
            group: None,
            variant_ids: Vec::new(),
            similar_ids: Vec::new(),
            filter_key: None,
            filtered_indices: Vec::new(),
            hover_set_by_browser: false,
        }
    }
}

impl BrowserIndex {
    /// Copies initial URL-supplied contextual filters into the browser filter state.
    pub fn sync_from_query(&mut self, query: &looktool::url::DesignerQuery) {
        self.weapon_type = query.weapon_type.clone();
        self.tint = query.tint.clone();
        self.group = query.group.clone();
        self.filter_key = None;
    }
    /// Builds sorted browser index lists from `catalog` in one pass.
    pub fn from_catalog(catalog: &DesignerCatalog) -> Self {
        let mut categories: Vec<(u64, String)> = catalog
            .categories
            .iter()
            .filter_map(|cat| {
                let name = catalog
                    .strings
                    .collection
                    .get(&cat.string_id)
                    .or_else(|| catalog.strings.collection.get(&(cat.string_id << 32)))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())?;
                Some((cat.category_id, name))
            })
            .collect();
        categories.sort_by(|a, b| a.1.cmp(&b.1));

        let mut sets: Vec<BrowserSet> = catalog
            .sets
            .iter()
            .filter(|set| set.visible)
            .map(|set| {
                let name = catalog
                    .collection_set_name(set)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("Set {}", set.set_id));
                let cats = catalog
                    .set_categories
                    .get(&set.set_id)
                    .cloned()
                    .unwrap_or_default();
                let item_ids = if !set.associated_item_ids.is_empty() {
                    &set.associated_item_ids
                } else {
                    &set.display_item_ids
                };
                let preview_item_id = item_ids
                    .iter()
                    .copied()
                    .find(|id| {
                        catalog
                            .item(*id)
                            .is_some_and(|it| it.slot == Some(CatalogSlot::Chest))
                    })
                    .or_else(|| item_ids.first().copied());
                BrowserSet {
                    set_id: set.set_id,
                    name_lower: name.to_ascii_lowercase(),
                    name,
                    categories: cats,
                    item_count: item_ids.len(),
                    preview_item_id,
                }
            })
            .collect();
        sets.sort_by(|a, b| a.name_lower.cmp(&b.name_lower).then(a.set_id.cmp(&b.set_id)));

        let mut items_by_slot: BTreeMap<OutfitSlot, Vec<BrowserItem>> = BTreeMap::new();
        for slot in OutfitSlot::ALL {
            items_by_slot.insert(slot, Vec::new());
        }
        for item in catalog.items.values() {
            let has_visual = item.appearance_spec.is_some()
                || !item.appearance_by_class.is_empty()
                || item.weapon_appearance_spec.is_some();
            if !has_visual {
                continue;
            }
            let weapon_kind = classify_weapon_kind(item);
            let name_lower = item.name.to_ascii_lowercase();
            let mut matched_slots = Vec::new();
            if let Some(cslot) = item.slot {
                matched_slots.push(catalog_to_url_slot(cslot));
            }
            for &cs in &item.con_slots {
                if let Some(cslot) = CatalogSlot::from_con_slot(cs) {
                    let us = catalog_to_url_slot(cslot);
                    if !matched_slots.contains(&us) {
                        matched_slots.push(us);
                    }
                }
            }
            for target_slot in matched_slots {
                if let Some(list) = items_by_slot.get_mut(&target_slot) {
                    list.push(BrowserItem {
                        id: item.id,
                        name: item.name.clone(),
                        name_lower: name_lower.clone(),
                        weapon_kind,
                        has_visual,
                    });
                }
            }
        }
        for list in items_by_slot.values_mut() {
            list.sort_by(|a, b| {
                b.has_visual
                    .cmp(&a.has_visual)
                    .then_with(|| a.name_lower.cmp(&b.name_lower))
                    .then_with(|| a.id.cmp(&b.id))
            });
        }

        let mut dyes: Vec<BrowserDye> = catalog
            .dyes
            .values()
            .map(|dye| {
                let (pri, sec, dis_p, dis_s) = dye_swatch_colors(catalog, dye.item_id);
                let tint_rgb = if !dis_p { pri } else { sec };
                BrowserDye {
                    item_id: dye.item_id,
                    name: dye.name.clone(),
                    name_lower: dye.name.to_ascii_lowercase(),
                    primary: pri,
                    secondary: sec,
                    tint_family: classify_tint_family(tint_rgb),
                    disable_primary: dis_p,
                    disable_secondary: dis_s,
                }
            })
            .collect();
        dyes.sort_by(|a, b| a.name_lower.cmp(&b.name_lower).then(a.item_id.cmp(&b.item_id)));

        let mut crystals: Vec<BrowserCrystal> = catalog
            .crystals
            .values()
            .map(|crystal| {
                let (core, glow) = crystal_swatch_colors(catalog, crystal.item_id);
                BrowserCrystal {
                    item_id: crystal.item_id,
                    name: crystal.name.clone(),
                    name_lower: crystal.name.to_ascii_lowercase(),
                    core,
                    glow,
                    tint_family: classify_tint_family(glow),
                }
            })
            .collect();
        crystals.sort_by(|a, b| a.name_lower.cmp(&b.name_lower).then(a.item_id.cmp(&b.item_id)));

        let mut tunings: Vec<BrowserTuning> = catalog
            .tunings
            .values()
            .map(|tuning| BrowserTuning {
                item_id: tuning.item_id,
                name: tuning.name.clone(),
                name_lower: tuning.name.to_ascii_lowercase(),
                fx_label: tuning
                    .epp_name
                    .clone()
                    .unwrap_or_else(|| format!("epp {}", tuning.epp_id)),
            })
            .collect();
        tunings.sort_by(|a, b| a.name_lower.cmp(&b.name_lower).then(a.item_id.cmp(&b.item_id)));

        let mut npcs: Vec<BrowserNpc> = catalog
            .npcs
            .values()
            .filter(|npc| catalog.npc_appearance(npc.id).is_some())
            .map(|npc| BrowserNpc {
                id: npc.id,
                fqn: npc.fqn.clone(),
                fqn_lower: npc.fqn.to_ascii_lowercase(),
                is_npp: npc.is_npp,
            })
            .collect();
        npcs.sort_by(|a, b| b.is_npp.cmp(&a.is_npp).then(a.fqn_lower.cmp(&b.fqn_lower)));

        Self {
            sets,
            categories,
            items_by_slot,
            dyes,
            crystals,
            tunings,
            npcs,
            weapon_type: None,
            tint: None,
            group: None,
            variant_ids: Vec::new(),
            similar_ids: Vec::new(),
            filter_key: None,
            filtered_indices: Vec::new(),
            hover_set_by_browser: false,
        }
    }

    /// Invalidates the cached filter vector so the next render pass recomputes matching rows.
    pub fn invalidate_filter(&mut self) {
        self.filter_key = None;
    }

    fn ensure_filtered(&mut self, catalog: &DesignerCatalog, state: &DesignerState) {
        let query = state.query();
        let active_item_id = state.effective_outfit().slot(query.slot).item_id;
        let filter_text = query.filter.as_deref().unwrap_or("").trim().to_ascii_lowercase();
        let weapon_type = self.weapon_type.as_deref().unwrap_or("").to_string();
        let tint = self.tint.as_deref().unwrap_or("").to_string();
        let group = self.group.as_deref().unwrap_or("").to_string();

        let key = FilterKey {
            browse: query.browse,
            slot: query.slot,
            filter: filter_text.clone(),
            weapon_type: weapon_type.clone(),
            tint: tint.clone(),
            group: group.clone(),
            active_item_id,
        };
        if self.filter_key.as_ref() == Some(&key) {
            return;
        }
        self.filtered_indices.clear();

        match query.browse {
            BrowseMode::Sets => {
                let group_id = group.parse::<u64>().ok();
                for (idx, set) in self.sets.iter().enumerate() {
                    if let Some(cat_id) = group_id
                        && !set.categories.contains(&cat_id)
                    {
                        continue;
                    }
                    if !filter_text.is_empty()
                        && !set.name_lower.contains(&filter_text)
                        && !set.set_id.to_string().contains(&filter_text)
                    {
                        continue;
                    }
                    self.filtered_indices.push(idx);
                }
            }
            BrowseMode::Items => {
                if let Some(list) = self.items_by_slot.get(&query.slot) {
                    for (idx, item) in list.iter().enumerate() {
                        if query.slot.is_weapon()
                            && !weapon_type.is_empty()
                            && item.weapon_kind != weapon_type
                        {
                            continue;
                        }
                        if !filter_text.is_empty()
                            && !item.name_lower.contains(&filter_text)
                            && !item.id.to_string().contains(&filter_text)
                        {
                            continue;
                        }
                        self.filtered_indices.push(idx);
                    }
                }
            }
            BrowseMode::Variants => {
                self.variant_ids.clear();
                if let Some(item_id) = active_item_id {
                    let class_id = catalog.class_id(query.origin.background_key());
                    if let Some(item) = catalog.item(item_id)
                        && let Some(ipp_id) = item.appearance_for_class(class_id)
                        && let Some(ids) = catalog.variants_by_appearance.get(&ipp_id)
                    {
                        for &id in ids {
                            if let Some(cand) = catalog.item(id)
                                && (filter_text.is_empty()
                                    || cand.name.to_ascii_lowercase().contains(&filter_text)
                                    || id.to_string().contains(&filter_text))
                            {
                                self.variant_ids.push(id);
                            }
                        }
                    }
                }
                self.filtered_indices.extend(0..self.variant_ids.len());
            }
            BrowseMode::Similar => {
                self.similar_ids.clear();
                if let Some(item_id) = active_item_id {
                    let class_id = catalog.class_id(query.origin.background_key());
                    for id in catalog.similar_items(item_id, class_id) {
                        if let Some(cand) = catalog.item(id)
                            && (filter_text.is_empty()
                                || cand.name.to_ascii_lowercase().contains(&filter_text)
                                || id.to_string().contains(&filter_text))
                        {
                            self.similar_ids.push(id);
                        }
                    }
                }
                self.filtered_indices.extend(0..self.similar_ids.len());
            }
            BrowseMode::Npcs => {
                for (idx, npc) in self.npcs.iter().enumerate() {
                    if !filter_text.is_empty()
                        && !npc.fqn_lower.contains(&filter_text)
                        && !npc.id.to_string().contains(&filter_text)
                    {
                        continue;
                    }
                    self.filtered_indices.push(idx);
                }
            }
            BrowseMode::Dyes => {
                for (idx, dye) in self.dyes.iter().enumerate() {
                    if !tint.is_empty() && dye.tint_family != tint {
                        continue;
                    }
                    if !filter_text.is_empty()
                        && !dye.name_lower.contains(&filter_text)
                        && !dye.item_id.to_string().contains(&filter_text)
                    {
                        continue;
                    }
                    self.filtered_indices.push(idx);
                }
            }
            BrowseMode::Crystals => {
                for (idx, crystal) in self.crystals.iter().enumerate() {
                    if !tint.is_empty() && crystal.tint_family != tint {
                        continue;
                    }
                    if !filter_text.is_empty()
                        && !crystal.name_lower.contains(&filter_text)
                        && !crystal.item_id.to_string().contains(&filter_text)
                    {
                        continue;
                    }
                    self.filtered_indices.push(idx);
                }
            }
            BrowseMode::Tunings => {
                for (idx, tuning) in self.tunings.iter().enumerate() {
                    if !filter_text.is_empty()
                        && !tuning.name_lower.contains(&filter_text)
                        && !tuning.fx_label.to_ascii_lowercase().contains(&filter_text)
                        && !tuning.item_id.to_string().contains(&filter_text)
                    {
                        continue;
                    }
                    self.filtered_indices.push(idx);
                }
            }
        }

        self.filter_key = Some(key);
    }
}

/// Builds a [`BasePreset`] from a Collections armor set ID (`s<id>`).
pub fn build_set_preset(catalog: &DesignerCatalog, set_id: u64) -> BasePreset {
    let mut preset = BasePreset::default();
    let Some(set) = catalog.collection_set(set_id) else {
        return preset;
    };
    let piece_ids = if !set.associated_item_ids.is_empty() {
        &set.associated_item_ids
    } else {
        &set.display_item_ids
    };
    for &item_id in piece_ids {
        if let Some(item) = catalog.item(item_id)
            && let Some(cslot) = item.slot
        {
            preset
                .items
                .entry(catalog_to_url_slot(cslot))
                .or_insert(item_id);
        }
    }
    preset
}

/// Builds a [`BasePreset`] from an NPC or NPP record ID (`n<id>`).
pub fn build_npc_preset(catalog: &DesignerCatalog, npc_id: u64) -> BasePreset {
    let mut preset = BasePreset::default();
    let Some((_, equip)) = catalog.npc_appearance(npc_id) else {
        return preset;
    };
    if let Some(row) = equip.first() {
        if let Some(main) = row.melee.or(row.ranged) {
            preset.items.insert(OutfitSlot::Mainhand, main);
        }
        if let Some(off) = row.melee_offhand.or(row.ranged_offhand) {
            preset.items.insert(OutfitSlot::Offhand, off);
        }
    }
    preset
}

/// Resolves display swatch colors `(primary, secondary, disable_primary, disable_secondary)` for a dye ID.
pub fn dye_swatch_colors(
    catalog: &DesignerCatalog,
    dye_id: u64,
) -> ([u8; 3], [u8; 3], bool, bool) {
    let neutral = [46, 50, 58];
    let Some(def) = catalog.color_def_for_item_or_id(dye_id) else {
        if let Some(dye) = catalog.dyes.get(&dye_id) {
            let p = dye
                .primary_rep
                .map(rgba_to_srgb)
                .unwrap_or(neutral);
            let s = dye
                .secondary_rep
                .map(rgba_to_srgb)
                .unwrap_or(p);
            return (p, s, dye.disable_primary, dye.disable_secondary);
        }
        return (neutral, neutral, false, false);
    };

    let scheme_slot = def
        .armor_scheme
        .and_then(|id| catalog.colorschemes.get(id))
        .and_then(|cs| cs.slot("chest").or_else(|| cs.slots.first()));

    let lookup_hue = |hue: Option<u32>| -> Option<[u8; 3]> {
        let hue_id = hue?;
        catalog
            .garment_colours
            .as_ref()
            .and_then(|c| c.get(hue_id))
    };

    let pri = if def.disable_primary {
        neutral
    } else {
        def.primary_rep
            .map(rgba_to_srgb)
            .or_else(|| lookup_hue(scheme_slot.and_then(|s| s.primary)))
            .unwrap_or(neutral)
    };
    let sec = if def.disable_secondary {
        neutral
    } else {
        def.secondary_rep
            .map(rgba_to_srgb)
            .or_else(|| lookup_hue(scheme_slot.and_then(|s| s.secondary)))
            .unwrap_or(pri)
    };
    (pri, sec, def.disable_primary, def.disable_secondary)
}

/// Resolves `(core, glow)` sRGB colors for a weapon crystal item ID.
pub fn crystal_swatch_colors(catalog: &DesignerCatalog, crystal_id: u64) -> ([u8; 3], [u8; 3]) {
    let glow_f = if let Some(c) = catalog.crystals.get(&crystal_id) {
        c.weapon_color
            .as_deref()
            .and_then(saber_colour_from_name)
            .or_else(|| c.primary_rep.map(|rgb| rgb.as_rgb()))
            .or_else(|| c.legacy_color.and_then(legacy_saber_colour))
    } else if let Some(def) = catalog.color_def_for_item_or_id(crystal_id) {
        def.weapon_color
            .as_deref()
            .and_then(saber_colour_from_name)
            .or_else(|| def.primary_rep.map(|rgb| rgb.as_rgb()))
    } else {
        None
    }
    .unwrap_or([0.35, 0.72, 1.0]);

    let glow = [
        (glow_f[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (glow_f[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (glow_f[2].clamp(0.0, 1.0) * 255.0).round() as u8,
    ];
    ([248, 250, 255], glow)
}

fn legacy_saber_colour(id: i32) -> Option<[f32; 3]> {
    match id {
        1 => Some([0.20, 0.55, 1.00]),
        2 => Some([1.00, 0.15, 0.12]),
        3 => Some([1.00, 0.85, 0.18]),
        4 => Some([0.20, 0.90, 0.30]),
        5 => Some([1.00, 0.45, 0.10]),
        6 => Some([0.80, 0.25, 0.95]),
        7 => Some([0.85, 0.92, 1.00]),
        _ => None,
    }
}

fn rgba_to_srgb(c: RgbaColor) -> [u8; 3] {
    [
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn catalog_to_url_slot(slot: CatalogSlot) -> OutfitSlot {
    match slot {
        CatalogSlot::Head => OutfitSlot::Head,
        CatalogSlot::Chest => OutfitSlot::Chest,
        CatalogSlot::Hands => OutfitSlot::Hands,
        CatalogSlot::Waist => OutfitSlot::Waist,
        CatalogSlot::Legs => OutfitSlot::Legs,
        CatalogSlot::Feet => OutfitSlot::Feet,
        CatalogSlot::Wrists => OutfitSlot::Wrists,
        CatalogSlot::MainHand => OutfitSlot::Mainhand,
        CatalogSlot::OffHand => OutfitSlot::Offhand,
    }
}

const WEAPON_KINDS: [&str; 9] = [
    "Lightsaber",
    "Double-Bladed",
    "Blaster Pistol",
    "Blaster Rifle",
    "Sniper Rifle",
    "Assault Cannon",
    "Vibrosword",
    "Electrostaff",
    "Focus / Shield",
];

fn classify_weapon_kind(item: &CatalogItem) -> &'static str {
    let text = format!(
        "{} {} {}",
        item.weapon_appearance_spec.as_deref().unwrap_or(""),
        item.fqn,
        item.name
    )
    .to_ascii_lowercase();

    if text.contains("dualsaber")
        || text.contains("saberstaff")
        || text.contains("double-bladed")
        || text.contains("double_bladed")
    {
        "Double-Bladed"
    } else if text.contains("lightsaber") || text.contains("saber") {
        "Lightsaber"
    } else if text.contains("sniper") {
        "Sniper Rifle"
    } else if text.contains("cannon") || text.contains("bfg") {
        "Assault Cannon"
    } else if text.contains("rifle") {
        "Blaster Rifle"
    } else if text.contains("pistol") || text.contains("blaster") {
        "Blaster Pistol"
    } else if text.contains("electrostaff") || text.contains("staff") || text.contains("pole") {
        "Electrostaff"
    } else if text.contains("vibro") || text.contains("sword") || text.contains("blade") {
        "Vibrosword"
    } else {
        "Focus / Shield"
    }
}

const TINT_FAMILIES: [&str; 10] = [
    "Black", "White", "Gray", "Red", "Orange", "Yellow", "Green", "Blue", "Purple", "Brown",
];

fn classify_tint_family(rgb: [u8; 3]) -> &'static str {
    let r = f32::from(rgb[0]) / 255.0;
    let g = f32::from(rgb[1]) / 255.0;
    let b = f32::from(rgb[2]) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    if max < 0.16 {
        return "Black";
    }
    if min > 0.78 && delta < 0.14 {
        return "White";
    }
    if delta < 0.12 {
        return "Gray";
    }

    let hue = if (max - r).abs() < 1e-5 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-5 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    if (15.0..50.0).contains(&hue) && max < 0.52 {
        return "Brown";
    }
    if !(15.0..335.0).contains(&hue) {
        "Red"
    } else if hue < 45.0 {
        "Orange"
    } else if hue < 75.0 {
        "Yellow"
    } else if hue < 165.0 {
        "Green"
    } else if hue < 255.0 {
        "Blue"
    } else {
        "Purple"
    }
}

/// Draws the right-hand virtualized catalog browser panel and returns true when a state edit occurred.
pub fn show_browser_panel(
    ui: &mut egui::Ui,
    catalog: Option<&DesignerCatalog>,
    index: &mut BrowserIndex,
    thumb_mgr: &mut ThumbnailManager,
    state: &mut DesignerState,
) -> bool {
    let mut changed = false;
    let compare_active = state.query().compare;

    // Browse mode tabs.
    ui.horizontal_wrapped(|ui| {
        for mode in BrowseMode::ALL {
            let selected = state.query().browse == mode;
            if ui.selectable_label(selected, mode.display_name()).clicked() {
                state.set_browse(mode);
                state.clear_hover_preview();
                index.hover_set_by_browser = false;
            }
        }
    });
    ui.separator();

    // Search bar.
    let mut filter_text = state.query().filter.clone().unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label("Search");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut filter_text)
                .desired_width((ui.available_width() - 40.0).max(120.0))
                .hint_text("Filter by name or ID"),
        );
        if resp.changed() {
            state.set_filter(Some(filter_text.clone()));
        }
        if !filter_text.is_empty() && ui.small_button("×").clicked() {
            state.set_filter(None);
        }
    });

    // Contextual filters.
    let browse = state.query().browse;
    let mut active_slot = state.query().slot;
    ui.horizontal_wrapped(|ui| {
        match browse {
            BrowseMode::Items | BrowseMode::Variants | BrowseMode::Similar => {
                ui.label("Slot");
                egui::ComboBox::from_id_salt("browser_slot_combo")
                    .selected_text(active_slot.display_name())
                    .width(108.0)
                    .show_ui(ui, |ui| {
                        for slot in OutfitSlot::ALL {
                            if ui
                                .selectable_value(&mut active_slot, slot, slot.display_name())
                                .changed()
                            {
                                state.set_slot(active_slot);
                            }
                        }
                    });

                if browse == BrowseMode::Items && active_slot.is_weapon() {
                    let current_wt = index.weapon_type.clone().unwrap_or_default();
                    let label = if current_wt.is_empty() {
                        "All Weapons"
                    } else {
                        current_wt.as_str()
                    };
                    egui::ComboBox::from_id_salt("browser_weapon_type_combo")
                        .selected_text(label)
                        .width(126.0)
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(current_wt.is_empty(), "All Weapons").clicked() {
                                index.weapon_type = None;
                            }
                            for kind in WEAPON_KINDS {
                                if ui.selectable_label(current_wt == kind, kind).clicked() {
                                    index.weapon_type = Some(kind.to_string());
                                }
                            }
                        });
                }
            }
            BrowseMode::Dyes => {
                let dye_slot = if active_slot.is_armor() {
                    active_slot
                } else {
                    OutfitSlot::Chest
                };
                ui.label(format!("Target: {}", dye_slot.display_name()));
                show_tint_combo(ui, &mut index.tint);
            }
            BrowseMode::Crystals | BrowseMode::Tunings => {
                let weapon_slot = if active_slot.is_weapon() {
                    active_slot
                } else {
                    OutfitSlot::Mainhand
                };
                ui.label(format!("Target: {}", weapon_slot.display_name()));
                if browse == BrowseMode::Crystals {
                    show_tint_combo(ui, &mut index.tint);
                }
            }
            BrowseMode::Sets => {
                let current_group = index.group.clone().unwrap_or_default();
                let current_label = current_group
                    .parse::<u64>()
                    .ok()
                    .and_then(|cid| index.categories.iter().find(|(id, _)| *id == cid))
                    .map(|(_, name)| name.as_str())
                    .unwrap_or("All Categories");
                egui::ComboBox::from_id_salt("browser_set_cat_combo")
                    .selected_text(current_label)
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(current_group.is_empty(), "All Categories").clicked()
                        {
                            index.group = None;
                        }
                        for (cat_id, cat_name) in &index.categories {
                            let id_str = cat_id.to_string();
                            if ui
                                .selectable_label(current_group == id_str, cat_name.as_str())
                                .clicked()
                            {
                                index.group = Some(id_str);
                            }
                        }
                    });
            }
            BrowseMode::Npcs => {
                ui.small("Click an NPC to wear its outfit.");
            }
        }
    });

    let Some(catalog) = catalog else {
        ui.separator();
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Loading offline SWTOR catalog...");
        });
        return changed;
    };

    index.ensure_filtered(catalog, state);
    let total_rows = index.filtered_indices.len();
    ui.small(format!("{total_rows} matching entries"));
    if total_rows == 0 && matches!(browse, BrowseMode::Variants | BrowseMode::Similar) {
        ui.small("Equip an item in the selected slot to inspect matching variants or similar items.");
    }
    ui.separator();

    if compare_active {
        ui.small("Compare mode shows the original look. Disable Compare to apply catalog entries.");
    }

    let ctx = ui.ctx().clone();
    let body_idx = state
        .displayed_query()
        .look
        .first()
        .copied()
        .unwrap_or(2)
        .saturating_sub(1)
        .min(3) as usize;
    let body_type = match state.displayed_query().gender {
        looktool::url::Gender::Female => ["bfs", "bfn", "bfa", "bfb"][body_idx],
        looktool::url::Gender::Male => ["bms", "bmn", "bma", "bmf"][body_idx],
    };
    let class_id = catalog.class_id(state.query().origin.background_key());
    let current_base = state.query().outfit.base;
    let current_slot_item = state.effective_outfit().slot(active_slot).item_id;
    let current_dye = state.effective_outfit().slot(if active_slot.is_armor() {
        active_slot
    } else {
        OutfitSlot::Chest
    }).dye_id;
    let target_weapon_slot = if active_slot.is_weapon() {
        active_slot
    } else {
        OutfitSlot::Mainhand
    };
    let current_crystal = state.effective_outfit().slot(target_weapon_slot).crystal_id;
    let current_tuning = state.effective_outfit().slot(target_weapon_slot).tuning_id;

    let mut any_hovered = false;
    let mut pending_hover: Option<PreviewOverride> = None;
    let mut pending_action: Option<BrowserAction> = None;

    let row_height = 48.0;
    egui::ScrollArea::vertical()
        .id_salt("catalog_browser_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_height, total_rows, |ui, row_range| {
            for &entry_idx in &index.filtered_indices[row_range] {
                match browse {
                    BrowseMode::Sets => {
                        let set = &index.sets[entry_idx];
                        let is_selected =
                            current_base == Some(looktool::url::OutfitBase::Set(set.set_id));
                        let tex = set.preview_item_id.and_then(|pid| {
                            thumb_mgr.item_texture(&ctx, catalog, body_type, class_id, pid)
                        });
                        let resp = draw_browser_row(
                            ui,
                            tex.as_ref(),
                            &set.name,
                            &format!("{} pieces  |  s{}", set.item_count, set.set_id),
                            is_selected,
                        );
                        if resp.clicked() && !compare_active {
                            pending_action = Some(BrowserAction::ApplySet(set.set_id));
                        }
                    }
                    BrowseMode::Items => {
                        let Some(items) = index.items_by_slot.get(&active_slot) else {
                            continue;
                        };
                        let item = &items[entry_idx];
                        let is_selected = current_slot_item == Some(item.id);
                        let tex =
                            thumb_mgr.item_texture(&ctx, catalog, body_type, class_id, item.id);
                        let subtitle = if active_slot.is_weapon() {
                            format!("{}  |  {}", item.weapon_kind, item.id)
                        } else {
                            format!("Item {}", item.id)
                        };
                        let resp =
                            draw_browser_row(ui, tex.as_ref(), &item.name, &subtitle, is_selected);
                        if resp.hovered() && !compare_active {
                            any_hovered = true;
                            pending_hover = Some(PreviewOverride::SlotItem {
                                slot: active_slot,
                                item_id: item.id,
                            });
                        }
                        if resp.clicked() && !compare_active {
                            pending_action = Some(BrowserAction::EquipItem(active_slot, item.id));
                        }
                    }
                    BrowseMode::Variants | BrowseMode::Similar => {
                        let item_id = if browse == BrowseMode::Variants {
                            index.variant_ids[entry_idx]
                        } else {
                            index.similar_ids[entry_idx]
                        };
                        let Some(item) = catalog.item(item_id) else {
                            continue;
                        };
                        let is_selected = current_slot_item == Some(item_id);
                        let tex =
                            thumb_mgr.item_texture(&ctx, catalog, body_type, class_id, item_id);
                        let resp = draw_browser_row(
                            ui,
                            tex.as_ref(),
                            &item.name,
                            &format!("Item {item_id}"),
                            is_selected,
                        );
                        if resp.hovered() && !compare_active {
                            any_hovered = true;
                            pending_hover = Some(PreviewOverride::SlotItem {
                                slot: active_slot,
                                item_id,
                            });
                        }
                        if resp.clicked() && !compare_active {
                            pending_action = Some(BrowserAction::EquipItem(active_slot, item_id));
                        }
                    }
                    BrowseMode::Npcs => {
                        let npc = &index.npcs[entry_idx];
                        let is_selected =
                            current_base == Some(looktool::url::OutfitBase::Npc(npc.id));
                        let resp = draw_browser_row(
                            ui,
                            None,
                            &npc.fqn,
                            &format!("n{}", npc.id),
                            is_selected,
                        );
                        if resp.clicked() && !compare_active {
                            pending_action = Some(BrowserAction::ApplyNpc(npc.id));
                        }
                    }
                    BrowseMode::Dyes => {
                        let dye = &index.dyes[entry_idx];
                        let dye_slot = if active_slot.is_armor() {
                            active_slot
                        } else {
                            OutfitSlot::Chest
                        };
                        let is_selected = current_dye == Some(dye.item_id);
                        let tex = thumb_mgr.dye_texture(
                            &ctx,
                            &dye.item_id.to_string(),
                            dye.primary,
                            dye.secondary,
                        );
                        let mut sub = dye.tint_family.to_string();
                        if dye.disable_primary {
                            sub.push_str(" (Secondary Only)");
                        } else if dye.disable_secondary {
                            sub.push_str(" (Primary Only)");
                        }
                        let resp =
                            draw_browser_row(ui, Some(&tex), &dye.name, &sub, is_selected);
                        if resp.hovered() && !compare_active {
                            any_hovered = true;
                            pending_hover = Some(PreviewOverride::Dye {
                                slot: dye_slot,
                                dye_id: dye.item_id,
                            });
                        }
                        if resp.clicked() && !compare_active {
                            pending_action = Some(BrowserAction::SetDye(dye_slot, dye.item_id));
                        }
                    }
                    BrowseMode::Crystals => {
                        let crystal = &index.crystals[entry_idx];
                        let is_selected = current_crystal == Some(crystal.item_id);
                        let tex = thumb_mgr.crystal_texture(
                            &ctx,
                            &crystal.item_id.to_string(),
                            crystal.core,
                            crystal.glow,
                        );
                        let resp = draw_browser_row(
                            ui,
                            Some(&tex),
                            &crystal.name,
                            &format!("{}  |  {}", crystal.tint_family, crystal.item_id),
                            is_selected,
                        );
                        if resp.hovered() && !compare_active {
                            any_hovered = true;
                            pending_hover = Some(PreviewOverride::Crystal {
                                slot: target_weapon_slot,
                                crystal_id: crystal.item_id,
                            });
                        }
                        if resp.clicked() && !compare_active {
                            pending_action = Some(BrowserAction::SetCrystal(
                                target_weapon_slot,
                                crystal.item_id,
                            ));
                        }
                    }
                    BrowseMode::Tunings => {
                        let tuning = &index.tunings[entry_idx];
                        let is_selected = current_tuning == Some(tuning.item_id);
                        let resp = draw_browser_row(
                            ui,
                            None,
                            &tuning.name,
                            &tuning.fx_label,
                            is_selected,
                        );
                        if resp.hovered() && !compare_active {
                            any_hovered = true;
                            pending_hover = Some(PreviewOverride::Tuning {
                                slot: target_weapon_slot,
                                tuning_id: tuning.item_id,
                            });
                        }
                        if resp.clicked() && !compare_active {
                            pending_action = Some(BrowserAction::SetTuning(
                                target_weapon_slot,
                                tuning.item_id,
                            ));
                        }
                    }
                }
            }
        });

    if let Some(action) = pending_action {
        state.clear_hover_preview();
        index.hover_set_by_browser = false;
        match action {
            BrowserAction::ApplySet(set_id) => {
                let preset = build_set_preset(catalog, set_id);
                state.apply_set(set_id, Some(preset));
            }
            BrowserAction::ApplyNpc(npc_id) => {
                let preset = build_npc_preset(catalog, npc_id);
                state.apply_npc(npc_id, Some(preset));
            }
            BrowserAction::EquipItem(slot, item_id) => {
                state.equip_slot(slot, item_id);
            }
            BrowserAction::SetDye(slot, dye_id) => {
                state.set_dye(slot, dye_id);
            }
            BrowserAction::SetCrystal(slot, crystal_id) => {
                state.set_crystal(slot, crystal_id);
            }
            BrowserAction::SetTuning(slot, tuning_id) => {
                state.set_tuning(slot, tuning_id);
            }
        }
        changed = true;
    } else if any_hovered {
        if let Some(ov) = pending_hover {
            if state.hover_preview() != &ov {
                state.set_hover_preview(ov);
                changed = true;
            }
            index.hover_set_by_browser = true;
        }
    } else if index.hover_set_by_browser {
        state.clear_hover_preview();
        index.hover_set_by_browser = false;
        changed = true;
    }

    changed
}

enum BrowserAction {
    ApplySet(u64),
    ApplyNpc(u64),
    EquipItem(OutfitSlot, u64),
    SetDye(OutfitSlot, u64),
    SetCrystal(OutfitSlot, u64),
    SetTuning(OutfitSlot, u64),
}

fn show_tint_combo(ui: &mut egui::Ui, tint: &mut Option<String>) {
    let current = tint.clone().unwrap_or_default();
    let label = if current.is_empty() {
        "All Tints"
    } else {
        current.as_str()
    };
    egui::ComboBox::from_id_salt("browser_tint_combo")
        .selected_text(label)
        .width(100.0)
        .show_ui(ui, |ui| {
            if ui.selectable_label(current.is_empty(), "All Tints").clicked() {
                *tint = None;
            }
            for family in TINT_FAMILIES {
                if ui.selectable_label(current == family, family).clicked() {
                    *tint = Some(family.to_string());
                }
            }
        });
}

fn draw_browser_row(
    ui: &mut egui::Ui,
    texture: Option<&egui::TextureHandle>,
    title: &str,
    subtitle: &str,
    selected: bool,
) -> egui::Response {
    let desired = egui::vec2(ui.available_width().max(120.0), 44.0);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.visuals();
        let bg = if selected {
            visuals.selection.bg_fill
        } else if response.hovered() {
            visuals.widgets.hovered.bg_fill
        } else {
            egui::Color32::TRANSPARENT
        };
        if bg != egui::Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, 4.0, bg);
        }

        let thumb_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 4.0, rect.top() + 2.0),
            egui::vec2(THUMB_SIDE, THUMB_SIDE),
        );
        if let Some(tex) = texture {
            ui.painter().image(
                tex.id(),
                thumb_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            ui.painter()
                .rect_filled(thumb_rect, 3.0, visuals.faint_bg_color);
        }

        let text_left = thumb_rect.right() + 8.0;
        let text_width = (rect.right() - text_left - 4.0).max(40.0);
        let title_pos = egui::pos2(text_left, rect.top() + 4.0);
        let sub_pos = egui::pos2(text_left, rect.top() + 23.0);

        let title_color = if selected {
            visuals.selection.stroke.color
        } else {
            visuals.text_color()
        };
        let sub_color = visuals.weak_text_color();

        let title_galley = ui.painter().layout(
            title.to_string(),
            egui::FontId::proportional(13.5),
            title_color,
            text_width,
        );
        ui.painter().galley(title_pos, title_galley, title_color);

        let sub_galley = ui.painter().layout(
            subtitle.to_string(),
            egui::FontId::proportional(11.0),
            sub_color,
            text_width,
        );
        ui.painter().galley(sub_pos, sub_galley, sub_color);
    }
    response
}
