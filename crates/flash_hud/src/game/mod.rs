//! What the HUD asks the game for, read from the install: the interface
//! movies and their pictures, the interface strings, the colour table and the
//! default window layout.
//!
//! Every interface movie is stored as `/resources/gfx/gfx_production/<name>.gfx`
//! and every picture as `/resources/gfx/gfx_production/bwa_uitexture_<n>.dds`.
//! The archives hash a lower-cased path, so a movie asked for as
//! `bwaui_textBox` is found the same as `bwaui_textbox`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use crate::convert::{self, Picture};

/// The folder that holds the interface movies and their pictures.
const GFX: &str = "/resources/gfx/gfx_production";
/// Scaleform's shared font library, holding all 16 of SWTOR's vector fonts
/// (`SWTOREuro`, `Trajan Pro 3`, `Franklin Gothic`, `Atkinson Hyperlegible`,
/// `R6D8 Mod` and `Aurek-Besh`) as `DefineFont3` tags.
pub const FONT_LIBRARY: &str = "/resources/gfx/fonts/swtor_fonts.gfx";

/// The GUI colour table, a game object named `guiColorTablePrototype`. The
/// 2026 install keeps it in bucket 699; another patch may move it, so the
/// other buckets are searched when it is not there.
const COLOUR_TABLE: &str = "guiColorTablePrototype";
const COLOUR_BUCKET: &str = "/resources/systemgenerated/buckets/699.bkt";
/// Its two maps share keys: one holds each colour's name, the other its hex.
const COLOUR_NAMES: u64 = 0x4000_000c_060d_4ffe;
const COLOUR_VALUES: u64 = 0x4000_000c_075d_0177;

mod images;
mod profiles;
mod strings;

pub(crate) use images::normalize_image_key;
pub use images::{
    DEFAULT_IMAGE_SIZE, ParsedImageAddress, builtin_rtt_default_size, decode_pvr, decode_tga,
    parse_image_address, resize, resolve_image_address,
};
use images::{decode_texture_rgba, detail_size};
pub use profiles::{
    MigrationKind, OptionValue, ProfileMigrationOp, ProfileOption, ProfileVersionMigration,
    SavedProfile, discover_profiles, find_swtor_settings_dir, migrate_profile_options,
    parse_default_profiles_xml, parse_profile, parse_profile_version_number,
    parse_profile_versions_xml,
};
use strings::translate_with;

/// Pictures the background worker has decoded, and the paths still waiting
/// for it.
#[derive(Default)]
struct PrefetchedImages {
    done: HashMap<String, Arc<Image>>,
    /// Icons pre-resized to SWTOR's default 52x52 slot size off the HUD thread.
    done_52: HashMap<String, Arc<Image>>,
    queued: std::collections::HashSet<String>,
}

/// How many pictures can wait for the prefetch worker at once.
const PREFETCH_QUEUE_LIMIT: usize = 512;
/// How many decoded pictures the prefetch cache keeps (about 30 MB at 128 by
/// 128, which most icon files are or are smaller than).
const PREFETCH_CACHE_LIMIT: usize = 512;

/// The install path an icon name or `img://` address names. A bare name such
/// as `forceleap` is an icon in `/resources/gfx/icons/`, which is how the HUD
/// builds its `img://` addresses.
fn icon_path(icon: &str) -> Option<String> {
    let icon = icon.trim();
    if icon.is_empty() {
        return None;
    }
    let address = if icon.starts_with("img://") {
        icon.to_string()
    } else if icon.contains('/') || icon.contains('.') {
        format!("img://{icon}")
    } else {
        format!("img://gfx/icons/{icon}.dds")
    };
    let parsed = resolve_image_address(&address)?;
    (!parsed.is_render_target && !parsed.path.is_empty()).then_some(parsed.path)
}

/// One background thread that reads and decodes `img://` pictures. It ends
/// when the last `GameData` drops its queue.
fn spawn_image_prefetch(
    install: Arc<tor_vfs::Install>,
    state: Arc<Mutex<PrefetchedImages>>,
) -> Option<std::sync::mpsc::Sender<String>> {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::Builder::new()
        .name("openhero-img-prefetch".into())
        .spawn(move || {
            let debug = std::env::var_os("OPENHERO_IMG_DEBUG").is_some();
            let mut decoded_count = 0usize;
            for path in rx {
                let bytes = install
                    .read(&format!("/resources/{path}"))
                    .and_then(|r| r.ok())
                    .map(|b| b.into_owned());
                if debug {
                    eprintln!(
                        "img prefetch {path}: {} bytes",
                        bytes.as_ref().map_or(0, |b| b.len())
                    );
                }
                let decoded = bytes.and_then(|b| decode_texture_rgba(&b, &path));
                let resized_52 = decoded.as_ref().and_then(|img| {
                    (img.width != 52 || img.height != 52).then(|| Arc::new(resize(img, 52, 52)))
                });
                let Ok(mut state) = state.lock() else { return };
                state.queued.remove(&path);
                if let Some(image) = decoded
                    && state.done.len() < PREFETCH_CACHE_LIMIT
                {
                    state.done.insert(path.clone(), Arc::new(image));
                    if let Some(img_52) = resized_52 {
                        state.done_52.insert(path, img_52);
                    }
                    decoded_count += 1;
                    if decoded_count.is_multiple_of(32) {
                        eprintln!(
                            "SWTOR HUD decoded {decoded_count} pictures ahead of the movie asking for them"
                        );
                    }
                }
            }
        })
        .ok()?;
    Some(tx)
}

/// How many decoded `img://` pictures `GameData::images` retains before
/// evicting the least recently used entry.
const IMAGE_CACHE_LIMIT: usize = 512;
const MOVIE_CACHE_LIMIT: usize = 64;
const PICTURE_CACHE_LIMIT: usize = 64;

struct LruCache<V> {
    limit: usize,
    entries: HashMap<String, (V, u64)>,
    tick: u64,
}

impl<V: Clone> LruCache<V> {
    fn new(limit: usize) -> Self {
        Self {
            limit: limit.max(1),
            entries: HashMap::new(),
            tick: 0,
        }
    }

    fn get(&mut self, key: &str) -> Option<V> {
        let entry = self.entries.get_mut(key)?;
        self.tick = self.tick.wrapping_add(1);
        entry.1 = self.tick;
        Some(entry.0.clone())
    }

    fn insert(&mut self, key: String, value: V) {
        if self.entries.len() >= self.limit
            && !self.entries.contains_key(&key)
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, last_used))| *last_used)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest);
        }
        self.tick = self.tick.wrapping_add(1);
        self.entries.insert(key, (value, self.tick));
    }

    fn remove(&mut self, key: &str) {
        self.entries.remove(key);
    }

    fn retain_keys(&mut self, mut pred: impl FnMut(&str) -> bool) {
        self.entries.retain(|k, _| pred(k));
    }

    fn trim_to(&mut self, max_entries: usize) {
        while self.entries.len() > max_entries {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, last_used))| *last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.entries.shrink_to_fit();
    }
}

