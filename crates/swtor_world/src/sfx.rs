//! Ability and weapon sounds: from an effect script's sound names to Ogg
//! Vorbis bytes.
//!
//! An ability's effect scripts (`epp.…`) start effects. Some name a Wwise
//! event outright, through the `audio_ability_general_dummy` effect and its
//! `@audio` parameter (`Play_ability_jediknight_forceleap_force`). Others
//! name an effect file (`/resources/art/fx/fxspec/<name>.fxspec`) whose
//! sound list names the event in `_fxResourceName`
//! (`play_weapon_melee_righthand_swing_normal`).
//!
//! The events sit in the logic banks of `swtor_main_bnk_audiodata_1.tor`
//! (155 banks, 27,096 events). Their file names are not known, so the
//! archive is read whole, which takes about a second. One event leads to its
//! sounds like this, as read from Force Leap's and Vicious Slash's events:
//!
//! - An event (object kind 4) holds a count and its action ids.
//! - An action (kind 3) has its type in byte 1; type 4 plays, and bytes 2
//!   to 5 name what it plays.
//! - A random container (kind 5) picks one of its children each time. A
//!   switch container (kind 6) is played here as its first child, and a
//!   layer container (kind 9) plays all of them. Children are found as the
//!   ids of the bank's sounds and containers that the container's bytes
//!   hold.
//! - A sound (kind 2) holds its codec (`0x00040001`, Vorbis) at byte 0, its
//!   stream type at 4, its source id at 8, the id of the media bank that
//!   holds it at 12, and its offset and length in that bank at 16 and 20.
//!
//! The media banks are in `swtor_main_bnk_audio_1.tor` (10 banks) and the
//! area banks' archives (see [`MEDIA_ARCHIVES`]). A sound
//! not in a media bank is looked for in `/resources/bnk2/streamed/`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fmt_swtor::wwise;

use crate::music::fnv1_32;

/// Fallback logic bank archive names when directory discovery finds none.
pub const LOGIC_ARCHIVES: [&str; 3] = [
    "swtor_main_bnk_audiodata_1.tor",
    "swtor_main_bnk_location_1.tor",
    "swtor_main_bnk_zed_1.tor",
];
/// Fallback media bank archive names when directory discovery finds none.
pub const MEDIA_ARCHIVES: [&str; 4] = [
    "swtor_main_bnk_audio_1.tor",
    "swtor_main_bnk_location_1.tor",
    "swtor_main_bnk_location_b_1.tor",
    "swtor_main_bnk_zed_1.tor",
];

fn is_logic_bank_archive(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".tor")
        && lower.contains("_bnk_")
        && !lower.contains("_streamed_")
        && !lower.contains("_audio_")
}

/// Archives whose banks may hold sounds. The logic banks of `_audiodata_`
/// count too: some carry their own sounds, such as the character creator's
/// style intros (`Play_guardian_intro`).
fn is_media_bank_archive(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".tor") && lower.contains("_bnk_") && !lower.contains("_streamed_")
}

fn discover_archives(assets: &Path, predicate: fn(&str) -> bool, fallback: &[&str]) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(assets)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| predicate(name))
        .collect();
    found.sort();
    if found.is_empty() {
        fallback.iter().map(|s| (*s).to_string()).collect()
    } else {
        found
    }
}

/// One sound's bytes, where they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SoundRef {
    pub source: u32,
    pub media_bank: u32,
    pub stream_type: u32,
}

/// What a node of an event's tree does.
#[derive(Debug, Clone, PartialEq)]
enum Node {
    Sound(SoundRef),
    /// Plays one child, picked at random.
    OneOf(Vec<u32>),
    /// Switch container: maps a Wwise switch group + active switch value onto
    /// child object IDs, falling back to its default switch.
    Switch(wwise::SwitchContainer),
    /// Plays every child.
    All(Vec<u32>),
}

/// A play action of an event: the object it plays, and its delay and
/// fade-in time in milliseconds (the action's `DelayTime` and
/// `TransitionTime` properties).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlayAction {
    target: u32,
    delay_ms: u32,
    fade_ms: u32,
}

/// A stop action of an event: the object it stops, and its fade-out time in
/// milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopTarget {
    pub target: u32,
    pub fade_ms: u32,
}

/// An action of an event that ends what plays, `delay_ms` after the event
/// starts: a stop, or a volume change down to silence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EndAction {
    target: u32,
    delay_ms: u32,
    fade_ms: u32,
}

impl EndAction {
    fn done_ms(&self) -> u32 {
        self.delay_ms.saturating_add(self.fade_ms)
    }
}

/// When the event of `play` itself ends the layer at `path`: the time from
/// the event's start and the fade-out that follows, in milliseconds.
///
/// Only a stop that comes later than the play counts. A stop that comes with
/// the play or before it clears an earlier voice, so the sound starts again.
/// Some events turn a sound down to silence first and stop it afterwards. The
/// layer then ends with that turning down, because nothing is heard after it.
fn layer_end(
    play: &PlayAction,
    path: &[u32],
    stops: &[EndAction],
    silences: &[EndAction],
) -> Option<(u32, u32)> {
    let first_later = |list: &[EndAction]| {
        list.iter()
            .filter(|e| e.delay_ms > play.delay_ms && path.contains(&e.target))
            .min_by_key(|e| e.delay_ms)
            .copied()
    };
    let stop = first_later(stops)?;
    let end = first_later(silences)
        .filter(|s| s.delay_ms < stop.delay_ms && s.done_ms() <= stop.done_ms())
        .unwrap_or(stop);
    Some((end.delay_ms, end.fade_ms))
}

/// The time between two plays of a repeating object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gap {
    /// The next play starts as soon as the last one ends.
    BackToBack,
    /// The next play starts this many milliseconds after the last one
    /// started (Wwise's trigger rate), plus a random amount between the
    /// two offsets.
    StartToStart {
        base_ms: f32,
        min_ms: f32,
        max_ms: f32,
    },
    /// The next play starts this many milliseconds after the last one
    /// ended (Wwise's delay transition), plus a random amount between the
    /// two offsets.
    AfterEnd {
        base_ms: f32,
        min_ms: f32,
        max_ms: f32,
    },
}

/// How an object repeats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Repeat {
    Once,
    /// Plays this many times in all.
    Times {
        count: u16,
        gap: Gap,
    },
    /// Plays until a stop event stops it.
    Forever {
        gap: Gap,
    },
    /// Plays until its own event ends it, `end_ms` after the event started,
    /// with a fade-out of `fade_ms`. `count` is how many times it plays at
    /// most, and `None` is without a limit.
    Until {
        count: Option<u16>,
        gap: Gap,
        end_ms: u32,
        fade_ms: u32,
    },
}

impl Repeat {
    /// How many times it plays (`None` is without a limit), the time between
    /// two plays, and the end its own event sets: the milliseconds from the
    /// event's start and the fade-out's length.
    pub fn plan(self) -> (Option<u16>, Gap, Option<(u32, u32)>) {
        match self {
            Repeat::Once => (Some(1), Gap::BackToBack, None),
            Repeat::Times { count, gap } => (Some(count.max(1)), gap, None),
            Repeat::Forever { gap } => (None, gap, None),
            Repeat::Until {
                count,
                gap,
                end_ms,
                fade_ms,
            } => (count.map(|c| c.max(1)), gap, Some((end_ms, fade_ms))),
        }
    }

    /// Whether it plays over and over without a limit of its own.
    pub fn loops(self) -> bool {
        self.plan().0.is_none()
    }

    /// The same plays, ended by their own event.
    fn until(self, (end_ms, fade_ms): (u32, u32)) -> Repeat {
        let (count, gap, _) = self.plan();
        Repeat::Until {
            count,
            gap,
            end_ms,
            fade_ms,
        }
    }
}

/// One layer of an event, with what is needed to play it like the game:
/// the objects from the action's target down to the layer (a stop event
/// names one of them), the variants, how it repeats, and the action's delay
/// and fade-in.
#[derive(Debug, Clone, PartialEq)]
pub struct EventLayer {
    pub path: Vec<u32>,
    pub choices: Vec<SoundRef>,
    pub repeat: Repeat,
    pub delay_ms: u32,
    pub fade_in_ms: u32,
}

/// The events of the logic banks, and the media banks' sounds.
#[derive(Default)]
pub struct SoundBanks {
    /// Event id to the ids its play actions name.
    events: HashMap<u32, Vec<u32>>,
    /// Event id to its play actions, with each action's delay and fade-in.
    plays: HashMap<u32, Vec<PlayAction>>,
    /// Event id to its stop actions, with each action's delay.
    stops: HashMap<u32, Vec<EndAction>>,
    /// Event id to its actions that turn an object down to silence.
    silences: HashMap<u32, Vec<EndAction>>,
    /// How a random or sequence container, or a sound, repeats, where it
    /// does.
    repeats: HashMap<u32, Repeat>,
    /// Sounds whose own loop property makes them repeat.
    sound_repeats: HashMap<SoundRef, Repeat>,
    nodes: HashMap<u32, Node>,
    /// Optional shared install reused when loaded via [`SoundBanks::load_from_install`].
    install: Option<std::sync::Arc<tor_vfs::Install>>,
    /// Media bank id to its entry hash inside `install`.
    media_hashes: HashMap<u32, u64>,
    media: Vec<memmap2::Mmap>,
    /// Media bank id to its archive (an index into `media`) and entry, and
    /// that bank's sound ids to where their bytes are, read when first
    /// needed.
    media_entries: HashMap<u32, (usize, tor_vfs::myp::Entry)>,
    #[allow(clippy::type_complexity)]
    media_index: std::sync::Mutex<HashMap<u32, HashMap<u32, (usize, usize)>>>,
    /// Bounded cache of recently decompressed media `.bnk` files so repeated
    /// sound lookups do not re-inflate the same multi-MB bank from `.tor`.
    #[allow(clippy::type_complexity)]
    media_bytes: std::sync::Mutex<(
        std::collections::VecDeque<u32>,
        HashMap<u32, std::sync::Arc<[u8]>>,
    )>,
    /// Cached `wem_id -> media_bank_id` lookup for cross-bank `SwapWemId` resolution.
    wem_bank_lookup: std::sync::Mutex<HashMap<u32, Option<u32>>>,
}

const MAX_CACHED_MEDIA_BANKS: usize = 16;

