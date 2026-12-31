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

use fmt_swtor::gom::fields::{Field, Value};
use fmt_swtor::wwise;

use crate::catalog::PrototypeCatalog;

/// Install path of SWTOR's interactive music logic bank.
pub const MUSIC_DATA_BANK: &str = "/resources/bnk2/music_data.bnk";
/// Install path of SWTOR's embedded music media bank.
pub const MUSIC_MEDIA_BANK: &str = "/resources/bnk2/music_media.bnk";

/// GOM prototype holding all 538 zone/region music definitions.
pub const AUDIO_REGIONS_PROTO: &str = "sndAudioRegionsTablePrototype";
/// How long a region stays silent before its music starts again, in ms.
const REGION_DELAY_FIELD: u64 = 0x4000_004f_7403_988f;
/// The delay most regions have, for music that no region names.
const DEFAULT_REGION_DELAY_MS: u32 = 5_000;

/// GOM prototype that gives each music cue its sound event.
pub const MUSIC_EVENTS_PROTO: &str = "utlHydraMusicEventsTablePrototype";
const MUSIC_EVENTS_MAP: u64 = 0x4000_0043_e117_18c3;
const MUSIC_EVENT_NAME: u64 = 0x4000_0043_e117_18c4;
const MUSIC_EVENT_PLAY_TIME: u64 = 0x4000_0043_e117_18c5;
const MUSIC_EVENT_PRIORITY: u64 = 0x4000_0043_e117_18c6;

/// The event that starts the whole music system. It plays the switch container
/// every other music event selects from.
const MUSIC_START_EVENT: &str = "musicsystem_start";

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
    SetState { group: u32, state: u32 },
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
    /// HIRC kind 12 (MusicSwitchContainer) -> the state group it follows and
    /// the node each state selects (0 for none).
    switches: HashMap<u32, (u32, HashMap<u32, u32>)>,
    /// HIRC kind 13 (MusicPlaylistContainer) -> its groups and segments in the
    /// order they play.
    playlists: HashMap<u32, CuePlaylist>,
}

/// How a playlist group plays its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistOrder {
    /// All of them, in order.
    Sequence,
    /// The next one each time the group plays.
    SequenceStep,
    /// All of them, in a random order.
    Random,
    /// A random one each time the group plays.
    RandomStep,
}

/// A group or a segment of a [`CuePlaylist`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistItem {
    /// The bank's own ID for the item.
    pub id: u32,
    /// A segment's tracks. Empty for a group and for a silent segment.
    pub tracks: Vec<TrackSource>,
    /// A group's children, as indices into [`CuePlaylist::items`].
    pub children: Vec<usize>,
    pub order: PlaylistOrder,
    /// How many times the item plays. 0 means without end.
    pub loops: u16,
    /// How many of the last children played a random group passes over.
    pub avoid_repeat: u16,
    /// A random group plays every child once before it repeats any.
    pub shuffle: bool,
    /// The child's share of its random group's choices.
    pub weight: u32,
}

/// A music playlist container. The first item is the root.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CuePlaylist {
    pub items: Vec<PlaylistItem>,
}

impl CuePlaylist {
    /// A playlist that plays `tracks` in order without end.
    pub fn looping(tracks: &[TrackSource]) -> Self {
        let item = |id, loops, tracks, children| PlaylistItem {
            id,
            tracks,
            children,
            order: PlaylistOrder::Sequence,
            loops,
            avoid_repeat: 0,
            shuffle: false,
            weight: 1,
        };
        let mut items = vec![item(0, 0, Vec::new(), (1..=tracks.len()).collect())];
        items.extend(
            tracks
                .iter()
                .map(|&t| item(t.source_id, 1, vec![t], Vec::new())),
        );
        CuePlaylist { items }
    }

    pub fn has_tracks(&self) -> bool {
        self.items.iter().any(|item| !item.tracks.is_empty())
    }

