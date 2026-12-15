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
use std::sync::{Arc, Mutex};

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

use images::decode_texture_rgba;
pub(crate) use images::normalize_image_key;
pub use images::{
    DEFAULT_IMAGE_SIZE, ParsedImageAddress, builtin_rtt_default_size, decode_pvr, decode_tga,
    parse_image_address, resize, resolve_image_address,
};
pub use profiles::{
    MigrationKind, OptionValue, ProfileMigrationOp, ProfileOption, ProfileVersionMigration,
    SavedProfile, discover_profiles, find_swtor_settings_dir, migrate_profile_options,
    parse_default_profiles_xml, parse_profile, parse_profile_version_number,
    parse_profile_versions_xml,
};
use strings::translate_with;

/// The colour-table name for a target `gap` levels above the player (below
/// when negative), as the target frame colours its level. The five colours
/// are the ones the HUD's own relative-level styles use (`TextboxStyles`
/// `STYLE_5`, `STYLE_7`..`STYLE_10`: blue-grey, easy, medium, hard, alert);
/// the game sends the level bands at run time, so the bands here are ours.
pub fn relative_level_colour_name(gap: i32) -> &'static str {
    match gap {
        i32::MIN..=-8 => "clr.font.bluegrey",
        -7..=-3 => "clr.font.easy",
        -2..=1 => "clr.font.medium",
        2..=4 => "clr.font.hard",
        _ => "clr.font.alert_light",
    }
}

