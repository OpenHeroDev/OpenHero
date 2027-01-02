//! Versioned per-character and legacy save-game storage.
//!
//! Consolidates OpenHero's character profiles, credits, quest logs, travel
//! discovery, and account-wide legacy state under `settings_dir()`:
//!
//! - `legacy/roster.txt`: character index (`schema_version = 1`).
//! - `legacy/wardrobe.txt`, `legacy/world_events.txt`, `legacy/galaxy_canon.txt`.
//! - `saves/<char_id>/character.txt`: authoritative character metadata and credit balance.
//! - `saves/<char_id>/quests.txt`, `travel.txt`, `character.look`, `gear.txt`, etc.
//!
//! All writes use a temporary file in the target directory followed by an
//! atomic rename so partial writes never corrupt existing saves.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::codex::Found;

/// Current on-disk schema version for all save and legacy files.
pub const SCHEMA_VERSION: u32 = 1;

/// Starting credit balance for a newly created or migrated character without
/// a prior `.credits` file.
pub const DEFAULT_CREDITS: i64 = 10_000;

/// Default character folder id used when no saved character is selected.
pub const DEFAULT_CHAR_ID: &str = "default";

/// Default campaign mode (`GAMEMODE_NONE` in `bwaui_character_create`).
pub const MODE_CAMPAIGN: u32 = 1;

/// Maximum number of loadout slots per character.
pub const MAX_LOADOUT_SLOTS: u8 = 10;

/// Default utility choices for a loadout slot.
pub const DEFAULT_UTILITIES: [u8; 8] = [0; 8];

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Error returned when parsing a versioned save or legacy file fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// The file specifies a `schema_version` newer than [`SCHEMA_VERSION`].
    UnsupportedSchemaVersion(u32),
    /// A required field or header was malformed.
    Malformed(String),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSchemaVersion(v) => {
                write!(
                    f,
                    "unsupported save schema_version {v} (expected <= {SCHEMA_VERSION})"
                )
            }
            Self::Malformed(msg) => write!(f, "malformed save data: {msg}"),
        }
    }
}

impl std::error::Error for SaveError {}

/// Returns the `legacy/` directory under `settings_dir`.
pub fn legacy_dir(settings_dir: &Path) -> PathBuf {
    settings_dir.join("legacy")
}

/// Returns the `saves/` directory under `settings_dir`.
pub fn saves_dir(settings_dir: &Path) -> PathBuf {
    settings_dir.join("saves")
}

/// Returns `saves/<char_id>/` under `settings_dir`.
pub fn char_dir(settings_dir: &Path, char_id: &str) -> PathBuf {
    saves_dir(settings_dir).join(char_id)
}

/// Returns `legacy/roster.txt` under `settings_dir`.
pub fn roster_path(settings_dir: &Path) -> PathBuf {
    legacy_dir(settings_dir).join("roster.txt")
}

/// Returns `legacy/world_events.txt` under `settings_dir`.
pub fn world_events_path(settings_dir: &Path) -> PathBuf {
    legacy_dir(settings_dir).join("world_events.txt")
}

/// Returns `legacy/galaxy_canon.txt` under `settings_dir`.
pub fn galaxy_canon_path(settings_dir: &Path) -> PathBuf {
    legacy_dir(settings_dir).join("galaxy_canon.txt")
}

/// Returns `saves/<char_id>/character.txt` under `settings_dir`.
pub fn character_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("character.txt")
}

/// Returns `saves/<char_id>/character.look` under `settings_dir`.
pub fn character_look_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("character.look")
}

/// Returns `saves/<char_id>/quests.txt` under `settings_dir`.
pub fn quests_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("quests.txt")
}

/// Returns `saves/<char_id>/gear.txt` under `settings_dir`.
pub fn gear_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("gear.txt")
}

/// Returns `saves/<char_id>/saber.txt` under `settings_dir`: the lightsaber
/// the character built, if they built one.
pub fn saber_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("saber.txt")
}

/// Returns `saves/<char_id>/outfits.txt` under `settings_dir`.
pub fn outfits_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("outfits.txt")
}

/// Returns `saves/<char_id>/travel.txt` under `settings_dir`.
pub fn travel_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("travel.txt")
}

/// Returns `saves/<char_id>/codex.txt` under `settings_dir`: the codex
/// entries the character has found.
pub fn codex_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("codex.txt")
}

/// Writes `content` to a temporary file in the same directory as `path` and
/// renames it into place.
pub fn atomic_write(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("save");
    let tmp = parent.join(format!(".{name}.tmp.{pid}.{seq}"));
    if let Err(err) = std::fs::write(&tmp, content) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Atomically writes UTF-8 text to `path`.
pub fn atomic_write_str(path: &Path, content: &str) -> std::io::Result<()> {
    atomic_write(path, content.as_bytes())
}

/// Copies `src` to `dst` atomically without modifying `src`.
fn atomic_copy(src: &Path, dst: &Path) -> std::io::Result<()> {
    let bytes = std::fs::read(src)?;
    atomic_write(dst, &bytes)
}

/// Parses a `schema_version = <n>` or `schema_version <n>` line value.
fn parse_schema_version(raw: &str) -> Result<u32, SaveError> {
    let trimmed = raw.trim().trim_start_matches('=').trim();
    let version = trimmed
        .parse::<u32>()
        .map_err(|_| SaveError::Malformed(format!("invalid schema_version '{raw}'")))?;
    if version == 0 || version > SCHEMA_VERSION {
        return Err(SaveError::UnsupportedSchemaVersion(version));
    }
    Ok(version)
}

/// Splits a `key = value` or `key value` line into `(key, value)`.
fn split_kv(line: &str) -> (&str, &str) {
    if let Some((k, v)) = line.split_once('=') {
        let k = k.trim();
        // Only treat `=` as separator when the key has no spaces.
        if !k.contains(' ') {
            return (k, v.trim());
        }
    }
    line.split_once(' ')
        .map_or((line.trim(), ""), |(k, v)| (k.trim(), v.trim()))
}

fn parse_utilities(raw: &str) -> [u8; 8] {
    let mut out = DEFAULT_UTILITIES;
    for (idx, part) in raw.split(',').take(8).enumerate() {
        out[idx] = part.trim().parse::<u8>().unwrap_or(0);
    }
    out
}

fn format_utilities(utilities: &[u8; 8]) -> String {
    utilities
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// One saved loadout slot stored inside `character.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedLoadoutSlot {
    pub slot: u8,
    pub name: String,
    pub loadout_key: String,
    pub discipline_key: String,
    pub utilities: [u8; 8],
    pub quickbar: Vec<String>,
    /// The ability wheel's places, if the player rearranged them.
    pub wheel: Vec<String>,
    pub gear: Vec<String>,
    pub outfit: Option<u32>,
}

/// A character's rested experience as they were last seen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rested {
    pub xp: u32,
    /// When that was, in Unix seconds; 0 for a save from before this was kept.
    pub at: u64,
    /// Whether they were in a rest area.
    pub in_area: bool,
}

impl Rested {
    /// Reads `<xp> <at> <0 or 1>`; anything missing or unreadable is 0.
    fn parse(value: &str) -> Self {
        let mut parts = value.split_whitespace().map(|p| p.parse().unwrap_or(0));
        let mut next = || parts.next().unwrap_or(0u64);
        Self {
            xp: u32::try_from(next()).unwrap_or(0),
            at: next(),
            in_area: next() == 1,
        }
    }

    /// The seconds between then and `now`.
    pub fn away(self, now: u64) -> u64 {
        if self.at == 0 {
            return 0;
        }
        now.saturating_sub(self.at)
    }
}

/// One character's `saves/<char_id>/character.txt` profile, including the
/// single authoritative credit balance.
#[derive(Debug, Clone, PartialEq)]
pub struct SaveProfile {
    pub schema_version: u32,
    pub rested: Rested,
    pub char_id: String,
    pub name: String,
    pub class: String,
    pub level: u32,
    pub xp: u32,
    pub credits: i64,
    pub light_points: i64,
    pub dark_points: i64,
    pub planet: String,
    pub look: Option<PathBuf>,
    pub played: u64,
    pub area: Option<String>,
    pub at: Option<String>,
    pub yaw: Option<f32>,
    pub kit: Option<(String, String)>,
    pub mode: u32,
    pub shared_galaxy_opt_in: bool,
    /// The combat style chosen first, kept once there is a second.
    pub first_style: Option<String>,
    pub second_style: Option<String>,
    pub second_style_unlocked: bool,
    pub active_loadout: u8,
    pub loadouts: Vec<SavedLoadoutSlot>,
    /// The options that belong to this character, as `input::options::Rules`
    /// writes them. `None` for one who has only had the shared options.
    pub rules: Option<String>,
}