impl SoundBanks {
    /// Reads every logic bank's events and the media banks' list directly
    /// from an already-opened [`tor_vfs::Install`], avoiding cold `.tor`
    /// archive remapping and scanning both logic and media headers in parallel.
    pub fn load_from_install(install: std::sync::Arc<tor_vfs::Install>) -> Result<Self, String> {
        let mut out = SoundBanks {
            install: Some(install.clone()),
            ..SoundBanks::default()
        };
        let archive_flags: Vec<(bool, bool)> = install
            .archives
            .iter()
            .map(|a| {
                (
                    is_logic_bank_archive(&a.name),
                    is_media_bank_archive(&a.name),
                )
            })
            .collect();
        if !archive_flags.iter().any(|&(_, is_media)| is_media) {
            return Err("no media bank archive could be opened".into());
        }
        let mut filtered: Vec<(u16, u64, u64, bool, bool)> = install
            .iter()
            .filter_map(|(&hash, loc)| {
                let (is_logic, is_media) = archive_flags[usize::from(loc.archive)];
                (is_logic || is_media).then_some((
                    loc.archive,
                    loc.entry.offset,
                    hash,
                    is_logic,
                    is_media,
                ))
            })
            .collect();
        filtered.sort_unstable_by_key(|&(archive, offset, hash, _, _)| (archive, offset, hash));
        let mut logic_hashes = Vec::new();
        let mut media_hashes = Vec::new();
        let mut seen_bnk = std::collections::HashSet::with_capacity(filtered.len());
        for (_, _, hash, is_logic, is_media) in filtered {
            seen_bnk.insert(hash);
            if is_logic {
                logic_hashes.push(hash);
            }
            if is_media {
                media_hashes.push(hash);
            }
        }
        let mut overridden_media_hashes = Vec::new();
        for hash in install.overridden_hashes() {
            if !seen_bnk.insert(hash) {
                continue;
            }
            if install.read_hash_magic(hash) == Some(*b"BKHD") {
                logic_hashes.push(hash);
                overridden_media_hashes.push(hash);
            }
        }
        let workers = std::thread::available_parallelism()
            .map(|n| n.get().min(8))
            .unwrap_or(4);
        let prio = tor_vfs::priority::Inherit::here();
        if !logic_hashes.is_empty() {
            let chunk_size = logic_hashes.len().div_ceil(workers).max(1);
            let parts: Vec<SoundBanks> = std::thread::scope(|s| {
                let mut handles = Vec::new();
                for chunk in logic_hashes.chunks(chunk_size) {
                    let install = &install;
                    handles.push(s.spawn(move || {
                        tor_vfs::priority::inherit(prio);
                        let mut local = SoundBanks::default();
                        for &hash in chunk {
                            if install.read_hash_magic(hash) != Some(*b"BKHD") {
                                continue;
                            }
                            if let Some(Ok(data)) = install.read_hash(hash) {
                                local.add_logic_bank(&data);
                            }
                        }
                        local
                    }));
                }
                handles.into_iter().filter_map(|h| h.join().ok()).collect()
            });
            for part in parts {
                out.merge_logic(part);
            }
        }
        if !media_hashes.is_empty() {
            let chunk_size = media_hashes.len().div_ceil(workers).max(1);
            let parts: Vec<Vec<(u32, u64)>> = std::thread::scope(|s| {
                let mut handles = Vec::new();
                for chunk in media_hashes.chunks(chunk_size) {
                    let install = &install;
                    handles.push(s.spawn(move || {
                        tor_vfs::priority::inherit(prio);
                        let mut local = Vec::new();
                        for &hash in chunk {
                            if install.read_hash_magic(hash) != Some(*b"BKHD") {
                                continue;
                            }
                            if let Some(Ok(head)) = install.read_hash_prefix(hash, 16)
                                && head.len() >= 16
                                && &head[0..4] == b"BKHD"
                            {
                                let id = u32::from_le_bytes(head[12..16].try_into().unwrap());
                                local.push((id, hash));
                            }
                        }
                        local
                    }));
                }
                handles.into_iter().filter_map(|h| h.join().ok()).collect()
            });
            for part in parts {
                for (id, hash) in part {
                    out.media_hashes.entry(id).or_insert(hash);
                }
            }
        }
        for hash in overridden_media_hashes {
            if let Some(Ok(head)) = install.read_hash_prefix(hash, 16)
                && head.len() >= 16
                && &head[0..4] == b"BKHD"
            {
                let id = u32::from_le_bytes(head[12..16].try_into().unwrap());
                out.media_hashes.insert(id, hash);
            }
        }
        Ok(out)
    }

    /// Clears cached decompressed media banks, parsed `DIDX` tables, and
    /// `wem_id -> bank_id` lookup entries (for example after an addon reload).
    pub fn clear_media_cache(&self) {
        if let Ok(mut guard) = self.media_bytes.lock() {
            guard.0.clear();
            guard.1.clear();
        }
        if let Ok(mut guard) = self.media_index.lock() {
            guard.clear();
        }
        if let Ok(mut guard) = self.wem_bank_lookup.lock() {
            guard.clear();
        }
    }

    fn merge_logic(&mut self, part: SoundBanks) {
        for (id, list) in part.events {
            self.events.entry(id).or_default().extend(list);
        }
        for (id, list) in part.plays {
            self.plays.entry(id).or_default().extend(list);
        }
        for (id, list) in part.stops {
            self.stops.entry(id).or_default().extend(list);
        }
        for (id, list) in part.silences {
            self.silences.entry(id).or_default().extend(list);
        }
        for (id, r) in part.repeats {
            self.repeats.entry(id).or_insert(r);
        }
        for (id, r) in part.sound_repeats {
            self.sound_repeats.entry(id).or_insert(r);
        }
        for (id, node) in part.nodes {
            self.nodes.entry(id).or_insert(node);
        }
    }

    /// Reads every logic bank's events and the media banks' list.
    pub fn load(install_root: &Path) -> Result<Self, String> {
        let assets = install_root.join("Assets");
        let mut out = SoundBanks::default();
        let logic_archives = discover_archives(&assets, is_logic_bank_archive, &LOGIC_ARCHIVES);
        let media_archives = discover_archives(&assets, is_media_bank_archive, &MEDIA_ARCHIVES);
        let logic_set: std::collections::HashSet<&str> =
            logic_archives.iter().map(String::as_str).collect();
        let mut all_archives: Vec<String> = media_archives;
        for name in &logic_archives {
            if !all_archives.iter().any(|m| m == name) {
                all_archives.push(name.clone());
            }
        }
        let workers = std::thread::available_parallelism()
            .map(|n| n.get().min(8))
            .unwrap_or(4);
        let prio = tor_vfs::priority::Inherit::here();
        for name in &all_archives {
            let path: PathBuf = assets.join(name);
            let Ok(bytes) = tor_vfs::myp::map(&path) else {
                continue;
            };
            let mut entries = match tor_vfs::myp::entries(&bytes) {
                Ok(entries) => entries,
                Err(e) if logic_set.contains(name.as_str()) => return Err(format!("{name}: {e}")),
                Err(_) => continue,
            };
            entries.sort_unstable_by_key(|e| (e.offset, e.hash));
            let is_logic = logic_set.contains(name.as_str());
            let is_media = is_media_bank_archive(name) || MEDIA_ARCHIVES.contains(&name.as_str());
            let at = out.media.len();
            let chunk_size = entries.len().div_ceil(workers).max(1);
            #[allow(clippy::type_complexity)]
            let parts: Vec<(SoundBanks, Vec<(u32, tor_vfs::myp::Entry)>)> =
                std::thread::scope(|s| {
                    let mut handles = Vec::new();
                    for chunk in entries.chunks(chunk_size) {
                        let bytes = &bytes;
                        handles.push(s.spawn(move || {
                            tor_vfs::priority::inherit(prio);
                            let mut local = SoundBanks::default();
                            let mut media_ids = Vec::new();
                            for e in chunk {
                                if is_media {
                                    let Ok(head) = tor_vfs::myp::read_prefix(bytes, e, 16) else {
                                        continue;
                                    };
                                    if head.len() < 16 || &head[0..4] != b"BKHD" {
                                        continue;
                                    }
                                    let id = u32::from_le_bytes(head[12..16].try_into().unwrap());
                                    media_ids.push((id, *e));
                                    if is_logic && let Ok(data) = tor_vfs::myp::read(bytes, e) {
                                        local.add_logic_bank(&data);
                                    }
                                } else if is_logic {
                                    if !is_bank(bytes, e) {
                                        continue;
                                    }
                                    if let Ok(data) = tor_vfs::myp::read(bytes, e) {
                                        local.add_logic_bank(&data);
                                    }
                                }
                            }
                            (local, media_ids)
                        }));
                    }
                    handles.into_iter().filter_map(|h| h.join().ok()).collect()
                });
            for (part, media_ids) in parts {
                if is_logic {
                    out.merge_logic(part);
                }
                if is_media {
                    for (id, e) in media_ids {
                        out.media_entries.entry(id).or_insert((at, e));
                    }
                }
            }
            if is_media {
                out.media.push(bytes);
            }
        }
        if out.media.is_empty() {
            return Err("no media bank archive could be opened".into());
        }
        Ok(out)
    }

    /// How many events were read.
    pub fn event_count(&self) -> usize {
        self.events.len()
    }