/// Pictures the background worker has decoded, and the paths still waiting
/// for it.
#[derive(Default)]
struct PrefetchedImages {
    done: HashMap<String, Arc<Image>>,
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
                let Ok(mut state) = state.lock() else { return };
                state.queued.remove(&path);
                if let Some(image) = decoded
                    && state.done.len() < PREFETCH_CACHE_LIMIT
                {
                    state.done.insert(path, Arc::new(image));
                    decoded_count += 1;
                    if decoded_count % 32 == 0 {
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

pub struct GameData {
    install: Mutex<Arc<tor_vfs::Install>>,
    /// Pictures decoded ahead of the HUD asking for them, and the paths queued.
    prefetch: Arc<Mutex<PrefetchedImages>>,
    /// The prefetch worker's queue, made on the first request.
    prefetch_tx: Mutex<Option<std::sync::mpsc::Sender<String>>>,
    language: Mutex<String>,
    pictures: Mutex<HashMap<String, Option<Arc<Picture>>>>,
    movies: Mutex<HashMap<String, Option<Arc<Vec<u8>>>>>,
    strings: Mutex<HashMap<String, Option<HashMap<u32, String>>>>,
    /// Pictures served to `BitmapData.loadBitmap`, by their `img://` address.
    images: Mutex<HashMap<String, Option<Arc<Image>>>>,
    /// Live host-supplied render targets (`img://rtt_*`), keyed by lowercase
    /// base address (before `:w,h`).
    dynamic_images: Mutex<HashMap<String, Arc<Image>>>,
    /// The abilities the host has put on the HUD, by the id it gave each.
    abilities: Mutex<HashMap<u32, Ability>>,
    /// Active buffs and debuffs shown in effect trays, by effect id.
    effects: Mutex<HashMap<u32, Effect>>,
    /// Active player and target cast bars, by HUD unit id, used to keep idle
    /// frame skipping at 60 fps while any cast bar is animating.
    casts: Mutex<HashMap<u32, Timer>>,
    /// Running cooldowns by timer id: when each ends, and its whole length.
    timers: Mutex<HashMap<u32, Timer>>,
    /// The player's global cooldown while it runs.
    gcd: Mutex<Option<Timer>>,
    /// The current target's level less the player's, for the target
    /// frame's level colour (`getsRelativeLevelColorToTarget`).
    target_level_gap: Mutex<Option<i32>>,
    /// Active missions shown in `MissionTracker` and `LogWindow`.
    missions: Mutex<Vec<crate::panels::MissionEntry>>,
    /// Active area metadata for `HudWorldMap`.
    map_info: Mutex<crate::panels::MapInfo>,
    /// Player summary tooltips for `CharacterSheet` and portrait level.
    char_sheet: Mutex<crate::panels::CharacterSheetInfo>,
    /// Items indexed by slot/item id for `as.GetsItem`.
    items: Mutex<HashMap<u32, crate::panels::ItemEntry>>,
    /// Per-item sell prices in credits for `getsItemCost`, keyed by item id.
    item_sell_values: Mutex<HashMap<u32, u32>>,
    /// Per-item armor type labels for `getsItemArmorType`, keyed by item id.
    item_armor_types: Mutex<HashMap<u32, String>>,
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
    /// Ability window tabs for `getsAbilityTabNames` and `getsAbilityListByTab`.
    ability_tabs: Mutex<Vec<crate::panels::AbilityTabEntry>>,
    /// The Collections window's categories and items, once the host has read
    /// them from the install.
    collections: Mutex<Option<Arc<crate::collections::Collections>>>,
    /// What the Collections window asked for last, for the count it asks for
    /// next.
    collection_query: Mutex<crate::collections::Query>,
}

/// Disk cache path for a converted `.swf`, keyed by converter version (`v1`),
/// movie stem, raw `.gfx` byte length, and 64-bit FNV-1a hash of the raw `.gfx`.
fn swf_cache_path(stem: &str, raw_gfx: &[u8]) -> Option<std::path::PathBuf> {
    if std::env::var("OPENHERO_NO_SWF_CACHE")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    {
        return None;
    }
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in raw_gfx {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    Some(
        base.join("openhero")
            .join("swf-v1")
            .join(format!("{stem}_{}_{hash:016x}.swf", raw_gfx.len())),
    )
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
        Arc::new(Self {
            install: Mutex::new(Arc::new(install)),
            prefetch: Arc::default(),
            prefetch_tx: Mutex::default(),
            language: Mutex::new("en-us".into()),
            pictures: Mutex::default(),
            movies: Mutex::default(),
            strings: Mutex::default(),
            images: Mutex::default(),
            dynamic_images: Mutex::default(),
            abilities: Mutex::default(),
            effects: Mutex::default(),
            casts: Mutex::default(),
            timers: Mutex::default(),
            gcd: Mutex::default(),
            target_level_gap: Mutex::default(),
            missions: Mutex::default(),
            map_info: Mutex::default(),
            char_sheet: Mutex::default(),
            items: Mutex::default(),
            item_sell_values: Mutex::default(),
            item_armor_types: Mutex::default(),
            buyback_items: Mutex::default(),
            vendor_open: AtomicBool::new(false),
            equipped_slots: Mutex::default(),
            codex: Mutex::default(),
            disciplines: Mutex::default(),
            currencies: Mutex::default(),
            ability_tabs: Mutex::default(),
            collections: Mutex::default(),
            collection_query: Mutex::default(),
        })
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let install = self.install.lock().ok()?;
        install.read(path)?.ok().map(|bytes| bytes.into_owned())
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
            let Ok(install) = self.install.lock().map(|i| i.clone()) else {
                return;
            };
            *tx = spawn_image_prefetch(install, self.prefetch.clone());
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
    /// Converted once and cached on disk keyed by raw `.gfx` length and hash.
    pub fn movie(&self, name: &str) -> Option<Arc<Vec<u8>>> {
        let norm = name.replace('\\', "/");
        let file_name = norm.rsplit('/').next().unwrap_or(&norm);
        if file_name.eq_ignore_ascii_case("gfxfontlib.swf")
            || file_name.eq_ignore_ascii_case("swtor_fonts.gfx")
            || file_name.eq_ignore_ascii_case("swtor_fonts.swf")
        {
            if let Some(found) = self.movies.lock().ok()?.get("swtor_fonts") {
                return found.clone();
            }
            let font_swf = self.font_library().map(Arc::new);
            self.movies
                .lock()
                .ok()?
                .insert("swtor_fonts".to_string(), font_swf.clone());
            return font_swf;
        }
        let stem = file_name
            .trim_end_matches(".gfx")
            .trim_end_matches(".swf")
            .to_ascii_lowercase();
        if let Some(found) = self.movies.lock().ok()?.get(&stem) {
            return found.clone();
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
            let cache_path = swf_cache_path(&stem, &bytes);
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
        self.movies.lock().ok()?.insert(stem, converted.clone());
        converted
    }

    /// SWTOR's shared font library (`/resources/gfx/fonts/swtor_fonts.gfx`),
    /// converted to a plain SWF so Ruffle can register its `DefineFont3` tags.
    pub fn font_library(&self) -> Option<Vec<u8>> {
        let bytes = self.read(FONT_LIBRARY)?;
        match convert::convert(&bytes, |_| None) {
            Ok((swf, _)) => Some(swf),
            Err(error) => {
                eprintln!("flash hud: swtor_fonts did not convert: {error}");
                None
            }
        }
    }

    /// A texture sheet's pixels, by the file name a movie asks for.
    fn picture(&self, name: &str) -> Option<Arc<Picture>> {
        let name = name.to_ascii_lowercase();
        if let Some(found) = self.pictures.lock().ok()?.get(&name) {
            return found.clone();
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
        self.pictures.lock().ok()?.insert(name, decoded.clone());
        decoded
    }

    /// Release decoded texture atlases and converted movie buffers once the
    /// initial HUD movies are loaded. Ability icons stay cached in `images`.
    pub fn clear_startup_caches(&self) {
        if let Ok(mut pictures) = self.pictures.lock() {
            pictures.clear();
            pictures.shrink_to_fit();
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
        if let Some(found) = self.images.lock().ok()?.get(address) {
            return found.clone();
        }
        let made = self.load_image_parsed(&parsed);
        self.images
            .lock()
            .ok()?
            .insert(address.to_string(), made.clone());
        made
    }

    /// Every `img://` address the HUD has asked for so far, with the size
    /// served, or `None` when nothing could be served. For checks and logs.
    pub fn asked_images(&self) -> Vec<(String, Option<(u32, u32)>)> {
        let Ok(images) = self.images.lock() else {
            return vec![];
        };
        let mut out: Vec<_> = images
            .iter()
            .map(|(k, v)| (k.clone(), v.as_ref().map(|i| (i.width, i.height))))
            .collect();
        out.sort();
        out
    }

    fn load_image_parsed(&self, parsed: &ParsedImageAddress) -> Option<Arc<Image>> {
        if parsed.is_render_target {
            return None;
        }
        // A picture the worker has already decoded only needs its size.
        if let Some(base) = self
            .prefetch
            .lock()
            .ok()
            .and_then(|state| state.done.get(&parsed.path).cloned())
        {
            let (w, h) = parsed.target_size;
            return Some(if w > 0 && h > 0 && (w, h) != (base.width, base.height) {
                Arc::new(resize(&base, w, h))
            } else {
                base
            });
        }
        // A collection item's plate picture: the store's pictures are not in
        // the install, so the item's own icon stands in.
        let path = self
            .collections()
            .and_then(|c| c.plate_icon_for(&parsed.path))
            .map(|icon| format!("gfx/icons/{}.dds", icon.to_ascii_lowercase()))
            .unwrap_or_else(|| parsed.path.clone());
        let bytes = self.read(&format!("/resources/{path}"))?;
        let image = decode_texture_rgba(&bytes, &path)?;
        let (w, h) = parsed.target_size;
        Some(Arc::new(if w > 0 && h > 0 && (w, h) != (image.width, image.height) {
            resize(&image, w, h)
        } else {
            image
        }))
    }

    /// Put an ability on the HUD under `id`, the number the host sends in
    /// `onChangedQuickSlot`. The HUD then asks for its icon and name by it.
    pub fn set_ability(&self, id: u32, ability: Ability) {
        self.prefetch_images([ability.icon.clone()]);
        if let Ok(mut abilities) = self.abilities.lock() {
            abilities.insert(id, ability);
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

    /// Set (or clear) the current target's level less the player's.
    pub fn set_target_level_gap(&self, gap: Option<i32>) {
        if let Ok(mut g) = self.target_level_gap.lock() {
            *g = gap;
        }
    }

    /// The current target's level less the player's, if there is a target.
    pub fn target_level_gap(&self) -> Option<i32> {
        *self.target_level_gap.lock().ok()?
    }

    pub fn set_missions(&self, missions: Vec<crate::panels::MissionEntry>) {
        if let Ok(mut guard) = self.missions.lock() {
            *guard = missions;
        }
    }

    pub fn missions(&self) -> Vec<crate::panels::MissionEntry> {
        self.missions.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn mission(&self, id: u32) -> Option<crate::panels::MissionEntry> {
        self.missions
            .lock()
            .ok()?
            .iter()
            .find(|m| m.id == id)
            .cloned()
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
            guard.insert(item.id, item);
        }
    }

    pub fn item(&self, id: u32) -> Option<crate::panels::ItemEntry> {
        if id >= crate::collections::PIECE_ID_BASE {
            return self.collection_piece(id);
        }
        self.items.lock().ok()?.get(&id).cloned()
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
                items.insert(it.id, it.clone());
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
        self.prefetch_images(list.iter().map(|c| c.icon.clone()));
        if let Ok(mut guard) = self.currencies.lock() {
            *guard = list;
        }
    }

    pub fn currencies(&self) -> Vec<crate::panels::CurrencyEntry> {
        self.currencies
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn set_ability_tabs(&self, tabs: Vec<crate::panels::AbilityTabEntry>) {
        if let Ok(mut guard) = self.ability_tabs.lock() {
            *guard = tabs;
        }
    }

    pub fn ability_tabs(&self) -> Vec<crate::panels::AbilityTabEntry> {
        self.ability_tabs
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// The ability the host put on the HUD under `id`.
    pub fn ability(&self, id: u32) -> Option<Ability> {
        self.abilities.lock().ok()?.get(&id).cloned()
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
    pub fn colour_table(&self) -> Vec<String> {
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
        let find = |bytes: &[u8]| {
            let nodes = fmt_swtor::gom::bucket::read(bytes).ok()?;
            nodes.iter().find(|n| n.name == COLOUR_TABLE)?.decode().ok()
        };
        if let Some(fields) = self.read(COLOUR_BUCKET).and_then(|b| find(&b)) {
            return Some(fields);
        }
        let install = self.install.lock().ok()?;
        for h in install.sweep_order() {
            if install
                .read_hash_prefix(h, 4)
                .and_then(Result::ok)
                .as_deref()
                != Some(b"PBUK")
            {
                continue;
            }
            if let Some(Ok(bytes)) = install.read_hash(h)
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
        self.install.lock().ok().map(|i| i.root.clone())
    }
}

#[cfg(test)]
mod relative_level_tests {
    use super::relative_level_colour_name;

    #[test]
    fn a_target_far_above_the_player_reads_red_and_one_at_par_yellow() {
        assert_eq!(relative_level_colour_name(9), "clr.font.alert_light");
        assert_eq!(relative_level_colour_name(3), "clr.font.hard");
        assert_eq!(relative_level_colour_name(0), "clr.font.medium");
        assert_eq!(relative_level_colour_name(-4), "clr.font.easy");
        assert_eq!(relative_level_colour_name(-10), "clr.font.bluegrey");
    }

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
