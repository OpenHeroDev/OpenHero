//! Persistent shared `ItemCatalog` scanned once from `itm.*` GOM records
//! using [`FieldCursor`].
//!
//! Indexes compact item metadata into `(level_band, base_quality, category)`
//! buckets for world-drop loot tables, vendor stock reconstruction, crafting
//! materials, companion gifts, and wardrobe lookups, and caches the compiled
//! binary index in `crates/store` keyed by `(install_fingerprint,
//! profile_fingerprint)`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use fmt_swtor::gom::fields::FieldCursor;
use fmt_swtor::gom::known::{
    CBT_WEAPON_SPEC, ITM_APPEARANCE_SPEC, ITM_ARMOR_SPEC, ITM_BASE_LEVEL, ITM_BASE_QUALITY,
    ITM_BINDING_RULE, ITM_CONSUMABLE_TYPE, ITM_ICON, ITM_MINIMUM_LEVEL, ITM_SLOT_TYPES,
    ITM_STACK_SIZE, ITM_VALUE,
};
use fmt_swtor::gom::{Node, bucket, pack, prototype};
use store::{Key, Store};
use tor_vfs::Install;

/// Store kind for serialized [`ItemCatalog`] caches.
pub const ITEM_CATALOG_STORE_KIND: &str = "item_catalog-v1";

/// Maximum number of decompressed `PBUK` buckets kept in the bounded cache.
pub const MAX_CACHED_BUCKETS: usize = 32;

/// `itmBindingRule` enum value for Bind on Pickup (BoP).
pub const BINDING_RULE_BOP: u8 = 4;

/// `itmBaseQuality` value for Cheap / Grey trash items.
pub const QUALITY_CHEAP: u8 = 1;

const MAGIC: &[u8; 4] = b"OHIC";
const FORMAT_VERSION: u32 = 1;

/// World-drop and economy item category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum ItemCategory {
    TrashJunk = 0,
    MedpacStim = 1,
    Armor = 2,
    Weapon = 3,
    ModEnhancement = 4,
    CompanionGift = 5,
    CraftingMat = 6,
}

impl ItemCategory {
    pub const ALL: [Self; 7] = [
        Self::TrashJunk,
        Self::MedpacStim,
        Self::Armor,
        Self::Weapon,
        Self::ModEnhancement,
        Self::CompanionGift,
        Self::CraftingMat,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TrashJunk => "trash_junk",
            Self::MedpacStim => "medpac_stim",
            Self::Armor => "armor",
            Self::Weapon => "weapon",
            Self::ModEnhancement => "mod_enhancement",
            Self::CompanionGift => "companion_gift",
            Self::CraftingMat => "crafting_mat",
        }
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::TrashJunk),
            1 => Some(Self::MedpacStim),
            2 => Some(Self::Armor),
            3 => Some(Self::Weapon),
            4 => Some(Self::ModEnhancement),
            5 => Some(Self::CompanionGift),
            6 => Some(Self::CraftingMat),
            _ => None,
        }
    }
}

/// Maps an item level (`1..=80`) into a 5-level bucket band (`0..=15`).
pub fn level_band(level: u16) -> u8 {
    let clamped = level.clamp(1, 80);
    ((clamped - 1) / 5) as u8
}

/// Bounded LRU cache of raw `PBUK` bucket bytes so sequential scans never
/// pin unbounded bucket data in memory.
#[derive(Default)]
struct BoundedBucketCache {
    entries: HashMap<u64, Arc<[u8]>>,
    order: VecDeque<u64>,
}

impl BoundedBucketCache {
    fn get_or_read(&mut self, install: &Install, hash: u64) -> Option<Arc<[u8]>> {
        if let Some(bytes) = self.entries.get(&hash) {
            return Some(Arc::clone(bytes));
        }
        let raw = install.read_hash(hash)?.ok()?;
        let arc: Arc<[u8]> = raw.into_owned().into();
        if self.entries.len() >= MAX_CACHED_BUCKETS
            && let Some(evict) = self.order.pop_front()
        {
            self.entries.remove(&evict);
        }
        self.entries.insert(hash, Arc::clone(&arc));
        self.order.push_back(hash);
        Some(arc)
    }
}

/// Compact item descriptor extracted from an `itm.*` GOM record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemCatalogEntry {
    pub id: u64,
    pub fqn: String,
    pub level: u16,
    pub quality: u8,
    pub binding_rule: u8,
    pub value: u32,
    pub slot_types: Vec<i32>,
    pub armor_spec: Option<i64>,
    pub weapon_spec: Option<u64>,
    pub appearance_spec: Option<u64>,
    pub icon: String,
    pub category: Option<ItemCategory>,
    pub level_band: u8,
    pub world_drop_eligible: bool,
}

