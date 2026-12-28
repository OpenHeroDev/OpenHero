//! SWTOR interactive music bank (`music_data.bnk`) and zone music resolution.
//!
//! SWTOR routes both cutscene `Play Music` cues (such as
//! `event.regalmoment_22` and `eventtheme.class.jedi_calm`) and zone music
//! entries from `sndAudioRegionsTablePrototype` (`playmusic_regionevent_*`,
//! `playmusic_regionbackground_*`) through `/resources/bnk2/music_data.bnk`.
//!
//! Each `playmusic_*` event (HIRC kind 4) triggers one or more `SetState`
//! actions (HIRC kind 3, type `0x19`) or `Play` actions (type `0x04`). The
//! state ID selects a `MusicPlaylistContainer` (kind 13) or `MusicSegment`
//! (kind 10) inside a `MusicSwitchContainer` (kind 12), which leads to
//! `MusicTrack` (kind 11) objects whose source IDs stream from
//! `/resources/bnk2/streamed/<source_id>.wem` (or sit embedded in
//! `/resources/bnk2/music_media.bnk`).

use std::collections::{HashMap, HashSet};

use fmt_swtor::gom::fields::Value;
use fmt_swtor::wwise;

use crate::catalog::PrototypeCatalog;

/// Install path of SWTOR's interactive music logic bank.
pub const MUSIC_DATA_BANK: &str = "/resources/bnk2/music_data.bnk";
/// Install path of SWTOR's embedded music media bank.
pub const MUSIC_MEDIA_BANK: &str = "/resources/bnk2/music_media.bnk";

/// GOM prototype holding all 538 zone/region music definitions.
pub const AUDIO_REGIONS_PROTO: &str = "sndAudioRegionsTablePrototype";

/// Wwise lowercase 32-bit FNV-1 hash used for event, state-group, and state IDs.
pub fn fnv1_32(s: &str) -> u32 {
    let mut h: u32 = 2_166_136_261;
    for b in s.as_bytes() {
        h = h.wrapping_mul(16_777_619);
        h ^= u32::from(b.to_ascii_lowercase());
    }
    h
}

/// Converts a cutscene `Play Music` argument (such as `event.regalmoment_22` or
/// `eventtheme.class.jedi_calm`) or a Wwise event name (`playmusic_...`) into
/// ordered candidate Wwise event names to look up in [`MusicBank`].
pub fn event_name_candidates(cue: &str) -> Vec<String> {
    let trimmed = cue.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let underscored = lower.replace('.', "_");
    let mut out = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    if lower.starts_with("playmusic_") {
        push(lower.clone());
        push(underscored);
    } else {
        push(format!("playmusic_{underscored}"));
        push(underscored);
        push(lower);
    }
    out
}

/// Converts a cutscene `Play Music` argument into candidate Wwise state names
/// (the fallback when an event name is absent from `music_data.bnk` but its
/// state leaf still exists in a `MusicSwitchContainer`).
pub fn state_name_candidates(cue: &str) -> Vec<String> {
    let trimmed = cue.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    let stripped = trimmed
        .strip_prefix("playmusic_")
        .unwrap_or(&trimmed)
        .replace('.', "_");
    for prefix in [
        "eventtheme_",
        "event_",
        "regionevent_",
        "regionbackground_",
        "background_",
    ] {
        if let Some(rest) = stripped.strip_prefix(prefix) {
            push(rest.to_string());
        }
    }
    push(stripped);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionTarget {
    SetState { state: u32 },
    Play { target: u32 },
}

/// One decoded `MusicTrack` source reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackSource {
    /// 0 = embedded in `music_media.bnk`, 1 = streamed `.wem`, 2 = prefetch.
    pub stream_type: u32,
    pub source_id: u32,
}

/// Parsed Wwise interactive music graph from `/resources/bnk2/music_data.bnk`.
#[derive(Debug, Clone, Default)]
pub struct MusicBank {
    /// HIRC kind 4 (Event) -> action IDs.
    events: HashMap<u32, Vec<u32>>,
    /// HIRC kind 3 (Action) -> SetState or Play target.
    actions: HashMap<u32, ActionTarget>,
    /// HIRC kind 12 (MusicSwitchContainer) decision leaves: state ID -> playlist/segment IDs.
    state_nodes: HashMap<u32, Vec<u32>>,
    /// HIRC kind 13 (MusicPlaylistContainer) -> child segment IDs (kind 10).
    playlist_segments: HashMap<u32, Vec<u32>>,
    /// HIRC kind 10 (MusicSegment) -> child track IDs (kind 11).
    segment_tracks: HashMap<u32, Vec<u32>>,
    /// HIRC kind 11 (MusicTrack) -> `.wem` source IDs.
    track_sources: HashMap<u32, TrackSource>,
}