    /// Reads the item records that end a playlist container's payload:
    /// a count, then 26 bytes for each item, a group before its children.
    fn from_payload(s: &[u8], segment: impl Fn(u32) -> Vec<TrackSource>) -> Option<Self> {
        const ITEM: usize = 26;
        let int = |at: usize| u32::from_le_bytes(s[at..at + 4].try_into().unwrap());
        let short = |at: usize| u16::from_le_bytes(s[at..at + 2].try_into().unwrap());
        // Items of a segment (0 for a group), ID, child count, order, loops,
        // weight, repeats to avoid, whether weights count, and shuffle.
        let (first, count) = (0..s.len().checked_sub(4 + ITEM)? + 1).find_map(|at| {
            let count = int(at) as usize;
            let first = at + 4;
            let fits = count > 0
                && count.checked_mul(ITEM) == Some(s.len() - first)
                && int(first) == 0
                && (0..count)
                    .map(|n| int(first + n * ITEM + 8) as usize)
                    .sum::<usize>()
                    == count - 1;
            fits.then_some((first, count))
        })?;
        let mut items: Vec<PlaylistItem> = Vec::with_capacity(count);
        // Groups that still wait for children, and how many.
        let mut open: Vec<(usize, usize)> = Vec::new();
        for n in 0..count {
            let at = first + n * ITEM;
            if n > 0 {
                while open.last().is_some_and(|&(_, left)| left == 0) {
                    open.pop();
                }
                let (parent, left) = open.last_mut()?;
                *left -= 1;
                items[*parent].children.push(n);
            }
            let segment_id = int(at);
            items.push(PlaylistItem {
                id: int(at + 4),
                tracks: if segment_id == 0 {
                    Vec::new()
                } else {
                    segment(segment_id)
                },
                children: Vec::new(),
                order: match int(at + 12) {
                    1 => PlaylistOrder::SequenceStep,
                    2 => PlaylistOrder::Random,
                    3 => PlaylistOrder::RandomStep,
                    _ => PlaylistOrder::Sequence,
                },
                loops: short(at + 16),
                avoid_repeat: short(at + 22),
                shuffle: s[at + 25] != 0,
                weight: int(at + 18),
            });
            open.push((n, int(at + 8) as usize));
        }
        Some(CuePlaylist { items })
    }
}

/// What the groups of every playlist played last, by item ID. It outlives a
/// single play of a cue, so a group that plays one child at a time goes on to
/// another one in the next fight.
#[derive(Debug, Clone, Default)]
pub struct PlaylistMemory {
    /// The next child of a stepped sequence.
    next: HashMap<u32, usize>,
    /// The children a random group has played, the last one at the end.
    played: HashMap<u32, Vec<usize>>,
}

struct PlaylistFrame {
    item: usize,
    /// Children started in this pass.
    started: usize,
    /// Passes finished.
    passes: u16,
}

/// A place in a playing [`CuePlaylist`].
pub struct PlaylistCursor {
    playlist: CuePlaylist,
    stack: Vec<PlaylistFrame>,
    /// The tracks of the current segment that are still to play.
    segment: std::collections::VecDeque<TrackSource>,
}

impl PlaylistCursor {
    pub fn new(playlist: CuePlaylist) -> Self {
        let root = PlaylistFrame {
            item: 0,
            started: 0,
            passes: 0,
        };
        let stack = if playlist.items.is_empty() {
            Vec::new()
        } else {
            vec![root]
        };
        PlaylistCursor {
            playlist,
            stack,
            segment: Default::default(),
        }
    }