impl SaveProfile {
    /// Creates a new profile with default values for `char_id`.
    pub fn new(
        char_id: impl Into<String>,
        class: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            rested: Rested::default(),
            char_id: char_id.into(),
            name: name.into(),
            class: class.into(),
            level: 1,
            xp: 0,
            credits: DEFAULT_CREDITS,
            light_points: 0,
            dark_points: 0,
            planet: String::new(),
            look: None,
            played: 0,
            area: None,
            at: None,
            yaw: None,
            kit: None,
            mode: MODE_CAMPAIGN,
            shared_galaxy_opt_in: false,
            first_style: None,
            second_style: None,
            second_style_unlocked: false,
            active_loadout: 1,
            loadouts: Vec::new(),
            rules: None,
        }
    }

    /// Loads `saves/<char_id>/character.txt` if present and valid.
    pub fn load(settings_dir: &Path, char_id: &str) -> Option<Self> {
        let text = std::fs::read_to_string(character_path(settings_dir, char_id)).ok()?;
        Self::from_text(char_id, &text).ok()
    }

    /// Atomically writes `saves/<char_id>/character.txt`.
    pub fn save(&self, settings_dir: &Path) -> std::io::Result<()> {
        atomic_write_str(
            &character_path(settings_dir, &self.char_id),
            &self.to_text(),
        )
    }

    /// Reads the authoritative credit balance for `char_id`, returning
    /// [`DEFAULT_CREDITS`] when no profile exists yet.
    pub fn load_credits(settings_dir: &Path, char_id: &str) -> i64 {
        Self::load(settings_dir, char_id).map_or(DEFAULT_CREDITS, |p| p.credits)
    }

    /// Updates only the credit balance in `saves/<char_id>/character.txt`,
    /// creating a minimal profile for `char_id` if none exists yet.
    pub fn save_credits(settings_dir: &Path, char_id: &str, credits: i64) -> std::io::Result<()> {
        let mut profile = Self::load(settings_dir, char_id)
            .unwrap_or_else(|| Self::new(char_id, "jedi_knight", "Hero"));
        profile.credits = credits;
        profile.save(settings_dir)
    }

    /// Loads an alt character's save files read-only for summoning as a
    /// companion (`character.txt`, `character.look`, `gear.txt`, `outfits.txt`).
    pub fn load_alt_companion_readonly(
        settings_dir: &Path,
        alt_char_id: &str,
    ) -> Option<ReadOnlyAltCompanion> {
        let profile = Self::load(settings_dir, alt_char_id)?;
        let look_text =
            std::fs::read_to_string(character_look_path(settings_dir, alt_char_id)).ok();
        let gear_text = std::fs::read_to_string(gear_path(settings_dir, alt_char_id)).ok();
        let outfits_text = std::fs::read_to_string(outfits_path(settings_dir, alt_char_id)).ok();
        Some(ReadOnlyAltCompanion {
            profile,
            look_text,
            gear_text,
            outfits_text,
        })
    }

    /// Parses a `character.txt` or legacy `.toon` document.
    pub fn from_text(char_id: &str, text: &str) -> Result<Self, SaveError> {
        let mut profile = Self::new(char_id, "jedi_knight", "");
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = split_kv(line);
            match key {
                "schema_version" => {
                    profile.schema_version = parse_schema_version(value)?;
                }
                "name" => profile.name = value.to_string(),
                "class" => profile.class = value.to_string(),
                "level" => profile.level = value.parse().unwrap_or(1),
                "xp" => profile.xp = value.parse().unwrap_or(0),
                "rested" => profile.rested = Rested::parse(value),
                "credits" => profile.credits = value.parse().unwrap_or(DEFAULT_CREDITS),
                "light_points" => profile.light_points = value.parse().unwrap_or(0),
                "dark_points" => profile.dark_points = value.parse().unwrap_or(0),
                "planet" => profile.planet = value.to_string(),
                "look" if !value.is_empty() => profile.look = Some(PathBuf::from(value)),
                "played" => profile.played = value.parse().unwrap_or(0),
                "area" if !value.is_empty() => profile.area = Some(value.to_string()),
                "at" if !value.is_empty() => profile.at = Some(value.to_string()),
                "yaw" if !value.is_empty() => profile.yaw = value.parse().ok(),
                "mode" => profile.mode = value.parse().unwrap_or(MODE_CAMPAIGN),
                "shared_galaxy_opt_in" => {
                    profile.shared_galaxy_opt_in = value == "true" || value == "1";
                }
                "kit" => {
                    if let Some((l, d)) = value.split_once(' ') {
                        profile.kit = Some((l.trim().to_string(), d.trim().to_string()));
                    }
                }
                "first_style" if !value.is_empty() => {
                    profile.first_style = Some(value.to_string());
                }
                "second_style" if !value.is_empty() => {
                    profile.second_style = Some(value.to_string());
                }
                "second_style_unlocked" => {
                    profile.second_style_unlocked = value == "true" || value == "1";
                }
                "active_loadout" => {
                    profile.active_loadout =
                        value.parse::<u8>().unwrap_or(1).clamp(1, MAX_LOADOUT_SLOTS);
                }
                "rules" if !value.is_empty() => profile.rules = Some(value.to_string()),
                "loadout" => {
                    let mut parts = value.splitn(5, ' ');
                    if let (Some(slot_s), Some(lk), Some(dk), Some(util_s), Some(name)) = (
                        parts.next(),
                        parts.next(),
                        parts.next(),
                        parts.next(),
                        parts.next(),
                    ) && let Ok(slot) = slot_s.parse::<u8>()
                    {
                        profile.loadouts.push(SavedLoadoutSlot {
                            slot,
                            name: name.trim().to_string(),
                            loadout_key: lk.to_string(),
                            discipline_key: dk.to_string(),
                            utilities: parse_utilities(util_s),
                            quickbar: Vec::new(),
                            wheel: Vec::new(),
                            gear: Vec::new(),
                            outfit: None,
                        });
                    }
                }
                "loadout_gear" => {
                    if let Some((slot_s, items)) = value.split_once(' ')
                        && let Ok(slot) = slot_s.parse::<u8>()
                        && let Some(entry) = profile.loadouts.iter_mut().find(|s| s.slot == slot)
                    {
                        entry.gear = items
                            .split('|')
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect();
                    }
                }
                "loadout_bar" => {
                    if let Some((slot_s, items)) = value.split_once(' ')
                        && let Ok(slot) = slot_s.parse::<u8>()
                        && let Some(entry) = profile.loadouts.iter_mut().find(|s| s.slot == slot)
                    {
                        entry.quickbar = items
                            .split('|')
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect();
                    }
                }
                "loadout_wheel" => {
                    if let Some((slot_s, places)) = value.split_once(' ')
                        && let Ok(slot) = slot_s.parse::<u8>()
                        && let Some(entry) = profile.loadouts.iter_mut().find(|s| s.slot == slot)
                    {
                        entry.wheel = places
                            .split('|')
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect();
                    }
                }
                "loadout_outfit" => {
                    if let Some((slot_s, outfit_s)) = value.split_once(' ')
                        && let Ok(slot) = slot_s.parse::<u8>()
                        && let Ok(outfit) = outfit_s.parse::<u32>()
                        && let Some(entry) = profile.loadouts.iter_mut().find(|s| s.slot == slot)
                    {
                        entry.outfit = Some(outfit);
                    }
                }
                _ => {}
            }
        }
        Ok(profile)
    }

    /// Serializes the profile in `schema_version = 1` plain-text format.
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "schema_version = {}\nname {}\nclass {}\nlevel {}\ncredits {}\nplanet {}\nplayed {}\n",
            SCHEMA_VERSION,
            self.name,
            self.class,
            self.level,
            self.credits,
            self.planet,
            self.played
        );
        if self.xp > 0 {
            out.push_str(&format!("xp {}\n", self.xp));
        }
        if self.rested != Rested::default() {
            let Rested { xp, at, in_area } = self.rested;
            out.push_str(&format!("rested {xp} {at} {}\n", u8::from(in_area)));
        }
        if self.light_points != 0 {
            out.push_str(&format!("light_points {}\n", self.light_points));
        }
        if self.dark_points != 0 {
            out.push_str(&format!("dark_points {}\n", self.dark_points));
        }
        if let Some(look) = &self.look {
            out.push_str(&format!("look {}\n", look.display()));
        }
        if let (Some(area), Some(at)) = (&self.area, &self.at) {
            out.push_str(&format!("area {area}\nat {at}\n"));
        }
        if let Some(yaw) = self.yaw {
            out.push_str(&format!("yaw {yaw:.3}\n"));
        }
        if let Some((loadout, discipline)) = &self.kit {
            out.push_str(&format!("kit {loadout} {discipline}\n"));
        }
        if self.mode != MODE_CAMPAIGN {
            out.push_str(&format!("mode {}\n", self.mode));
        }
        if self.shared_galaxy_opt_in {
            out.push_str("shared_galaxy_opt_in true\n");
        }
        if let Some(style) = &self.first_style {
            out.push_str(&format!("first_style {style}\n"));
        }
        if let Some(style) = &self.second_style {
            out.push_str(&format!("second_style {style}\n"));
        }
        if self.second_style_unlocked {
            out.push_str("second_style_unlocked true\n");
        }
        if let Some(rules) = &self.rules {
            out.push_str(&format!("rules {rules}\n"));
        }
        if self.active_loadout != 1 || !self.loadouts.is_empty() {
            out.push_str(&format!("active_loadout {}\n", self.active_loadout));
        }
        for slot in &self.loadouts {
            out.push_str(&format!(
                "loadout {} {} {} {} {}\n",
                slot.slot,
                slot.loadout_key,
                slot.discipline_key,
                format_utilities(&slot.utilities),
                slot.name
            ));
            if !slot.gear.is_empty() {
                out.push_str(&format!(
                    "loadout_gear {} {}\n",
                    slot.slot,
                    slot.gear.join("|")
                ));
            }
            if !slot.quickbar.is_empty() {
                out.push_str(&format!(
                    "loadout_bar {} {}\n",
                    slot.slot,
                    slot.quickbar.join("|")
                ));
            }
            if !slot.wheel.is_empty() {
                out.push_str(&format!(
                    "loadout_wheel {} {}\n",
                    slot.slot,
                    slot.wheel.join("|")
                ));
            }
            if let Some(outfit) = slot.outfit {
                out.push_str(&format!("loadout_outfit {} {}\n", slot.slot, outfit));
            }
        }
        out
    }
}