impl MusicBank {
    /// Loads and indexes `/resources/bnk2/music_data.bnk` from `install`.
    pub fn load(install: &tor_vfs::Install) -> Result<Self, String> {
        let bytes = install
            .read(MUSIC_DATA_BANK)
            .ok_or_else(|| format!("{MUSIC_DATA_BANK} is not in the install"))?
            .map_err(|e| e.to_string())?;
        Self::from_bytes(&bytes)
    }

    /// Parses a Wwise `.bnk` byte slice into a [`MusicBank`] graph.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let bank = wwise::read_bank(bytes).map_err(|e| e.to_string())?;
        let mut kinds: HashMap<u32, u32> = HashMap::with_capacity(bank.objects.len());
        for obj in &bank.objects {
            kinds.insert(obj.id, obj.kind);
        }

        let mut out = MusicBank::default();

        // 1. Events (kind 4): u32 count, then count * u32 action_id.
        for obj in bank.objects_of(4) {
            let s = &bytes[obj.offset..obj.offset + obj.len];
            if s.len() < 4 {
                continue;
            }
            let count = u32::from_le_bytes(s[0..4].try_into().unwrap()) as usize;
            let mut list = Vec::with_capacity(count.min(16));
            for i in 0..count {
                let off = 4 + i * 4;
                if off + 4 > s.len() {
                    break;
                }
                list.push(u32::from_le_bytes(s[off..off + 4].try_into().unwrap()));
            }
            out.events.insert(obj.id, list);
        }

        // 2. Actions (kind 3): byte 0 = scope, byte 1 = action type.
        //    0x19 = SetState (group @ 8, state @ 12), 0x04 = Play (target @ 2).
        for obj in bank.objects_of(3) {
            let s = &bytes[obj.offset..obj.offset + obj.len];
            if s.len() < 6 {
                continue;
            }
            match s[1] {
                0x19 if s.len() >= 16 => {
                    let state = u32::from_le_bytes(s[12..16].try_into().unwrap());
                    out.actions.insert(obj.id, ActionTarget::SetState { state });
                }
                0x04 => {
                    let target = u32::from_le_bytes(s[2..6].try_into().unwrap());
                    out.actions.insert(obj.id, ActionTarget::Play { target });
                }
                _ => {}
            }
        }

        // 3. MusicTracks (kind 11): stream_type @ 8, source_id @ 12.
        for obj in bank.objects_of(11) {
            let s = &bytes[obj.offset..obj.offset + obj.len];
            if s.len() >= 16 {
                let stream_type = u32::from_le_bytes(s[8..12].try_into().unwrap());
                let source_id = u32::from_le_bytes(s[12..16].try_into().unwrap());
                if source_id != 0 {
                    out.track_sources.insert(
                        obj.id,
                        TrackSource {
                            stream_type,
                            source_id,
                        },
                    );
                }
            }
        }

        // 4. MusicSegments (kind 10): collect references to known MusicTrack IDs.
        for obj in bank.objects_of(10) {
            let s = &bytes[obj.offset..obj.offset + obj.len];
            let mut tracks = Vec::new();
            for pos in 0..s.len().saturating_sub(3) {
                let val = u32::from_le_bytes(s[pos..pos + 4].try_into().unwrap());
                if kinds.get(&val) == Some(&11) && !tracks.contains(&val) {
                    tracks.push(val);
                }
            }
            if !tracks.is_empty() {
                out.segment_tracks.insert(obj.id, tracks);
            }
        }

        // 5. MusicPlaylistContainers (kind 13): collect references to known MusicSegment IDs.
        for obj in bank.objects_of(13) {
            let s = &bytes[obj.offset..obj.offset + obj.len];
            let mut segs = Vec::new();
            for pos in 0..s.len().saturating_sub(3) {
                let val = u32::from_le_bytes(s[pos..pos + 4].try_into().unwrap());
                if kinds.get(&val) == Some(&10) && !segs.contains(&val) {
                    segs.push(val);
                }
            }
            if !segs.is_empty() {
                out.playlist_segments.insert(obj.id, segs);
            }
        }

        // 6. MusicSwitchContainers (kind 12): decision tree leaves pair
        //    `[state_id: u32][node_id: u32]` where `node_id` is a kind 13
        //    playlist or kind 10 segment.
        let valid_states: HashSet<u32> = out
            .actions
            .values()
            .filter_map(|a| match *a {
                ActionTarget::SetState { state } => Some(state),
                ActionTarget::Play { .. } => None,
            })
            .collect();
        for obj in bank.objects_of(12) {
            let s = &bytes[obj.offset..obj.offset + obj.len];
            for pos in 0..s.len().saturating_sub(7) {
                let state = u32::from_le_bytes(s[pos..pos + 4].try_into().unwrap());
                if !valid_states.contains(&state) {
                    continue;
                }
                let node = u32::from_le_bytes(s[pos + 4..pos + 8].try_into().unwrap());
                if matches!(kinds.get(&node), Some(10 | 13)) {
                    let list = out.state_nodes.entry(state).or_default();
                    if !list.contains(&node) {
                        list.push(node);
                    }
                }
            }
        }