    fn add_logic_bank(&mut self, data: &[u8]) {
        let Ok(bank) = wwise::read_bank(data) else {
            return;
        };
        let kinds: HashMap<u32, u32> = bank.objects.iter().map(|o| (o.id, o.kind)).collect();
        let mut plays: HashMap<u32, u32> = HashMap::new();
        let mut play_actions: HashMap<u32, PlayAction> = HashMap::new();
        let mut stop_actions: HashMap<u32, EndAction> = HashMap::new();
        let mut silence_actions: HashMap<u32, EndAction> = HashMap::new();
        for o in bank.objects_of(3) {
            let s = &data[o.offset..o.offset + o.len];
            let Some(action) = read_action(s) else {
                continue;
            };
            match action {
                Action::Play(p) => {
                    plays.insert(o.id, p.target);
                    play_actions.insert(o.id, p);
                }
                Action::Stop(t) => {
                    stop_actions.insert(o.id, t);
                }
                Action::Silence(t) => {
                    silence_actions.insert(o.id, t);
                }
            }
        }
        for o in bank.objects_of(4) {
            let s = &data[o.offset..o.offset + o.len];
            if s.len() < 4 {
                continue;
            }
            let count = u32::from_le_bytes(s[0..4].try_into().unwrap()) as usize;
            let targets: Vec<u32> = (0..count)
                .filter_map(|i| s.get(4 + i * 4..8 + i * 4))
                .filter_map(|w| {
                    plays
                        .get(&u32::from_le_bytes(w.try_into().unwrap()))
                        .copied()
                })
                .collect();
            if !targets.is_empty() {
                self.events.entry(o.id).or_insert(targets);
            }
            let action_ids = || {
                (0..count)
                    .filter_map(|i| s.get(4 + i * 4..8 + i * 4))
                    .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
            };
            let p: Vec<PlayAction> = action_ids()
                .filter_map(|a| play_actions.get(&a).copied())
                .collect();
            if !p.is_empty() {
                self.plays.entry(o.id).or_insert(p);
            }
            let t: Vec<EndAction> = action_ids()
                .filter_map(|a| stop_actions.get(&a).copied())
                .collect();
            if !t.is_empty() {
                self.stops.entry(o.id).or_insert(t);
            }
            let t: Vec<EndAction> = action_ids()
                .filter_map(|a| silence_actions.get(&a).copied())
                .collect();
            if !t.is_empty() {
                self.silences.entry(o.id).or_insert(t);
            }
        }
        for o in &bank.objects {
            let s = &data[o.offset..o.offset + o.len];
            let repeat = match o.kind {
                2 => sound_repeat(s),
                5 => container_repeat(s),
                _ => None,
            };
            // Only objects that repeat are kept: a container that plays
            // once leaves its sounds' own loops in charge.
            if let Some(r) = repeat.filter(|r| *r != Repeat::Once) {
                self.repeats.entry(o.id).or_insert(r);
                if o.kind == 2 && s.len() >= 16 {
                    self.sound_repeats
                        .entry(SoundRef {
                            stream_type: u32::from_le_bytes(s[4..8].try_into().unwrap()),
                            source: u32::from_le_bytes(s[8..12].try_into().unwrap()),
                            media_bank: u32::from_le_bytes(s[12..16].try_into().unwrap()),
                        })
                        .or_insert(r);
                }
            }
            let node = match o.kind {
                2 if s.len() >= 16 => Node::Sound(SoundRef {
                    stream_type: u32::from_le_bytes(s[4..8].try_into().unwrap()),
                    source: u32::from_le_bytes(s[8..12].try_into().unwrap()),
                    media_bank: u32::from_le_bytes(s[12..16].try_into().unwrap()),
                }),
                5 | 9 => {
                    let mut children = vec![];
                    for pos in 0..s.len().saturating_sub(3) {
                        let v = u32::from_le_bytes(s[pos..pos + 4].try_into().unwrap());
                        if v != o.id
                            && matches!(kinds.get(&v), Some(2 | 5 | 6 | 9))
                            && !children.contains(&v)
                        {
                            children.push(v);
                        }
                    }
                    if o.kind == 5 {
                        Node::OneOf(children)
                    } else {
                        Node::All(children)
                    }
                }
                6 => {
                    let sc = wwise::parse_hirc_switch_container(s).unwrap_or_else(|| {
                        let mut first_child = Vec::new();
                        for pos in 0..s.len().saturating_sub(3) {
                            let v = u32::from_le_bytes(s[pos..pos + 4].try_into().unwrap());
                            if v != o.id && matches!(kinds.get(&v), Some(2 | 5 | 6 | 9)) {
                                first_child.push(v);
                                break;
                            }
                        }
                        wwise::SwitchContainer {
                            group_id: 0,
                            default_switch: 0,
                            mappings: vec![wwise::SwitchMapping {
                                switch_id: 0,
                                child_ids: first_child,
                            }],
                        }
                    });
                    Node::Switch(sc)
                }
                _ => continue,
            };
            if let Node::Switch(sc) = node {
                let replace = match self.nodes.get(&o.id) {
                    Some(Node::Switch(prev)) => {
                        let prev_nonempty = prev
                            .mappings
                            .iter()
                            .filter(|m| !m.child_ids.is_empty())
                            .count();
                        let new_nonempty = sc
                            .mappings
                            .iter()
                            .filter(|m| !m.child_ids.is_empty())
                            .count();
                        new_nonempty > prev_nonempty
                    }
                    None => true,
                    _ => false,
                };
                if replace {
                    self.nodes.insert(o.id, Node::Switch(sc));
                }
            } else {
                self.nodes.entry(o.id).or_insert(node);
            }
        }
    }

    /// Every set of choices an event plays: each inner list is one sound
    /// to play, of which one is picked at random.
    pub fn event(&self, name: &str) -> Vec<Vec<SoundRef>> {
        self.event_with_switches(name, &[])
    }

    /// Switch-aware variant of [`Self::event`]. `switches` is a slice of
    /// `(group_id, switch_id)` pairs in priority order (for example, specific
    /// weapon switch before category fallback).
    pub fn event_with_switches(&self, name: &str, switches: &[(u32, u32)]) -> Vec<Vec<SoundRef>> {
        let Some(targets) = self.events.get(&fnv1_32(name)) else {
            return vec![];
        };
        let mut out = vec![];
        let mut visited = vec![];
        for t in targets {
            self.walk(*t, 0, switches, &mut visited, &mut out);
        }
        out
    }

    /// Returns whether `name` has at least one play action in the loaded logic banks.
    pub fn has_event(&self, name: &str) -> bool {
        self.plays
            .get(&fnv1_32(name))
            .is_some_and(|actions| !actions.is_empty())
    }

    /// Every layer an event plays, with how each repeats and the action's
    /// delay and fade-in.
    pub fn event_layers(&self, name: &str) -> Vec<EventLayer> {
        self.event_layers_with_switches(name, &[])
    }

    /// Switch-aware variant of [`Self::event_layers`]. `switches` is a slice of
    /// `(group_id, switch_id)` pairs in priority order.
    pub fn event_layers_with_switches(
        &self,
        name: &str,
        switches: &[(u32, u32)],
    ) -> Vec<EventLayer> {
        let id = fnv1_32(name);
        let Some(actions) = self.plays.get(&id) else {
            return vec![];
        };
        let stops = self.stops.get(&id).map_or(&[][..], Vec::as_slice);
        let silences = self.silences.get(&id).map_or(&[][..], Vec::as_slice);
        let mut out = vec![];
        for a in actions {
            let mut layers = vec![];
            self.walk_layers(a.target, 0, switches, &mut vec![], &mut layers);
            for (path, choices) in layers {
                // The nearest object on the path that repeats decides how
                // the layer repeats.
                let repeat = path
                    .iter()
                    .rev()
                    .find_map(|id| self.repeats.get(id).copied())
                    .or_else(|| {
                        choices
                            .iter()
                            .find_map(|c| self.sound_repeats.get(c).copied())
                    })
                    .unwrap_or(Repeat::Once);
                let repeat = match layer_end(a, &path, stops, silences) {
                    Some(end) => repeat.until(end),
                    None => repeat,
                };
                out.push(EventLayer {
                    path,
                    choices,
                    repeat,
                    delay_ms: a.delay_ms,
                    fade_in_ms: a.fade_ms,
                });
            }
        }
        out
    }

    /// The objects an event stops as it starts, with each stop's fade-out
    /// time. A delayed stop of something the event itself plays is not one of
    /// them: it ends that layer later (see [`Repeat::Until`]).
    pub fn event_stops(&self, name: &str) -> Vec<StopTarget> {
        let Some(stops) = self.stops.get(&fnv1_32(name)) else {
            return Vec::new();
        };
        let own: Vec<Vec<u32>> = if stops.iter().any(|s| s.delay_ms > 0) {
            self.event_layers(name)
                .into_iter()
                .map(|l| l.path)
                .collect()
        } else {
            Vec::new()
        };
        stops
            .iter()
            .filter(|s| s.delay_ms == 0 || !own.iter().any(|path| path.contains(&s.target)))
            .map(|s| StopTarget {
                target: s.target,
                fade_ms: s.fade_ms,
            })
            .collect()
    }

    fn switch_children(sc: &wwise::SwitchContainer, switches: &[(u32, u32)]) -> Vec<u32> {
        let cands: Vec<u32> = switches
            .iter()
            .filter_map(|&(g, sw)| (g == sc.group_id).then_some(sw))
            .collect();
        sc.resolve_children_candidates(&cands).to_vec()
    }

    fn walk_layers(
        &self,
        id: u32,
        depth: usize,
        switches: &[(u32, u32)],
        path: &mut Vec<u32>,
        out: &mut Vec<(Vec<u32>, Vec<SoundRef>)>,
    ) {
        if depth > 8 || path.contains(&id) {
            return;
        }
        path.push(id);
        match self.nodes.get(&id) {
            Some(Node::Sound(s)) => out.push((path.clone(), vec![*s])),
            Some(Node::OneOf(_)) => {
                let mut flat = vec![];
                let mut visited = path[..path.len().saturating_sub(1)].to_vec();
                self.walk(id, depth, switches, &mut visited, &mut flat);
                if let Some(choices) = flat.into_iter().next() {
                    out.push((path.clone(), choices));
                }
            }
            Some(Node::Switch(sc)) => {
                for branch in Self::switch_children(sc, switches) {
                    self.walk_layers(branch, depth + 1, switches, path, out);
                }
            }
            None => {}
            Some(Node::All(children)) => {
                for c in children.clone() {
                    self.walk_layers(c, depth + 1, switches, path, out);
                }
            }
        }
        path.pop();
    }

    fn walk(
        &self,
        id: u32,
        depth: usize,
        switches: &[(u32, u32)],
        visited: &mut Vec<u32>,
        out: &mut Vec<Vec<SoundRef>>,
    ) {
        if depth > 8 || visited.contains(&id) {
            return;
        }
        visited.push(id);
        match self.nodes.get(&id) {
            Some(Node::Sound(s)) => out.push(vec![*s]),
            Some(Node::OneOf(children)) => {
                // Each child that is a single sound or a nested random
                // container contributes all of its choices; a multi-layer
                // child is flattened to its first sound.
                let mut choices = vec![];
                for c in children {
                    let mut inner = vec![];
                    self.walk(*c, depth + 1, switches, visited, &mut inner);
                    if inner.len() == 1 {
                        for s in inner.into_iter().flatten() {
                            if !choices.contains(&s) {
                                choices.push(s);
                            }
                        }
                    } else if let Some(first) = inner.into_iter().flatten().next()
                        && !choices.contains(&first)
                    {
                        choices.push(first);
                    }
                }
                if !choices.is_empty() {
                    out.push(choices);
                }
            }
            Some(Node::Switch(sc)) => {
                for branch in Self::switch_children(sc, switches) {
                    self.walk(branch, depth + 1, switches, visited, out);
                }
            }
            Some(Node::All(children)) => {
                for c in children {
                    self.walk(*c, depth + 1, switches, visited, out);
                }
            }
            None => {}
        }
        visited.pop();
    }