/// Shared, persistent index of `itm.*` prototypes bucketed by
/// `(level_band, base_quality, category)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemCatalog {
    pub entries: Vec<ItemCatalogEntry>,
    by_id: HashMap<u64, u32>,
    by_fqn: HashMap<String, u32>,
    buckets: BTreeMap<(u8, u8, ItemCategory), Vec<u32>>,
}

/// The catalog that is in memory, and the files it was read from.
struct Held {
    files: String,
    catalog: Weak<ItemCatalog>,
}

impl Held {
    /// The catalog of `files`. `read` makes it when nobody holds it any more.
    fn get(
        &mut self,
        files: String,
        read: impl FnOnce() -> Result<ItemCatalog, String>,
    ) -> Result<Arc<ItemCatalog>, String> {
        if self.files == files
            && let Some(catalog) = self.catalog.upgrade()
        {
            return Ok(catalog);
        }
        let catalog = Arc::new(read()?);
        self.catalog = Arc::downgrade(&catalog);
        self.files = files;
        Ok(catalog)
    }
}

impl ItemCatalog {
    /// The catalog of `install`, as [`Self::load_or_build_default`] gives it.
    /// Everyone who asks gets the same one, and it stays in memory for as long
    /// as somebody holds it. Reading it takes long enough to hold a frame up,
    /// so a worker should be the first to ask. Whoever asks in the meantime
    /// waits for it.
    pub fn shared(install: &Install) -> Result<Arc<Self>, String> {
        static HELD: Mutex<Held> = Mutex::new(Held {
            files: String::new(),
            catalog: Weak::new(),
        });
        HELD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(install.manifest(), || {
                Self::load_or_build_default(install, "default")
            })
    }

    /// Loads the compiled catalog from `store` for `(install_fingerprint,
    /// profile_fingerprint)`, or builds it in a single `FieldCursor` pass and
    /// persists it to `store`.
    pub fn load_or_build(
        install: &Install,
        store: &Store,
        profile_fingerprint: &str,
    ) -> Result<Self, String> {
        let install_fingerprint = install.manifest();
        let key = Key::for_profile(
            ITEM_CATALOG_STORE_KIND,
            &install_fingerprint,
            profile_fingerprint,
        );
        if let Some(bytes) = store.get(ITEM_CATALOG_STORE_KIND, &key)
            && let Ok(catalog) = Self::from_bytes(&bytes)
        {
            return Ok(catalog);
        }
        let catalog = Self::build(install)?;
        let bytes = catalog.to_bytes();
        let _ = store.put(ITEM_CATALOG_STORE_KIND, &key, &bytes);
        Ok(catalog)
    }

    /// Loads via the default environment [`Store::open`], falling back to an
    /// uncached [`Self::build`] when no store directory is configured.
    pub fn load_or_build_default(
        install: &Install,
        profile_fingerprint: &str,
    ) -> Result<Self, String> {
        match Store::open() {
            Some(store) => Self::load_or_build(install, &store, profile_fingerprint),
            None => Self::build(install),
        }
    }

    /// Scans all `itm.*` prototypes in `install` once using [`FieldCursor`].
    pub fn build(install: &Install) -> Result<Self, String> {
        let (proto_hashes, bucket_hashes) = discover_sources(install);
        let mut catalog = Self::default();
        let mut slot_buf = Vec::new();
        let mut bucket_cache = BoundedBucketCache::default();

        for hash in proto_hashes {
            let Some(Ok(bytes)) = install.read_hash(hash) else {
                continue;
            };
            let Ok(node) = prototype::read(&bytes) else {
                continue;
            };
            if node.kind() != "itm" {
                continue;
            }
            if let Some(entry) = scan_item_with_override(install, &node, &mut slot_buf) {
                catalog.insert_entry(entry);
            }
        }

        for hash in bucket_hashes {
            let Some(bytes) = bucket_cache.get_or_read(install, hash) else {
                continue;
            };
            let Ok(nodes) = bucket::read(&bytes) else {
                continue;
            };
            for node in nodes {
                if node.kind() != "itm" {
                    continue;
                }
                if let Some(entry) = scan_item_with_override(install, &node, &mut slot_buf) {
                    catalog.insert_entry(entry);
                }
            }
        }

        Ok(catalog)
    }