/// One character summary row in `legacy/roster.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterEntry {
    pub id: String,
    pub name: String,
    pub class: String,
    pub level: u32,
    pub area: String,
    pub shared_galaxy: bool,
}

impl RosterEntry {
    /// Builds a roster summary row from a [`SaveProfile`].
    pub fn from_profile(profile: &SaveProfile) -> Self {
        Self {
            id: profile.char_id.clone(),
            name: profile.name.clone(),
            class: profile.class.clone(),
            level: profile.level,
            area: profile
                .area
                .clone()
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| profile.planet.clone()),
            shared_galaxy: profile.shared_galaxy_opt_in,
        }
    }
}

/// Account-wide character index stored in `legacy/roster.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyRoster {
    pub schema_version: u32,
    pub last_id: u32,
    pub entries: Vec<RosterEntry>,
}

impl Default for LegacyRoster {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            last_id: 0,
            entries: Vec::new(),
        }
    }
}

impl LegacyRoster {
    /// Loads `legacy/roster.txt`, returning an empty roster if absent or invalid.
    pub fn load(settings_dir: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(roster_path(settings_dir)) else {
            return Self::default();
        };
        Self::from_text(&text).unwrap_or_default()
    }

    /// Atomically writes `legacy/roster.txt`.
    pub fn save(&self, settings_dir: &Path) -> std::io::Result<()> {
        atomic_write_str(&roster_path(settings_dir), &self.to_text())
    }

    /// Parses `legacy/roster.txt` in `schema_version = 1` format.
    pub fn from_text(text: &str) -> Result<Self, SaveError> {
        let mut roster = Self::default();
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                let k = key.trim();
                let v = value.trim();
                match k {
                    "schema_version" => roster.schema_version = parse_schema_version(v)?,
                    "last_id" => roster.last_id = v.parse().unwrap_or(0),
                    _ => {}
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("entry |") {
                let parts: Vec<&str> = rest.split('|').map(str::trim).collect();
                if parts.len() >= 6 {
                    roster.entries.push(RosterEntry {
                        id: parts[0].to_string(),
                        name: parts[1].to_string(),
                        class: parts[2].to_string(),
                        level: parts[3].parse().unwrap_or(1),
                        area: parts[4].to_string(),
                        shared_galaxy: parts[5] == "true" || parts[5] == "1",
                    });
                }
            }
        }
        Ok(roster)
    }

    /// Serializes the roster to `schema_version = 1` plain text.
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "schema_version = {}\nlast_id = {}\n",
            SCHEMA_VERSION, self.last_id
        );
        for e in &self.entries {
            let clean_name = e.name.replace('|', " ");
            let clean_area = e.area.replace('|', " ");
            out.push_str(&format!(
                "entry | {} | {} | {} | {} | {} | {}\n",
                e.id, clean_name, e.class, e.level, clean_area, e.shared_galaxy
            ));
        }
        out
    }

    /// Inserts or updates a roster entry by `id`.
    pub fn upsert(&mut self, entry: RosterEntry) {
        if let Ok(num) = entry.id.parse::<u32>() {
            self.last_id = self.last_id.max(num);
        }
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
    }

    /// Removes a character from the roster index by `id`.
    pub fn remove(&mut self, id: &str) {
        self.entries.retain(|e| e.id != id);
    }

    /// Allocates the next monotonically increasing numeric character id.
    pub fn next_id(&mut self) -> u32 {
        let max_entry = self
            .entries
            .iter()
            .filter_map(|e| e.id.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        let id = self.last_id.max(max_entry) + 1;
        self.last_id = id;
        id
    }
}

/// Loads all [`SaveProfile`] records present under `saves/*/character.txt`.
pub fn load_all_profiles(settings_dir: &Path) -> Vec<SaveProfile> {
    let dir = saves_dir(settings_dir);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_dir() {
                return None;
            }
            let char_id = path.file_name()?.to_str()?;
            SaveProfile::load(settings_dir, char_id)
        })
        .collect()
}

/// Loads `saves/<char_id>/quests.txt` if present.
pub fn load_quests_text(settings_dir: &Path, char_id: &str) -> Option<String> {
    std::fs::read_to_string(quests_path(settings_dir, char_id)).ok()
}

/// Atomically writes `saves/<char_id>/quests.txt`.
pub fn save_quests_text(settings_dir: &Path, char_id: &str, text: &str) -> std::io::Result<()> {
    atomic_write_str(&quests_path(settings_dir, char_id), text)
}

/// Loads discovered taxi record names from `saves/<char_id>/travel.txt`.
///
/// Returns `None` when `travel.txt` does not exist yet.
pub fn load_discovered_taxis(settings_dir: &Path, char_id: &str) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(travel_path(settings_dir, char_id)).ok()?;
    let mut records = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = split_kv(line);
        if key == "schema_version" {
            if parse_schema_version(value).is_err() {
                return None;
            }
            continue;
        }
        if key == "taxi" && !value.is_empty() {
            records.push(value.to_string());
        }
    }
    Some(records)
}

/// Atomically writes discovered taxi record names to `saves/<char_id>/travel.txt`
/// while preserving any other `travel.txt` keys such as `bind` or `docked_area`.
pub fn save_discovered_taxis(
    settings_dir: &Path,
    char_id: &str,
    records: &[String],
) -> std::io::Result<()> {
    let path = travel_path(settings_dir, char_id);
    let mut preserved = Vec::new();
    if let Ok(existing) = std::fs::read_to_string(&path) {
        for raw_line in existing.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, _) = split_kv(line);
            if key != "schema_version" && key != "taxi" {
                preserved.push(line.to_string());
            }
        }
    }
    let mut sorted = records.to_vec();
    sorted.sort();
    sorted.dedup();
    let mut out = format!("schema_version = {SCHEMA_VERSION}\n");
    for line in preserved {
        out.push_str(&line);
        out.push('\n');
    }
    for rec in sorted {
        out.push_str(&format!("taxi {rec}\n"));
    }
    atomic_write_str(&path, &out)
}