    /// The track to play next, or `None` when the playlist is over. `random`
    /// gives a number below the one it is given.
    pub fn next_track(
        &mut self,
        memory: &mut PlaylistMemory,
        random: &mut dyn FnMut(usize) -> usize,
    ) -> Option<TrackSource> {
        /// Steps through silent segments before giving up on a track.
        const MOST_STEPS: usize = 2_000;
        for _ in 0..MOST_STEPS {
            if let Some(track) = self.segment.pop_front() {
                return Some(track);
            }
            let frame = self.stack.last_mut()?;
            let item = &self.playlist.items[frame.item];
            let per_pass = match item.order {
                _ if item.children.is_empty() => 1,
                PlaylistOrder::Sequence | PlaylistOrder::Random => item.children.len(),
                PlaylistOrder::SequenceStep | PlaylistOrder::RandomStep => 1,
            };
            if frame.started >= per_pass {
                frame.started = 0;
                frame.passes = frame.passes.saturating_add(1);
                if item.loops != 0 && frame.passes >= item.loops {
                    self.stack.pop();
                    continue;
                }
            }
            let nth = frame.started;
            frame.started += 1;
            if item.children.is_empty() {
                self.segment.extend(item.tracks.iter().copied());
                continue;
            }
            let child = match item.order {
                PlaylistOrder::Sequence => nth,
                PlaylistOrder::SequenceStep => {
                    let next = memory.next.entry(item.id).or_default();
                    let child = *next % item.children.len();
                    *next = child + 1;
                    child
                }
                PlaylistOrder::Random | PlaylistOrder::RandomStep => {
                    let played = memory.played.entry(item.id).or_default();
                    pick_child(&self.playlist, item, played, random)
                }
            };
            self.stack.push(PlaylistFrame {
                item: item.children[child],
                started: 0,
                passes: 0,
            });
        }
        None
    }
}

/// A random child of `item`, by weight, that is not among the last ones played.
fn pick_child(
    playlist: &CuePlaylist,
    item: &PlaylistItem,
    played: &mut Vec<usize>,
    random: &mut dyn FnMut(usize) -> usize,
) -> usize {
    let count = item.children.len();
    if item.shuffle && played.len() >= count {
        played.clear();
    }
    let avoid = if item.shuffle {
        played.len()
    } else {
        usize::from(item.avoid_repeat).min(count - 1)
    };
    let recent = &played[played.len().saturating_sub(avoid)..];
    let weight = |n: usize| playlist.items[item.children[n]].weight.max(1) as usize;
    let choices: Vec<usize> = (0..count).filter(|n| !recent.contains(n)).collect();
    let total: usize = choices.iter().map(|&n| weight(n)).sum();
    let mut at = random(total.max(1));
    let mut child = choices.last().copied().unwrap_or(0);
    for n in choices {
        if at < weight(n) {
            child = n;
            break;
        }
        at -= weight(n);
    }
    played.push(child);
    if played.len() > count {
        played.remove(0);
    }
    child
}