    /// Inserts one already-extracted item entry and updates lookup and bucket indices.
    pub fn insert_entry(&mut self, entry: ItemCatalogEntry) {
        if self.by_id.contains_key(&entry.id) {
            return;
        }
        let idx = self.entries.len() as u32;
        if entry.world_drop_eligible
            && let Some(cat) = entry.category
        {
            self.buckets
                .entry((entry.level_band, entry.quality, cat))
                .or_default()
                .push(idx);
        }
        self.by_id.insert(entry.id, idx);
        self.by_fqn.insert(entry.fqn.clone(), idx);
        self.entries.push(entry);
    }

    /// Looks up an item by its GOM object ID.
    pub fn get(&self, id: u64) -> Option<&ItemCatalogEntry> {
        self.by_id
            .get(&id)
            .and_then(|&idx| self.entries.get(idx as usize))
    }

    /// Looks up an item by its FQN (`itm....`).
    pub fn get_by_fqn(&self, fqn: &str) -> Option<&ItemCatalogEntry> {
        self.by_fqn
            .get(fqn)
            .and_then(|&idx| self.entries.get(idx as usize))
    }

    /// Returns an item by dense catalog index.
    pub fn entry(&self, idx: u32) -> Option<&ItemCatalogEntry> {
        self.entries.get(idx as usize)
    }

    /// Returns the dense entry indices in `(level_band, base_quality, category)`.
    pub fn bucket(&self, level_band: u8, base_quality: u8, category: ItemCategory) -> &[u32] {
        self.buckets
            .get(&(level_band, base_quality, category))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Iterates over eligible world-drop items in `(level_band, base_quality, category)`.
    pub fn bucket_items(
        &self,
        level_band: u8,
        base_quality: u8,
        category: ItemCategory,
    ) -> impl Iterator<Item = &ItemCatalogEntry> {
        self.bucket(level_band, base_quality, category)
            .iter()
            .filter_map(|&idx| self.entries.get(idx as usize))
    }

    /// Iterates over entries whose FQN starts with `prefix` (for example zone or
    /// flashpoint boss pools such as `itm.fp.esseles.`).
    pub fn entries_with_prefix<'a>(
        &'a self,
        prefix: &'a str,
    ) -> impl Iterator<Item = &'a ItemCatalogEntry> {
        self.entries
            .iter()
            .filter(move |e| e.fqn.starts_with(prefix))
    }

    /// Number of non-empty `(level_band, base_quality, category)` buckets.
    pub fn bucket_count(&self) -> usize {
        self.buckets.len()
    }

    /// Number of items eligible for random world drops.
    pub fn world_drop_count(&self) -> usize {
        self.buckets.values().map(Vec::len).sum()
    }

    /// Serializes the catalog into a compact versioned binary blob for `crates/store`.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.entries.len() * 64 + 16);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for entry in &self.entries {
            out.extend_from_slice(&entry.id.to_le_bytes());
            write_str(&mut out, &entry.fqn);
            out.extend_from_slice(&entry.level.to_le_bytes());
            out.push(entry.quality);
            out.push(entry.binding_rule);
            out.extend_from_slice(&entry.value.to_le_bytes());
            out.extend_from_slice(&(entry.slot_types.len() as u16).to_le_bytes());
            for &s in &entry.slot_types {
                out.extend_from_slice(&s.to_le_bytes());
            }
            write_opt_i64(&mut out, entry.armor_spec);
            write_opt_u64(&mut out, entry.weapon_spec);
            write_opt_u64(&mut out, entry.appearance_spec);
            write_str(&mut out, &entry.icon);
            out.push(entry.category.map_or(u8::MAX, |c| c as u8));
            out.push(entry.level_band);
            out.push(u8::from(entry.world_drop_eligible));
        }
        out
    }

    /// Deserializes a catalog previously written by [`Self::to_bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut r = ByteReader { b: bytes, at: 0 };
        if r.take(4)? != MAGIC {
            return Err("invalid ItemCatalog magic".to_string());
        }
        let version = r.u32()?;
        if version != FORMAT_VERSION {
            return Err(format!("unsupported ItemCatalog version {version}"));
        }
        let count = r.u32()? as usize;
        let mut catalog = Self {
            entries: Vec::with_capacity(count),
            by_id: HashMap::with_capacity(count),
            by_fqn: HashMap::with_capacity(count),
            buckets: BTreeMap::new(),
        };
        for _ in 0..count {
            let id = r.u64()?;
            let fqn = r.str()?;
            let level = r.u16()?;
            let quality = r.u8()?;
            let binding_rule = r.u8()?;
            let value = r.u32()?;
            let slot_count = r.u16()? as usize;
            let mut slot_types = Vec::with_capacity(slot_count);
            for _ in 0..slot_count {
                slot_types.push(r.i32()?);
            }
            let armor_spec = r.opt_i64()?;
            let weapon_spec = r.opt_u64()?;
            let appearance_spec = r.opt_u64()?;
            let icon = r.str()?;
            let category = match r.u8()? {
                u8::MAX => None,
                v => ItemCategory::from_u8(v),
            };
            let level_band = r.u8()?;
            let world_drop_eligible = r.u8()? != 0;
            catalog.insert_entry(ItemCatalogEntry {
                id,
                fqn,
                level,
                quality,
                binding_rule,
                value,
                slot_types,
                armor_spec,
                weapon_spec,
                appearance_spec,
                icon,
                category,
                level_band,
                world_drop_eligible,
            });
        }
        if r.at != bytes.len() {
            return Err("trailing bytes in ItemCatalog".to_string());
        }
        Ok(catalog)
    }
}