/// The codex entries the character has found: none without a file yet.
///
/// # Errors
/// When the file is there and cannot be read. The entries are unknown then,
/// so nothing may be written over them.
pub fn load_codex(settings_dir: &Path, char_id: &str) -> std::io::Result<Found> {
    match std::fs::read_to_string(codex_path(settings_dir, char_id)) {
        Ok(text) => Ok(Found::from_text(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Found::default()),
        Err(e) => Err(e),
    }
}

/// Atomically writes `saves/<char_id>/codex.txt`.
pub fn save_codex(settings_dir: &Path, char_id: &str, found: &Found) -> std::io::Result<()> {
    atomic_write_str(&codex_path(settings_dir, char_id), &found.to_text())
}

/// Per-character files copied into and restored from a manual save slot.
const SLOT_CHAR_FILES: [&str; 13] = [
    "character.txt",
    "character.look",
    "quests.txt",
    "gear.txt",
    "saber.txt",
    "outfits.txt",
    "travel.txt",
    "codex.txt",
    "crafting.txt",
    "mail.txt",
    "companions.txt",
    "currencies.txt",
    crate::script_unlocks::FILE_NAME,
];

/// Metadata stored in `saves/<char_id>/slots/<slot_id>/slot.txt`.
#[derive(Debug, Clone, PartialEq)]
pub struct SaveSlotMeta {
    /// Sanitized folder id under `saves/<char_id>/slots/`.
    pub slot_id: String,
    /// Human-readable label shown in the Save/Load modal.
    pub label: String,
    /// Unix timestamp in seconds when the slot was written.
    pub saved_at: u64,
    /// Active area identifier (`id` or path).
    pub area_id: String,
    /// Display name of the active area.
    pub area_name: String,
    /// Player world position `(x, y, z)` in metres.
    pub pos: [f32; 3],
    /// Player facing yaw in radians.
    pub yaw: f32,
    /// Character level when saved.
    pub level: u32,
    /// Character XP when saved.
    pub xp: u32,
    /// Character credit balance when saved.
    pub credits: i64,
}

impl SaveSlotMeta {
    /// Serializes this metadata record to `slot.txt` format (`schema_version = 1`).
    pub fn to_text(&self) -> String {
        format!(
            "schema_version = {SCHEMA_VERSION}\n\
             slot_id = {}\n\
             label = {}\n\
             saved_at = {}\n\
             area_id = {}\n\
             area_name = {}\n\
             pos = {:.4} {:.4} {:.4}\n\
             yaw = {:.6}\n\
             level = {}\n\
             xp = {}\n\
             credits = {}\n",
            sanitize_slot_id(&self.slot_id),
            self.label.replace(['\r', '\n'], " "),
            self.saved_at,
            self.area_id.replace(['\r', '\n'], " "),
            self.area_name.replace(['\r', '\n'], " "),
            self.pos[0],
            self.pos[1],
            self.pos[2],
            self.yaw,
            self.level,
            self.xp,
            self.credits,
        )
    }

    /// Parses a `slot.txt` file, checking `schema_version = 1`.
    pub fn from_text(text: &str) -> Result<Self, SaveError> {
        let mut slot_id = String::new();
        let mut label = String::new();
        let mut saved_at = 0u64;
        let mut area_id = String::new();
        let mut area_name = String::new();
        let mut pos = [0.0f32; 3];
        let mut yaw = 0.0f32;
        let mut level = 1u32;
        let mut xp = 0u32;
        let mut credits = 0i64;
        let mut seen_version = false;

        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = split_kv(line);
            match key {
                "schema_version" => {
                    parse_schema_version(value)?;
                    seen_version = true;
                }
                "slot_id" => slot_id = sanitize_slot_id(value),
                "label" => label = value.to_string(),
                "saved_at" => saved_at = value.parse().unwrap_or(0),
                "area_id" => area_id = value.to_string(),
                "area_name" => area_name = value.to_string(),
                "pos" => {
                    let mut parts = value.split_whitespace();
                    let x = parts.next().and_then(|s| s.parse::<f32>().ok());
                    let y = parts.next().and_then(|s| s.parse::<f32>().ok());
                    let z = parts.next().and_then(|s| s.parse::<f32>().ok());
                    if let (Some(x), Some(y), Some(z)) = (x, y, z) {
                        pos = [x, y, z];
                    }
                }
                "yaw" => yaw = value.parse().unwrap_or(0.0),
                "level" => level = value.parse().unwrap_or(1).max(1),
                "xp" => xp = value.parse().unwrap_or(0),
                "credits" => credits = value.parse().unwrap_or(0),
                _ => {}
            }
        }

        if !seen_version {
            return Err(SaveError::Malformed(
                "missing schema_version in slot.txt".into(),
            ));
        }
        if slot_id.is_empty() {
            return Err(SaveError::Malformed("missing slot_id in slot.txt".into()));
        }

        Ok(Self {
            slot_id,
            label,
            saved_at,
            area_id,
            area_name,
            pos,
            yaw,
            level,
            xp,
            credits,
        })
    }
}

/// Sanitizes a manual save slot id to `[A-Za-z0-9_-]`, preventing path traversal.
pub fn sanitize_slot_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "slot".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Returns `saves/<char_id>/slots/` under `settings_dir`.
pub fn slots_dir(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("slots")
}

/// Returns `saves/<char_id>/slots/<slot_id>/` under `settings_dir`.
pub fn slot_dir(settings_dir: &Path, char_id: &str, slot_id: &str) -> PathBuf {
    slots_dir(settings_dir, char_id).join(sanitize_slot_id(slot_id))
}

/// Returns `saves/<char_id>/slots/<slot_id>/slot.txt` under `settings_dir`.
pub fn slot_meta_path(settings_dir: &Path, char_id: &str, slot_id: &str) -> PathBuf {
    slot_dir(settings_dir, char_id, slot_id).join("slot.txt")
}

/// Lists all valid manual save slots for `char_id`, sorted newest-first by
/// `saved_at` and then `slot_id`.
pub fn list_save_slots(settings_dir: &Path, char_id: &str) -> Vec<SaveSlotMeta> {
    let dir = slots_dir(settings_dir, char_id);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let meta_path = path.join("slot.txt");
        if let Ok(text) = std::fs::read_to_string(&meta_path)
            && let Ok(meta) = SaveSlotMeta::from_text(&text)
        {
            out.push(meta);
        }
    }
    out.sort_by(|a, b| {
        b.saved_at
            .cmp(&a.saved_at)
            .then_with(|| b.slot_id.cmp(&a.slot_id))
    });
    out
}

/// Snapshots all existing per-character save files into `saves/<char_id>/slots/<slot_id>/`
/// and writes `slot.txt` atomically.
pub fn create_save_slot(
    settings_dir: &Path,
    char_id: &str,
    meta: &SaveSlotMeta,
) -> std::io::Result<SaveSlotMeta> {
    let safe_id = sanitize_slot_id(&meta.slot_id);
    let mut stored = meta.clone();
    stored.slot_id = safe_id.clone();

    let src_dir = char_dir(settings_dir, char_id);
    let dst_dir = slot_dir(settings_dir, char_id, &safe_id);
    std::fs::create_dir_all(&dst_dir)?;

    for file_name in SLOT_CHAR_FILES {
        let src = src_dir.join(file_name);
        let dst = dst_dir.join(file_name);
        if src.is_file() {
            atomic_copy(&src, &dst)?;
        } else if file_name != "character.txt" && dst.is_file() {
            std::fs::remove_file(&dst)?;
        }
    }
    atomic_write_str(
        &slot_meta_path(settings_dir, char_id, &safe_id),
        &stored.to_text(),
    )?;
    Ok(stored)
}

/// Restores all saved character files from `saves/<char_id>/slots/<slot_id>/`
/// back into `saves/<char_id>/`, keeping the slot intact so it can be loaded again.
pub fn restore_save_slot(
    settings_dir: &Path,
    char_id: &str,
    slot_id: &str,
) -> std::io::Result<SaveSlotMeta> {
    let safe_id = sanitize_slot_id(slot_id);
    let meta_path = slot_meta_path(settings_dir, char_id, &safe_id);
    let meta_text = std::fs::read_to_string(&meta_path)?;
    let meta = SaveSlotMeta::from_text(&meta_text)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;

    let src_dir = slot_dir(settings_dir, char_id, &safe_id);
    let dst_dir = char_dir(settings_dir, char_id);
    std::fs::create_dir_all(&dst_dir)?;

    for file_name in SLOT_CHAR_FILES {
        let src = src_dir.join(file_name);
        let dst = dst_dir.join(file_name);
        if src.is_file() {
            atomic_copy(&src, &dst)?;
        } else if file_name != "character.txt" && dst.is_file() {
            std::fs::remove_file(&dst)?;
        }
    }
    Ok(meta)
}

/// Deletes `saves/<char_id>/slots/<slot_id>/` if it exists.
pub fn delete_save_slot(settings_dir: &Path, char_id: &str, slot_id: &str) -> std::io::Result<()> {
    let dir = slot_dir(settings_dir, char_id, slot_id);
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// Summary of what [`migrate_legacy_saves`] copied on startup.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    /// True when `saves/` already existed and migration was skipped.
    pub skipped_existing: bool,
    /// Character ids migrated into `saves/<char_id>/`.
    pub migrated_chars: Vec<String>,
}