pub struct GameData {
    install: Arc<tor_vfs::Install>,
    /// Pictures decoded ahead of the HUD asking for them, and the paths queued.
    prefetch: Arc<Mutex<PrefetchedImages>>,
    /// The prefetch worker's queue, made on the first request.
    prefetch_tx: Mutex<Option<std::sync::mpsc::Sender<String>>>,
    language: Mutex<String>,
    /// Custom SWF/GFX movies registered by the host or mod packages, keyed by lowercase stem.
    custom_movies: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    /// Custom raw assets (e.g. `.dds`, `.tga`, `.pvr`) keyed by lowercase normalized path.
    custom_assets: Mutex<HashMap<String, Arc<Vec<u8>>>>,
    pictures: Mutex<LruCache<Arc<Picture>>>,
    movies: Mutex<LruCache<Arc<Vec<u8>>>>,
    font_library_cache: OnceLock<Option<Arc<Vec<u8>>>>,
    swf_font_cache: OnceLock<Option<Arc<ruffle_core::SwfFontCache>>>,
    colour_table_cache: OnceLock<Vec<String>>,
    strings: Mutex<HashMap<String, Option<HashMap<u32, String>>>>,
    /// Base-size decoded `img://` pictures keyed by normalized asset path.
    base_images: Mutex<LruCache<Arc<Image>>>,
    /// Resized `img://` variants served to `BitmapData.loadBitmap`, keyed by normalized `path:w,h`.
    images: Mutex<LruCache<Arc<Image>>>,
    /// Live host-supplied render targets (`img://rtt_*`), keyed by lowercase
    /// base address (before `:w,h`).
    dynamic_images: Mutex<HashMap<String, Arc<Image>>>,
    /// The abilities the host has put on the HUD, by the id it gave each.
    abilities: Mutex<HashMap<u32, Arc<Ability>>>,
    /// Active buffs and debuffs shown in effect trays, by effect id.
    effects: Mutex<HashMap<u32, Effect>>,
    /// Active player and target cast bars, by HUD unit id, used to keep idle
    /// frame skipping at 60 fps while any cast bar is animating.
    casts: Mutex<HashMap<u32, Timer>>,
    /// Running cooldowns by timer id: when each ends, and its whole length.
    timers: Mutex<HashMap<u32, Timer>>,
    /// The player's global cooldown while it runs.
    gcd: Mutex<Option<Timer>>,
    /// Active missions shown in `MissionTracker` and `LogWindow`.
    missions: Mutex<Vec<Arc<crate::panels::MissionEntry>>>,
    /// Active area metadata for `HudWorldMap`.
    map_info: Mutex<crate::panels::MapInfo>,
    /// Player summary tooltips for `CharacterSheet` and portrait level.
    char_sheet: Mutex<crate::panels::CharacterSheetInfo>,
    /// Items indexed by slot/item id for `as.GetsItem`.
    items: Mutex<HashMap<u32, Arc<crate::panels::ItemEntry>>>,
    /// Per-item sell prices in credits for `getsItemCost`, keyed by item id.
    item_sell_values: Mutex<HashMap<u32, u32>>,
    /// Per-item armor type labels for `getsItemArmorType`, keyed by item id.
    item_armor_types: Mutex<HashMap<u32, String>>,
    /// Per-item `(shield_chance_percent, shield_absorb_percent)` for `getsItemStats`, keyed by item id.
    item_shield_stats: Mutex<HashMap<u32, (f64, f64)>>,
    /// Item IDs currently in the vendor buyback list for `getsItemIsBuyBack`.
    buyback_items: Mutex<HashSet<u32>>,
    /// Whether the Vendor window is currently open (`guiIsVendorEnabled`).
    vendor_open: AtomicBool,
    /// Currently equipped player gear (1-based slots `1..=15`) for `getsPlayerEquipmentSlots`.
    equipped_slots: Mutex<Vec<(u8, crate::panels::ItemEntry)>>,
    /// Codex categories and entries for `LogWindow` -> Codex tab.
    codex: Mutex<(
        Vec<crate::panels::CodexCategoryEntry>,
        Vec<crate::panels::CodexEntry>,
    )>,
    /// Available disciplines for the player's current class.
    disciplines: Mutex<Vec<crate::panels::DisciplineEntry>>,
    /// Currency tab entries for `getsGuiCurrency`.
    currencies: Mutex<Vec<crate::panels::CurrencyEntry>>,
    /// Companion HUD state (scoped per `GameData` instead of process-wide static).
    companion_state: RwLock<crate::ext::companion::CompanionHudState>,
    /// Alliance / Contact HUD state (scoped per `GameData` instead of process-wide static).
    alliance_state: RwLock<crate::ext::alliance::AllianceHudState>,
    /// The Collections window's categories and items, once the host has read
    /// them from the install.
    collections: Mutex<Option<Arc<crate::collections::Collections>>>,
    /// What the Collections window asked for last, for the count it asks for
    /// next.
    collection_query: Mutex<crate::collections::Query>,
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Disk cache path for a converted `.swf`, keyed by converter version (`v1`),
/// movie stem, raw `.gfx` byte length, 64-bit FNV-1a hash of the raw `.gfx`,
/// and a fingerprint of any referenced `.dds` atlases.
fn swf_cache_path(
    stem: &str,
    raw_gfx: &[u8],
    atlas_fingerprint: u64,
) -> Option<std::path::PathBuf> {
    if std::env::var("OPENHERO_NO_SWF_CACHE")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    {
        return None;
    }
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let hash = fnv1a_64(raw_gfx);
    Some(base.join("openhero").join("swf-v1").join(format!(
        "{stem}_{}_{hash:016x}_{atlas_fingerprint:016x}.swf",
        raw_gfx.len()
    )))
}

/// Scan tag `1009` entries in a Scaleform `.gfx` movie to collect referenced
/// external picture file names for cache invalidation.
fn collect_gfx_atlas_names(raw_gfx: &[u8]) -> Vec<String> {
    let Some(magic) = raw_gfx.get(..3) else {
        return Vec::new();
    };
    let Some(rest) = raw_gfx.get(8..) else {
        return Vec::new();
    };
    let owned;
    let body: &[u8] = match magic {
        b"CFX" | b"CWS" => {
            let Ok(v) = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(rest, 64 << 20)
            else {
                return Vec::new();
            };
            owned = v;
            &owned
        }
        b"GFX" | b"FWS" => rest,
        _ => return Vec::new(),
    };
    let Some(&first) = body.first() else {
        return Vec::new();
    };
    let nbits = usize::from(first >> 3);
    let mut at = (5 + 4 * nbits).div_ceil(8) + 4;
    if body.len() < at {
        return Vec::new();
    }
    let mut names = Vec::new();
    while at + 2 <= body.len() {
        let header = u16::from_le_bytes([body[at], body[at + 1]]);
        let code = header >> 6;
        let mut len = usize::from(header & 0x3f);
        let mut start = at + 2;
        if len == 0x3f {
            let Some(b) = body.get(start..start + 4).and_then(|s| s.try_into().ok()) else {
                break;
            };
            len = u32::from_le_bytes(b) as usize;
            start += 4;
        }
        let Some(end) = start.checked_add(len).filter(|&e| e <= body.len()) else {
            break;
        };
        if code == 1009 {
            let tag = &body[start..end];
            if let Some(&orig_len) = tag.get(10) {
                let name_at = 11 + usize::from(orig_len);
                if let Some(&name_len) = tag.get(name_at)
                    && let Some(name_bytes) =
                        tag.get(name_at + 1..name_at + 1 + usize::from(name_len))
                {
                    let name = String::from_utf8_lossy(name_bytes).to_ascii_lowercase();
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
        }
        at = end;
        if code == 0 {
            break;
        }
    }
    names.sort();
    names
}

/// A running timer: when it ends, and its whole length in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timer {
    pub ends: std::time::Instant,
    pub duration: f64,
}

impl Timer {
    /// Seconds left, never below 0.
    pub fn remaining(&self) -> f64 {
        self.ends
            .saturating_duration_since(std::time::Instant::now())
            .as_secs_f64()
    }
}

/// The number an ability asked for by its game name (`abl.…`) is kept
/// under: FNV-1a of the name, folded to 32 bits with the top bit set so it
/// never meets a slot's own small number.
pub fn fqn_ability_id(fqn: &str) -> u32 {
    let h = fqn.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    h | 0x8000_0000
}

/// One ability as the HUD asks about it via `as.GetsAbility`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ability {
    /// The icon's file name in `/resources/gfx/icons/`, without `.dds`,
    /// such as `forceleap`. It is the ability record's `ablIconSpec`.
    pub icon: String,
    /// The name shown in its tooltip.
    pub name: String,
    /// The tooltip body text from `str.abl` (variant 1).
    pub description: String,
    /// Required character level (`0` omits the level line).
    pub level: u32,
    /// Damage type label (for example `"Energy"` or `"Kinetic"`).
    pub damage_type: String,
    /// The global cooldown it triggers, in seconds; 0 when it is off the
    /// global cooldown. A slot shows the global cooldown's sweep only when
    /// this is above 0.
    pub gcd: f64,
    /// Cooldown duration in seconds (`0.0` when no cooldown).
    pub cooldown: f64,
    /// Charge recharge duration in seconds (`0.0` when not charged).
    pub cooldown_charge: f64,
    /// Minimum range in decameters (`10 m` units, matching `IconButtonIdAbility`).
    pub range_min: f64,
    /// Maximum range in decameters (`0.4` = `4 m`, `3.0` = `30 m`).
    pub range_max: f64,
    /// Energy cost (`0.0` when none).
    pub energy_cost: f64,
    /// Force / Focus cost (`0.0` when none).
    pub force_cost: f64,
    /// Action point cost (`0.0` when none).
    pub action_point_cost: f64,
    /// Whether this ability is passive.
    pub is_passive: bool,
    /// Cast activation time in seconds (`0.0` = instant).
    pub cast_time: f64,
    /// Channeled activation time in seconds (`0.0` = not channeled).
    pub channel_time: f64,
    /// Whether this ability is modal (stance / toggle).
    pub is_modal: bool,
    /// Whether this ability auto-casts.
    pub is_auto_cast: bool,
    /// Optional on-equip description line.
    pub on_equip: String,
    /// Whether this ability has proc glow visuals.
    pub has_effect_proc_visuals: bool,
}

/// One active buff or debuff as the HUD asks about it via `as.GetsEffect`.
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    /// Icon file name in `/resources/gfx/icons/`, without `.dds`.
    pub icon: String,
    /// Display name shown in the effect tooltip title.
    pub name: String,
    /// Tooltip body text for the effect.
    pub description: String,
    /// Remaining duration timer for the effect's sweep and text.
    pub timer: Timer,
}