    /// A sound's bytes as Ogg Vorbis.
    pub fn ogg(&self, install: &tor_vfs::Install, s: SoundRef) -> Result<Vec<u8>, String> {
        if let Some(ov) = install.resolve_wem_override(s.source) {
            match ov {
                tor_vfs::overrides::WemOverride::Loose(loose) => {
                    let wem = loose
                        .read()
                        .map_err(|e| format!("wem override {}: {e}", s.source))?;
                    return wwise::to_ogg(&wem);
                }
                tor_vfs::overrides::WemOverride::SwapWemId(target_id) => {
                    let path = format!("/resources/bnk2/streamed/{target_id}.wem");
                    if let Some(res) = install.read(&path) {
                        let wem = res.map_err(|e| format!("{path}: {e}"))?;
                        return wwise::to_ogg(&wem);
                    }
                    if let Some(wem) = self.media_wem(SoundRef {
                        source: target_id,
                        ..s
                    })? {
                        return wwise::to_ogg(&wem);
                    }
                    if let Some(wem) = self.find_embedded_wem(target_id)? {
                        return wwise::to_ogg(&wem);
                    }
                    return Err(format!(
                        "swapped sound {} -> {target_id} is in no media bank and not streamed",
                        s.source
                    ));
                }
            }
        }
        if let Some(wem) = self.media_wem(s)? {
            return wwise::to_ogg(&wem);
        }
        let path = format!("/resources/bnk2/streamed/{}.wem", s.source);
        match install.read(&path) {
            Some(Ok(wem)) => wwise::to_ogg(&wem),
            Some(Err(e)) => Err(format!("{path}: {e}")),
            None => Err(format!(
                "sound {} is in no media bank and not streamed",
                s.source
            )),
        }
    }

    fn find_embedded_wem(&self, target_id: u32) -> Result<Option<Vec<u8>>, String> {
        if let Ok(guard) = self.wem_bank_lookup.lock()
            && let Some(&cached_bank) = guard.get(&target_id)
        {
            return match cached_bank {
                Some(bank_id) => self.media_wem(SoundRef {
                    source: target_id,
                    media_bank: bank_id,
                    stream_type: 0,
                }),
                None => Ok(None),
            };
        }
        let bank_ids: Vec<u32> = if self.install.is_some() {
            self.media_hashes.keys().copied().collect()
        } else {
            self.media_entries.keys().copied().collect()
        };
        for bank_id in bank_ids {
            if let Some(wem) = self.media_wem(SoundRef {
                source: target_id,
                media_bank: bank_id,
                stream_type: 0,
            })? {
                if let Ok(mut guard) = self.wem_bank_lookup.lock() {
                    guard.insert(target_id, Some(bank_id));
                }
                return Ok(Some(wem));
            }
        }
        if let Ok(mut guard) = self.wem_bank_lookup.lock() {
            guard.insert(target_id, None);
        }
        Ok(None)
    }

    fn media_bank_bytes(&self, bank_id: u32) -> Result<Option<std::sync::Arc<[u8]>>, String> {
        {
            let guard = self.media_bytes.lock().map_err(|e| e.to_string())?;
            if let Some(cached) = guard.1.get(&bank_id) {
                return Ok(Some(cached.clone()));
            }
        }
        let raw: std::borrow::Cow<'_, [u8]> = if let Some(install) = &self.install {
            let Some(&hash) = self.media_hashes.get(&bank_id) else {
                return Ok(None);
            };
            let Some(res) = install.read_hash(hash) else {
                return Ok(None);
            };
            res.map_err(|e| e.to_string())?
        } else {
            let Some((at, entry)) = self.media_entries.get(&bank_id) else {
                return Ok(None);
            };
            let media = &self.media[*at];
            tor_vfs::myp::read(media, entry).map_err(|e| e.to_string())?
        };
        let arc: std::sync::Arc<[u8]> = raw.into();
        let mut guard = self.media_bytes.lock().map_err(|e| e.to_string())?;
        if !guard.1.contains_key(&bank_id) {
            if guard.0.len() >= MAX_CACHED_MEDIA_BANKS
                && let Some(evict) = guard.0.pop_front()
            {
                guard.1.remove(&evict);
            }
            guard.0.push_back(bank_id);
            guard.1.insert(bank_id, arc.clone());
        }
        Ok(Some(arc))
    }

    fn media_wem(&self, s: SoundRef) -> Result<Option<Vec<u8>>, String> {
        let Some(data) = self.media_bank_bytes(s.media_bank)? else {
            return Ok(None);
        };
        let mut index = self.media_index.lock().map_err(|e| e.to_string())?;
        if let std::collections::hash_map::Entry::Vacant(e) = index.entry(s.media_bank) {
            let bank = wwise::read_bank(&data).map_err(|e| e.to_string())?;
            // The reader's offsets already count from the start of the file.
            let map: HashMap<u32, (usize, usize)> = bank
                .embedded
                .iter()
                .map(|e| (e.id, (e.offset, e.len)))
                .collect();
            e.insert(map);
        }
        let Some(&(at, len)) = index.get(&s.media_bank).and_then(|m| m.get(&s.source)) else {
            return Ok(None);
        };
        Ok(data.get(at..at + len).map(<[u8]>::to_vec))
    }
}

/// Wwise switch group names used for equipped weapons and armor.
pub const SWITCH_GROUP_WEAPONS_MELEE_RIGHTHAND: &str = "weapons_melee_righthand";
pub const SWITCH_GROUP_WEAPONS_MELEE_LEFTHAND: &str = "weapons_melee_lefthand";
pub const SWITCH_GROUP_WEAPONS_RANGED_RIGHTHAND: &str = "weapons_ranged_righthand";
pub const SWITCH_GROUP_WEAPONS_RANGED_LEFTHAND: &str = "weapons_ranged_lefthand";
pub const SWITCH_GROUP_ARMOR_TYPE: &str = "armor_type";

/// Wwise switch group ID used by the 29 `Play_voc_*` combat bark events in
/// `swtor_main_bnk_audiodata_1.tor` to select a character's vocal soundset.
pub const VOCAL_SWITCH_GROUP_ID: u32 = 0x22d9_1cf8;

/// The sound of a blaster bolt that hits metal or another hard surface. SWTOR's
/// own impact events have a metal branch, but no recordings for it are in the
/// game's files. This is SWTOR's sound of a small turret laser that hits
/// something, which OpenHero uses in its place.
pub const HARD_BOLT_IMPACT: &str = "Play_cine_worldevent_turretlaser_impact_small";

/// Whether `event` is one of SWTOR's sounds of a blaster bolt that hits. Without
/// a switch, both play a hit on flesh.
pub fn is_bolt_impact(event: &str) -> bool {
    let event = event.trim();
    event.eq_ignore_ascii_case("Play_damage_laser_impact")
        || event.eq_ignore_ascii_case("Play_damage_laser_general")
}

/// Mapping from `nppSoundPackage` spec names (such as `"alien_fleshraider_high"`)
/// to localized Wwise vocal soundset switch names (such as `"Fleshrdr_M_Alien_Low_Soundset"`),
/// loaded from `sndSoundsetPackagePrototype`.
#[derive(Debug, Clone, Default)]
pub struct SoundsetPackages {
    by_spec: HashMap<String, String>,
    /// The packages of characters that sound like metal when they are hit.
    metal: std::collections::HashSet<String>,
}

impl SoundsetPackages {
    /// Loads `sndSoundsetPackagePrototype` from `catalog` in `install`.
    pub fn load(install: &tor_vfs::Install, catalog: &crate::catalog::PrototypeCatalog) -> Self {
        let Ok(fields) = catalog.fields_by_name(install, "sndSoundsetPackagePrototype") else {
            return Self::default();
        };
        let Some(records) = fields
            .fields
            .iter()
            .find(|f| f.id == fmt_swtor::gom::known::SND_SOUNDSET_PACKAGE_RECORDS)
        else {
            return Self::default();
        };
        let fmt_swtor::gom::fields::Value::Map(entries) = &records.value else {
            return Self::default();
        };
        let mut by_spec = HashMap::with_capacity(entries.len());
        let mut metal = std::collections::HashSet::new();
        for (_, row) in entries {
            let fmt_swtor::gom::fields::Value::Object(obj_fields) = row else {
                continue;
            };
            let mut spec: Option<&str> = None;
            let mut soundset: Option<&str> = None;
            let mut is_metal = false;
            for f in obj_fields {
                match (f.id, &f.value) {
                    (
                        fmt_swtor::gom::known::SND_SOUNDSET_PACKAGE_SPEC,
                        fmt_swtor::gom::fields::Value::Str(s),
                    ) => spec = Some(s.trim()),
                    (
                        fmt_swtor::gom::known::SND_SOUNDSET_PACKAGE_IMPACT_CLASS,
                        fmt_swtor::gom::fields::Value::Str(s),
                    ) => is_metal = s.trim().eq_ignore_ascii_case("metal"),
                    (
                        fmt_swtor::gom::known::SND_SOUNDSET_PACKAGE_SOUNDSETS,
                        fmt_swtor::gom::fields::Value::Map(langs),
                    ) => {
                        let en_us = langs.iter().find_map(|(k, v)| match (k, v) {
                            (
                                fmt_swtor::gom::fields::Value::Str(lang),
                                fmt_swtor::gom::fields::Value::Str(val),
                            ) if lang.eq_ignore_ascii_case("en-us") && !val.trim().is_empty() => {
                                Some(val.trim())
                            }
                            _ => None,
                        });
                        soundset = en_us.or_else(|| {
                            langs.iter().find_map(|(_, v)| match v {
                                fmt_swtor::gom::fields::Value::Str(val)
                                    if !val.trim().is_empty() =>
                                {
                                    Some(val.trim())
                                }
                                _ => None,
                            })
                        });
                    }
                    _ => {}
                }
            }
            if let Some(sp) = spec.filter(|sp| is_metal && !sp.is_empty()) {
                metal.insert(sp.to_ascii_lowercase());
            }
            if let (Some(sp), Some(ss)) = (spec, soundset)
                && !sp.is_empty()
                && !ss.is_empty()
            {
                by_spec.insert(sp.to_ascii_lowercase(), ss.to_string());
            }
        }
        Self { by_spec, metal }
    }

    /// Inserts a synthetic `sound_package -> vocal_soundset` mapping (for unit tests).
    pub fn insert(&mut self, sound_package: &str, vocal_soundset: &str) {
        self.by_spec.insert(
            sound_package.trim().to_ascii_lowercase(),
            vocal_soundset.trim().to_string(),
        );
    }

    /// Marks `sound_package` as one that sounds like metal (for unit tests).
    pub fn insert_metal(&mut self, sound_package: &str) {
        self.metal.insert(sound_package.trim().to_ascii_lowercase());
    }

    /// Whether the table has not been read.
    pub fn is_empty(&self) -> bool {
        self.by_spec.is_empty() && self.metal.is_empty()
    }

    /// Whether a character with `sound_package` sounds like metal when it is hit,
    /// as a droid does.
    pub fn is_metal(&self, sound_package: &str) -> bool {
        self.metal
            .contains(&sound_package.trim().to_ascii_lowercase())
    }

    /// Returns the vocal soundset name for `sound_package` (case-insensitive).
    pub fn vocal_soundset(&self, sound_package: &str) -> Option<&str> {
        self.by_spec
            .get(&sound_package.trim().to_ascii_lowercase())
            .map(String::as_str)
    }