/// Performs non-destructive startup migration from legacy `characters/*.toon`,
/// `.credits`, `.taxis`, `.quests`, `.gear`, `.look`, and root `character.look`
/// / `quests.txt` / `taxis.txt` / `taxis.credits` into `saves/<char_id>/` and
/// `legacy/roster.txt`.
///
/// Does nothing if `saves/` already exists. Never deletes any original file.
pub fn migrate_legacy_saves(settings_dir: &Path) -> std::io::Result<MigrationReport> {
    if saves_dir(settings_dir).exists() {
        return Ok(MigrationReport {
            skipped_existing: true,
            migrated_chars: Vec::new(),
        });
    }

    let mut report = MigrationReport::default();
    let mut roster = LegacyRoster::default();

    let chars_dir = settings_dir.join("characters");
    if chars_dir.is_dir() {
        if let Some(last_id) = std::fs::read_to_string(chars_dir.join("last_id.txt"))
            .ok()
            .and_then(|t| t.trim().parse::<u32>().ok())
        {
            roster.last_id = last_id;
        }

        let mut toon_files: Vec<(u32, PathBuf)> = std::fs::read_dir(&chars_dir)?
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("toon") {
                    return None;
                }
                let id = path.file_stem()?.to_str()?.parse::<u32>().ok()?;
                Some((id, path))
            })
            .collect();
        toon_files.sort_by_key(|(id, _)| *id);

        for (id, toon_path) in toon_files {
            let char_id = id.to_string();
            let Ok(text) = std::fs::read_to_string(&toon_path) else {
                continue;
            };
            let Ok(mut profile) = SaveProfile::from_text(&char_id, &text) else {
                continue;
            };
            if let Some(credits) = std::fs::read_to_string(chars_dir.join(format!("{id}.credits")))
                .ok()
                .and_then(|t| t.trim().parse::<i64>().ok())
            {
                profile.credits = credits;
            }

            let legacy_look = chars_dir.join(format!("{id}.look"));
            let dst_look = character_look_path(settings_dir, &char_id);
            if legacy_look.is_file() {
                atomic_copy(&legacy_look, &dst_look)?;
                profile.look = Some(dst_look);
            } else if let Some(look_path) = &profile.look
                && look_path.is_file()
            {
                atomic_copy(look_path, &dst_look)?;
                profile.look = Some(dst_look);
            }

            let legacy_quests = chars_dir.join(format!("{id}.quests"));
            if legacy_quests.is_file() {
                atomic_copy(&legacy_quests, &quests_path(settings_dir, &char_id))?;
            }

            let legacy_gear = chars_dir.join(format!("{id}.gear"));
            if legacy_gear.is_file() {
                atomic_copy(&legacy_gear, &gear_path(settings_dir, &char_id))?;
            }

            let legacy_taxis = chars_dir.join(format!("{id}.taxis"));
            if let Ok(taxis_text) = std::fs::read_to_string(&legacy_taxis) {
                let records: Vec<String> = taxis_text
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(String::from)
                    .collect();
                save_discovered_taxis(settings_dir, &char_id, &records)?;
            }

            profile.save(settings_dir)?;
            roster.upsert(RosterEntry::from_profile(&profile));
            report.migrated_chars.push(char_id);
        }
    }

    let root_look = settings_dir.join("character.look");
    let root_quests = settings_dir.join("quests.txt");
    let root_taxis = settings_dir.join("taxis.txt");
    let root_credits = settings_dir.join("taxis.credits");
    let has_root_files = root_look.is_file()
        || root_quests.is_file()
        || root_taxis.is_file()
        || root_credits.is_file();

    if has_root_files {
        let mut profile = SaveProfile::new(DEFAULT_CHAR_ID, "jedi_knight", "Hero");
        profile.planet = "Tython".to_string();
        if let Some(credits) = std::fs::read_to_string(&root_credits)
            .ok()
            .and_then(|t| t.trim().parse::<i64>().ok())
        {
            profile.credits = credits;
        }
        if root_look.is_file() {
            let dst_look = character_look_path(settings_dir, DEFAULT_CHAR_ID);
            atomic_copy(&root_look, &dst_look)?;
            profile.look = Some(dst_look);
        }
        if root_quests.is_file() {
            atomic_copy(&root_quests, &quests_path(settings_dir, DEFAULT_CHAR_ID))?;
        }
        if let Ok(taxis_text) = std::fs::read_to_string(&root_taxis) {
            let records: Vec<String> = taxis_text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect();
            save_discovered_taxis(settings_dir, DEFAULT_CHAR_ID, &records)?;
        }
        profile.save(settings_dir)?;
        roster.upsert(RosterEntry::from_profile(&profile));
        report.migrated_chars.push(DEFAULT_CHAR_ID.to_string());
    }

    if !report.migrated_chars.is_empty() {
        roster.save(settings_dir)?;
        ensure_legacy_stubs(settings_dir)?;
    }

    Ok(report)
}

/// Read-only snapshot of a summoned alt character's save files.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadOnlyAltCompanion {
    pub profile: SaveProfile,
    pub look_text: Option<String>,
    pub gear_text: Option<String>,
    pub outfits_text: Option<String>,
}

/// Ownership boundary ensuring all XP, credits, loot, and quest updates write
/// strictly to `saves/<host_char_id>/` even when controlling a summoned alt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSaveTarget {
    pub host_char_id: String,
}

impl HostSaveTarget {
    /// Creates a save router bound to `host_char_id`.
    pub fn new(host_char_id: impl Into<String>) -> Self {
        Self {
            host_char_id: host_char_id.into(),
        }
    }

    /// Writes `credits` strictly to `saves/<host_char_id>/character.txt`.
    pub fn save_credits(&self, settings_dir: &Path, credits: i64) -> std::io::Result<()> {
        SaveProfile::save_credits(settings_dir, &self.host_char_id, credits)
    }

    /// Writes `level` and `xp` strictly to `saves/<host_char_id>/character.txt`.
    pub fn save_progress(&self, settings_dir: &Path, level: u32, xp: u32) -> std::io::Result<()> {
        let mut profile = SaveProfile::load(settings_dir, &self.host_char_id)
            .unwrap_or_else(|| SaveProfile::new(&self.host_char_id, "jedi_knight", "Hero"));
        profile.level = level;
        profile.xp = xp;
        profile.save(settings_dir)
    }

    /// Writes `quests_text` strictly to `saves/<host_char_id>/quests.txt`.
    pub fn save_quests(&self, settings_dir: &Path, quests_text: &str) -> std::io::Result<()> {
        save_quests_text(settings_dir, &self.host_char_id, quests_text)
    }
}

/// Ensures the account-wide legacy stub files exist with `schema_version = 1`.
fn ensure_legacy_stubs(settings_dir: &Path) -> std::io::Result<()> {
    for name in ["wardrobe.txt", "world_events.txt", "galaxy_canon.txt"] {
        let path = legacy_dir(settings_dir).join(name);
        if !path.exists() {
            atomic_write_str(&path, &format!("schema_version = {SCHEMA_VERSION}\n"))?;
        }
    }
    Ok(())
}

/// One attributed story or world outcome stored in `legacy/world_events.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldEvent {
    pub event_id: String,
    pub actor_char_id: String,
    pub story_arc: String,
    pub step: i64,
    pub outcome: String,
    pub timestamp: u64,
}

/// Account-wide attributed world-event log stored in `legacy/world_events.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldEventLog {
    pub schema_version: u32,
    pub events: Vec<WorldEvent>,
}

impl Default for WorldEventLog {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            events: Vec::new(),
        }
    }
}

impl WorldEventLog {
    /// Loads `legacy/world_events.txt`, returning an empty log if absent or invalid.
    pub fn load(settings_dir: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(world_events_path(settings_dir)) else {
            return Self::default();
        };
        Self::from_text(&text).unwrap_or_default()
    }

    /// Atomically writes `legacy/world_events.txt`.
    pub fn save(&self, settings_dir: &Path) -> std::io::Result<()> {
        atomic_write_str(&world_events_path(settings_dir), &self.to_text())
    }