        Ok(out)
    }

    /// Number of indexed Wwise events in this bank.
    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    /// Resolves a cutscene `Play Music` cue or `playmusic_*` Wwise event name
    /// into its ordered list of playable `.wem` source IDs.
    pub fn resolve_cue(&self, cue: &str) -> Vec<TrackSource> {
        for cand in event_name_candidates(cue) {
            let sources = self.resolve_event_id(fnv1_32(&cand));
            if !sources.is_empty() {
                return sources;
            }
        }
        for state_name in state_name_candidates(cue) {
            let sources = self.resolve_state_id(fnv1_32(&state_name));
            if !sources.is_empty() {
                return sources;
            }
        }
        Vec::new()
    }

    /// Resolves a Wwise event ID (FNV-1 32-bit hash) to its `.wem` sources.
    pub fn resolve_event_id(&self, event_id: u32) -> Vec<TrackSource> {
        let Some(action_ids) = self.events.get(&event_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for &aid in action_ids {
            match self.actions.get(&aid) {
                Some(&ActionTarget::SetState { state }) => {
                    for src in self.resolve_state_id(state) {
                        if seen.insert(src.source_id) {
                            out.push(src);
                        }
                    }
                }
                Some(&ActionTarget::Play { target }) => {
                    for src in self.collect_node_sources(target) {
                        if seen.insert(src.source_id) {
                            out.push(src);
                        }
                    }
                }
                None => {}
            }
        }
        out
    }

    /// Resolves a Wwise state ID to its `.wem` sources through the switch trees.
    pub fn resolve_state_id(&self, state_id: u32) -> Vec<TrackSource> {
        let Some(nodes) = self.state_nodes.get(&state_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for &node in nodes {
            for src in self.collect_node_sources(node) {
                if seen.insert(src.source_id) {
                    out.push(src);
                }
            }
        }
        out
    }

    fn collect_node_sources(&self, node_id: u32) -> Vec<TrackSource> {
        let mut out = Vec::new();
        if let Some(segs) = self.playlist_segments.get(&node_id) {
            for &seg in segs {
                if let Some(tracks) = self.segment_tracks.get(&seg) {
                    for &trk in tracks {
                        if let Some(&src) = self.track_sources.get(&trk) {
                            out.push(src);
                        }
                    }
                }
            }
        } else if let Some(tracks) = self.segment_tracks.get(&node_id) {
            for &trk in tracks {
                if let Some(&src) = self.track_sources.get(&trk) {
                    out.push(src);
                }
            }
        } else if let Some(&src) = self.track_sources.get(&node_id) {
            out.push(src);
        }
        out
    }
}

struct CachedMusicMedia {
    bytes: Vec<u8>,
    bank: wwise::Bank,
}

static MUSIC_MEDIA_CACHE: std::sync::Mutex<Option<(Option<tor_vfs::ContentKey>, CachedMusicMedia)>> =
    std::sync::Mutex::new(None);

/// Clears the cached `/resources/bnk2/music_media.bnk` buffer (for example
/// after an addon reload).
pub fn clear_music_media_cache() {
    if let Ok(mut guard) = MUSIC_MEDIA_CACHE.lock() {
        *guard = None;
    }
}

/// Reads a music track's `.wem` bytes (streamed from `/resources/bnk2/streamed/`
/// or embedded inside `/resources/bnk2/music_media.bnk`) and converts Wwise
/// Vorbis into standard Ogg Vorbis bytes ready for playback.
pub fn read_track_ogg(install: &tor_vfs::Install, source: TrackSource) -> Result<Vec<u8>, String> {
    if let Some(ov) = install.resolve_wem_override(source.source_id) {
        match ov {
            tor_vfs::overrides::WemOverride::Loose(loose) => {
                let wem = loose
                    .read()
                    .map_err(|e| format!("music override {}: {e}", source.source_id))?;
                return wwise::to_ogg(&wem)
                    .map_err(|e| format!("music override {}: {e}", source.source_id));
            }
            tor_vfs::overrides::WemOverride::SwapWemId(target_id) => {
                return read_track_ogg_by_id(install, target_id);
            }
        }
    }
    read_track_ogg_by_id(install, source.source_id)
}

fn read_track_ogg_by_id(install: &tor_vfs::Install, source_id: u32) -> Result<Vec<u8>, String> {
    let streamed_path = format!("/resources/bnk2/streamed/{source_id}.wem");
    if let Some(res) = install.read(&streamed_path) {
        let wem = res.map_err(|e| e.to_string())?;
        return wwise::to_ogg(&wem).map_err(|e| format!("{streamed_path}: {e}"));
    }
    let current_key = install.content_key(tor_vfs::hash::game_path_hash(MUSIC_MEDIA_BANK));
    {
        let guard = MUSIC_MEDIA_CACHE.lock().map_err(|e| e.to_string())?;
        if let Some((cached_key, media)) = guard.as_ref()
            && *cached_key == current_key
        {
            if let Some(wem) = media.bank.sound(&media.bytes, source_id) {
                return wwise::to_ogg(wem).map_err(|e| format!("music_media:{source_id}: {e}"));
            }
            return Err(format!(
                "music source {source_id} is not in streamed archives or music_media.bnk"
            ));
        }
    }
    if let Some(Ok(raw)) = install.read(MUSIC_MEDIA_BANK) {
        let bytes = raw.into_owned();
        if let Ok(bank) = wwise::read_bank(&bytes) {
            let wem_ogg = bank
                .sound(&bytes, source_id)
                .map(|wem| wwise::to_ogg(wem).map_err(|e| format!("music_media:{source_id}: {e}")));
            if let Ok(mut guard) = MUSIC_MEDIA_CACHE.lock() {
                *guard = Some((current_key, CachedMusicMedia { bytes, bank }));
            }
            if let Some(res) = wem_ogg {
                return res;
            }
        }
    }
    Err(format!(
        "music source {source_id} is not in streamed archives or music_media.bnk"
    ))
}

/// Resolved zone music playlist for one game area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneMusic {
    pub label: String,
    pub event: String,
    pub tracks: Vec<TrackSource>,
}