    /// Returns `(VOCAL_SWITCH_GROUP_ID, fnv1_32(vocal_soundset))` for a resolved
    /// vocal soundset name.
    pub fn switch_for_vocal_soundset(vocal_soundset: &str) -> (u32, u32) {
        (VOCAL_SWITCH_GROUP_ID, fnv1_32(vocal_soundset.trim()))
    }

    /// Returns `(VOCAL_SWITCH_GROUP_ID, fnv1_32(vocal_soundset))` for `sound_package`.
    pub fn vocal_switch(&self, sound_package: &str) -> Option<(u32, u32)> {
        self.vocal_soundset(sound_package)
            .map(Self::switch_for_vocal_soundset)
    }
}

/// GOM field ID on the `itmsoundtypes` prototype holding the table of item
/// `sound_type` strings to Wwise switch names.
const ITM_SOUND_TYPES_TABLE_FIELD: u64 = 0x4000_0000_0069_c692;

/// One row of the `itmsoundtypes` GOM lookup table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemSoundEntry {
    pub wwise_switch: String,
    pub wwise_switch_id: u32,
    pub fallback_switch: Option<String>,
    pub fallback_switch_id: Option<u32>,
}

/// Mapping from GOM `ItemRecord::sound_type` strings (such as
/// `"weapon.melee.lightsaber_classic01"`) to Wwise switch IDs, loaded from the
/// `itmsoundtypes` GOM prototype.
#[derive(Debug, Clone, Default)]
pub struct ItemSoundTypes {
    entries: HashMap<String, ItemSoundEntry>,
}

impl ItemSoundTypes {
    /// Loads the `itmsoundtypes` table from `catalog` in `install`.
    pub fn load(install: &tor_vfs::Install, catalog: &crate::catalog::PrototypeCatalog) -> Self {
        let Ok(fields) = catalog.fields_by_name(install, "itmsoundtypes") else {
            return Self::default();
        };
        let Some(table) = fields
            .fields
            .iter()
            .find(|f| f.id == ITM_SOUND_TYPES_TABLE_FIELD)
        else {
            return Self::default();
        };
        let fmt_swtor::gom::fields::Value::List(rows) = &table.value else {
            return Self::default();
        };
        let mut entries = HashMap::with_capacity(rows.len());
        for row in rows {
            let fmt_swtor::gom::fields::Value::List(cols) = row else {
                continue;
            };
            let str_at = |idx: usize| -> Option<&str> {
                match cols.get(idx) {
                    Some(fmt_swtor::gom::fields::Value::Str(s)) => Some(s.as_str()),
                    _ => None,
                }
            };
            let Some(key) = str_at(0).map(|s| s.trim().to_ascii_lowercase()) else {
                continue;
            };
            let Some(primary) = str_at(1).map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let fallback = str_at(4)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let wwise_switch_id = fnv1_32(primary);
            let fallback_switch_id = fallback.as_deref().map(fnv1_32);
            entries.insert(
                key,
                ItemSoundEntry {
                    wwise_switch: primary.to_string(),
                    wwise_switch_id,
                    fallback_switch: fallback,
                    fallback_switch_id,
                },
            );
        }
        Self { entries }
    }

    /// Inserts a synthetic mapping entry (for unit tests).
    pub fn insert(&mut self, sound_type: &str, wwise_switch: &str, fallback: Option<&str>) {
        self.entries.insert(
            sound_type.to_ascii_lowercase(),
            ItemSoundEntry {
                wwise_switch: wwise_switch.to_string(),
                wwise_switch_id: fnv1_32(wwise_switch),
                fallback_switch: fallback.map(str::to_string),
                fallback_switch_id: fallback.map(fnv1_32),
            },
        );
    }

    /// Looks up the Wwise switch entry for `sound_type`.
    pub fn get(&self, sound_type: &str) -> Option<&ItemSoundEntry> {
        self.entries.get(&sound_type.to_ascii_lowercase())
    }

    /// Returns ordered `(group_id, switch_id)` pairs for one weapon slot.
    pub fn weapon_switches(
        &self,
        sound_type: &str,
        is_ranged: bool,
        offhand: bool,
    ) -> Vec<(u32, u32)> {
        let group = match (is_ranged, offhand) {
            (false, false) => SWITCH_GROUP_WEAPONS_MELEE_RIGHTHAND,
            (false, true) => SWITCH_GROUP_WEAPONS_MELEE_LEFTHAND,
            (true, false) => SWITCH_GROUP_WEAPONS_RANGED_RIGHTHAND,
            (true, true) => SWITCH_GROUP_WEAPONS_RANGED_LEFTHAND,
        };
        let group_id = fnv1_32(group);
        let mut out = Vec::new();
        if let Some(entry) = self.get(sound_type) {
            out.push((group_id, entry.wwise_switch_id));
            if let Some(fb) = entry.fallback_switch_id {
                out.push((group_id, fb));
            }
        }
        out
    }

    /// Builds the full list of active Wwise weapon `(group_id, switch_id)`
    /// pairs for a character's equipped weapon sound types.
    pub fn switches_for_weapons(
        &self,
        melee: Option<&str>,
        melee_offhand: Option<&str>,
        ranged: Option<&str>,
        ranged_offhand: Option<&str>,
    ) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        if let Some(st) = melee {
            out.extend(self.weapon_switches(st, false, false));
        }
        // A dual saber swings with the left hand too, and it is the main-hand
        // weapon.
        if let Some(st) = melee_offhand.or(melee) {
            out.extend(self.weapon_switches(st, false, true));
        }
        if let Some(st) = ranged {
            out.extend(self.weapon_switches(st, true, false));
        }
        if let Some(st) = ranged_offhand {
            out.extend(self.weapon_switches(st, true, true));
        }
        out
    }
}

/// What an event action does, where it plays, stops or silences something.
enum Action {
    Play(PlayAction),
    Stop(EndAction),
    Silence(EndAction),
}

/// A volume at or below this many decibels is silence. The banks write
/// -96.3 dB for it.
const SILENCE_DB: f32 = -96.0;

/// The action property that delays a play, in milliseconds.
const PROP_DELAY_TIME: u8 = 0x0D;
/// The action property that fades a play in or a stop out, in milliseconds.
const PROP_TRANSITION_TIME: u8 = 0x0E;
/// The object property that makes a sound loop; its value is the number of
/// plays, and 0 means forever.
const PROP_LOOP: u8 = 0x06;

/// Reads an event action of a version 62 bank. The action's type is its
/// first two bytes (0x0403 plays; 0x0102, 0x0103, 0x0104 and 0x0105 stop;
/// 0x0A02 and 0x0A03 set a volume), the object it names is the next four, and
/// a property list follows: a count, that many one-byte ids, and a four-byte
/// value for each. A volume action goes on with a count of random ranges, a
/// fade curve byte, a byte that says how the value is meant, and the value in
/// decibels.
fn read_action(s: &[u8]) -> Option<Action> {
    let kind = u16::from_le_bytes(s.get(0..2)?.try_into().ok()?);
    let target = u32::from_le_bytes(s.get(2..6)?.try_into().ok()?);
    let props = read_props(s, 6).unwrap_or_default();
    let prop = |id: u8| {
        props
            .iter()
            .find(|(p, _)| *p == id)
            .map_or(0, |(_, v)| u32::from_le_bytes(*v))
    };
    match kind {
        0x0403 => Some(Action::Play(PlayAction {
            target,
            delay_ms: prop(PROP_DELAY_TIME),
            fade_ms: prop(PROP_TRANSITION_TIME),
        })),
        0x0102 | 0x0103 => Some(Action::Stop(EndAction {
            target,
            delay_ms: prop(PROP_DELAY_TIME),
            fade_ms: prop(PROP_TRANSITION_TIME),
        })),
        0x0A02 | 0x0A03 => {
            let at = 7 + 5 * props.len();
            // An action with random ranges has a longer list here.
            if *s.get(at)? != 0 {
                return None;
            }
            let db = f32::from_le_bytes(s.get(at + 3..at + 7)?.try_into().ok()?);
            (db <= SILENCE_DB).then_some(Action::Silence(EndAction {
                target,
                delay_ms: prop(PROP_DELAY_TIME),
                fade_ms: prop(PROP_TRANSITION_TIME),
            }))
        }
        _ => None,
    }
}

/// A property list at `at`: a count, that many one-byte ids, then a
/// four-byte value for each.
fn read_props(s: &[u8], at: usize) -> Option<Vec<(u8, [u8; 4])>> {
    let n = *s.get(at)? as usize;
    let ids = s.get(at + 1..at + 1 + n)?;
    let values = s.get(at + 1 + n..at + 1 + n + 4 * n)?;
    Some(
        ids.iter()
            .enumerate()
            .map(|(i, id)| (*id, values[i * 4..i * 4 + 4].try_into().unwrap()))
            .collect(),
    )
}

/// Where a node's own property list starts, from the start of its base
/// parameters: the effect list (an override flag, a count, and for a
/// non-zero count a bypass byte and seven bytes an effect), the output bus
/// and parent ids, and two priority flags.
fn node_props_at(s: &[u8], at: usize) -> Option<usize> {
    let fx = *s.get(at + 1)? as usize;
    let at = at + 2 + if fx > 0 { 1 + 7 * fx } else { 0 };
    Some(at + 4 + 4 + 2)
}