    /// Parses `legacy/world_events.txt` in `schema_version = 1` format.
    pub fn from_text(text: &str) -> Result<Self, SaveError> {
        let mut log = Self::default();
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                let k = key.trim();
                let v = value.trim();
                if k == "schema_version" && !line.contains('|') {
                    log.schema_version = parse_schema_version(v)?;
                    continue;
                }
            }
            let parts: Vec<&str> = line.split('|').map(str::trim).collect();
            if parts.len() >= 6 {
                log.events.push(WorldEvent {
                    event_id: parts[0].to_string(),
                    actor_char_id: parts[1].to_string(),
                    story_arc: parts[2].to_string(),
                    step: parts[3].parse().unwrap_or(0),
                    outcome: parts[4].to_string(),
                    timestamp: parts[5].parse().unwrap_or(0),
                });
            }
        }
        Ok(log)
    }

    /// Serializes the world-event log to `schema_version = 1` plain text.
    pub fn to_text(&self) -> String {
        let mut out = format!("schema_version = {SCHEMA_VERSION}\n");
        for ev in &self.events {
            let event_id = ev.event_id.replace('|', " ");
            let actor = ev.actor_char_id.replace('|', " ");
            let arc = ev.story_arc.replace('|', " ");
            let outcome = ev.outcome.replace('|', " ");
            out.push_str(&format!(
                "{event_id} | {actor} | {arc} | {} | {outcome} | {}\n",
                ev.step, ev.timestamp
            ));
        }
        out
    }

    /// Appends an attributed world event to the log.
    pub fn record(&mut self, event: WorldEvent) {
        self.events.push(event);
    }
}

/// Appends one attributed world event to `legacy/world_events.txt` and saves
/// it atomically, regardless of whether Shared World State is enabled.
pub fn record_world_event(settings_dir: &Path, event: WorldEvent) -> std::io::Result<()> {
    let mut log = WorldEventLog::load(settings_dir);
    log.record(event);
    log.save(settings_dir)
}

/// Per-arc canonical character overrides stored in `legacy/galaxy_canon.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalaxyCanon {
    pub schema_version: u32,
    pub arc_canon: BTreeMap<String, String>,
}

impl Default for GalaxyCanon {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            arc_canon: BTreeMap::new(),
        }
    }
}

impl GalaxyCanon {
    /// Loads `legacy/galaxy_canon.txt`, returning an empty map if absent or invalid.
    pub fn load(settings_dir: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(galaxy_canon_path(settings_dir)) else {
            return Self::default();
        };
        Self::from_text(&text).unwrap_or_default()
    }

    /// Atomically writes `legacy/galaxy_canon.txt`.
    pub fn save(&self, settings_dir: &Path) -> std::io::Result<()> {
        atomic_write_str(&galaxy_canon_path(settings_dir), &self.to_text())
    }