fn collect_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Str(s) if !s.trim().is_empty() => out.push(s.trim().to_string()),
        Value::List(items) => items.iter().for_each(|v| collect_strings(v, out)),
        Value::Map(entries) => entries.iter().for_each(|(_, v)| collect_strings(v, out)),
        Value::Object(fields) => fields.iter().for_each(|f| collect_strings(&f.value, out)),
        _ => {}
    }
}

/// GOM encounter music cue bundle (`spnEncounterMusicCombatIntro`,
/// `spnEncounterMusicCombatMain`, `spnEncounterMusicCombatSuccess`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncounterMusicSpec {
    pub intro: Option<String>,
    pub main: Option<String>,
    pub success: Option<String>,
}

impl EncounterMusicSpec {
    pub fn is_empty(&self) -> bool {
        self.intro.as_deref().is_none_or(|s| s.trim().is_empty())
            && self.main.as_deref().is_none_or(|s| s.trim().is_empty())
            && self.success.as_deref().is_none_or(|s| s.trim().is_empty())
    }
}

/// Resolved playable tracks for each phase of a combat encounter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedEncounterMusic {
    pub intro: Option<ZoneMusic>,
    /// The cues to choose from: the encounter's own alone, else the pool.
    pub main: Vec<ZoneMusic>,
    pub success: Option<ZoneMusic>,
}

impl ResolvedEncounterMusic {
    pub fn has_combat_music(&self) -> bool {
        self.intro.is_some() || !self.main.is_empty()
    }
}

/// Families of combat cues for an encounter that names none of its own
/// (`spnEncounterMusicCombatMain`), in order of preference. Each family is the
/// numbered cues that start with the name. SWTOR's own choice is not known.
pub const DEFAULT_COMBAT_FAMILIES: &[&str] = &[
    "action.mediumintensity.general",
    "action.highintensity.imperial",
    "action.highintensity.republic",
];

/// The families for a boss or champion.
pub const DEFAULT_BOSS_COMBAT_FAMILIES: &[&str] = &[
    "action.highintensity.boss",
    "action.highintensity.imperial",
    "action.highintensity.republic",
    "action.mediumintensity.general",
];

/// The one combat cue with no number, for when no family has any.
const LAST_COMBAT_CUE: &str = "playmusic_action_combat_default";

/// The highest number tried in a family of cues.
const MAX_CUE_NUMBER: u32 = 40;

/// The pool of default combat or boss cues that `bank` holds. It is the first
/// family with any music. An ordinary fight adds the next ones until there are
/// two tracks to choose between; a boss keeps to boss music.
pub fn default_combat_music(bank: &MusicBank, is_boss: bool) -> Vec<ZoneMusic> {
    let families = if is_boss {
        DEFAULT_BOSS_COMBAT_FAMILIES
    } else {
        DEFAULT_COMBAT_FAMILIES
    };
    let enough = if is_boss { 1 } else { 2 };
    let mut pool: Vec<ZoneMusic> = Vec::new();
    let mut seen = HashSet::new();
    for family in families {
        for n in 1..=MAX_CUE_NUMBER {
            if let Some(mut cue) = encounter_music_for_cue(bank, &format!("{family}_{n:02}")) {
                cue.tracks.retain(|t| seen.insert(t.source_id));
                if !cue.tracks.is_empty() {
                    pool.push(cue);
                }
            }
        }
        if seen.len() >= enough {
            break;
        }
    }
    if pool.is_empty() {
        pool.extend(encounter_music_for_cue(bank, LAST_COMBAT_CUE));
    }
    pool
}