/// What a sound event does to the music that is playing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventSound {
    /// The bank has no such event, so the music goes on as it was.
    Unchanged,
    /// The event selects no music.
    Silent,
    Playlist(CuePlaylist),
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
                    let group = u32::from_le_bytes(s[8..12].try_into().unwrap());
                    let state = u32::from_le_bytes(s[12..16].try_into().unwrap());
                    out.actions
                        .insert(obj.id, ActionTarget::SetState { group, state });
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
            let playlist = CuePlaylist::from_payload(s, |segment| {
                let tracks = out.segment_tracks.get(&segment);
                tracks
                    .into_iter()
                    .flatten()
                    .filter_map(|track| out.track_sources.get(track).copied())
                    .collect()
            });
            if let Some(playlist) = playlist {
                out.playlists.insert(obj.id, playlist);
            }
        }

        // 6. MusicSwitchContainers (kind 12): decision tree leaves pair
        //    `[state_id: u32][node_id: u32]` where `node_id` is a kind 13
        //    playlist or kind 10 segment.
        let valid_states: HashSet<u32> = out
            .actions
            .values()
            .filter_map(|a| match *a {
                ActionTarget::SetState { state, .. } => Some(state),
                ActionTarget::Play { .. } => None,
            })
            .collect();
        for obj in bank.objects_of(12) {
            let s = &bytes[obj.offset..obj.offset + obj.len];
            if let Some(switch) = switch_nodes(s, &kinds) {
                out.switches.insert(obj.id, switch);
            }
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
                Some(&ActionTarget::SetState { state, .. }) => {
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

    /// What the event called `name` plays. The states the event sets are
    /// followed down from the switch container the music system starts, which
    /// leads to a single playlist.
    pub fn event_sound(&self, name: &str) -> EventSound {
        let event_id = fnv1_32(name);
        let Some(action_ids) = self.events.get(&event_id) else {
            return EventSound::Unchanged;
        };
        let actions = || action_ids.iter().filter_map(|id| self.actions.get(id));
        let played = actions().find_map(|action| match *action {
            ActionTarget::Play { target } => Some(target),
            ActionTarget::SetState { .. } => None,
        });
        let states: HashMap<u32, u32> = actions()
            .filter_map(|action| match *action {
                ActionTarget::SetState { group, state } => Some((group, state)),
                ActionTarget::Play { .. } => None,
            })
            .collect();
        if played.is_none() && states.is_empty() {
            return EventSound::Unchanged;
        }
        let Some(mut node) = played.or_else(|| self.root_switch()) else {
            return self.event_sound_from_any_state(event_id);
        };
        // The switches are two deep. The bound only guards against a loop.
        for _ in 0..8 {
            let Some((group, nodes)) = self.switches.get(&node) else {
                break;
            };
            let Some(state) = states.get(group) else {
                // The event leaves this group as an earlier event set it.
                return self.event_sound_from_any_state(event_id);
            };
            match nodes.get(state) {
                Some(&next) if next != 0 => node = next,
                _ => return EventSound::Silent,
            }
        }
        let playlist = match self.playlists.get(&node) {
            Some(playlist) => playlist.clone(),
            None => CuePlaylist::looping(&self.collect_node_sources(node)),
        };
        if playlist.has_tracks() {
            EventSound::Playlist(playlist)
        } else {
            EventSound::Silent
        }
    }

    /// Every track that any of the event's states can select, for an event
    /// whose states do not lead to one playlist.
    fn event_sound_from_any_state(&self, event_id: u32) -> EventSound {
        let sources = self.resolve_event_id(event_id);
        if sources.is_empty() {
            EventSound::Unchanged
        } else {
            EventSound::Playlist(CuePlaylist::looping(&sources))
        }
    }

    fn root_switch(&self) -> Option<u32> {
        let actions = self.events.get(&fnv1_32(MUSIC_START_EVENT))?;
        actions
            .iter()
            .find_map(|id| match *self.actions.get(id)? {
                ActionTarget::Play { target } => Some(target),
                ActionTarget::SetState { .. } => None,
            })
            .filter(|node| self.switches.contains_key(node))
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

/// Reads the end of a switch container's payload: the state group, the default
/// state, a flag, then a count and that many pairs of state and node.
fn switch_nodes(s: &[u8], kinds: &HashMap<u32, u32>) -> Option<(u32, HashMap<u32, u32>)> {
    /// The group's type, its ID, the default state and the flag.
    const HEAD: usize = 13;
    let int = |at: usize| u32::from_le_bytes(s[at..at + 4].try_into().unwrap());
    (HEAD..s.len().saturating_sub(3)).find_map(|at| {
        let count = int(at) as usize;
        let first = at + 4;
        if count == 0 || count.checked_mul(8) != Some(s.len() - first) {
            return None;
        }
        let nodes: HashMap<u32, u32> = (0..count)
            .map(|n| (int(first + n * 8), int(first + n * 8 + 4)))
            .collect();
        nodes
            .values()
            .all(|node| *node == 0 || matches!(kinds.get(node), Some(10 | 12 | 13)))
            .then(|| (int(at - HEAD + 4), nodes))
    })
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
    /// How long the area stays silent before this music starts again.
    pub return_delay_ms: u32,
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

/// The delay before a region's music starts again, wherever the region table's
/// entry holds it.
fn region_delay_ms(value: &Value) -> Option<u32> {
    match value {
        Value::List(items) => items.iter().find_map(region_delay_ms),
        Value::Map(entries) => entries.iter().find_map(|(_, v)| region_delay_ms(v)),
        Value::Object(fields) => fields.iter().find_map(|f| match f.value {
            Value::Time(ms) if f.id == REGION_DELAY_FIELD => u32::try_from(ms).ok(),
            _ => region_delay_ms(&f.value),
        }),
        _ => None,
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
        [&self.intro, &self.main, &self.success]
            .into_iter()
            .all(|cue| Self::named(cue).is_none())
    }

    /// Whether a fight with this encounter has music while it lasts.
    pub fn has_combat_music(&self) -> bool {
        Self::named(&self.intro).is_some() || Self::named(&self.main).is_some()
    }

    /// The cue in one of the three fields, unless it is empty.
    pub fn named(cue: &Option<String>) -> Option<&str> {
        cue.as_deref().map(str::trim).filter(|cue| !cue.is_empty())
    }
}

/// One entry of the client's music event table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MusicEvent {
    /// The sound event the cue plays.
    pub event: String,
    /// How long the music plays before it gives way to the area's music.
    /// `None` means until something else replaces it.
    pub play_ms: Option<u32>,
    /// A cue does not replace music of a higher priority.
    pub priority: i64,
}

/// The client's table from music cues to sound events.
#[derive(Debug, Clone, Default)]
pub struct MusicEventTable {
    events: HashMap<u64, MusicEvent>,
}

impl MusicEventTable {
    pub fn load(install: &tor_vfs::Install, catalog: &PrototypeCatalog) -> Result<Self, String> {
        let fields = catalog.fields_by_name(install, MUSIC_EVENTS_PROTO)?;
        let table = Self::from_fields(&fields.fields);
        if table.is_empty() {
            return Err(format!("{MUSIC_EVENTS_PROTO} has no music events"));
        }
        Ok(table)
    }

    fn from_fields(fields: &[Field]) -> Self {
        let mut events = HashMap::new();
        let map = fields.iter().find(|f| f.id == MUSIC_EVENTS_MAP);
        if let Some(Value::Map(entries)) = map.map(|f| &f.value) {
            for (key, value) in entries {
                let key = match *key {
                    Value::Int(key) => key as u64,
                    Value::Ref(key) | Value::Ref2(key) => key,
                    _ => continue,
                };
                let Value::Object(entry) = value else {
                    continue;
                };
                let field = |id| entry.iter().find(|f| f.id == id).map(|f| &f.value);
                // One cue has no event. It exists to change nothing.
                let Some(Value::Str(event)) = field(MUSIC_EVENT_NAME) else {
                    continue;
                };
                let number = |id| match field(id) {
                    Some(&(Value::Time(n) | Value::Int(n))) => n,
                    _ => 0,
                };
                let play_ms = u32::try_from(number(MUSIC_EVENT_PLAY_TIME)).unwrap_or(0);
                events.insert(
                    key,
                    MusicEvent {
                        event: event.clone(),
                        play_ms: (play_ms > 0).then_some(play_ms),
                        priority: number(MUSIC_EVENT_PRIORITY),
                    },
                );
            }
        }
        MusicEventTable { events }
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Adds or replaces the entry for `cue`.
    pub fn insert(&mut self, cue: &str, event: MusicEvent) {
        self.events.insert(Self::key(cue), event);
    }

    pub fn get(&self, cue: &str) -> Option<&MusicEvent> {
        self.events.get(&Self::key(cue))
    }

    /// The table's key for a cue: FNV-1a (64-bit) of its name in upper case.
    fn key(cue: &str) -> u64 {
        cue.trim().bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b.to_ascii_uppercase())).wrapping_mul(0x0100_0000_01b3)
        })
    }
}