    /// Parses `legacy/galaxy_canon.txt` in `schema_version = 1` format.
    pub fn from_text(text: &str) -> Result<Self, SaveError> {
        let mut canon = Self::default();
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                let k = key.trim();
                let v = value.trim();
                if k == "schema_version" && !line.contains('|') {
                    canon.schema_version = parse_schema_version(v)?;
                    continue;
                }
            }
            if let Some(rest) = line.strip_prefix("canon |") {
                let parts: Vec<&str> = rest.split('|').map(str::trim).collect();
                if parts.len() >= 2 && !parts[0].is_empty() && !parts[1].is_empty() {
                    canon
                        .arc_canon
                        .insert(parts[0].to_string(), parts[1].to_string());
                }
            }
        }
        Ok(canon)
    }

    /// Serializes the canonical arc overrides to `schema_version = 1` plain text.
    pub fn to_text(&self) -> String {
        let mut out = format!("schema_version = {SCHEMA_VERSION}\n");
        for (arc, actor) in &self.arc_canon {
            let clean_arc = arc.replace('|', " ");
            let clean_actor = actor.replace('|', " ");
            out.push_str(&format!("canon | {clean_arc} | {clean_actor}\n"));
        }
        out
    }

    /// Sets the canonical character id for `story_arc`.
    pub fn set_canon(&mut self, story_arc: impl Into<String>, actor_char_id: impl Into<String>) {
        self.arc_canon
            .insert(story_arc.into(), actor_char_id.into());
    }

    /// Returns the canonical character id configured for `story_arc`, if any.
    pub fn canon_for(&self, story_arc: &str) -> Option<&str> {
        self.arc_canon.get(story_arc).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "openhero_save_test_{}_{}_{}",
            label,
            std::process::id(),
            seq
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn rested_experience_is_saved_with_the_time_it_was_counted_to() {
        let mut p = SaveProfile::new("1", "trooper", "T");
        assert!(!p.to_text().contains("rested"));
        p.rested = Rested {
            xp: 420,
            at: 1_000,
            in_area: true,
        };
        let back = SaveProfile::from_text("1", &p.to_text()).unwrap();
        assert_eq!(back.rested, p.rested);
        assert_eq!(back.rested.away(1_060), 60);
        assert_eq!(back.rested.away(900), 0, "a clock set back");
        assert_eq!(Rested::default().away(1_060), 0, "an older save");
        assert_eq!(Rested::parse("x"), Rested::default());
    }

    #[test]
    fn atomic_write_overwrites_without_leaving_temp_files() {
        let dir = temp_dir("atomic");
        let target = dir.join("saves/1/character.txt");

        atomic_write_str(&target, "first").expect("first write");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "first");

        atomic_write_str(&target, "second").expect("overwrite");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "second");

        let parent = target.parent().unwrap();
        let entries: Vec<String> = std::fs::read_dir(parent)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        assert_eq!(entries, vec!["character.txt".to_string()]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn schema_version_one_roundtrip_and_future_version_rejection() {
        let mut profile = SaveProfile::new("7", "sith_warrior", "Vekra");
        profile.level = 14;
        profile.xp = 2340;
        profile.credits = 42_500;
        profile.light_points = 150;
        profile.dark_points = 900;
        profile.planet = "Korriban".to_string();
        profile.area = Some("4611686018427387904".to_string());
        profile.at = Some("1.50,0.00,-3.25".to_string());
        profile.kit = Some((
            "sith_warrior".to_string(),
            "juggernaut_vengeance".to_string(),
        ));
        profile.shared_galaxy_opt_in = true;

        let text = profile.to_text();
        assert!(text.starts_with("schema_version = 1\n"));
        let parsed = SaveProfile::from_text("7", &text).expect("parse schema_version = 1");
        assert_eq!(parsed.credits, 42_500);
        assert_eq!(parsed.level, 14);
        assert_eq!(parsed.xp, 2340);
        assert_eq!(parsed.light_points, 150);
        assert_eq!(parsed.dark_points, 900);
        assert!(parsed.shared_galaxy_opt_in);

        let future = "schema_version = 99\nname Vekra\n";
        assert_eq!(
            SaveProfile::from_text("7", future),
            Err(SaveError::UnsupportedSchemaVersion(99))
        );

        let mut roster = LegacyRoster::default();
        roster.upsert(RosterEntry::from_profile(&profile));
        let roster_text = roster.to_text();
        assert!(roster_text.starts_with("schema_version = 1\n"));
        let parsed_roster = LegacyRoster::from_text(&roster_text).expect("parse roster");
        assert_eq!(parsed_roster.entries.len(), 1);
        assert_eq!(parsed_roster.entries[0].id, "7");
        assert_eq!(parsed_roster.entries[0].name, "Vekra");
        assert!(parsed_roster.entries[0].shared_galaxy);

        assert_eq!(
            LegacyRoster::from_text("schema_version = 2\n"),
            Err(SaveError::UnsupportedSchemaVersion(2))
        );
    }

    #[test]
    fn non_destructive_migration_copies_toon_and_root_files_without_deleting_originals() {
        let dir = temp_dir("migrate");
        let chars = dir.join("characters");
        std::fs::create_dir_all(&chars).unwrap();

        let toon_file = chars.join("3.toon");
        let credits_file = chars.join("3.credits");
        let taxis_file = chars.join("3.taxis");
        let quests_file = chars.join("3.quests");
        let look_file = chars.join("3.look");
        std::fs::write(chars.join("last_id.txt"), "3").unwrap();
        std::fs::write(
            &toon_file,
            "name Kira\nclass jedi_knight\nlevel 5\nxp 120\nplanet Tython\nplayed 1765100000\n",
        )
        .unwrap();
        std::fs::write(&credits_file, "18750\n").unwrap();
        std::fs::write(&taxis_file, "tax.tython.temple\ntax.tython.gnarls\n").unwrap();
        std::fs::write(&quests_file, "1001 2\n").unwrap();
        std::fs::write(&look_file, "species human\n").unwrap();

        let root_look = dir.join("character.look");
        let root_quests = dir.join("quests.txt");
        std::fs::write(&root_look, "species mirialan\n").unwrap();
        std::fs::write(&root_quests, "2002 1\n").unwrap();

        let report = migrate_legacy_saves(&dir).expect("migrate");
        assert!(!report.skipped_existing);
        assert_eq!(report.migrated_chars, vec!["3", "default"]);

        // Originals must still exist untouched.
        assert!(toon_file.is_file());
        assert!(credits_file.is_file());
        assert!(taxis_file.is_file());
        assert!(quests_file.is_file());
        assert!(look_file.is_file());
        assert!(root_look.is_file());
        assert!(root_quests.is_file());

        // Migrated saves and legacy roster must be populated.
        let p3 = SaveProfile::load(&dir, "3").expect("migrated char 3");
        assert_eq!(p3.name, "Kira");
        assert_eq!(p3.level, 5);
        assert_eq!(p3.xp, 120);
        assert_eq!(p3.credits, 18_750);
        assert_eq!(load_quests_text(&dir, "3").as_deref(), Some("1001 2\n"));
        assert_eq!(
            load_discovered_taxis(&dir, "3"),
            Some(vec![
                "tax.tython.gnarls".to_string(),
                "tax.tython.temple".to_string()
            ])
        );
        assert!(character_look_path(&dir, "3").is_file());

        assert_eq!(
            load_quests_text(&dir, DEFAULT_CHAR_ID).as_deref(),
            Some("2002 1\n")
        );
        assert!(character_look_path(&dir, DEFAULT_CHAR_ID).is_file());

        let roster = LegacyRoster::load(&dir);
        assert_eq!(roster.last_id, 3);
        assert_eq!(roster.entries.len(), 2);
        assert!(
            roster
                .entries
                .iter()
                .any(|e| e.id == "3" && e.name == "Kira")
        );
        assert!(roster.entries.iter().any(|e| e.id == DEFAULT_CHAR_ID));

        // Second run must skip because saves/ now exists.
        let second = migrate_legacy_saves(&dir).expect("second migrate");
        assert!(second.skipped_existing);
        assert!(second.migrated_chars.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn world_event_log_and_galaxy_canon_roundtrip() {
        let dir = temp_dir("world_events");
        let ev1 = WorldEvent {
            event_id: "balmorra_colonel".into(),
            actor_char_id: "1".into(),
            story_arc: "planet.balmorra".into(),
            step: 3,
            outcome: "spared".into(),
            timestamp: 100,
        };
        let ev2 = WorldEvent {
            event_id: "balmorra_colonel".into(),
            actor_char_id: "2".into(),
            story_arc: "planet.balmorra".into(),
            step: 3,
            outcome: "executed".into(),
            timestamp: 200,
        };
        record_world_event(&dir, ev1.clone()).expect("record ev1");
        record_world_event(&dir, ev2.clone()).expect("record ev2");

        let loaded = WorldEventLog::load(&dir);
        assert_eq!(loaded.schema_version, SCHEMA_VERSION);
        assert_eq!(loaded.events, vec![ev1, ev2]);

        let mut canon = GalaxyCanon::default();
        canon.set_canon("planet.balmorra", "1");
        canon.save(&dir).expect("save canon");

        let loaded_canon = GalaxyCanon::load(&dir);
        assert_eq!(loaded_canon.canon_for("planet.balmorra"), Some("1"));
        assert_eq!(
            WorldEventLog::from_text("schema_version = 99\n"),
            Err(SaveError::UnsupportedSchemaVersion(99))
        );
        assert_eq!(
            GalaxyCanon::from_text("schema_version = 99\n"),
            Err(SaveError::UnsupportedSchemaVersion(99))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn readonly_alt_companion_and_host_save_routing() {
        let dir = temp_dir("alt_companion");
        let mut host = SaveProfile::new("1", "jedi_knight", "Host");
        host.level = 20;
        host.credits = 5_000;
        host.save(&dir).expect("save host");

        let mut alt = SaveProfile::new("2", "sith_warrior", "AltVekra");
        alt.level = 5;
        alt.credits = 999;
        alt.save(&dir).expect("save alt");
        atomic_write_str(&character_look_path(&dir, "2"), "species sith\n").unwrap();
        atomic_write_str(&gear_path(&dir, "2"), "equip 1 itm.saber\n").unwrap();
        atomic_write_str(&outfits_path(&dir, "2"), "outfit 1 Dark\n").unwrap();

        let alt_before = std::fs::read_to_string(character_path(&dir, "2")).unwrap();

        let loaded = SaveProfile::load_alt_companion_readonly(&dir, "2").expect("load alt");
        assert_eq!(loaded.profile.name, "AltVekra");
        assert_eq!(loaded.look_text.as_deref(), Some("species sith\n"));
        assert_eq!(loaded.gear_text.as_deref(), Some("equip 1 itm.saber\n"));
        assert_eq!(loaded.outfits_text.as_deref(), Some("outfit 1 Dark\n"));

        let router = HostSaveTarget::new("1");
        router.save_credits(&dir, 7_500).expect("host credits");
        router.save_progress(&dir, 21, 450).expect("host progress");
        router.save_quests(&dir, "3001 4\n").expect("host quests");

        let host_after = SaveProfile::load(&dir, "1").expect("host after");
        assert_eq!(host_after.credits, 7_500);
        assert_eq!(host_after.level, 21);
        assert_eq!(host_after.xp, 450);
        assert_eq!(load_quests_text(&dir, "1").as_deref(), Some("3001 4\n"));

        // Alt character files must remain completely unmodified.
        assert_eq!(
            std::fs::read_to_string(character_path(&dir, "2")).unwrap(),
            alt_before
        );
        assert!(load_quests_text(&dir, "2").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_slots_create_list_overwrite_restore_and_delete() {
        let dir = temp_dir("save_slots");
        let mut profile = SaveProfile::new("7", "jedi_knight", "Aryn");
        profile.level = 4;
        profile.xp = 350;
        profile.credits = 12_500;
        profile.save(&dir).expect("save profile");
        save_quests_text(&dir, "7", "1001 1\n").expect("save quests");
        save_discovered_taxis(&dir, "7", &["tax.tython.temple".to_string()]).expect("save taxis");

        let slot1 = SaveSlotMeta {
            slot_id: "../escape/slot_one!".into(),
            label: "Save 1 — Tython".into(),
            saved_at: 1_700_000_100,
            area_id: "4611686019869492753".into(),
            area_name: "Tython".into(),
            pos: [-587.4, -69.0, -1272.8],
            yaw: 1.25,
            level: 4,
            xp: 350,
            credits: 12_500,
        };
        let created1 = create_save_slot(&dir, "7", &slot1).expect("create slot 1");
        assert_eq!(created1.slot_id, "escape_slot_one");

        // Advance active character state and create a newer second slot.
        profile.level = 5;
        profile.credits = 900;
        profile.save(&dir).expect("update profile");
        save_quests_text(&dir, "7", "1001 9\n").expect("update quests");

        let slot2 = SaveSlotMeta {
            slot_id: "slot_two".into(),
            label: "Save 2 — Coruscant".into(),
            saved_at: 1_700_000_200,
            area_id: "coruscant".into(),
            area_name: "Coruscant".into(),
            pos: [10.0, 2.0, -30.0],
            yaw: 0.5,
            level: 5,
            xp: 0,
            credits: 900,
        };
        create_save_slot(&dir, "7", &slot2).expect("create slot 2");

        let listed = list_save_slots(&dir, "7");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].slot_id, "slot_two");
        assert_eq!(listed[1].slot_id, "escape_slot_one");

        // Restore slot 1 and verify active save files revert while slot 1 stays intact.
        let restored = restore_save_slot(&dir, "7", "escape_slot_one").expect("restore slot 1");
        assert_eq!(restored.area_name, "Tython");
        assert_eq!(restored.pos, [-587.4, -69.0, -1272.8]);

        let active_after = SaveProfile::load(&dir, "7").expect("load active");
        assert_eq!(active_after.level, 4);
        assert_eq!(active_after.credits, 12_500);
        assert_eq!(load_quests_text(&dir, "7").as_deref(), Some("1001 1\n"));
        assert!(slot_meta_path(&dir, "7", "escape_slot_one").is_file());

        // Overwrite slot 2 and delete slot 1.
        let mut slot2_overwrite = slot2.clone();
        slot2_overwrite.label = "Save 2 — Updated".into();
        create_save_slot(&dir, "7", &slot2_overwrite).expect("overwrite slot 2");
        delete_save_slot(&dir, "7", "escape_slot_one").expect("delete slot 1");

        let listed_after = list_save_slots(&dir, "7");
        assert_eq!(listed_after.len(), 1);
        assert_eq!(listed_after[0].label, "Save 2 — Updated");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_slot_keeps_the_codex_as_it_was() {
        let dir = temp_dir("slot_codex");
        SaveProfile::new("9", "jedi_knight", "Hero")
            .save(&dir)
            .expect("save profile");
        assert!(load_codex(&dir, "9").expect("no codex yet").is_empty());
        let mut early = Found::default();
        early.add("cdx.planets.tython");
        save_codex(&dir, "9", &early).expect("save codex");
        let slot = SaveSlotMeta {
            slot_id: "slot_codex".into(),
            label: "Codex".into(),
            saved_at: 1_700_000_000,
            area_id: "tython".into(),
            area_name: "Tython".into(),
            pos: [0.0, 0.0, 0.0],
            yaw: 0.0,
            level: 1,
            xp: 0,
            credits: DEFAULT_CREDITS,
        };
        create_save_slot(&dir, "9", &slot).expect("create slot");
        let mut later = early.clone();
        later.add("cdx.planets.coruscant");
        save_codex(&dir, "9", &later).expect("save codex");
        restore_save_slot(&dir, "9", "slot_codex").expect("restore slot");
        assert_eq!(load_codex(&dir, "9").expect("read codex"), early);
        // A file that is no text is not taken for an empty codex.
        std::fs::write(codex_path(&dir, "9"), [0xff, 0xfe, 0x00]).expect("damage codex");
        assert!(load_codex(&dir, "9").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_save_slot_removes_newer_absent_files() {
        let dir = temp_dir("restore_removes_stale");
        let profile = SaveProfile::new("8", "jedi_knight", "Hero");
        profile.save(&dir).expect("save initial profile");

        let slot1 = SaveSlotMeta {
            slot_id: "slot_early".into(),
            label: "Early Save".into(),
            saved_at: 1_700_000_000,
            area_id: "tython".into(),
            area_name: "Tython".into(),
            pos: [0.0, 0.0, 0.0],
            yaw: 0.0,
            level: 1,
            xp: 0,
            credits: DEFAULT_CREDITS,
        };
        create_save_slot(&dir, "8", &slot1).expect("create early slot");

        // Later progress creates quests.txt and gear.txt that were absent in slot_early.
        save_quests_text(&dir, "8", "1001 2\n").expect("write later quests");
        atomic_write_str(&gear_path(&dir, "8"), "equipped 1 itm.test\n").expect("write later gear");
        assert!(quests_path(&dir, "8").is_file());
        assert!(gear_path(&dir, "8").is_file());

        restore_save_slot(&dir, "8", "slot_early").expect("restore early slot");
        assert!(!quests_path(&dir, "8").exists());
        assert!(!gear_path(&dir, "8").exists());
        assert!(character_path(&dir, "8").is_file());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn personal_and_galaxy_queries_respect_isolation_opt_in_and_canon() {
        let mut galaxy_events = WorldEventLog::default();
        galaxy_events.record(WorldEvent {
            event_id: "class_ch1".into(),
            actor_char_id: "alt_a".into(),
            story_arc: "class.sith_warrior".into(),
            step: 4,
            outcome: "light".into(),
            timestamp: 100,
        });
        galaxy_events.record(WorldEvent {
            event_id: "planetary_arc".into(),
            actor_char_id: "alt_a".into(),
            story_arc: "planet.taris".into(),
            step: 2,
            outcome: "saved_colony".into(),
            timestamp: 150,
        });
        galaxy_events.record(WorldEvent {
            event_id: "planetary_arc".into(),
            actor_char_id: "alt_b".into(),
            story_arc: "planet.taris".into(),
            step: 2,
            outcome: "razed_colony".into(),
            timestamp: 200,
        });

        let mut view = WorldStateView {
            host_char_id: "alt_c".into(),
            shared_galaxy_opt_in: false,
            personal_log: WorldEventLog::default(),
            galaxy_events,
            galaxy_canon: GalaxyCanon::default(),
        };

        let class_q = WorldQuery::new("class.sith_warrior", WorldEventScope::Personal);
        let taris_q = WorldQuery::new("planet.taris", WorldEventScope::SharedArc);
        let unknown_q = WorldQuery::new("planet.taris", WorldEventScope::Unknown);

        assert!(query_personal(&view, &class_q).is_none());
        assert!(query_personal(&view, &taris_q).is_none());
        assert!(query_galaxy(&view, &taris_q).is_none());

        view.shared_galaxy_opt_in = true;
        assert!(query_galaxy(&view, &class_q).is_none());
        assert!(query_galaxy(&view, &unknown_q).is_none());
        assert_eq!(
            query_galaxy(&view, &taris_q).map(|e| e.outcome.as_str()),
            Some("razed_colony")
        );

        view.galaxy_canon.set_canon("planet.taris", "alt_a");
        assert_eq!(
            query_galaxy(&view, &taris_q).map(|e| e.outcome.as_str()),
            Some("saved_colony")
        );
        assert!(query_personal(&view, &taris_q).is_none());
    }
}

/// Scope of a story or dialogue world-state condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldEventScope {
    /// Class stories, personal mission completions, titles, and lines asserting
    /// that the current character personally performed an action.
    Personal,
    /// Shared multi-class arcs such as planetary stories and expansions.
    SharedArc,
    /// Ambiguous dialogue or condition line whose scope is unknown.
    Unknown,
}

/// Query describing a world-state outcome to look up in [`WorldStateView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldQuery<'a> {
    pub story_arc: &'a str,
    pub event_id: Option<&'a str>,
    pub step: Option<i64>,
    pub expected_outcome: Option<&'a str>,
    pub scope: WorldEventScope,
}

impl<'a> WorldQuery<'a> {
    /// Creates a query for `story_arc` with the given [`WorldEventScope`].
    pub fn new(story_arc: &'a str, scope: WorldEventScope) -> Self {
        Self {
            story_arc,
            event_id: None,
            step: None,
            expected_outcome: None,
            scope,
        }
    }

    fn matches(&self, ev: &WorldEvent) -> bool {
        ev.story_arc == self.story_arc
            && self.event_id.is_none_or(|id| ev.event_id == id)
            && self.step.is_none_or(|s| ev.step == s)
            && self.expected_outcome.is_none_or(|o| ev.outcome == o)
    }
}

/// Two-view world-state context separating a character's personal records from
/// the shared legacy event log and canonical arc overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorldStateView {
    pub host_char_id: String,
    pub shared_galaxy_opt_in: bool,
    pub personal_log: WorldEventLog,
    pub galaxy_events: WorldEventLog,
    pub galaxy_canon: GalaxyCanon,
}

impl WorldStateView {
    /// Loads a [`WorldStateView`] for `profile` from `settings_dir`.
    pub fn from_settings(settings_dir: &Path, profile: &SaveProfile) -> Self {
        let galaxy_events = WorldEventLog::load(settings_dir);
        let personal_events = galaxy_events
            .events
            .iter()
            .filter(|e| e.actor_char_id == profile.char_id)
            .cloned()
            .collect();
        Self {
            host_char_id: profile.char_id.clone(),
            shared_galaxy_opt_in: profile.shared_galaxy_opt_in,
            personal_log: WorldEventLog {
                schema_version: galaxy_events.schema_version,
                events: personal_events,
            },
            galaxy_events,
            galaxy_canon: GalaxyCanon::load(settings_dir),
        }
    }
}

/// Queries only events attributed to `view.host_char_id`.
pub fn query_personal<'a>(
    view: &'a WorldStateView,
    query: &WorldQuery<'_>,
) -> Option<&'a WorldEvent> {
    view.personal_log
        .events
        .iter()
        .chain(view.galaxy_events.events.iter())
        .filter(|ev| ev.actor_char_id == view.host_char_id && query.matches(ev))
        .max_by_key(|ev| ev.timestamp)
}

/// Queries shared world state when `view.shared_galaxy_opt_in` is true and
/// `query.scope` is [`WorldEventScope::SharedArc`], falling back to
/// [`query_personal`] otherwise (including for [`WorldEventScope::Unknown`]).
pub fn query_galaxy<'a>(
    view: &'a WorldStateView,
    query: &WorldQuery<'_>,
) -> Option<&'a WorldEvent> {
    if !view.shared_galaxy_opt_in || query.scope != WorldEventScope::SharedArc {
        return query_personal(view, query);
    }
    if let Some(canon_actor) = view.galaxy_canon.canon_for(query.story_arc) {
        return view
            .galaxy_events
            .events
            .iter()
            .filter(|ev| ev.actor_char_id == canon_actor && query.matches(ev))
            .max_by_key(|ev| ev.timestamp);
    }
    view.galaxy_events
        .events
        .iter()
        .filter(|ev| query.matches(ev))
        .max_by_key(|ev| ev.timestamp)
}