/// Resolves all three encounter combat music phases (`intro`, `main`,
/// `success`) via [`encounter_music_for_cue`], falling back to
/// the [`default_combat_music`] pool when no authored main combat cue resolves.
pub fn resolve_encounter_music(
    bank: &MusicBank,
    spec: Option<&EncounterMusicSpec>,
    is_boss: bool,
) -> ResolvedEncounterMusic {
    let intro = spec
        .and_then(|s| s.intro.as_deref())
        .and_then(|c| encounter_music_for_cue(bank, c));
    let main = spec
        .and_then(|s| s.main.as_deref())
        .and_then(|c| encounter_music_for_cue(bank, c))
        .map_or_else(|| default_combat_music(bank, is_boss), |own| vec![own]);
    let success = spec
        .and_then(|s| s.success.as_deref())
        .and_then(|c| encounter_music_for_cue(bank, c));
    ResolvedEncounterMusic {
        intro,
        main,
        success,
    }
}

/// Resolves a GOM encounter music cue string (such as
/// `spnEncounterMusicCombatMain` = `"action.highintensity.imperial_07"` or
/// `"playmusic.eventtheme.planet_fp_manaan_01"`) against `bank`.
pub fn encounter_music_for_cue(bank: &MusicBank, cue: &str) -> Option<ZoneMusic> {
    let trimmed = cue.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.replace('.', "_").to_ascii_lowercase();
    let candidates = if normalized.starts_with("playmusic_") {
        vec![normalized]
    } else {
        vec![format!("playmusic_{normalized}"), normalized]
    };
    for ev in candidates {
        let tracks = bank.resolve_cue(&ev);
        if !tracks.is_empty() {
            return Some(ZoneMusic {
                label: trimmed.to_string(),
                event: ev,
                tracks,
            });
        }
    }
    None
}

fn is_music_stop_word(token: &str) -> bool {
    matches!(
        token,
        "area"
            | "main"
            | "zone"
            | "world"
            | "planet"
            | "flashpoint"
            | "republic"
            | "imperial"
            | "empire"
            | "multi"
            | "single"
            | "player"
            | "phase"
            | "story"
            | "heroic"
            | "daily"
            | "ship"
            | "space"
            | "station"
            | "test"
            | "rebuild"
    )
}

fn expand_planet_prefix(token: &str) -> &'static [&'static str] {
    match token {
        "kor" => &["korriban"],
        "dro" | "dk" => &["dromundkaas", "dromund"],
        "ald" => &["alderaan"],
        "bal" | "bal2" => &["balmorra"],
        "bel" => &["belsavis"],
        "crl" => &["corellia"],
        "cor" => &["coruscant"],
        "dan" => &["dantooine"],
        "hut" => &["hutta"],
        "ord" => &["ordmantell", "mantell"],
        "nar" | "ns" => &["narshaddaa", "shaddaa"],
        "tat" => &["tatooine"],
        "tar" => &["taris"],
        "tyt" => &["tython"],
        "hot" => &["hoth"],
        "vos" => &["voss"],
        "que" => &["quesh"],
        "ilu" => &["ilum"],
        "mak" => &["makeb"],
        "ori" => &["oricon"],
        "man" => &["manaan"],
        "ris" => &["rishi"],
        "yav" => &["yavin"],
        "zio" => &["ziost"],
        "zak" => &["zakuul"],
        "ode" => &["odessen"],
        "czk" => &["cz198"],
        "oss" => &["ossus"],
        "ond" => &["onderon"],
        "mek" => &["meksha"],
        _ => &[],
    }
}

/// Extracts region-table search tokens from an internal area name, expanding
/// SWTOR's short planet prefixes (`kor`, `dro`, `ald`, `bal`, `bel`, `crl`,
/// etc.) and two-word planet names (`dromund_kaas`, `nar_shaddaa`, `ord_mantell`).
fn area_music_tokens(area_low: &str) -> Vec<String> {
    let raw: Vec<&str> = area_low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let mut out = Vec::new();
    let mut push = |tok: String| {
        if !out.contains(&tok) {
            out.push(tok);
        }
    };
    for &t in &raw {
        for &expanded in expand_planet_prefix(t) {
            push(expanded.to_string());
        }
        if t.len() >= 4 && !is_music_stop_word(t) {
            push(t.to_string());
        }
    }
    for pair in raw.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a.len() >= 3 && b.len() >= 3 && !is_music_stop_word(a) && !is_music_stop_word(b) {
            push(format!("{a}{b}"));
        }
    }
    out
}