/// A cue an encounter names, looked up in the table and the bank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncounterCue {
    pub cue: String,
    pub event: MusicEvent,
    pub sound: EventSound,
}

impl EncounterCue {
    pub fn find(bank: &MusicBank, table: &MusicEventTable, cue: &str) -> Option<Self> {
        let event = table.get(cue)?.clone();
        let sound = bank.event_sound(&event.event);
        Some(EncounterCue {
            cue: cue.trim().to_string(),
            event,
            sound,
        })
    }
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
                return_delay_ms: DEFAULT_REGION_DELAY_MS,
            });
        }
    }

    // 2. Match against `sndAudioRegionsTablePrototype`'s 538 region entries.
    let tokens = area_music_tokens(&area_low);

    if let Ok(fields) = catalog.fields_by_name(install, AUDIO_REGIONS_PROTO)
        && let Some(Value::Map(entries)) = fields.fields.first().map(|f| &f.value)
    {
        let mut best: Option<(i32, ZoneMusic)> = None;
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
                    let music = ZoneMusic {
                        label,
                        event: ev.clone(),
                        tracks,
                        // An entry without the field has no delay.
                        return_delay_ms: region_delay_ms(value).unwrap_or(0),
                    };
                    best = Some((score, music));
                }
            }
        }
        if let Some((_, music)) = best {
            return Some(music);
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
                return_delay_ms: DEFAULT_REGION_DELAY_MS,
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
        bank.actions.insert(
            100,
            ActionTarget::SetState {
                group: 1,
                state: st_id,
            },
        );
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

    fn source(source_id: u32) -> TrackSource {
        TrackSource {
            stream_type: 1,
            source_id,
        }
    }

    /// One 26-byte playlist item record.
    fn item(segment: u32, id: u32, children: u32, order: i32, loops: u16, avoid: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(segment.to_le_bytes());
        out.extend(id.to_le_bytes());
        out.extend(children.to_le_bytes());
        out.extend(order.to_le_bytes());
        out.extend(loops.to_le_bytes());
        out.extend(50_000u32.to_le_bytes());
        out.extend(avoid.to_le_bytes());
        out.extend([1, 0]);
        out
    }

    fn playlist(items: &[Vec<u8>]) -> CuePlaylist {
        let mut payload = vec![0xff; 40];
        payload.extend((items.len() as u32).to_le_bytes());
        payload.extend(items.concat());
        CuePlaylist::from_payload(&payload, |segment| vec![source(segment)]).expect("a playlist")
    }

    fn play(cursor: &mut PlaylistCursor, memory: &mut PlaylistMemory, most: usize) -> Vec<u32> {
        (0..most)
            .map_while(|_| cursor.next_track(memory, &mut |_| 0))
            .map(|track| track.source_id)
            .collect()
    }

    #[test]
    fn a_playlist_plays_its_groups_in_the_banks_order() {
        // Two passes over a segment that plays twice and a group of two.
        let list = playlist(&[
            item(0, 1, 2, 0, 2, 0),
            item(10, 2, 0, -1, 2, 0),
            item(0, 3, 2, 0, 1, 0),
            item(20, 4, 0, -1, 1, 0),
            item(30, 5, 0, -1, 1, 0),
        ]);
        assert_eq!(list.items[0].children, [1, 2]);
        assert_eq!(list.items[2].children, [3, 4]);
        let mut cursor = PlaylistCursor::new(list);
        assert_eq!(
            play(&mut cursor, &mut Default::default(), 50),
            [10, 10, 20, 30, 10, 10, 20, 30]
        );

        // Loops of 0 never end.
        let mut cursor =
            PlaylistCursor::new(playlist(&[item(0, 1, 1, 0, 0, 0), item(7, 2, 0, -1, 1, 0)]));
        assert_eq!(play(&mut cursor, &mut Default::default(), 50).len(), 50);
    }

    #[test]
    fn a_stepped_playlist_varies_from_one_fight_to_the_next() {
        for order in [1, 3] {
            let list = playlist(&[
                item(0, 1, 3, order, 1, 1),
                item(10, 2, 0, -1, 1, 0),
                item(20, 3, 0, -1, 1, 0),
                item(30, 4, 0, -1, 1, 0),
            ]);
            let mut memory = PlaylistMemory::default();
            let mut last = None;
            for _ in 0..6 {
                let heard = play(&mut PlaylistCursor::new(list.clone()), &mut memory, 50);
                assert_eq!(heard.len(), 1, "one track for each play");
                assert_ne!(last, Some(heard[0]), "never the same one twice");
                last = Some(heard[0]);
            }
        }
    }

    #[test]
    fn a_random_playlist_plays_every_child_in_a_pass() {
        let list = playlist(&[
            item(0, 1, 3, 2, 1, 25),
            item(10, 2, 0, -1, 1, 0),
            item(20, 3, 0, -1, 1, 0),
            item(30, 4, 0, -1, 1, 0),
        ]);
        let mut heard = play(&mut PlaylistCursor::new(list), &mut Default::default(), 50);
        heard.sort_unstable();
        assert_eq!(heard, [10, 20, 30]);
    }

    #[test]
    fn a_playlist_of_silence_ends() {
        let silent = CuePlaylist::from_payload(
            &[
                2u32.to_le_bytes().to_vec(),
                item(0, 1, 1, 0, 0, 0),
                item(9, 2, 0, -1, 1, 0),
            ]
            .concat(),
            |_| Vec::new(),
        )
        .expect("a playlist");
        assert!(!silent.has_tracks());
        assert!(play(&mut PlaylistCursor::new(silent), &mut Default::default(), 5).is_empty());
    }

    #[test]
    fn an_event_selects_one_playlist_through_both_switches() {
        let mut bank = MusicBank::default();
        let (kind, name) = (1, 2);
        let mut event = |event: &str, states: &[(u32, u32)]| {
            let id = fnv1_32(event);
            let ids: Vec<u32> = (0..states.len() as u32)
                .map(|n| id.wrapping_add(n + 1))
                .collect();
            for (&action, &(group, state)) in ids.iter().zip(states) {
                bank.actions
                    .insert(action, ActionTarget::SetState { group, state });
            }
            bank.events.insert(id, ids);
        };
        event("high_01", &[(kind, 100), (name, 5)]);
        event("low_01", &[(kind, 200), (name, 5)]);
        event("nothing", &[(kind, 300), (name, 5)]);
        bank.events.insert(fnv1_32(MUSIC_START_EVENT), vec![1]);
        bank.actions.insert(1, ActionTarget::Play { target: 50 });
        // The same state selects another playlist in each of the two switches.
        bank.switches
            .insert(50, (kind, [(100, 51), (200, 52), (300, 0)].into()));
        bank.switches.insert(51, (name, [(5, 61)].into()));
        bank.switches.insert(52, (name, [(5, 62)].into()));
        bank.state_nodes.insert(5, vec![61, 62]);
        for (node, track) in [(61, 611), (62, 621)] {
            bank.playlists
                .insert(node, CuePlaylist::looping(&[source(track)]));
        }

        let heard = |event: &str| match bank.event_sound(event) {
            EventSound::Playlist(list) => list.items[1].tracks[0].source_id,
            other => panic!("{event} gave {other:?}"),
        };
        assert_eq!(heard("high_01"), 611);
        assert_eq!(heard("low_01"), 621);
        assert_eq!(bank.event_sound("nothing"), EventSound::Silent);
        assert_eq!(bank.event_sound("unknown"), EventSound::Unchanged);
    }

    #[test]
    fn the_music_table_finds_a_cue_by_its_name_in_any_case() {
        let entry = |fields: Vec<(u64, Value)>| {
            Value::Object(
                fields
                    .into_iter()
                    .map(|(id, value)| Field { id, kind: 0, value })
                    .collect(),
            )
        };
        let key = |cue: &str| Value::Int(MusicEventTable::key(cue) as i64);
        let map = Value::Map(vec![
            (
                key("event.bigmoment"),
                entry(vec![
                    (
                        MUSIC_EVENT_NAME,
                        Value::Str("playmusic_event_bigmoment_01".into()),
                    ),
                    (MUSIC_EVENT_PLAY_TIME, Value::Time(50_000)),
                    (MUSIC_EVENT_PRIORITY, Value::Int(6)),
                ]),
            ),
            (
                key("tool.no_music_change"),
                entry(vec![(MUSIC_EVENT_PRIORITY, Value::Int(5))]),
            ),
        ]);
        let table = MusicEventTable::from_fields(&[Field {
            id: MUSIC_EVENTS_MAP,
            kind: 0,
            value: map,
        }]);
        let found = table.get("Event.BigMoment").expect("the cue");
        assert_eq!(found.event, "playmusic_event_bigmoment_01");
        assert_eq!((found.play_ms, found.priority), (Some(50_000), 6));
        assert_eq!(table.get("tool.no_music_change"), None);
        assert_eq!(table.get("action.fadeout"), None);
    }

    #[test]
    fn live_every_encounter_cue_goes_through_the_music_table() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open install");
        let catalog = PrototypeCatalog::new(&install);
        let bank = MusicBank::load(&install).expect("music bank");
        let table = MusicEventTable::load(&install, &catalog).expect("music table");
        println!("{} music events in the table", table.len());

        // Every cue the encounters name, by phase, with one of its encounters.
        let mut cues: [std::collections::BTreeMap<String, (usize, String)>; 3] = Default::default();
        for name in catalog.names_starting_with("enc.") {
            let Ok(fields) = catalog.fields_by_name(&install, &name) else {
                continue;
            };
            let encounter = fmt_swtor::gom::known::Encounter::from_fields(&fields);
            let phases = [
                &encounter.music_combat_intro,
                &encounter.music_combat_main,
                &encounter.music_combat_success,
            ];
            for (cues, cue) in cues.iter_mut().zip(phases) {
                if let Some(cue) = EncounterMusicSpec::named(cue) {
                    let entry = cues.entry(cue.to_string());
                    entry.or_insert_with(|| (0, name.clone())).0 += 1;
                }
            }
        }

        for (phase, cues) in ["intro", "main", "success"].into_iter().zip(&cues) {
            assert!(!cues.is_empty(), "no {phase} cues were read");
            let (mut playing, mut silent, mut absent) = (0, 0, 0);
            for (cue, (encounters, example)) in cues {
                match EncounterCue::find(&bank, &table, cue).map(|found| found.sound) {
                    Some(EventSound::Playlist(list)) => {
                        playing += 1;
                        let mut cursor = PlaylistCursor::new(list);
                        let first = cursor.next_track(&mut Default::default(), &mut |_| 0);
                        assert!(first.is_some(), "{cue} has a playlist without a track");
                    }
                    Some(EventSound::Silent) => silent += 1,
                    other => {
                        absent += 1;
                        let guess = bank.resolve_cue(cue);
                        println!(
                            "{phase} cue {cue} ({encounters} encounters, {example}): {}",
                            if other.is_some() {
                                "its event is not in the bank"
                            } else {
                                "not in the table"
                            }
                        );
                        // The table is enough: no cue it lacks is in the bank
                        // under a guessed name.
                        assert!(guess.is_empty(), "the bank has {cue} after all");
                    }
                }
            }
            println!(
                "{phase}: {} cues, {playing} play music, {silent} are silence, {absent} are absent",
                cues.len()
            );
            assert!(
                playing * 10 >= (cues.len() - silent) * 9,
                "{phase} cues are missed"
            );
        }
        for cue in [
            "action.highintensity.kotet_general_loop_05",
            "action.mediumintensity.lots_general_loop_01",
            "action.highintensity.sithclassthemealt",
        ] {
            let found = EncounterCue::find(&bank, &table, cue);
            assert!(
                matches!(
                    found,
                    Some(EncounterCue {
                        sound: EventSound::Playlist(_),
                        ..
                    })
                ),
                "{cue} finds no music"
            );
        }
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