/// A picture for the HUD, in straight-alpha RGBA8.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl GameData {
    pub fn new(install: tor_vfs::Install) -> Arc<Self> {
        Self::from_install(Arc::new(install))
    }

    /// Construct [`GameData`] sharing an existing `Arc<tor_vfs::Install>`
    /// without opening a duplicate archive index.
    pub fn from_install(install: Arc<tor_vfs::Install>) -> Arc<Self> {
        Arc::new(Self {
            install,
            prefetch: Arc::default(),
            prefetch_tx: Mutex::default(),
            language: Mutex::new("en-us".into()),
            custom_movies: Mutex::default(),
            custom_assets: Mutex::default(),
            pictures: Mutex::new(LruCache::new(PICTURE_CACHE_LIMIT)),
            movies: Mutex::new(LruCache::new(MOVIE_CACHE_LIMIT)),
            font_library_cache: OnceLock::new(),
            swf_font_cache: OnceLock::new(),
            colour_table_cache: OnceLock::new(),
            strings: Mutex::default(),
            base_images: Mutex::new(LruCache::new(IMAGE_CACHE_LIMIT)),
            images: Mutex::new(LruCache::new(IMAGE_CACHE_LIMIT)),
            dynamic_images: Mutex::default(),
            abilities: Mutex::default(),
            effects: Mutex::default(),
            casts: Mutex::default(),
            timers: Mutex::default(),
            gcd: Mutex::default(),
            missions: Mutex::default(),
            map_info: Mutex::default(),
            char_sheet: Mutex::default(),
            items: Mutex::default(),
            item_sell_values: Mutex::default(),
            item_armor_types: Mutex::default(),
            item_shield_stats: Mutex::default(),
            buyback_items: Mutex::default(),
            vendor_open: AtomicBool::new(false),
            equipped_slots: Mutex::default(),
            codex: Mutex::default(),
            disciplines: Mutex::default(),
            currencies: Mutex::default(),
            companion_state: RwLock::default(),
            alliance_state: RwLock::default(),
            collections: Mutex::default(),
            collection_query: Mutex::default(),
        })
    }

    fn normalize_asset_key(path: &str) -> String {
        let mut s = path.trim().replace('\\', "/").to_ascii_lowercase();
        if !s.starts_with('/') {
            s.insert(0, '/');
        }
        s
    }

    /// Register a custom `.swf` or `.gfx` movie overlay checked before `.tor` archives.
    pub fn register_custom_movie(&self, name: &str, bytes: Arc<Vec<u8>>) {
        let norm = name.replace('\\', "/");
        let file_name = norm.rsplit('/').next().unwrap_or(&norm);
        let stem = file_name
            .trim_end_matches(".gfx")
            .trim_end_matches(".swf")
            .to_ascii_lowercase();
        if let Ok(mut map) = self.custom_movies.lock() {
            map.insert(stem.clone(), bytes);
        }
        if let Ok(mut movies) = self.movies.lock() {
            movies.remove(&stem);
        }
    }

    /// Remove a previously registered custom movie overlay.
    pub fn unregister_custom_movie(&self, name: &str) {
        let norm = name.replace('\\', "/");
        let file_name = norm.rsplit('/').next().unwrap_or(&norm);
        let stem = file_name
            .trim_end_matches(".gfx")
            .trim_end_matches(".swf")
            .to_ascii_lowercase();
        if let Ok(mut map) = self.custom_movies.lock() {
            map.remove(&stem);
        }
        if let Ok(mut movies) = self.movies.lock() {
            movies.remove(&stem);
        }
    }

    /// Register a custom raw asset (e.g. `/resources/gfx/icons/foo.dds` or
    /// `gfx/icons/foo.dds`) checked before `.tor` archives, and invalidate
    /// any cached images/pictures for it.
    pub fn register_custom_asset(&self, path: &str, bytes: Arc<Vec<u8>>) {
        let key = Self::normalize_asset_key(path);
        let with_resources = if key.starts_with("/resources/") {
            key.clone()
        } else {
            format!("/resources{key}")
        };
        if let Ok(mut map) = self.custom_assets.lock() {
            map.insert(with_resources.clone(), bytes);
        }
        let rel = with_resources
            .strip_prefix("/resources/")
            .unwrap_or(&with_resources)
            .to_string();
        if let Ok(mut base) = self.base_images.lock() {
            base.remove(&rel);
        }
        if let Ok(mut resized) = self.images.lock() {
            let prefix = format!("{rel}:");
            resized.retain_keys(|k| k != rel && !k.starts_with(&prefix));
        }
        if let Ok(mut pics) = self.pictures.lock() {
            let file_name = rel.rsplit('/').next().unwrap_or(&rel);
            pics.remove(file_name);
        }
        if let Ok(mut prefetch) = self.prefetch.lock() {
            prefetch.done.remove(&rel);
            prefetch.done_52.remove(&rel);
        }
    }

    /// Remove a previously registered custom asset overlay.
    pub fn unregister_custom_asset(&self, path: &str) {
        let key = Self::normalize_asset_key(path);
        let with_resources = if key.starts_with("/resources/") {
            key
        } else {
            format!("/resources{key}")
        };
        if let Ok(mut map) = self.custom_assets.lock() {
            map.remove(&with_resources);
        }
        let rel = with_resources
            .strip_prefix("/resources/")
            .unwrap_or(&with_resources);
        if let Ok(mut prefetch) = self.prefetch.lock() {
            prefetch.done.remove(rel);
            prefetch.done_52.remove(rel);
        }
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let norm = Self::normalize_asset_key(path);
        if let Ok(custom) = self.custom_assets.lock()
            && let Some(bytes) = custom.get(&norm)
        {
            return Some((**bytes).clone());
        }
        self.install
            .read(path)?
            .ok()
            .map(|bytes| bytes.into_owned())
    }

    /// Read and decode `img://` pictures on a background thread ahead of the
    /// movie asking for them, so the HUD thread only resizes a finished
    /// picture when a panel fills in. The queue and the cache are both capped,
    /// and each path is queued once.
    pub fn prefetch_images<I: IntoIterator<Item = String>>(&self, icons: I) {
        let paths: Vec<String> = icons.into_iter().filter_map(|i| icon_path(&i)).collect();
        if paths.is_empty() {
            return;
        }
        let Ok(mut tx) = self.prefetch_tx.lock() else {
            return;
        };
        if tx.is_none() {
            *tx = spawn_image_prefetch(self.install.clone(), self.prefetch.clone());
        }
        let Some(sender) = tx.as_ref() else { return };
        let Ok(mut state) = self.prefetch.lock() else {
            return;
        };
        for path in paths {
            if state.done.contains_key(&path) || state.queued.contains(&path) {
                continue;
            }
            if state.queued.len() >= PREFETCH_QUEUE_LIMIT {
                break;
            }
            state.queued.insert(path.clone());
            if sender.send(path.clone()).is_err() {
                state.queued.remove(&path);
            }
        }
    }

    /// A movie as SWF bytes, by the name or archive path a movie or the HUD's
    /// code asks for (`bwaui_menubar`, `bwaui_textBox.swf`, `ui_hud.gfx`,
    /// `gfxfontlib.swf`, `/gfx/gfx_production/bwaui_space_overlay.gfx`).
    /// Checks custom movie overlays first, then `.tor` archives (converted once
    /// and cached on disk keyed by raw `.gfx` + referenced `.dds` atlas hashes).
    pub fn movie(&self, name: &str) -> Option<Arc<Vec<u8>>> {
        let norm = name.replace('\\', "/");
        let file_name = norm.rsplit('/').next().unwrap_or(&norm);
        if file_name.eq_ignore_ascii_case("gfxfontlib.swf")
            || file_name.eq_ignore_ascii_case("swtor_fonts.gfx")
            || file_name.eq_ignore_ascii_case("swtor_fonts.swf")
        {
            return self.font_library_arc();
        }
        let stem = file_name
            .trim_end_matches(".gfx")
            .trim_end_matches(".swf")
            .to_ascii_lowercase();
        if let Ok(custom) = self.custom_movies.lock()
            && let Some(bytes) = custom.get(&stem)
        {
            let is_swf = matches!(bytes.get(..3), Some(b"FWS" | b"CWS"));
            if is_swf {
                return Some(bytes.clone());
            }
            if let Ok((swf, _)) = convert::convert(bytes, |p| self.picture(p)) {
                let arc = Arc::new(swf);
                if let Ok(mut movies) = self.movies.lock() {
                    movies.insert(stem, arc.clone());
                }
                return Some(arc);
            }
        }
        if let Some(found) = self.movies.lock().ok()?.get(&stem) {
            return Some(found);
        }
        let full_candidate = if norm.starts_with("/resources/") {
            Some(norm.to_ascii_lowercase())
        } else if norm.starts_with("/gfx/") {
            Some(format!("/resources{}", norm.to_ascii_lowercase()))
        } else {
            None
        };
        let raw_bytes = full_candidate
            .as_deref()
            .and_then(|p| {
                let gfx_p = if let Some(s) = p.strip_suffix(".swf") {
                    format!("{s}.gfx")
                } else {
                    p.to_string()
                };
                self.read(&gfx_p)
            })
            .or_else(|| self.read(&format!("{GFX}/{stem}.gfx")));
        let converted = raw_bytes.and_then(|bytes| {
            let atlas_fp = self.atlas_fingerprint(&bytes);
            let cache_path = swf_cache_path(&stem, &bytes, atlas_fp);
            if let Some(path) = cache_path.as_ref()
                && let Ok(cached) = std::fs::read(path)
                && cached.len() >= 8
                && (&cached[..3] == b"FWS" || &cached[..3] == b"CWS")
            {
                return Some(Arc::new(cached));
            }
            match convert::convert(&bytes, |p| self.picture(p)) {
                Ok((swf, report)) => {
                    if !report.missing.is_empty() {
                        eprintln!("flash hud: {stem} lacks pictures {:?}", report.missing);
                    }
                    if let Some(path) = cache_path.as_ref() {
                        if let Some(parent) = path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        let tmp = path.with_extension("swf.tmp");
                        if std::fs::write(&tmp, &swf).is_ok() {
                            let _ = std::fs::rename(&tmp, path);
                        }
                    }
                    Some(Arc::new(swf))
                }
                Err(error) => {
                    eprintln!("flash hud: {stem} did not convert: {error}");
                    None
                }
            }
        });
        if let Some(ref swf) = converted {
            self.movies.lock().ok()?.insert(stem, swf.clone());
        }
        converted
    }

    fn atlas_fingerprint(&self, raw_gfx: &[u8]) -> u64 {
        let names = collect_gfx_atlas_names(raw_gfx);
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        for name in names {
            for &b in name.as_bytes() {
                fp ^= u64::from(b);
                fp = fp.wrapping_mul(0x0100_0000_01b3);
            }
            if let Some(bytes) = self.read(&format!("{GFX}/{name}")) {
                let len_bytes = (bytes.len() as u64).to_le_bytes();
                let h = fnv1a_64(&bytes).to_le_bytes();
                for b in len_bytes.into_iter().chain(h) {
                    fp ^= u64::from(b);
                    fp = fp.wrapping_mul(0x0100_0000_01b3);
                }
            }
        }
        fp
    }

    /// SWTOR's shared font library (`/resources/gfx/fonts/swtor_fonts.gfx`),
    /// converted to a plain SWF, cached in memory (`OnceLock`) and on disk.
    pub fn font_library_arc(&self) -> Option<Arc<Vec<u8>>> {
        self.font_library_cache
            .get_or_init(|| {
                let bytes = self.read(FONT_LIBRARY)?;
                let cache_path = swf_cache_path("swtor_fonts", &bytes, 0);
                if let Some(path) = cache_path.as_ref()
                    && let Ok(cached) = std::fs::read(path)
                    && cached.len() >= 8
                    && (&cached[..3] == b"FWS" || &cached[..3] == b"CWS")
                {
                    return Some(Arc::new(cached));
                }
                match convert::convert(&bytes, |_| None) {
                    Ok((swf, _)) => {
                        if let Some(path) = cache_path.as_ref() {
                            if let Some(parent) = path.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            let tmp = path.with_extension("swf.tmp");
                            if std::fs::write(&tmp, &swf).is_ok() {
                                let _ = std::fs::rename(&tmp, path);
                            }
                        }
                        Some(Arc::new(swf))
                    }
                    Err(error) => {
                        eprintln!("flash hud: swtor_fonts did not convert: {error}");
                        None
                    }
                }
            })
            .clone()
    }

    /// SWTOR's shared font library (`/resources/gfx/fonts/swtor_fonts.gfx`),
    /// converted to a plain SWF so Ruffle can register its `DefineFont3` tags.
    pub fn font_library(&self) -> Option<Vec<u8>> {
        self.font_library_arc().map(|a| (*a).clone())
    }

    /// Parsed `DefineFont2`/`DefineFont3` font cache from `swtor_fonts.gfx`,
    /// shared across all `Player` instances.
    pub fn swf_font_cache(&self) -> Option<Arc<ruffle_core::SwfFontCache>> {
        self.swf_font_cache
            .get_or_init(|| {
                let swf = self.font_library_arc()?;
                match ruffle_core::SwfFontCache::from_swf_bytes(&swf) {
                    Ok(cache) => Some(Arc::new(cache)),
                    Err(error) => {
                        eprintln!("flash hud: swtor_fonts SwfFontCache failed: {error}");
                        None
                    }
                }
            })
            .clone()
    }

    /// A texture sheet's pixels, by the file name a movie asks for.
    fn picture(&self, name: &str) -> Option<Arc<Picture>> {
        let name = name.to_ascii_lowercase();
        if let Some(found) = self.pictures.lock().ok()?.get(&name) {
            return Some(found);
        }
        let decoded = self
            .read(&format!("{GFX}/{name}"))
            .and_then(|bytes| decode_texture_rgba(&bytes, &name))
            .map(|d| {
                Arc::new(Picture {
                    width: d.width,
                    height: d.height,
                    rgba: d.rgba,
                })
            });
        if let Some(ref pic) = decoded {
            self.pictures.lock().ok()?.insert(name, pic.clone());
        }
        decoded
    }

    /// Trim startup caches to a smaller warm LRU working set rather than
    /// wiping shared atlases and movies needed by lazy panels.
    pub fn clear_startup_caches(&self) {
        if let Ok(mut pictures) = self.pictures.lock() {
            pictures.trim_to(16);
        }
        if let Ok(mut movies) = self.movies.lock() {
            movies.trim_to(32);
        }
    }

    /// Register or update a live host-rendered image for an `img://rtt_*`
    /// address (such as `"img://rtt_1001"`, `"img://rtt_uitarget"`,
    /// `"img://rtt_smallmap"`, or `"img://rtt_worldmap"`).
    pub fn set_dynamic_image(&self, address: &str, image: Image) {
        let normalized = normalize_image_key(address);
        if let Ok(mut dyn_imgs) = self.dynamic_images.lock() {
            dyn_imgs.insert(normalized, Arc::new(image));
        }
    }

    /// The picture for a Scaleform image address. The address
    /// `img://gfx/icons/forceleap.dds:62,62` is the file
    /// `/resources/gfx/icons/forceleap.dds`, scaled to 62 by 62 pixels. Live
    /// render targets (`img://rtt_...`) are served from `dynamic_images`, with
    /// built-in default dimensions for `rtt_worldmap` (1024x1024),
    /// `rtt_smallmap` (256x256), and `rtt_minimap` (256x256) when `:w,h` is
    /// omitted.
    pub fn image(&self, address: &str) -> Option<Arc<Image>> {
        let parsed = resolve_image_address(address)?;
        if parsed.is_render_target {
            let key = format!("img://{}", parsed.path);
            if let Some(img) = self.dynamic_images.lock().ok()?.get(&key).cloned() {
                let target_size = parsed
                    .explicit_size
                    .or_else(|| builtin_rtt_default_size(&parsed.path));
                if let Some((w, h)) = target_size
                    && w > 0
                    && h > 0
                    && (img.width != w || img.height != h)
                {
                    return Some(Arc::new(resize(&img, w, h)));
                }
                return Some(img);
            }
            return None;
        }
        let (w, h) = parsed.target_size;
        let variant_key = format!("{}:{w},{h}", parsed.path);
        if let Some(found) = self.images.lock().ok()?.get(&variant_key) {
            return Some(found);
        }
        let made = self.load_image_parsed(&parsed)?;
        self.images.lock().ok()?.insert(variant_key, made.clone());
        Some(made)
    }

    /// Every `img://` address the HUD has asked for so far, with the size
    /// served, or `None` when nothing could be served. For checks and logs.
    pub fn asked_images(&self) -> Vec<(String, Option<(u32, u32)>)> {
        let Ok(images) = self.images.lock() else {
            return vec![];
        };
        let mut out: Vec<_> = images
            .entries
            .iter()
            .map(|(k, (v, _))| (k.clone(), Some((v.width, v.height))))
            .collect();
        out.sort();
        out
    }

    /// More pixels of a picture [`Self::image`] shrank, for drawing it larger
    /// than its address asks for. `None` when there are no more.
    pub fn image_detail(&self, address: &str) -> Option<Arc<Image>> {
        let parsed = resolve_image_address(address)?;
        let base = self.base_image(&parsed)?;
        let (w, h) = detail_size((base.width, base.height), parsed.target_size)?;
        if (w, h) == (base.width, base.height) {
            return Some(base);
        }
        let variant_key = format!("{}:{w},{h}", parsed.path);
        if let Some(found) = self.images.lock().ok()?.get(&variant_key) {
            return Some(found);
        }
        let made = Arc::new(resize(&base, w, h));
        self.images.lock().ok()?.insert(variant_key, made.clone());
        Some(made)
    }

    /// The picture's file, decoded, at its own size.
    fn base_image(&self, parsed: &ParsedImageAddress) -> Option<Arc<Image>> {
        if parsed.is_render_target {
            return None;
        }
        Some(
            if let Some(cached) = self.base_images.lock().ok()?.get(&parsed.path) {
                cached
            } else if let Some(prefetched) = self
                .prefetch
                .lock()
                .ok()
                .and_then(|state| state.done.get(&parsed.path).cloned())
            {
                if let Ok(mut cache) = self.base_images.lock() {
                    cache.insert(parsed.path.clone(), prefetched.clone());
                }
                prefetched
            } else {
                // A collection item's plate picture: the store's pictures are not in
                // the install, so the item's own icon stands in.
                let path = self
                    .collections()
                    .and_then(|c| c.plate_icon_for(&parsed.path))
                    .map(|icon| format!("gfx/icons/{}.dds", icon.to_ascii_lowercase()))
                    .unwrap_or_else(|| parsed.path.clone());
                let bytes = self.read(&format!("/resources/{path}"))?;
                let decoded = Arc::new(decode_texture_rgba(&bytes, &path)?);
                if let Ok(mut cache) = self.base_images.lock() {
                    cache.insert(parsed.path.clone(), decoded.clone());
                }
                decoded
            },
        )
    }

    fn load_image_parsed(&self, parsed: &ParsedImageAddress) -> Option<Arc<Image>> {
        let (w, h) = parsed.target_size;
        if w == 52 && h == 52
            && let Some(prefetched_52) = self
                .prefetch
                .lock()
                .ok()
                .and_then(|state| state.done_52.get(&parsed.path).cloned())
        {
            return Some(prefetched_52);
        }
        let base = self.base_image(parsed)?;
        Some(if w > 0 && h > 0 && (w, h) != (base.width, base.height) {
            Arc::new(resize(&base, w, h))
        } else {
            base
        })
    }

    /// Put an ability on the HUD under `id`, the number the host sends in
    /// `onChangedQuickSlot`. The HUD then asks for its icon and name by it.
    pub fn set_ability(&self, id: u32, ability: Ability) {
        self.prefetch_images([ability.icon.clone()]);
        if let Ok(mut abilities) = self.abilities.lock() {
            abilities.insert(id, Arc::new(ability));
        }
    }

    /// Start, restart or end (`None`) the cooldown timer `id`. The HUD asks
    /// for its time left every frame while a slot shows it.
    pub fn set_timer(&self, id: u32, timer: Option<Timer>) {
        if let Ok(mut timers) = self.timers.lock() {
            match timer {
                Some(t) => {
                    timers.insert(id, t);
                }
                None => {
                    timers.remove(&id);
                }
            }
        }
    }

    /// The cooldown timer `id`, while it runs.
    pub fn timer(&self, id: u32) -> Option<Timer> {
        let t = *self.timers.lock().ok()?.get(&id)?;
        (t.remaining() > 0.0).then_some(t)
    }

    /// Start or end the player's global cooldown.
    pub fn set_gcd(&self, timer: Option<Timer>) {
        if let Ok(mut gcd) = self.gcd.lock() {
            *gcd = timer;
        }
    }

    /// The player's global cooldown, while it runs.
    pub fn gcd(&self) -> Option<Timer> {
        let t = (*self.gcd.lock().ok()?)?;
        (t.remaining() > 0.0).then_some(t)
    }

    pub fn set_missions(&self, missions: Vec<crate::panels::MissionEntry>) {
        if let Ok(mut guard) = self.missions.lock() {
            *guard = missions.into_iter().map(Arc::new).collect();
        }
    }

    pub fn missions(&self) -> Vec<crate::panels::MissionEntry> {
        self.missions
            .lock()
            .map(|g| g.iter().map(|m| (**m).clone()).collect())
            .unwrap_or_default()
    }

    pub fn mission_arc(&self, id: u32) -> Option<Arc<crate::panels::MissionEntry>> {
        self.missions
            .lock()
            .ok()?
            .iter()
            .find(|m| m.id == id)
            .cloned()
    }

    pub fn mission(&self, id: u32) -> Option<crate::panels::MissionEntry> {
        self.mission_arc(id).map(|m| (*m).clone())
    }

    pub fn set_map_info(&self, info: crate::panels::MapInfo) {
        if let Ok(mut guard) = self.map_info.lock() {
            *guard = info;
        }
    }

    pub fn map_info(&self) -> crate::panels::MapInfo {
        self.map_info.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn set_char_sheet(&self, info: crate::panels::CharacterSheetInfo) {
        if let Ok(mut guard) = self.char_sheet.lock() {
            *guard = info;
        }
    }

    pub fn char_sheet(&self) -> crate::panels::CharacterSheetInfo {
        self.char_sheet
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn set_item(&self, item: crate::panels::ItemEntry) {
        self.prefetch_images([item.icon.clone()]);
        if let Ok(mut guard) = self.items.lock() {
            guard.insert(item.id, Arc::new(item));
        }
    }

    pub fn item_arc(&self, id: u32) -> Option<Arc<crate::panels::ItemEntry>> {
        if id >= crate::collections::PIECE_ID_BASE {
            return self.collection_piece(id).map(Arc::new);
        }
        self.items.lock().ok()?.get(&id).cloned()
    }

    pub fn item(&self, id: u32) -> Option<crate::panels::ItemEntry> {
        self.item_arc(id).map(|it| (*it).clone())
    }

    pub fn set_item_sell_value(&self, id: u32, sell_value: u32) {
        if let Ok(mut guard) = self.item_sell_values.lock() {
            guard.insert(id, sell_value);
        }
    }

    pub fn item_sell_value(&self, id: u32) -> Option<u32> {
        self.item_sell_values.lock().ok()?.get(&id).copied()
    }

    pub fn set_item_armor_type(&self, id: u32, armor_type: String) {
        if let Ok(mut guard) = self.item_armor_types.lock() {
            guard.insert(id, armor_type);
        }
    }

    pub fn item_armor_type(&self, id: u32) -> Option<String> {
        self.item_armor_types.lock().ok()?.get(&id).cloned()
    }

    pub fn set_item_shield_stats(&self, id: u32, chance_percent: f64, absorb_percent: f64) {
        if let Ok(mut guard) = self.item_shield_stats.lock() {
            guard.insert(id, (chance_percent, absorb_percent));
        }
    }

    pub fn item_shield_stats(&self, id: u32) -> Option<(f64, f64)> {
        self.item_shield_stats.lock().ok()?.get(&id).copied()
    }

    pub fn set_buyback_items(&self, ids: HashSet<u32>) {
        if let Ok(mut guard) = self.buyback_items.lock() {
            *guard = ids;
        }
    }

    pub fn is_buyback_item(&self, id: u32) -> bool {
        self.buyback_items
            .lock()
            .is_ok_and(|guard| guard.contains(&id))
    }

    pub fn set_vendor_open(&self, open: bool) {
        self.vendor_open.store(open, Ordering::Release);
    }

    pub fn vendor_open(&self) -> bool {
        self.vendor_open.load(Ordering::Acquire)
    }

    /// Put the collection on the Collections window without cloning it.
    pub fn set_collections_arc(&self, collections: Arc<crate::collections::Collections>) {
        if let Ok(mut guard) = self.collections.lock() {
            *guard = Some(collections);
        }
    }

    /// Put the collection on the Collections window.
    pub fn set_collections(&self, collections: crate::collections::Collections) {
        self.set_collections_arc(Arc::new(collections));
    }

    /// The collection, once the host has set it.
    pub fn collections(&self) -> Option<Arc<crate::collections::Collections>> {
        self.collections.lock().ok()?.clone()
    }

    /// Remember what the window asked for, and give the last question.
    pub fn set_collection_query(&self, query: crate::collections::Query) {
        if let Ok(mut guard) = self.collection_query.lock() {
            *guard = query;
        }
    }

    pub fn collection_query(&self) -> crate::collections::Query {
        self.collection_query
            .lock()
            .map(|q| q.clone())
            .unwrap_or_default()
    }

    /// A piece of a collection item as `getsItem*` knows it (the preview's
    /// icons ask for their tooltip by the id the plate gave them).
    fn collection_piece(&self, id: u32) -> Option<crate::panels::ItemEntry> {
        let collections = self.collections()?;
        let offset = id - crate::collections::PIECE_ID_BASE;
        let per = crate::collections::MAX_PIECES as u32 + 1;
        let item = collections.item(offset / per)?;
        let (_, look) = collections
            .piece_entries(item)
            .into_iter()
            .find(|(piece, _)| *piece == id)?;
        Some(crate::panels::ItemEntry {
            id,
            name: look.name,
            icon: look.icon,
            quality: look.quality.max(1),
            stack_count: 1,
            ..Default::default()
        })
    }

    pub fn set_equipped_slots(&self, slots: Vec<(u8, crate::panels::ItemEntry)>) {
        self.prefetch_images(slots.iter().map(|(_, it)| it.icon.clone()));
        if let Ok(mut items) = self.items.lock() {
            for (_, it) in &slots {
                items.insert(it.id, Arc::new(it.clone()));
            }
        }
        if let Ok(mut guard) = self.equipped_slots.lock() {
            *guard = slots;
        }
    }

    pub fn equipped_slots(&self) -> Vec<(u8, crate::panels::ItemEntry)> {
        self.equipped_slots
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn set_codex(
        &self,
        categories: Vec<crate::panels::CodexCategoryEntry>,
        entries: Vec<crate::panels::CodexEntry>,
    ) {
        if let Ok(mut guard) = self.codex.lock() {
            *guard = (categories, entries);
        }
    }

    pub fn codex(
        &self,
    ) -> (
        Vec<crate::panels::CodexCategoryEntry>,
        Vec<crate::panels::CodexEntry>,
    ) {
        self.codex.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn set_disciplines(&self, list: Vec<crate::panels::DisciplineEntry>) {
        if let Ok(mut guard) = self.disciplines.lock() {
            *guard = list;
        }
    }

    pub fn disciplines(&self) -> Vec<crate::panels::DisciplineEntry> {
        self.disciplines
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn set_currencies(&self, list: Vec<crate::panels::CurrencyEntry>) {
        // The tab adds a currency once the player has some, so only those need
        // their pictures now.
        let held = list.iter().filter(|c| c.amount > 0);
        self.prefetch_images(held.map(|c| c.icon.clone()));
        if let Ok(mut guard) = self.currencies.lock() {
            *guard = list;
        }
    }

    /// The currency the item `id` is, when it is one.
    pub fn currency(&self, id: u32) -> Option<crate::panels::CurrencyEntry> {
        let list = self.currencies.lock().ok()?;
        list.iter().find(|c| c.id == id).cloned()
    }

    pub fn currencies(&self) -> Vec<crate::panels::CurrencyEntry> {
        self.currencies
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// The ability the host put on the HUD under `id`.
    pub fn ability_arc(&self, id: u32) -> Option<Arc<Ability>> {
        self.abilities.lock().ok()?.get(&id).cloned()
    }

    /// The ability the host put on the HUD under `id`.
    pub fn ability(&self, id: u32) -> Option<Ability> {
        self.ability_arc(id).map(|a| (*a).clone())
    }

    pub fn companion_state(&self) -> crate::ext::companion::CompanionHudState {
        self.companion_state
            .read()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    pub fn set_companion_state(&self, next: crate::ext::companion::CompanionHudState) {
        if let Ok(mut guard) = self.companion_state.write() {
            *guard = next;
        }
    }

    pub fn toggle_companion_quickbar(&self, set_opt: Option<bool>) -> bool {
        let Ok(mut guard) = self.companion_state.write() else {
            return false;
        };
        guard.quickbar_expanded = set_opt.unwrap_or(!guard.quickbar_expanded);
        guard.quickbar_expanded
    }

    pub fn with_companion_state<R>(
        &self,
        f: impl FnOnce(&crate::ext::companion::CompanionHudState) -> R,
    ) -> Option<R> {
        self.companion_state.read().ok().map(|s| f(&s))
    }

    pub fn alliance_state(&self) -> crate::ext::alliance::AllianceHudState {
        self.alliance_state
            .read()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    pub fn set_alliance_state(&self, next: crate::ext::alliance::AllianceHudState) {
        if let Ok(mut guard) = self.alliance_state.write() {
            *guard = next;
        }
    }

    pub fn with_alliance_state<R>(
        &self,
        f: impl FnOnce(&crate::ext::alliance::AllianceHudState) -> R,
    ) -> Option<R> {
        self.alliance_state.read().ok().map(|s| f(&s))
    }

    /// Record or remove (`None`) an active effect for `as.GetsEffect`.
    pub fn set_effect(&self, id: u32, effect: Option<Effect>) {
        if let Some(e) = &effect {
            self.prefetch_images([e.icon.clone()]);
        }
        if let Ok(mut guard) = self.effects.lock() {
            match effect {
                Some(e) => {
                    guard.insert(id, e);
                }
                None => {
                    guard.remove(&id);
                }
            }
        }
    }

    /// Look up an active effect by `id`.
    pub fn effect(&self, id: u32) -> Option<Effect> {
        self.effects.lock().ok()?.get(&id).cloned()
    }

    /// Record or clear (`None`) an active cast timer for a HUD unit id.
    pub fn set_cast_timer(&self, unit_id: u32, timer: Option<Timer>) {
        if let Ok(mut guard) = self.casts.lock() {
            match timer {
                Some(t) => {
                    guard.insert(unit_id, t);
                }
                None => {
                    guard.remove(&unit_id);
                }
            }
        }
    }

    /// True when any cooldown, global cooldown, cast bar, or buff/debuff timer is actively counting down.
    pub fn has_active_timers(&self) -> bool {
        if self
            .gcd
            .lock()
            .ok()
            .and_then(|g| *g)
            .is_some_and(|t| t.remaining() > 0.0)
        {
            return true;
        }
        if self
            .timers
            .lock()
            .ok()
            .is_some_and(|m| m.values().any(|t| t.remaining() > 0.0))
        {
            return true;
        }
        if self
            .casts
            .lock()
            .ok()
            .is_some_and(|m| m.values().any(|t| t.remaining() > 0.0))
        {
            return true;
        }
        self.effects
            .lock()
            .ok()
            .is_some_and(|m| m.values().any(|e| e.timer.remaining() > 0.0))
    }

    /// Update the active UI localization language and clear cached string tables
    /// when the language changes.
    pub fn set_language(&self, lang: &str) {
        let lang = lang.trim();
        if lang.is_empty() {
            return;
        }
        let changed = if let Ok(mut cur) = self.language.lock() {
            if cur.eq_ignore_ascii_case(lang) {
                false
            } else {
                *cur = lang.to_string();
                true
            }
        } else {
            false
        };
        if changed && let Ok(mut strings) = self.strings.lock() {
            strings.clear();
        }
    }

    /// The active UI localization language code (such as `"en-us"`).
    pub fn language(&self) -> String {
        self.language
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "en-us".to_string())
    }

    /// An interface string: entry `id` of `str/gui/<table>.stb`. The GUI
    /// tables number their strings in the low half of each entry's id.
    pub fn string(&self, table: &str, id: u32) -> Option<String> {
        let table = table
            .strip_prefix("str.gui.")
            .unwrap_or(table)
            .to_ascii_lowercase();
        let lang = self.language().to_ascii_lowercase();
        let mut strings = self.strings.lock().ok()?;
        if !strings.contains_key(&table) {
            let path = format!(
                "/resources/{}/str/gui/{}.stb",
                lang,
                table.replace('.', "/")
            );
            let loaded = self.read(&path).and_then(|bytes| {
                let entries = fmt_swtor::stb::read(&bytes).ok()?;
                Some(
                    entries
                        .iter()
                        .map(|e| (e.id as u32, e.text.to_string()))
                        .collect::<HashMap<_, _>>(),
                )
            });
            strings.insert(table.clone(), loaded);
        }
        strings.get(&table)?.as_ref()?.get(&id).cloned()
    }

    /// Replace every `loc:<id>[:<table>][:u]` key in `text` with its string, as
    /// SWTOR's Scaleform translator does. Bare `loc:<id>` keys without a table
    /// name default to the `"scaleform"` string table. Returns `None` when
    /// there is no `loc:` prefix in `text`.
    pub fn translate(&self, text: &str) -> Option<String> {
        translate_with(text, |table, id| self.string(table, id))
    }

    /// The colour table as the HUD wants it: name, hex, name, hex.
    /// Cached once in `OnceLock` on `GameData` so PBUK bucket scanning never repeats.
    pub fn colour_table_slice(&self) -> &[String] {
        self.colour_table_cache
            .get_or_init(|| self.compute_colour_table())
    }

    /// The colour table as the HUD wants it: name, hex, name, hex.
    pub fn colour_table(&self) -> Vec<String> {
        self.colour_table_slice().to_vec()
    }

    fn compute_colour_table(&self) -> Vec<String> {
        let Some(fields) = self.colour_object() else {
            return Vec::new();
        };
        let map = |id: u64| -> HashMap<u64, String> {
            use fmt_swtor::gom::fields::Value;
            let Some(field) = fields.fields.iter().find(|f| f.id == id) else {
                return HashMap::new();
            };
            let Value::Map(entries) = &field.value else {
                return HashMap::new();
            };
            entries
                .iter()
                .filter_map(|(k, v)| match (k, v) {
                    (Value::Ref(k) | Value::Ref2(k), Value::Str(s)) => Some((*k, s.clone())),
                    _ => None,
                })
                .collect()
        };
        let names = map(COLOUR_NAMES);
        let values = map(COLOUR_VALUES);
        let mut pairs: Vec<(&String, &String)> = names
            .iter()
            .filter_map(|(k, name)| values.get(k).map(|v| (name, v)))
            .collect();
        pairs.sort();
        pairs
            .into_iter()
            .flat_map(|(n, v)| [n.clone(), v.clone()])
            .collect()
    }

    /// The colour table object's fields: bucket 699 first, then every bucket.
    fn colour_object(&self) -> Option<fmt_swtor::gom::fields::Fields> {
        if self.install.has_node_overrides()
            && let Some(Ok(bytes)) = self.install.read_node_override(COLOUR_TABLE)
            && let Ok(fields) = fmt_swtor::gom::decode_node_override(&bytes)
        {
            return Some(fields);
        }
        let find = |bytes: &[u8]| {
            let nodes = fmt_swtor::gom::bucket::read(bytes).ok()?;
            nodes.iter().find(|n| n.name == COLOUR_TABLE)?.decode().ok()
        };
        if let Some(fields) = self.read(COLOUR_BUCKET).and_then(|b| find(&b)) {
            return Some(fields);
        }
        for h in self.install.sweep_order() {
            if self
                .install
                .read_hash_prefix(h, 4)
                .and_then(Result::ok)
                .as_deref()
                != Some(b"PBUK")
            {
                continue;
            }
            if let Some(Ok(bytes)) = self.install.read_hash(h)
                && let Some(fields) = find(&bytes)
            {
                return Some(fields);
            }
        }
        None
    }

    /// Raw XML text for a shipped GUI profile from `/resources/gfx/profiles/<name>.xml`.
    pub fn profile_raw(&self, name: &str) -> Option<String> {
        let stem = name
            .trim()
            .strip_suffix(".xml")
            .or_else(|| name.trim().strip_suffix(".XML"))
            .unwrap_or(name.trim());
        self.read(&format!("/resources/gfx/profiles/{stem}.xml"))
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// A GUI profile from `/resources/gfx/profiles/<name>.xml`, such as
    /// `default`: every window's anchor, offsets, scale and switches.
    pub fn profile(&self, name: &str) -> Vec<ProfileOption> {
        self.profile_raw(name)
            .map(|xml| parse_profile(&xml))
            .unwrap_or_default()
    }

    /// Read SWTOR's six nameplate configuration values from discovered
    /// `client_settings.ini` when present, falling back to defaults.
    pub fn nameplate_config(&self) -> crate::nameplates::NameplateConfig {
        let mut cfg = crate::nameplates::NameplateConfig::default();
        let Some(root) = self.install_root() else {
            return cfg;
        };
        if let Some(settings_dir) = find_swtor_settings_dir(&root)
            && let Ok(text) = std::fs::read_to_string(settings_dir.join("client_settings.ini"))
        {
            for line in text.lines() {
                let Some((k, v)) = line.split_once('=') else {
                    continue;
                };
                let Ok(val) = v.trim().parse::<f32>() else {
                    continue;
                };
                if !val.is_finite() {
                    continue;
                }
                match k.trim() {
                    "NameplateMinimumDistance" => cfg.minimum_distance = val.max(0.0),
                    "NameplateMaximumDistance" => cfg.maximum_distance = val.max(1.0),
                    "NameplateMinimumScale" => cfg.minimum_scale = val.clamp(0.1, 3.0),
                    "NameplateMaximumScale" => cfg.maximum_scale = val.clamp(0.1, 3.0),
                    "NameplateScaleModifier" => cfg.scale_modifier = val.clamp(0.1, 3.0),
                    "NameplateDepth" => cfg.depth = val,
                    _ => {}
                }
            }
        }
        cfg
    }

    /// Shipped GUI profiles listed in `/resources/gfx/profiles/defaultProfiles.xml`
    /// as `(display_name, file_stem)` pairs, falling back to `[("Default", "default")]`.
    pub fn default_profiles(&self) -> Vec<(String, String)> {
        if let Some(bytes) = self.read("/resources/gfx/profiles/defaultProfiles.xml")
            && let Ok(text) = std::str::from_utf8(&bytes)
        {
            let parsed = parse_default_profiles_xml(text);
            if !parsed.is_empty() {
                return parsed;
            }
        }
        vec![("Default".to_string(), "default".to_string())]
    }

    /// Shipped GUI profile version migrations from
    /// `/resources/gfx/profiles/gui_profile_versions.xml`.
    pub fn profile_versions(&self) -> Vec<ProfileVersionMigration> {
        if let Some(bytes) = self.read("/resources/gfx/profiles/gui_profile_versions.xml")
            && let Ok(text) = std::str::from_utf8(&bytes)
        {
            return parse_profile_versions_xml(text);
        }
        Vec::new()
    }

    /// Highest GUI profile version declared in `gui_profile_versions.xml`,
    /// defaulting to `5`.
    pub fn latest_profile_version(&self) -> u32 {
        self.profile_versions()
            .iter()
            .map(|m| m.version)
            .max()
            .unwrap_or(5)
    }

    pub fn install_root(&self) -> Option<std::path::PathBuf> {
        Some(self.install.root.clone())
    }
}

#[cfg(test)]
mod collections_tests {
    #[test]
    fn set_collections_arc_preserves_shared_allocation() {
        let dir = std::env::temp_dir().join("openhero_game_test_collections_arc");
        let _ = std::fs::create_dir_all(dir.join("Assets"));
        let game = super::GameData::new(tor_vfs::Install::open(&dir).expect("empty test install"));
        let mut collections = crate::collections::Collections::default();
        collections.items.push(crate::collections::Item {
            id: 42,
            mtx_id: 7,
            key_name: "itm.test".into(),
            pieces: vec![1],
            display: vec![1],
        });
        let shared = std::sync::Arc::new(collections);
        game.set_collections_arc(shared.clone());
        let got = game.collections().expect("collections stored");
        assert!(std::sync::Arc::ptr_eq(&shared, &got));
        assert_eq!(got.items.len(), 1);

        // Concurrent readers share the exact same Arc allocation without cloning Collections.
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let game = game.clone();
                let shared = shared.clone();
                std::thread::spawn(move || {
                    let read = game.collections().expect("collections readable on worker");
                    assert!(std::sync::Arc::ptr_eq(&shared, &read));
                    read.items[0].id
                })
            })
            .collect();
        for handle in handles {
            assert_eq!(handle.join().expect("reader thread"), 42);
        }
    }
}