fn scan_item_with_override(
    install: &Install,
    node: &Node<'_>,
    slot_buf: &mut Vec<i64>,
) -> Option<ItemCatalogEntry> {
    if install.has_node_overrides()
        && let Some(res) = install.read_node_override(node.name)
    {
        let ov_bytes = res.ok()?;
        let ov_node = if ov_bytes.starts_with(prototype::MAGIC) {
            let mut parsed = prototype::read(&ov_bytes).ok()?;
            parsed.id = node.id;
            parsed.name = node.name;
            parsed
        } else {
            Node {
                id: node.id,
                name: node.name,
                raw: &ov_bytes,
                compressed: true,
                layout: Some((0, 0)),
            }
        };
        return scan_item_node(&ov_node, slot_buf);
    }
    scan_item_node(node, slot_buf)
}

/// Scans one `itm.*` GOM node using [`FieldCursor`], reading only the fields
/// required for bucketing, loot/vendor evaluation, and wardrobe linking.
pub fn scan_item_node(node: &Node<'_>, slot_buf: &mut Vec<i64>) -> Option<ItemCatalogEntry> {
    let (data_at, header_ids) = node.layout?;
    let stream = node.stream_cow().ok()?;
    let mut cursor = FieldCursor::new(&stream, data_at, header_ids).ok()?;

    let mut base_level: Option<i64> = None;
    let mut minimum_level: Option<i64> = None;
    let mut base_quality: Option<i64> = None;
    let mut binding_rule: Option<i64> = None;
    let mut value: Option<i64> = None;
    let mut armor_spec: Option<i64> = None;
    let mut weapon_spec: Option<u64> = None;
    let mut appearance_spec: Option<u64> = None;
    let mut consumable_type: Option<i64> = None;
    let mut stack_size: Option<i64> = None;
    let mut icon = String::new();
    slot_buf.clear();

    while let Some(field) = cursor.next_field().ok()? {
        match field.id {
            ITM_BASE_LEVEL => base_level = field.as_int(),
            ITM_MINIMUM_LEVEL => minimum_level = field.as_int(),
            ITM_BASE_QUALITY => base_quality = field.as_int(),
            ITM_BINDING_RULE => binding_rule = field.as_int(),
            ITM_VALUE => value = field.as_int(),
            ITM_SLOT_TYPES => {
                let _ = field.read_int_list(slot_buf);
            }
            ITM_ARMOR_SPEC => armor_spec = field.as_int(),
            CBT_WEAPON_SPEC => weapon_spec = field.as_ref_id(),
            ITM_APPEARANCE_SPEC => appearance_spec = field.as_ref_id(),
            ITM_ICON => {
                if let Some(s) = field.as_str_lossy() {
                    icon = s.into_owned();
                }
            }
            ITM_CONSUMABLE_TYPE => consumable_type = field.as_int(),
            ITM_STACK_SIZE => stack_size = field.as_int(),
            _ => {}
        }
    }

    let level = minimum_level
        .or(base_level)
        .unwrap_or(1)
        .clamp(1, u16::MAX as i64) as u16;
    let quality = base_quality.unwrap_or(1).clamp(0, u8::MAX as i64) as u8;
    let binding_rule = binding_rule.unwrap_or(0).clamp(0, u8::MAX as i64) as u8;
    let value = value.unwrap_or(0).clamp(0, u32::MAX as i64) as u32;
    let slot_types: Vec<i32> = slot_buf.iter().map(|&v| v as i32).collect();

    let category = classify_category(
        node.name,
        quality,
        &slot_types,
        armor_spec,
        weapon_spec,
        consumable_type,
        stack_size,
    );
    let world_drop_eligible =
        category.is_some() && !is_excluded_from_world_drops(node.name, binding_rule);

    Some(ItemCatalogEntry {
        id: node.id,
        fqn: node.name.to_string(),
        level,
        quality,
        binding_rule,
        value,
        slot_types,
        armor_spec,
        weapon_spec,
        appearance_spec,
        icon,
        category,
        level_band: level_band(level),
        world_drop_eligible,
    })
}