/// A sound's loop property, where it has one. The sound's source comes
/// first: its plugin id, its stream type, its source and file ids, the
/// offset and size where the stream type is not 1 (streamed), and a flags
/// byte, then plugin parameters for plugin types 2 and 5.
fn sound_repeat(s: &[u8]) -> Option<Repeat> {
    let word = |at: usize| {
        s.get(at..at + 4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
    };
    let plugin = word(0)?;
    let stream = word(4)?;
    let mut at = 16 + if stream != 1 { 8 } else { 0 } + 1;
    if matches!(plugin & 0x0F, 2 | 5) {
        at += 4 + word(at)? as usize;
    }
    let props = read_props(s, node_props_at(s, at)?)?;
    let (_, v) = props.iter().find(|(p, _)| *p == PROP_LOOP)?;
    Some(match u32::from_le_bytes(*v) {
        0 => Repeat::Forever {
            gap: Gap::BackToBack,
        },
        1 => Repeat::Once,
        n => Repeat::Times {
            count: n.min(u32::from(u16::MAX)) as u16,
            gap: Gap::BackToBack,
        },
    })
}

/// A random or sequence container's repeat settings, read from the end of
/// its bytes. A version 62 container ends with its loop count, its
/// transition time and the two offsets of that time (floats, in
/// milliseconds), its avoid-repeat count, its transition, random and play
/// modes, five flags (the fourth says it plays continuously), its children
/// (a count and the ids) and its playlist (a two-byte count and an id and a
/// weight for each).
fn container_repeat(s: &[u8]) -> Option<Repeat> {
    let (loop_count, base, min, max, transition, continuous) = container_tail(s)?;
    if !continuous {
        return Some(Repeat::Once);
    }
    let gap = match transition {
        5 => Gap::StartToStart {
            base_ms: base,
            min_ms: min,
            max_ms: max,
        },
        3 => Gap::AfterEnd {
            base_ms: base,
            min_ms: min,
            max_ms: max,
        },
        _ => Gap::BackToBack,
    };
    Some(match loop_count {
        0 => Repeat::Forever { gap },
        1 => Repeat::Once,
        n => Repeat::Times { count: n, gap },
    })
}

/// The tail fields of a container (see [`container_repeat`]): the loop
/// count, the transition time and its two offsets, the transition mode, and
/// whether it plays continuously. `None` when no playlist and child count
/// fit the bytes.
fn container_tail(s: &[u8]) -> Option<(u16, f32, f32, f32, u8, bool)> {
    const FIXED: usize = 2 + 12 + 2 + 3 + 5;
    let word = |at: usize| {
        s.get(at..at + 4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
    };
    let len = s.len();
    // A weight ends in zero bytes, so an empty playlist would always seem
    // to fit; a container plays at least one child, and its playlist names
    // only its children.
    for playlist in 1..=64usize {
        let Some(pl_at) = len.checked_sub(2 + 8 * playlist) else {
            break;
        };
        if u16::from_le_bytes(s.get(pl_at..pl_at + 2)?.try_into().ok()?) as usize != playlist {
            continue;
        }
        let listed: Vec<u32> = (0..playlist)
            .filter_map(|i| word(pl_at + 2 + 8 * i))
            .collect();
        for children in playlist.max(1)..=64usize {
            let Some(ch_at) = pl_at.checked_sub(4 + 4 * children) else {
                break;
            };
            if word(ch_at)? as usize != children {
                continue;
            }
            let ids: Vec<u32> = (0..children)
                .filter_map(|i| word(ch_at + 4 + 4 * i))
                .collect();
            if ids.contains(&0) || !listed.iter().all(|id| ids.contains(id)) {
                continue;
            }
            let Some(at) = ch_at.checked_sub(FIXED) else {
                break;
            };
            let t = &s[at..ch_at];
            let flags = &t[19..24];
            if flags.iter().any(|f| *f > 1) || t[16] > 5 || t[17] > 1 || t[18] > 1 {
                continue;
            }
            let f = |i: usize| f32::from_le_bytes(t[i..i + 4].try_into().unwrap());
            let (base, min, max) = (f(2), f(6), f(10));
            if !(base.is_finite() && min.is_finite() && max.is_finite()) {
                continue;
            }
            return Some((
                u16::from_le_bytes([t[0], t[1]]),
                base,
                min,
                max,
                t[16],
                flags[3] == 1,
            ));
        }
    }
    None
}

fn is_bank(bytes: &[u8], e: &tor_vfs::myp::Entry) -> bool {
    tor_vfs::myp::read_prefix(bytes, e, 4).is_ok_and(|h| &h[..] == b"BKHD")
}

/// The Wwise events an effect file's sound list names (`_fxResourceName` or
/// `_fxAudioStartEvent`).
pub fn fxspec_sounds(install: &tor_vfs::Install, fx: &str) -> Vec<String> {
    let path = format!(
        "/resources/art/fx/fxspec/{}.fxspec",
        fx.trim_start_matches('/')
    );
    let Some(Ok(bytes)) = install.read(&path) else {
        return vec![];
    };
    let Ok(xml) = fmt_swtor::fxspec::read_fxspec_xml(&bytes) else {
        return vec![];
    };
    let mut out = vec![];
    for s in &xml.sounds {
        if !s.when_to_start.is_empty() && !s.when_to_start.eq_ignore_ascii_case("ONFXSTART") {
            continue;
        }
        for resource in [s.resource.as_str(), s.audio_start_event.as_str()] {
            for part in resource.split(',').map(str::trim) {
                let is_event = part.len() > 5
                    && part[..5].eq_ignore_ascii_case("play_")
                    && !part.contains(['\\', '/', '.']);
                if is_event && !out.iter().any(|v: &String| v == part) {
                    out.push(part.to_string());
                }
            }
        }
    }
    out
}

/// True when an effect is a sound dummy: a name that starts with `audio_`.
///
/// A `PLAY_SOUND` command names `audio_ability_general_dummy` and puts its
/// event in the `@audio` parameter. Cutscenes place sound dummies too. A
/// dummy has no effect graph of its own, so `fx::resolve_with_params`
/// refuses it, and `fx::resolve_sound_dummy` resolves it to an effect that
/// holds only its sound node.
pub fn is_sound_dummy(fx: &str) -> bool {
    fx.rsplit('/').next().unwrap_or(fx).starts_with("audio_")
}

/// Every event an effect can play, whoever starts it: the event its
/// `@audio` parameter names, and the events in its effect file's sound list.
/// For tools that list an effect's sounds, not for playing them.
pub fn all_effect_events(
    install: &tor_vfs::Install,
    fx: &fmt_swtor::gom::epp::PlayFx,
) -> Vec<String> {
    let mut out: Vec<String> = fx.sound().map(|e| vec![e.to_string()]).unwrap_or_default();
    for event in fxspec_sounds(install, &fx.fx) {
        if !out.iter().any(|v| v.eq_ignore_ascii_case(&event)) {
            out.push(event);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_dummies_are_the_effects_named_audio() {
        assert!(is_sound_dummy("audio_ability_general_dummy"));
        assert!(is_sound_dummy(
            "/resources/art/fx/fxspec/cinematics/audio_dummies/audio_holocall"
        ));
        assert!(!is_sound_dummy("abilities/jedi_consular/force_slam"));
        assert!(!is_sound_dummy("audio"));
        // The folder a file sits in does not make it a dummy; the name does,
        // and it is the same test `fx::resolve_with_params` makes.
        assert!(!is_sound_dummy("cinematics/audio_dummies/holocall"));
    }

    fn hex(s: &str) -> Vec<u8> {
        s.split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect()
    }

    // Bytes read from the version 62 banks of the Steam install.
    #[test]
    fn a_stop_action_with_a_fade_reads_its_target_and_fade() {
        let s = hex("03 01 ec 7e 73 09 01 0e fa 00 00 00 00 04 00 00 00 00");
        match read_action(&s) {
            Some(Action::Stop(t)) => assert_eq!(
                t,
                EndAction {
                    target: 0x09737eec,
                    delay_ms: 0,
                    fade_ms: 250
                }
            ),
            _ => panic!("not a stop"),
        }
    }

    // The four actions of `Play_cine_custom_crowdscreaming_10sec` in the
    // Steam install.
    #[test]
    fn a_delayed_stop_and_a_fade_to_silence_read_their_times() {
        let stop = hex("03 01 12 1e 5f 26 01 0d 74 27 00 00 00 04 00 00 00 00");
        match read_action(&stop) {
            Some(Action::Stop(t)) => assert_eq!(
                t,
                EndAction {
                    target: 0x265f1e12,
                    delay_ms: 10_100,
                    fade_ms: 0
                }
            ),
            _ => panic!("not a stop"),
        }
        let quiet = "03 0a 12 1e 5f 26 02 0d 0e 88 13 00 00 88 13 00 00 00 07 02 9a 99 c0 c2 00 00 00 00 00 00 00 00 00 00 00 00";
        match read_action(&hex(quiet)) {
            Some(Action::Silence(t)) => assert_eq!(
                t,
                EndAction {
                    target: 0x265f1e12,
                    delay_ms: 5000,
                    fade_ms: 5000
                }
            ),
            _ => panic!("not a silence"),
        }
        // The same action down to -8 dB leaves the sound to be heard.
        let softer = quiet.replace("9a 99 c0 c2", "00 00 00 c1");
        assert!(read_action(&hex(&softer)).is_none());
    }

    fn end(target: u32, delay_ms: u32, fade_ms: u32) -> EndAction {
        EndAction {
            target,
            delay_ms,
            fade_ms,
        }
    }

    /// An event that plays the endless sound 21 in the container 20, with
    /// these plays' delays, stops and silences.
    fn looping_event(
        delays: &[u32],
        stops: Vec<EndAction>,
        silences: Vec<EndAction>,
    ) -> SoundBanks {
        let mut banks = SoundBanks::default();
        let ev = fnv1_32("Play_test_loop");
        banks.plays.insert(
            ev,
            delays
                .iter()
                .map(|&delay_ms| PlayAction {
                    target: 20,
                    delay_ms,
                    fade_ms: 0,
                })
                .collect(),
        );
        banks.stops.insert(ev, stops);
        banks.silences.insert(ev, silences);
        banks.nodes.insert(20, Node::All(vec![21]));
        banks.nodes.insert(
            21,
            Node::Sound(SoundRef {
                source: 101,
                media_bank: 1,
                stream_type: 0,
            }),
        );
        banks.repeats.insert(
            21,
            Repeat::Forever {
                gap: Gap::BackToBack,
            },
        );
        banks
    }

    fn plans(banks: &SoundBanks) -> Vec<(Option<u16>, Option<(u32, u32)>)> {
        banks
            .event_layers("Play_test_loop")
            .iter()
            .map(|l| {
                let (count, _, end) = l.repeat.plan();
                (count, end)
            })
            .collect()
    }

    #[test]
    fn a_later_stop_of_the_same_event_ends_the_loop_it_plays() {
        // The stop names the sound itself, or the container above it.
        for target in [21, 20] {
            let banks = looping_event(&[0], vec![end(target, 10_100, 500)], vec![]);
            assert_eq!(plans(&banks), [(None, Some((10_100, 500)))]);
            assert!(banks.event_layers("Play_test_loop")[0].repeat.loops());
            assert!(banks.event_stops("Play_test_loop").is_empty());
        }
    }

    #[test]
    fn a_stop_that_comes_with_the_play_only_clears_the_earlier_voice() {
        let banks = looping_event(&[0], vec![end(20, 0, 250)], vec![]);
        assert_eq!(plans(&banks), [(None, None)]);
        assert_eq!(
            banks.event_stops("Play_test_loop"),
            [StopTarget {
                target: 20,
                fade_ms: 250
            }]
        );
        // The first play ends as the second one starts.
        let banks = looping_event(&[0, 2000], vec![end(20, 2000, 0)], vec![]);
        assert_eq!(plans(&banks), [(None, Some((2000, 0))), (None, None)]);
    }

    #[test]
    fn a_stop_of_another_sound_ends_no_layer() {
        let banks = looping_event(&[0], vec![end(99, 3000, 0)], vec![]);
        assert_eq!(plans(&banks), [(None, None)]);
        assert_eq!(banks.event_stops("Play_test_loop").len(), 1);
    }

    #[test]
    fn a_layer_ends_with_the_fade_to_silence_before_its_stop() {
        let banks = looping_event(&[0], vec![end(20, 10_100, 0)], vec![end(20, 5000, 5000)]);
        assert_eq!(plans(&banks), [(None, Some((5000, 5000)))]);
        // A silence that never leads to a stop leaves the loop as it is.
        let banks = looping_event(&[0], vec![], vec![end(20, 5000, 5000)]);
        assert_eq!(plans(&banks), [(None, None)]);
    }
    #[test]
    fn a_play_action_reads_its_delay_and_fade_in() {
        let s = hex("03 04 c9 03 72 19 02 0d 0e 2c 01 00 00 c8 00 00 00 00 06 ac 50 46 ed");
        match read_action(&s) {
            Some(Action::Play(p)) => {
                assert_eq!(
                    p,
                    PlayAction {
                        target: 0x197203c9,
                        delay_ms: 300,
                        fade_ms: 200
                    }
                )
            }
            _ => panic!("not a play"),
        }
    }

    #[test]
    fn container_tails_read_loop_counts_and_transitions() {
        // The comlink ring: three plays, one every four seconds.
        let ring = hex(
            "00 00 00 00 00 00 49 9e 9c 26 00 00 00 00 00 01 01 01 02 00 00 01 01 01 00 00 00 00 00 00 03 00 00 00 7a 45 00 00 00 00 00 00 00 00 01 00 05 00 00 00 01 00 01 01 01 00 00 00 e5 2e c2 01 01 00 e5 2e c2 01 50 c3 00 00",
        );
        assert_eq!(
            container_repeat(&ring),
            Some(Repeat::Times {
                count: 3,
                gap: Gap::StartToStart {
                    base_ms: 4000.0,
                    min_ms: 0.0,
                    max_ms: 0.0
                }
            })
        );
        // A button click: plays once.
        let click = hex(
            "00 00 00 00 00 00 49 9e 9c 26 00 00 01 03 00 00 20 42 00 00 01 01 01 01 00 01 00 01 00 00 00 00 00 00 00 01 00 00 00 7a 44 00 00 00 00 00 00 00 00 01 00 00 00 00 00 01 00 00 01 01 00 00 00 f8 aa 2a 2b 01 00 f8 aa 2a 2b 50 c3 00 00",
        );
        assert_eq!(container_repeat(&click), Some(Repeat::Once));
        // The activity window's dailies loop: forever, back to back.
        let lp = hex(
            "00 00 00 00 00 00 b9 2f e7 2f 00 00 01 00 00 00 c0 c0 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 7a 44 00 00 00 00 00 00 00 00 01 00 04 00 00 00 01 00 01 01 01 00 00 00 f9 c6 3a 12 01 00 f9 c6 3a 12 50 c3 00 00",
        );
        assert_eq!(
            container_repeat(&lp),
            Some(Repeat::Forever {
                gap: Gap::BackToBack
            })
        );
    }

    #[test]
    fn a_sound_without_a_loop_property_has_no_repeat() {
        let s = hex(
            "01 00 04 00 00 00 00 00 3f 6f 96 01 38 b2 bb d2 00 77 75 00 24 5b 01 00 00 00 00 00 00 00 00 09 ac 99 20 00 01 02 04 05 00 00 a0 42 00 00 a0 c2 00 00 01 00 01 02 00 00 02 00 00 00 00 00 00 00 00",
        );
        assert_eq!(sound_repeat(&s), None);
    }

    #[test]
    fn a_sound_with_a_loop_property_of_zero_loops_forever() {
        // The activity window's operations loop.
        let s = hex(
            "01 00 04 00 00 00 00 00 b7 9e 6c 13 ac 50 46 ed 50 3e 59 00 21 74 06 00 00 00 00 00 00 00 00 fe 7b e5 19 00 00 01 06 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00",
        );
        assert_eq!(
            sound_repeat(&s),
            Some(Repeat::Forever {
                gap: Gap::BackToBack
            })
        );
    }

    #[test]
    fn bank_archive_filters_classify_tor_names() {
        assert!(is_logic_bank_archive("swtor_main_bnk_audiodata_1.tor"));
        assert!(is_logic_bank_archive("swtor_main_bnk_location_2.tor"));
        assert!(!is_logic_bank_archive("swtor_main_bnk_audio_1.tor"));
        assert!(!is_logic_bank_archive("swtor_main_bnk_streamed_a_1.tor"));
        assert!(is_media_bank_archive("swtor_main_bnk_audio_1.tor"));
        assert!(is_media_bank_archive("swtor_main_bnk_location_b_1.tor"));
        assert!(is_media_bank_archive("swtor_main_bnk_audiodata_1.tor"));
        assert!(!is_media_bank_archive("swtor_main_bnk_streamed_a_1.tor"));
    }

    #[test]
    fn parent_child_container_cycle_yields_each_leaf_layer_once() {
        let mut banks = SoundBanks::default();
        let ev_id = fnv1_32("Play_test_cycle");
        let leaf_a = SoundRef {
            source: 101,
            media_bank: 1,
            stream_type: 0,
        };
        let leaf_b = SoundRef {
            source: 102,
            media_bank: 1,
            stream_type: 0,
        };
        banks.events.insert(ev_id, vec![10]);
        banks.plays.insert(
            ev_id,
            vec![PlayAction {
                target: 10,
                delay_ms: 0,
                fade_ms: 0,
            }],
        );
        // Simulate a parent-pointer cycle where child 20 lists parent 10 as a child.
        banks.nodes.insert(10, Node::All(vec![20, 30]));
        banks.nodes.insert(20, Node::All(vec![10, 31]));
        banks.nodes.insert(30, Node::Sound(leaf_a));
        banks.nodes.insert(31, Node::Sound(leaf_b));

        let layers = banks.event_layers("Play_test_cycle");
        assert_eq!(layers.len(), 2, "expected 2 unique layers, got {layers:?}");
        assert_eq!(layers[0].choices, vec![leaf_b]);
        assert_eq!(layers[1].choices, vec![leaf_a]);

        let flat = banks.event("Play_test_cycle");
        assert_eq!(flat, vec![vec![leaf_b], vec![leaf_a]]);
    }

    #[test]
    fn load_from_install_matches_load_on_real_install() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = std::sync::Arc::new(tor_vfs::Install::open(&root).expect("open install"));
        let from_install =
            SoundBanks::load_from_install(install.clone()).expect("load_from_install");
        let from_disk = SoundBanks::load(&root).expect("load");

        assert_eq!(from_install.events.len(), from_disk.events.len());
        assert_eq!(from_install.plays.len(), from_disk.plays.len());
        assert_eq!(from_install.stops.len(), from_disk.stops.len());
        assert_eq!(from_install.repeats, from_disk.repeats);
        assert_eq!(from_install.sound_repeats, from_disk.sound_repeats);
        assert_eq!(from_install.nodes.len(), from_disk.nodes.len());
        for (id, node) in &from_disk.nodes {
            assert_eq!(from_install.nodes.get(id), Some(node), "node {id} differs");
        }
        assert_eq!(
            from_install.media_hashes.len(),
            from_disk.media_entries.len()
        );
        for (&id, &hash) in &from_install.media_hashes {
            let bytes_install = install
                .read_hash_prefix(hash, 16)
                .and_then(Result::ok)
                .expect("read media bank from install");
            let (at, entry) = from_disk
                .media_entries
                .get(&id)
                .expect("media bank in disk load");
            let bytes_disk = tor_vfs::myp::read_prefix(&from_disk.media[*at], entry, 16)
                .expect("read media bank from disk");
            assert_eq!(
                bytes_install.as_ref(),
                bytes_disk.as_ref(),
                "media bank {id} differs"
            );
        }
    }

    #[test]
    fn switch_container_resolves_active_switch_and_falls_back_to_default() {
        let mut banks = SoundBanks::default();
        let ev_id = fnv1_32("play_weapon_melee_righthand_swing_normal");
        let group_id = fnv1_32(SWITCH_GROUP_WEAPONS_MELEE_RIGHTHAND);
        let sw_classic = fnv1_32("weapon_lightsaber_classic_01");
        let sw_20 = fnv1_32("weapon_lightsaber_20");
        let sw_default = fnv1_32("weapon_lightsaber");

        let s_classic = SoundRef {
            source: 1001,
            media_bank: 1,
            stream_type: 0,
        };
        let s_20 = SoundRef {
            source: 1002,
            media_bank: 1,
            stream_type: 0,
        };
        let s_default = SoundRef {
            source: 1003,
            media_bank: 1,
            stream_type: 0,
        };

        banks.events.insert(ev_id, vec![50]);
        banks.plays.insert(
            ev_id,
            vec![PlayAction {
                target: 50,
                delay_ms: 0,
                fade_ms: 0,
            }],
        );
        banks.nodes.insert(
            50,
            Node::Switch(wwise::SwitchContainer {
                group_id,
                default_switch: sw_default,
                mappings: vec![
                    wwise::SwitchMapping {
                        switch_id: sw_default,
                        child_ids: vec![51],
                    },
                    wwise::SwitchMapping {
                        switch_id: sw_classic,
                        child_ids: vec![52],
                    },
                    wwise::SwitchMapping {
                        switch_id: sw_20,
                        child_ids: vec![53],
                    },
                ],
            }),
        );
        banks.nodes.insert(51, Node::Sound(s_default));
        banks.nodes.insert(52, Node::Sound(s_classic));
        banks.nodes.insert(53, Node::Sound(s_20));

        let mut table = ItemSoundTypes::default();
        table.insert(
            "weapon.melee.lightsaber_classic01",
            "weapon_lightsaber_classic_01",
            Some("weapon_lightsaber"),
        );
        table.insert(
            "weapon.melee.lightsaber20",
            "weapon_lightsaber_20",
            Some("weapon_lightsaber"),
        );
        table.insert(
            "weapon.melee.lightsaber_unknown",
            "weapon_lightsaber_unknown",
            Some("weapon_lightsaber"),
        );

        let sw_c = table.weapon_switches("weapon.melee.lightsaber_classic01", false, false);
        let sw_b = table.weapon_switches("weapon.melee.lightsaber20", false, false);
        let sw_u = table.weapon_switches("weapon.melee.lightsaber_unknown", false, false);

        assert_eq!(
            banks.event_with_switches("play_weapon_melee_righthand_swing_normal", &sw_c),
            vec![vec![s_classic]]
        );
        assert_eq!(
            banks.event_with_switches("play_weapon_melee_righthand_swing_normal", &sw_b),
            vec![vec![s_20]]
        );
        // Unknown primary falls back to category fallback `weapon_lightsaber` before default.
        assert_eq!(
            banks.event_with_switches("play_weapon_melee_righthand_swing_normal", &sw_u),
            vec![vec![s_default]]
        );
        // Empty switches fall back to default_switch.
        assert_eq!(
            banks.event("play_weapon_melee_righthand_swing_normal"),
            vec![vec![s_default]]
        );
    }

    #[test]
    fn live_dual_sabers_have_a_left_hand_swing() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = std::sync::Arc::new(tor_vfs::Install::open(&root).expect("open install"));
        let catalog = crate::catalog::PrototypeCatalog::new(&install);
        let banks = SoundBanks::load_from_install(install.clone()).expect("load_from_install");
        let sound_types = ItemSoundTypes::load(&install, &catalog);
        let mut seen = std::collections::BTreeSet::new();
        let mut silent = 0;
        for (_, _, fields) in catalog.records_starting_with(&install, "itm.") {
            let rec = fmt_swtor::gom::known::ItemRecord::from_fields(&fields);
            let Some(st) = rec.sound_type.filter(|_| {
                rec.weapon_appearance_spec
                    .is_some_and(|s| s.contains("dualsaber") || s.contains("polesaber"))
            }) else {
                continue;
            };
            if !seen.insert(st.clone()) {
                continue;
            }
            let count = |event: &str, sw: &[(u32, u32)]| {
                banks
                    .event_with_switches(event, sw)
                    .into_iter()
                    .flatten()
                    .count()
            };
            let sw = sound_types.switches_for_weapons(Some(&st), None, None, None);
            let right = count("play_weapon_melee_righthand_swing_normal", &sw);
            let left = count("play_weapon_melee_lefthand_swing_normal", &sw);
            let main_only = sound_types.weapon_switches(&st, false, false);
            let before = count("play_weapon_melee_lefthand_swing_normal", &main_only);
            println!("DUAL {st}: right {right}, left {left}, left without its switch {before}");
            silent += usize::from(right == 0 || left == 0);
        }
        assert!(!seen.is_empty(), "no dual saber item was read");
        assert_eq!(silent, 0, "a dual saber has no swing for one hand");
    }

    #[test]
    fn live_tor_weapons_resolve_distinct_saber_and_blaster_wems() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = std::sync::Arc::new(tor_vfs::Install::open(&root).expect("open install"));
        let catalog = crate::catalog::PrototypeCatalog::new(&install);
        let banks = SoundBanks::load_from_install(install.clone()).expect("load_from_install");
        let sound_types = ItemSoundTypes::load(&install, &catalog);

        let saber_items = [
            "itm.custom.vanity.origin_story.weapons.mainhand_lightsaber_korriban_inq",
            "itm.custom.vanity.origin_story.weapons.mainhand_lightsaber_korriban_war",
            "itm.custom.vanity.origin_story.weapons.mainhand_polesaber_korriban",
            "itm.eq.random.cdps1.lightsaber.premium.level_10_dark",
        ];
        let mut saber_hum_sets = std::collections::HashSet::new();
        let mut saber_swing_sets = std::collections::HashSet::new();
        for item_name in saber_items {
            let fields = catalog
                .fields_by_name(&install, item_name)
                .expect("saber item");
            let rec = fmt_swtor::gom::known::ItemRecord::from_fields(&fields);
            let st = rec.sound_type.as_deref().expect("saber sound_type");
            let sw = sound_types.weapon_switches(st, false, false);
            let hum_wems: Vec<u32> = banks
                .event_with_switches("play_weapon_melee_righthand_activeloop", &sw)
                .into_iter()
                .flatten()
                .map(|s| s.source)
                .collect();
            let swing_wems: Vec<u32> = banks
                .event_with_switches("play_weapon_melee_righthand_swing_normal", &sw)
                .into_iter()
                .flatten()
                .map(|s| s.source)
                .collect();
            println!("SABER {item_name} sound_type={st} -> hum={hum_wems:?} swing={swing_wems:?}");
            assert!(!hum_wems.is_empty(), "expected hum WEMs for {item_name}");
            assert!(
                !swing_wems.is_empty(),
                "expected swing WEMs for {item_name}"
            );
            saber_hum_sets.insert(hum_wems);
            saber_swing_sets.insert(swing_wems);
        }
        assert!(
            saber_hum_sets.len() >= 3,
            "expected >=3 distinct saber hum WEM sets, got {}",
            saber_hum_sets.len()
        );
        assert!(
            saber_swing_sets.len() >= 2,
            "expected >=2 distinct saber swing WEM sets, got {}",
            saber_swing_sets.len()
        );

        let blaster_items = [
            "itm.eq.random.blaster.premium.level_002",
            "itm.eq.random.blaster.premium.level_004",
            "itm.eq.random.blaster.premium.level_006",
            "itm.eq.random.blaster.premium.level_008",
        ];
        let mut blaster_fire_sets = std::collections::HashSet::new();
        for item_name in blaster_items {
            let fields = catalog
                .fields_by_name(&install, item_name)
                .expect("blaster item");
            let rec = fmt_swtor::gom::known::ItemRecord::from_fields(&fields);
            let st = rec.sound_type.as_deref().expect("blaster sound_type");
            let sw = sound_types.weapon_switches(st, true, false);
            let fire_wems: Vec<u32> = banks
                .event_with_switches("play_weapon_ranged_righthand_fire_normal", &sw)
                .into_iter()
                .flatten()
                .map(|s| s.source)
                .collect();
            println!(
                "BLASTER {item_name} sound_type={st} sw={sw:?} node={:?} -> fire={fire_wems:?}",
                banks.nodes.get(&549363048).map(|n| match n {
                    Node::Switch(sc) => (sc.group_id, sc.mappings.len()),
                    _ => (0, 0),
                })
            );
            assert!(!fire_wems.is_empty(), "expected fire WEMs for {item_name}");
            blaster_fire_sets.insert(fire_wems);
        }
        assert!(
            blaster_fire_sets.len() >= 3,
            "expected >=3 distinct blaster fire WEM sets, got {}",
            blaster_fire_sets.len()
        );
    }

    fn build_media_bnk(bank_id: u32, wems: &[(u32, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"BKHD");
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&62u32.to_le_bytes());
        out.extend_from_slice(&bank_id.to_le_bytes());

        let mut didx = Vec::new();
        let mut data = Vec::new();
        for (id, bytes) in wems {
            let off = data.len() as u32;
            let len = bytes.len() as u32;
            didx.extend_from_slice(&id.to_le_bytes());
            didx.extend_from_slice(&off.to_le_bytes());
            didx.extend_from_slice(&len.to_le_bytes());
            data.extend_from_slice(bytes);
        }
        out.extend_from_slice(b"DIDX");
        out.extend_from_slice(&(didx.len() as u32).to_le_bytes());
        out.extend_from_slice(&didx);
        out.extend_from_slice(b"DATA");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out
    }

    fn write_test_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
        let mut data = Vec::new();
        let mut central = Vec::new();
        for (name, body) in entries {
            let offset = data.len() as u32;
            let name_b = name.as_bytes();
            let size = body.len() as u32;
            data.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            data.extend_from_slice(&20u16.to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            data.extend_from_slice(&0u32.to_le_bytes());
            data.extend_from_slice(&size.to_le_bytes());
            data.extend_from_slice(&size.to_le_bytes());
            data.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            data.extend_from_slice(name_b);
            data.extend_from_slice(body);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_b);
        }
        let cd_offset = data.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        data.extend_from_slice(&central);
        data.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&count.to_le_bytes());
        data.extend_from_slice(&count.to_le_bytes());
        data.extend_from_slice(&cd_size.to_le_bytes());
        data.extend_from_slice(&cd_offset.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        std::fs::write(path, data).unwrap();
    }

    #[test]
    fn sound_banks_replacewem_loose_and_cross_bank_swap() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("oh_sfx_wem_ov_{nanos}"));
        let assets = root.join("Assets");
        let ov_dir = root.join("override");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::create_dir_all(&ov_dir).unwrap();

        let bank1 = build_media_bnk(10, &[(1001, b"ORIG_WEM_1001")]);
        let bank2 = build_media_bnk(20, &[(2002, b"SWAP_WEM_2002")]);
        let tor = tor_vfs::myp::build(&[
            (
                tor_vfs::hash::file_hash("/resources/bnk2/bank1.bnk"),
                &bank1,
                false,
            ),
            (
                tor_vfs::hash::file_hash("/resources/bnk2/bank2.bnk"),
                &bank2,
                false,
            ),
        ]);
        std::fs::write(assets.join("swtor_main_bnk_audio_1.tor"), tor).unwrap();

        let install = std::sync::Arc::new(tor_vfs::Install::open(&root).unwrap());
        install.set_profile_path(None);
        install.set_override_dir(Some(ov_dir.clone()));
        let banks = SoundBanks::load_from_install(install.clone()).unwrap();

        assert_eq!(
            banks.find_embedded_wem(2002).unwrap().as_deref(),
            Some(b"SWAP_WEM_2002".as_slice())
        );

        // 1. Cross-bank SwapWemId: 1001 (bank 10) -> 2002 (bank 20).
        write_test_zip(
            &ov_dir.join("swap.zip"),
            &[("settings.txt", b"replacewem 1001 2002\n")],
        );
        install.rescan_overrides();
        assert_eq!(
            install.resolve_wem_override(1001),
            Some(tor_vfs::overrides::WemOverride::SwapWemId(2002))
        );
        let err = banks
            .ogg(
                &install,
                SoundRef {
                    source: 1001,
                    media_bank: 10,
                    stream_type: 0,
                },
            )
            .unwrap_err();
        assert!(
            !err.contains("is in no media bank"),
            "SwapWemId should resolve bank 20's WEM before to_ogg: {err}"
        );

        // 2. Loose .wem override + clear_media_cache.
        write_test_zip(
            &ov_dir.join("swap.zip"),
            &[
                ("settings.txt", b"replacewem 1001 files/1001.wem\n"),
                ("files/1001.wem", b"LOOSE_WEM_1001"),
            ],
        );
        install.rescan_overrides();
        banks.clear_media_cache();
        assert!(matches!(
            install.resolve_wem_override(1001),
            Some(tor_vfs::overrides::WemOverride::Loose(_))
        ));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn soundset_packages_resolve_vocal_switches() {
        let mut pkgs = SoundsetPackages::default();
        pkgs.insert_metal("Droid_Battle");
        assert!(pkgs.is_metal("droid_battle "));
        assert!(!pkgs.is_metal("human_male"));
        pkgs.insert("alien_fleshraider_high", "Fleshrdr_M_Alien_Low_Soundset");
        assert_eq!(
            pkgs.vocal_soundset("ALIEN_FLESHRAIDER_HIGH"),
            Some("Fleshrdr_M_Alien_Low_Soundset")
        );
        assert_eq!(
            pkgs.vocal_switch("alien_fleshraider_high"),
            Some((
                VOCAL_SWITCH_GROUP_ID,
                fnv1_32("Fleshrdr_M_Alien_Low_Soundset")
            ))
        );
        assert_eq!(pkgs.vocal_switch("unknown_pkg"), None);
    }
}