/// `sndAudioRegionsTablePrototype` and falling back to faction/class themes for
/// player ships and fleet hubs whose table entries are silence guards.
pub fn zone_music_for_area(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    area_name: &str,
    bank: &MusicBank,
) -> Option<ZoneMusic> {
    let area_low = area_name.to_ascii_lowercase();

    // 1. Class ships and fleet hubs use explicit calm/theme cues so they are
    //    never left silent by "Ship Silence" login-music guard regions.
    let explicit: Option<(&str, &str)> = if area_low.contains("jedi")
        && (area_low.contains("ship") || area_low.contains("ps_"))
    {
        Some(("Jedi Ship Theme", "playmusic_eventtheme_class_jedi_calm"))
    } else if area_low.contains("sith") && (area_low.contains("ship") || area_low.contains("ps_")) {
        Some(("Sith Ship Theme", "playmusic_eventtheme_class_sith_calm"))
    } else if area_low.contains("bounty") && (area_low.contains("ship") || area_low.contains("ps_"))
    {
        Some((
            "Bounty Hunter Ship Theme",
            "playmusic_eventtheme_class_bountyhunter_calm",
        ))
    } else if area_low.contains("smuggler")
        && (area_low.contains("ship") || area_low.contains("ps_"))
    {
        Some((
            "Smuggler Ship Theme",
            "playmusic_eventtheme_class_smuggler_calm",
        ))
    } else if area_low.contains("trooper")
        && (area_low.contains("ship") || area_low.contains("ps_"))
    {
        Some((
            "Trooper Ship Theme",
            "playmusic_eventtheme_class_trooper_calm",
        ))
    } else if area_low.contains("agent") && (area_low.contains("ship") || area_low.contains("ps_"))
    {
        Some((
            "Imperial Agent Ship Theme",
            "playmusic_eventtheme_class_agent_calm",
        ))
    } else if area_low.contains("republic_fleet") || area_low.contains("carrick") {
        Some((
            "Republic Fleet Theme",
            "playmusic_eventtheme_general_jediorder_01",
        ))
    } else if area_low.contains("imperial_fleet") || area_low.contains("vaiken") {
        Some((
            "Imperial Fleet Theme",
            "playmusic_regionbackground_flagship",
        ))
    } else {
        None
    };
    if let Some((label, ev)) = explicit {
        let tracks = bank.resolve_cue(ev);
        if !tracks.is_empty() {
            return Some(ZoneMusic {
                label: label.to_string(),
                event: ev.to_string(),
                tracks,
            });
        }
    }

    // 2. Match against `sndAudioRegionsTablePrototype`'s 538 region entries.
    let tokens = area_music_tokens(&area_low);

    if let Ok(fields) = catalog.fields_by_name(install, AUDIO_REGIONS_PROTO)
        && let Some(Value::Map(entries)) = fields.fields.first().map(|f| &f.value)
    {
        let mut best: Option<(i32, String, String, Vec<TrackSource>)> = None;
        for (_, value) in entries {
            let mut strs = Vec::new();
            collect_strings(value, &mut strs);
            if strs.is_empty() {
                continue;
            }
            let joined = strs.join(" ").to_ascii_lowercase();
            if joined.contains("silence") || joined.contains("cantina_inside") {
                continue;
            }
            let token_hits = tokens
                .iter()
                .filter(|t| joined.contains(t.as_str()))
                .count() as i32;
            if token_hits == 0 {
                continue;
            }
            let events: Vec<&String> = strs
                .iter()
                .filter(|s| s.to_ascii_lowercase().starts_with("playmusic_"))
                .collect();
            for ev in events {
                let tracks = bank.resolve_cue(ev);
                if tracks.is_empty() {
                    continue;
                }
                let mut score = token_hits * 100;
                let ev_low = ev.to_ascii_lowercase();
                if joined.contains("default") || ev_low.contains("default") {
                    score += 30;
                }
                if joined.contains("main") || ev_low.contains("_main") {
                    score += 25;
                }
                if ev_low.contains("regionbackground_") {
                    score += 20;
                }
                if joined.contains("action") || joined.contains("combat") || joined.contains("boss")
                {
                    score -= 40;
                }
                if best.as_ref().is_none_or(|b| score > b.0) {
                    let label = strs.first().cloned().unwrap_or_else(|| ev.clone());
                    best = Some((score, label, ev.clone(), tracks));
                }
            }
        }
        if let Some((_, label, event, tracks)) = best {
            return Some(ZoneMusic {
                label,
                event,
                tracks,
            });
        }
    }

    // 3. Calm ambient Star Wars fallback when an area has no named region entry.
    for fallback in [
        "playmusic_background_calm",
        "playmusic_eventtheme_general_jediorder_01",
        "playmusic_eventtheme_class_jedi_calm",
    ] {
        let tracks = bank.resolve_cue(fallback);
        if !tracks.is_empty() {
            return Some(ZoneMusic {
                label: "Ambient Star Wars Theme".to_string(),
                event: fallback.to_string(),
                tracks,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wwise_fnv1_matches_verified_swtor_music_hashes() {
        assert_eq!(fnv1_32("playmusic_event_regalmoment_22"), 4_294_204_968);
        assert_eq!(
            fnv1_32("playmusic_eventtheme_class_jedi_calm"),
            2_976_731_560
        );
        assert_eq!(fnv1_32("regalmoment_22"), 4_027_744_445);
        assert_eq!(fnv1_32("class_jedi_calm"), 3_563_912_354);
    }

    #[test]
    fn cue_names_normalize_to_playmusic_event_and_state_candidates() {
        assert_eq!(
            event_name_candidates("event.regalmoment_22")[0],
            "playmusic_event_regalmoment_22"
        );
        assert_eq!(
            event_name_candidates("eventtheme.class.jedi_calm")[0],
            "playmusic_eventtheme_class_jedi_calm"
        );
        assert_eq!(
            event_name_candidates("playmusic_regionevent_tython_main")[0],
            "playmusic_regionevent_tython_main"
        );
        assert!(state_name_candidates("event.regalmoment_22").contains(&"regalmoment_22".into()));
        assert!(
            state_name_candidates("eventtheme.class.jedi_calm").contains(&"class_jedi_calm".into())
        );
    }

    #[test]
    fn synthetic_music_bank_resolves_event_through_state_switch_to_wem() {
        let mut bank = MusicBank::default();
        let ev_id = fnv1_32("playmusic_event_regalmoment_22");
        let st_id = fnv1_32("regalmoment_22");
        bank.events.insert(ev_id, vec![100]);
        bank.actions
            .insert(100, ActionTarget::SetState { state: st_id });
        bank.state_nodes.insert(st_id, vec![200]);
        bank.playlist_segments.insert(200, vec![300, 301]);
        bank.segment_tracks.insert(300, vec![400]);
        bank.segment_tracks.insert(301, vec![401]);
        bank.track_sources.insert(
            400,
            TrackSource {
                stream_type: 1,
                source_id: 80_809_533,
            },
        );
        bank.track_sources.insert(
            401,
            TrackSource {
                stream_type: 1,
                source_id: 91_179_527,
            },
        );

        let sources = bank.resolve_cue("event.regalmoment_22");
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].source_id, 80_809_533);
        assert_eq!(sources[1].source_id, 91_179_527);
    }

    #[test]
    fn encounter_music_resolves_intro_main_and_success_cues() {
        let mut bank = MusicBank::default();
        for (idx, (ev, st, src)) in [
            ("playmusic_action_intro_01", "action_intro_01", 10_001u32),
            (
                "playmusic_action_highintensity_imperial_07",
                "action_highintensity_imperial_07",
                10_002,
            ),
            ("playmusic_action_victory_01", "action_victory_01", 10_003),
        ]
        .into_iter()
        .enumerate()
        {
            let base = (idx as u32 + 1) * 1000;
            bank.events.insert(fnv1_32(ev), vec![base + 1]);
            bank.actions
                .insert(base + 1, ActionTarget::SetState { state: fnv1_32(st) });
            bank.state_nodes.insert(fnv1_32(st), vec![base + 2]);
            bank.playlist_segments.insert(base + 2, vec![base + 3]);
            bank.segment_tracks.insert(base + 3, vec![base + 4]);
            bank.track_sources.insert(
                base + 4,
                TrackSource {
                    stream_type: 1,
                    source_id: src,
                },
            );
        }

        let spec = EncounterMusicSpec {
            intro: Some("action.intro.01".into()),
            main: Some("action.highintensity.imperial_07".into()),
            success: Some("action.victory.01".into()),
        };
        let resolved = resolve_encounter_music(&bank, Some(&spec), false);
        assert!(resolved.has_combat_music());
        assert_eq!(resolved.intro.unwrap().tracks[0].source_id, 10_001);
        assert_eq!(resolved.main[0].tracks[0].source_id, 10_002);
        assert_eq!(resolved.success.unwrap().tracks[0].source_id, 10_003);

        // Fallback resolves default combat music when spec is None.
        let fallback = resolve_encounter_music(&bank, None, true);
        assert!(fallback.has_combat_music());
        assert_eq!(fallback.main[0].tracks[0].source_id, 10_002);
    }

    fn bank_of(cues: &[(&str, &[u32])]) -> MusicBank {
        let mut bank = MusicBank::default();
        for (n, (cue, sources)) in cues.iter().enumerate() {
            let base = (n as u32 + 1) * 1000;
            bank.events.insert(fnv1_32(cue), vec![base]);
            bank.actions
                .insert(base, ActionTarget::Play { target: base + 1 });
            let tracks: Vec<u32> = (0..sources.len() as u32).map(|i| base + 2 + i).collect();
            for (&track, &source_id) in tracks.iter().zip(*sources) {
                bank.track_sources.insert(
                    track,
                    TrackSource {
                        stream_type: 1,
                        source_id,
                    },
                );
            }
            bank.segment_tracks.insert(base + 1, tracks);
        }
        bank
    }

    #[test]
    fn default_combat_music_is_a_pool() {
        let labels = |bank: &MusicBank, is_boss| -> Vec<String> {
            default_combat_music(bank, is_boss)
                .into_iter()
                .map(|cue| cue.label)
                .collect()
        };
        let general = "playmusic_action_mediumintensity_general_01";
        let boss = "playmusic_action_highintensity_boss_02";
        let imperial = "playmusic_action_highintensity_imperial_07";

        // Every numbered cue of the family counts, gaps and all.
        let bank = bank_of(&[
            (general, &[1]),
            ("playmusic_action_mediumintensity_general_04", &[2]),
            (boss, &[3]),
            (imperial, &[4]),
        ]);
        assert_eq!(
            labels(&bank, false),
            [
                "action.mediumintensity.general_01",
                "action.mediumintensity.general_04"
            ]
        );
        assert_eq!(labels(&bank, true), ["action.highintensity.boss_02"]);

        // One track is no choice, so an ordinary fight takes the next family.
        let bank = bank_of(&[(general, &[1]), (imperial, &[4])]);
        assert_eq!(
            labels(&bank, false),
            [
                "action.mediumintensity.general_01",
                "action.highintensity.imperial_07"
            ]
        );
        // Two tracks of one cue are.
        let bank = bank_of(&[(general, &[1, 2]), (imperial, &[4])]);
        assert_eq!(labels(&bank, false), ["action.mediumintensity.general_01"]);

        let bank = bank_of(&[(LAST_COMBAT_CUE, &[9])]);
        assert_eq!(labels(&bank, false), [LAST_COMBAT_CUE]);
        assert!(labels(&bank_of(&[]), true).is_empty());

        // An encounter's own music is not mixed with the pool.
        let bank = bank_of(&[(general, &[1, 2]), (imperial, &[4])]);
        let spec = EncounterMusicSpec {
            main: Some("action.highintensity.imperial_07".into()),
            ..Default::default()
        };
        let own = resolve_encounter_music(&bank, Some(&spec), true).main;
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].tracks[0].source_id, 4);
    }

    #[test]
    fn area_music_tokens_expands_planet_prefixes_and_two_word_names() {
        assert!(area_music_tokens("kor_rebuild_test").contains(&"korriban".into()));
        assert!(!area_music_tokens("kor_rebuild_test").contains(&"test".into()));
        assert!(area_music_tokens("dro_main").contains(&"dromundkaas".into()));
        assert!(area_music_tokens("ald_main").contains(&"alderaan".into()));
        assert!(area_music_tokens("bal2_main").contains(&"balmorra".into()));
        assert!(area_music_tokens("bel_main").contains(&"belsavis".into()));
        assert!(area_music_tokens("crl_main").contains(&"corellia".into()));
        assert!(area_music_tokens("ord_main").contains(&"ordmantell".into()));
        assert!(area_music_tokens("dromund_kaas_expanse").contains(&"dromundkaas".into()));
        assert!(area_music_tokens("nar_shaddaa").contains(&"narshaddaa".into()));
    }

    #[test]
    fn live_korriban_and_abbreviated_planets_resolve_planet_music() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open install");
        let catalog = PrototypeCatalog::new(&install);
        let bank = MusicBank::load(&install).expect("music bank");
        for area in [
            "kor_rebuild_test",
            "dro_main",
            "ald_main",
            "bal_main",
            "bel_main",
            "crl_main",
        ] {
            let zone = zone_music_for_area(&install, &catalog, area, &bank)
                .unwrap_or_else(|| panic!("no music resolved for {area}"));
            println!("resolved {area} -> {} ({})", zone.label, zone.event);
            assert_ne!(
                zone.event, "playmusic_background_calm",
                "{area} fell back to generic background calm"
            );
            if area == "kor_rebuild_test" {
                assert!(
                    zone.event.to_ascii_lowercase().contains("korriban"),
                    "expected korriban event for kor_rebuild_test, got {}",
                    zone.event
                );
            }
        }
    }

    #[test]
    fn music_media_cache_clears_and_respects_replacewem() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("oh_music_wem_ov_{nanos}"));
        let assets = root.join("Assets");
        let ov_dir = root.join("override");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::create_dir_all(&ov_dir).unwrap();

        let tor = tor_vfs::myp::build(&[(
            tor_vfs::hash::file_hash("/resources/bnk2/streamed/4242.wem"),
            b"STREAMED_4242",
            false,
        )]);
        std::fs::write(assets.join("swtor_main_bnk_streamed_1.tor"), tor).unwrap();

        let install = tor_vfs::Install::open(&root).unwrap();
        install.set_profile_path(None);
        install.set_override_dir(Some(ov_dir.clone()));

        // Loose override in override dir for 1234 -> 4242 swap.
        std::fs::create_dir_all(ov_dir.join("mod_a")).unwrap();
        std::fs::write(ov_dir.join("mod_a/addon.txt"), "name = mod_a\n").unwrap();

        clear_music_media_cache();
        let err = read_track_ogg(
            &install,
            TrackSource {
                stream_type: 1,
                source_id: 1234,
            },
        )
        .unwrap_err();
        assert!(err.contains("1234"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