/// Returns `true` when an item must never appear in random world-drop buckets:
/// Cartel Market (`mtx.*` / `cm.*`), dev/test items, and BoP or quest items.
pub fn is_excluded_from_world_drops(fqn: &str, binding_rule: u8) -> bool {
    let lower = fqn.to_ascii_lowercase();
    if lower.starts_with("mtx.")
        || lower.starts_with("cm.")
        || lower.starts_with("itm.mtx.")
        || lower.starts_with("itm.cm.")
        || lower.contains(".mtx.")
        || lower.contains(".cm.")
        || lower.contains(".cartel.")
    {
        return true;
    }
    if lower.starts_with("itm.test.")
        || lower.starts_with("itm.dev.")
        || lower.starts_with("itm.gm.")
        || lower.contains(".test.")
        || lower.contains(".dev.")
        || lower.contains(".debug.")
        || lower.contains(".qa.")
        || lower.contains(".template.")
        || lower.contains(".placeholder.")
    {
        return true;
    }
    if binding_rule == BINDING_RULE_BOP {
        return true;
    }
    if lower.starts_with("itm.gen.quest.")
        || lower.contains(".qst.")
        || lower.contains(".quest.")
        || lower.contains(".mission.")
    {
        return true;
    }
    false
}

/// Classifies an `itm.*` record into one of the seven economy/loot categories.
pub fn classify_category(
    fqn: &str,
    quality: u8,
    slot_types: &[i32],
    armor_spec: Option<i64>,
    weapon_spec: Option<u64>,
    consumable_type: Option<i64>,
    stack_size: Option<i64>,
) -> Option<ItemCategory> {
    let lower = fqn.to_ascii_lowercase();

    if quality <= QUALITY_CHEAP
        || lower.starts_with("itm.loot.global.junk.")
        || lower.contains(".junk.")
        || lower.contains(".trash.")
    {
        return Some(ItemCategory::TrashJunk);
    }

    if lower.contains(".gift.")
        || lower.contains(".companion_gift")
        || lower.starts_with("itm.gift.")
        || lower.starts_with("itm.comp.gift.")
    {
        return Some(ItemCategory::CompanionGift);
    }

    if lower.starts_with("itm.craft.")
        || lower.starts_with("itm.mat.")
        || lower.starts_with("itm.crew.")
        || lower.contains(".crafting.")
        || lower.contains(".material.")
        || lower.contains(".scavenging.")
        || lower.contains(".archaeology.")
        || lower.contains(".bioanalysis.")
        || lower.contains(".slicing.")
        || lower.contains(".underworld_trading.")
        || lower.contains(".treasure_hunting.")
        || lower.contains(".diplomacy.")
        || lower.contains(".investigation.")
    {
        return Some(ItemCategory::CraftingMat);
    }

    if lower.contains(".medpac")
        || lower.contains(".stim")
        || lower.contains(".adrenal")
        || lower.starts_with("itm.consumable.")
        || lower.starts_with("itm.med.")
        || (consumable_type.is_some() && stack_size.unwrap_or(1) > 1)
    {
        return Some(ItemCategory::MedpacStim);
    }

    if lower.starts_with("itm.mod.")
        || lower.contains(".mod.")
        || lower.contains(".enhancement.")
        || lower.contains(".armoring.")
        || lower.contains(".barrel.")
        || lower.contains(".hilt.")
        || lower.contains(".crystal.")
        || lower.contains(".augment.")
        || slot_types.iter().any(|&s| matches!(s, 17..=24 | 30..=33))
    {
        return Some(ItemCategory::ModEnhancement);
    }

    if weapon_spec.is_some()
        || slot_types
            .iter()
            .any(|&s| matches!(s, 3 | 4 | 29 | 34 | 35 | 38 | 39 | 40 | 50))
        || lower.contains(".weapon.")
        || lower.contains(".blaster")
        || lower.contains(".lightsaber")
        || lower.contains(".polesaber")
        || lower.contains(".vibroblade")
        || lower.contains(".rifle")
        || lower.contains(".cannon")
    {
        return Some(ItemCategory::Weapon);
    }

    if armor_spec.is_some()
        || slot_types
            .iter()
            .any(|&s| matches!(s, 1 | 2 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14))
        || lower.contains(".armor.")
    {
        return Some(ItemCategory::Armor);
    }

    None
}

fn discover_sources(install: &Install) -> (Vec<u64>, Vec<u64>) {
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

fn write_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn write_opt_i64(out: &mut Vec<u8>, v: Option<i64>) {
    match v {
        Some(n) => {
            out.push(1);
            out.extend_from_slice(&n.to_le_bytes());
        }
        None => out.push(0),
    }
}

fn write_opt_u64(out: &mut Vec<u8>, v: Option<u64>) {
    match v {
        Some(n) => {
            out.push(1);
            out.extend_from_slice(&n.to_le_bytes());
        }
        None => out.push(0),
    }
}

struct ByteReader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> ByteReader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let slice = self
            .b
            .get(self.at..self.at + n)
            .ok_or_else(|| format!("unexpected EOF at {}", self.at))?;
        self.at += n;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    fn opt_i64(&mut self) -> Result<Option<i64>, String> {
        match self.u8()? {
            0 => Ok(None),
            _ => Ok(Some(self.i64()?)),
        }
    }

    fn opt_u64(&mut self) -> Result<Option<u64>, String> {
        match self.u8()? {
            0 => Ok(None),
            _ => Ok(Some(self.u64()?)),
        }
    }

    fn str(&mut self) -> Result<String, String> {
        let len = self.u32()? as usize;
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn push_varint_u64(out: &mut Vec<u8>, v: u64) {
        if v < 0xc0 {
            out.push(v as u8);
        } else {
            let bytes = v.to_be_bytes();
            let first = bytes.iter().position(|&b| b != 0).unwrap_or(7);
            let slice = &bytes[first..];
            out.push(0xc7 + slice.len() as u8);
            out.extend_from_slice(slice);
        }
    }

    fn push_varint_i64(out: &mut Vec<u8>, v: i64) {
        if v >= 0 {
            push_varint_u64(out, v as u64);
        } else {
            let mag = v.wrapping_neg() as u64;
            let bytes = mag.to_be_bytes();
            let first = bytes.iter().position(|&b| b != 0).unwrap_or(7);
            let slice = &bytes[first..];
            out.push(0xbf + slice.len() as u8);
            out.extend_from_slice(slice);
        }
    }

    fn encode_item_stream(fields: &[(u64, u8, Vec<u8>)]) -> Vec<u8> {
        let mut sorted: Vec<_> = fields.to_vec();
        sorted.sort_by_key(|(id, _, _)| *id);
        let mut stream = Vec::new();
        stream.push(1); // class
        push_varint_u64(&mut stream, sorted.len() as u64);
        let mut prev_id = 0u64;
        for (id, kind, val_bytes) in sorted {
            push_varint_u64(&mut stream, id - prev_id);
            prev_id = id;
            stream.push(kind);
            stream.extend_from_slice(&val_bytes);
        }
        stream
    }

    fn enc_int(v: i64) -> Vec<u8> {
        let mut b = Vec::new();
        push_varint_i64(&mut b, v);
        b
    }

    fn enc_ref(v: u64) -> Vec<u8> {
        let mut b = Vec::new();
        push_varint_u64(&mut b, v);
        b
    }

    fn enc_str(s: &str) -> Vec<u8> {
        let mut b = Vec::new();
        push_varint_u64(&mut b, s.len() as u64);
        b.extend_from_slice(s.as_bytes());
        b
    }

    fn enc_int_list(vals: &[i64]) -> Vec<u8> {
        let mut b = Vec::new();
        b.push(2); // element kind = int
        push_varint_u64(&mut b, vals.len() as u64);
        push_varint_u64(&mut b, vals.len() as u64);
        for (i, &v) in vals.iter().enumerate() {
            push_varint_u64(&mut b, i as u64);
            push_varint_i64(&mut b, v);
        }
        b
    }

    fn scan_synthetic(id: u64, fqn: &str, fields: &[(u64, u8, Vec<u8>)]) -> ItemCatalogEntry {
        let stream = encode_item_stream(fields);
        let node = Node {
            id,
            name: fqn,
            raw: &stream,
            compressed: false,
            layout: Some((0, 0)),
        };
        let mut buf = Vec::new();
        scan_item_node(&node, &mut buf).unwrap()
    }

    #[test]
    fn classifies_all_seven_categories_and_buckets() {
        let mut cat = ItemCatalog::default();

        // 1. TrashJunk (quality 1)
        cat.insert_entry(scan_synthetic(
            1,
            "itm.loot.global.junk.beastclaws.level_005",
            &[
                (ITM_BASE_LEVEL, 2, enc_int(5)),
                (ITM_BASE_QUALITY, 5, enc_int(1)),
                (ITM_BINDING_RULE, 5, enc_int(2)),
                (ITM_VALUE, 2, enc_int(12)),
            ],
        ));
        // 2. MedpacStim
        cat.insert_entry(scan_synthetic(
            2,
            "itm.medpac.basic.level_007",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(7)),
                (ITM_BASE_QUALITY, 5, enc_int(2)),
                (ITM_BINDING_RULE, 5, enc_int(2)),
                (ITM_CONSUMABLE_TYPE, 5, enc_int(2)),
                (ITM_STACK_SIZE, 2, enc_int(20)),
                (ITM_ICON, 6, enc_str("icon_medpac")),
            ],
        ));
        // 3. Armor
        cat.insert_entry(scan_synthetic(
            3,
            "itm.eq.random.chest.light.premium.level_012",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(12)),
                (ITM_BASE_QUALITY, 5, enc_int(3)),
                (ITM_BINDING_RULE, 5, enc_int(3)),
                (ITM_SLOT_TYPES, 7, enc_int_list(&[7])),
                (ITM_ARMOR_SPEC, 2, enc_int(5_763_611_092_890_301_551)),
                (ITM_APPEARANCE_SPEC, 1, enc_ref(0xE000_0000_0000_1234)),
            ],
        ));
        // 4. Weapon
        cat.insert_entry(scan_synthetic(
            4,
            "itm.eq.random.blaster.prototype.level_018",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(18)),
                (ITM_BASE_QUALITY, 5, enc_int(4)),
                (ITM_BINDING_RULE, 5, enc_int(3)),
                (ITM_SLOT_TYPES, 7, enc_int_list(&[3])),
                (CBT_WEAPON_SPEC, 1, enc_ref(0xE000_0000_0000_5678)),
            ],
        ));
        // 5. ModEnhancement
        cat.insert_entry(scan_synthetic(
            5,
            "itm.mod.armoring.resolve.level_022",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(22)),
                (ITM_BASE_QUALITY, 5, enc_int(3)),
                (ITM_BINDING_RULE, 5, enc_int(2)),
            ],
        ));
        // 6. CompanionGift
        cat.insert_entry(scan_synthetic(
            6,
            "itm.gift.republic_memorabilia.rank_1",
            &[
                (ITM_BASE_LEVEL, 2, enc_int(10)),
                (ITM_BASE_QUALITY, 5, enc_int(3)),
                (ITM_BINDING_RULE, 5, enc_int(2)),
            ],
        ));
        // 7. CraftingMat
        cat.insert_entry(scan_synthetic(
            7,
            "itm.craft.scavenging.desh.grade_1",
            &[
                (ITM_BASE_LEVEL, 2, enc_int(1)),
                (ITM_BASE_QUALITY, 5, enc_int(2)),
                (ITM_BINDING_RULE, 5, enc_int(2)),
            ],
        ));

        assert_eq!(cat.world_drop_count(), 7);
        assert_eq!(cat.bucket(0, 1, ItemCategory::TrashJunk), &[0]);
        assert_eq!(cat.bucket(1, 2, ItemCategory::MedpacStim), &[1]);
        assert_eq!(cat.bucket(2, 3, ItemCategory::Armor), &[2]);
        assert_eq!(cat.bucket(3, 4, ItemCategory::Weapon), &[3]);
        assert_eq!(cat.bucket(4, 3, ItemCategory::ModEnhancement), &[4]);
        assert_eq!(cat.bucket(1, 3, ItemCategory::CompanionGift), &[5]);
        assert_eq!(cat.bucket(0, 2, ItemCategory::CraftingMat), &[6]);
        assert_eq!(cat.get(2).unwrap().icon, "icon_medpac");
        assert_eq!(
            cat.get(3).unwrap().appearance_spec,
            Some(0xE000_0000_0000_1234)
        );
    }

    #[test]
    fn excludes_cartel_market_dev_and_bop_quest_items_from_world_drops() {
        let mut cat = ItemCatalog::default();

        // Cartel Market (`mtx.*` / `cm.*`)
        cat.insert_entry(scan_synthetic(
            10,
            "itm.mtx.armor.tulak_hord.chest",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(1)),
                (ITM_BASE_QUALITY, 5, enc_int(5)),
                (ITM_BINDING_RULE, 5, enc_int(3)),
                (ITM_SLOT_TYPES, 7, enc_int_list(&[7])),
            ],
        ));
        cat.insert_entry(scan_synthetic(
            11,
            "itm.cm.weapon.lightsaber",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(1)),
                (ITM_BASE_QUALITY, 5, enc_int(5)),
                (ITM_BINDING_RULE, 5, enc_int(3)),
                (ITM_SLOT_TYPES, 7, enc_int_list(&[3])),
            ],
        ));
        // Dev item
        cat.insert_entry(scan_synthetic(
            12,
            "itm.test.god_blaster",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(80)),
                (ITM_BASE_QUALITY, 5, enc_int(5)),
                (ITM_BINDING_RULE, 5, enc_int(2)),
                (ITM_SLOT_TYPES, 7, enc_int_list(&[3])),
            ],
        ));
        // BoP quest item
        cat.insert_entry(scan_synthetic(
            13,
            "itm.gen.quest.tython.holocron",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(1)),
                (ITM_BASE_QUALITY, 5, enc_int(3)),
                (ITM_BINDING_RULE, 5, enc_int(BINDING_RULE_BOP as i64)),
                (ITM_SLOT_TYPES, 7, enc_int_list(&[7])),
            ],
        ));
        // BoP raid/flashpoint item
        cat.insert_entry(scan_synthetic(
            14,
            "itm.fp.esseles.chest.prototype",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(10)),
                (ITM_BASE_QUALITY, 5, enc_int(4)),
                (ITM_BINDING_RULE, 5, enc_int(BINDING_RULE_BOP as i64)),
                (ITM_SLOT_TYPES, 7, enc_int_list(&[7])),
            ],
        ));
        // Eligible BoE world drop
        cat.insert_entry(scan_synthetic(
            15,
            "itm.eq.random.chest.heavy.premium.level_010",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(10)),
                (ITM_BASE_QUALITY, 5, enc_int(3)),
                (ITM_BINDING_RULE, 5, enc_int(3)),
                (ITM_SLOT_TYPES, 7, enc_int_list(&[7])),
            ],
        ));

        assert_eq!(cat.entries.len(), 6);
        assert_eq!(cat.world_drop_count(), 1);
        assert_eq!(cat.bucket(1, 3, ItemCategory::Armor), &[5]);
        assert!(cat.entries_with_prefix("itm.fp.esseles.").count() == 1);
    }

    #[test]
    fn everybody_gets_the_same_catalog_while_somebody_holds_it() {
        let reads = std::cell::Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            Ok(ItemCatalog::default())
        };
        let mut held = Held {
            files: String::new(),
            catalog: Weak::new(),
        };
        let first = held.get("one game".into(), read).unwrap();
        let second = held.get("one game".into(), read).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(reads.get(), 1);
        let other = held.get("another game".into(), read).unwrap();
        assert!(!Arc::ptr_eq(&first, &other));
        assert_eq!(reads.get(), 2);

        // Nobody holds it any more, so it is read again.
        drop(other);
        held.get("another game".into(), read).unwrap();
        assert_eq!(reads.get(), 3);
        // A game that cannot be read is tried again.
        for _ in 0..2 {
            let broken = held.get("a third".into(), || Err("no files".into()));
            assert_eq!(broken.unwrap_err(), "no files");
        }
    }

    #[test]
    fn store_cache_round_trip_and_fingerprint_keying() {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "openhero-item-catalog-test-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::at(&dir);

        let mut cat = ItemCatalog::default();
        cat.insert_entry(scan_synthetic(
            100,
            "itm.eq.random.chest.medium.premium.level_014",
            &[
                (ITM_MINIMUM_LEVEL, 2, enc_int(14)),
                (ITM_BASE_QUALITY, 5, enc_int(3)),
                (ITM_BINDING_RULE, 5, enc_int(3)),
                (ITM_VALUE, 2, enc_int(250)),
                (ITM_SLOT_TYPES, 7, enc_int_list(&[7])),
                (ITM_ARMOR_SPEC, 2, enc_int(589_686_270_506_543_030)),
                (ITM_ICON, 6, enc_str("icon_chest_01")),
            ],
        ));

        let key_a = Key::for_profile(ITEM_CATALOG_STORE_KIND, "install-v1", "profile-default");
        let key_b = Key::for_profile(ITEM_CATALOG_STORE_KIND, "install-v1", "profile-modded");
        store
            .put(ITEM_CATALOG_STORE_KIND, &key_a, &cat.to_bytes())
            .unwrap();

        let loaded_bytes = store.get(ITEM_CATALOG_STORE_KIND, &key_a).unwrap();
        let loaded = ItemCatalog::from_bytes(&loaded_bytes).unwrap();
        assert_eq!(loaded, cat);
        assert!(store.get(ITEM_CATALOG_STORE_KIND, &key_b).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
