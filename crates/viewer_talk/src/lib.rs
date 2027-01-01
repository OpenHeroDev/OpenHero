//! Conversations and cutscenes for the OpenHero program.
//!
//! A conversation is opened from an NPC's spawner link, from
//! `OPENHERO_TALK_TO` or from `OPENHERO_CNV`. Its lines and choices are read
//! from the install's string tables. While it is open, the film system moves
//! the actors to the cutscene stage, plays their gestures, points the
//! conversation camera and fades between shots. The voice system plays each
//! line's audio and moves on when it ends. When the conversation closes, the
//! actors, the player and the music go back to where they were.
//!
//! The film system runs in the cutscene stage. The voice system runs in the
//! audio stage, before the music and the lip sync that follow it. The
//! program still draws the conversation panel in its HUD.

pub mod background;
pub mod piece_effects;
mod reading;
pub mod voice;
mod voice_files;

use reading::Reading;
pub use reading::TalkAhead;

use bevy::audio::AddAudioSource;
use bevy::prelude::*;
use input::PadButton;
use viewer::tune::Tunable;
use viewer::*;
use viewer_bodies::*;
use viewer_music::vorbis::with_tables_read;
use viewer_music::*;

/// How far in front of the player a personal holocall projects its caller,
/// in metres: where the call's cameras frame the NPC when no stage places it.
const HOLOCALL_DISTANCE: f32 = 2.0;

/// Adds the resources conversations and cutscenes use, and their systems.
pub struct TalkPlugin;

impl Plugin for TalkPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AreaStages>()
            .init_resource::<CutsceneState>()
            .init_resource::<CutscenePreloadState>()
            .init_resource::<viewer_bodies::PreloadedFaceLines>()
            .init_resource::<VoiceDecodeState>()
            .init_resource::<TalkAhead>()
            .add_audio_source::<voice::VoiceAudio>()
            .init_resource::<background::BackgroundSpeech>()
            .init_resource::<piece_effects::PieceEffects>()
            .add_systems(
                Update,
                (
                    piece_effects::follow_area,
                    film,
                    piece_effects::run,
                    scene_shakes,
                )
                    .chain()
                    .in_set(Stage::Cutscene),
            )
            .add_systems(
                Update,
                speak.in_set(Stage::Audio).before(MusicSet).before(lip_sync),
            )
            .add_systems(
                Update,
                background::speak_in_background
                    .in_set(Stage::Audio)
                    .after(lip_sync)
                    .before(MusicSet),
            )
            .configure_sets(Update, MusicSet.after(lip_sync));
    }
}

struct PreloadedDirector {
    conversation: String,
    director: swtor_story::cutscene::Director,
    holo_stage: Option<(String, fmt_swtor::stg::Stage)>,
    holo_body: String,
    holo_want: String,
    elapsed_ms: f64,
}

struct PreloadedAssets {
    conversation: String,
    #[allow(clippy::type_complexity)]
    gestures: Vec<(
        (String, String),
        Option<(std::sync::Arc<fmt_swtor::jba::Jba>, Vec<Option<usize>>)>,
    )>,
    face_lines: Vec<(
        (String, i64, String, bool),
        Result<swtor_world::face::SpokenLine, String>,
    )>,
    missing_fxa: Vec<String>,
}

#[derive(Default)]
struct CachedAreaCast {
    cast: std::sync::Arc<swtor_story::cutscene::AreaCast>,
    /// Per-NPC `(phased_out as u8) | ((near as u8) << 1)` flags from the last build.
    states: Vec<u8>,
    had_aliases: bool,
}

/// Async preload state for the active conversation: loads `Director` and
/// one-node-ahead gesture clips, FaceFX lines, and reachable cast records on
/// `AsyncComputeTaskPool` so conversation opens and node transitions do not
/// hitch the main thread.
#[derive(Resource, Default)]
pub struct CutscenePreloadState {
    /// The `npc.…` record each encounter's slot stands there, by the
    /// encounter's record and the slot. The game's data does not change, so
    /// these stay from one conversation to the next.
    slot_records: SlotRecords,
    /// The area's own bodies the open scene plays its cast with. They are in
    /// `CutsceneState::spawned_cast` under the record they play, and go back
    /// to their posts when the scene ends.
    borrowed: std::collections::HashSet<Entity>,
    /// Who the scene's sounds belong to, so its endless ones end with it.
    sound_owner: Option<Entity>,
    /// A marker at each named object of the area that the open scene plays
    /// effects on, by name, with the id its effects use. `None` stands for a
    /// name the area does not place, which is reported once.
    room_nodes: std::collections::HashMap<String, Option<(Entity, play::EntityId)>>,
    /// Where the open scene last stood each cast member, by record, with the
    /// way they face. An effect on someone who has no body plays there.
    mark_poses: std::collections::HashMap<String, swtor_story::cutscene::ActorPose>,
    /// The markers such effects play on.
    mark_nodes: Vec<Entity>,
    /// The pieces of placeables that the rest of the current node would still
    /// change, and the number of the scene. They are for a player who skips
    /// the last node.
    pieces_left: (Option<u64>, Vec<swtor_story::cutscene::CutsceneEvent>),
    conversation: String,
    last_node: Option<i64>,
    pending_director: Option<bevy::tasks::Task<PreloadedDirector>>,
    pending_assets: Option<bevy::tasks::Task<PreloadedAssets>>,
    companion_exclusions: Option<std::collections::HashSet<u64>>,
    companion_entities: [Option<Entity>; 4],
    companion_fqns: [Option<String>; 4],
    area_cast: Option<CachedAreaCast>,
}

impl CutscenePreloadState {
    fn clear(&mut self) {
        self.conversation.clear();
        self.last_node = None;
        self.pending_director = None;
        self.pending_assets = None;
        self.companion_entities = [None; 4];
        self.companion_fqns = Default::default();
        self.area_cast = None;
    }

    /// Returns the cached [`swtor_story::cutscene::AreaCast`], rebuilding it
    /// only when NPC count, phasing, 65 m proximity, or `aliases` change.
    fn area_cast(
        &mut self,
        g: &viewer::Game,
        aliases: Option<&Res<SpeakerAliases>>,
    ) -> std::sync::Arc<swtor_story::cutscene::AreaCast> {
        let me = g.world.unit(PLAYER).map(|u| u.position);
        const STREAM_RADIUS_SQ: f64 = 6_500.0 * 6_500.0;
        let near = |at: [i32; 3]| {
            me.is_none_or(|me| {
                let dx = f64::from(at[0]) - f64::from(me[0]);
                let dy = f64::from(at[1]) - f64::from(me[1]);
                let dz = f64::from(at[2]) - f64::from(me[2]);
                dx * dx + dy * dy + dz * dz < STREAM_RADIUS_SQ
            })
        };
        let npc_state = |n: &viewer::Npc| (n.phased_out as u8) | ((near(n.position) as u8) << 1);
        let has_aliases = aliases.is_some();
        let aliases_changed = aliases.is_some_and(|a| a.is_changed());
        let valid = self.area_cast.as_ref().is_some_and(|cached| {
            cached.had_aliases == has_aliases
                && !aliases_changed
                && cached.states.len() == g.npcs.len()
                && cached
                    .states
                    .iter()
                    .zip(g.npcs.iter())
                    .all(|(&s, n)| s == npc_state(n))
        });
        if !valid {
            let cast = area_cast(g, aliases.map(|a| &**a));
            let cache = self.area_cast.get_or_insert_with(CachedAreaCast::default);
            cache.cast = std::sync::Arc::new(cast);
            cache.had_aliases = has_aliases;
            cache.states.clear();
            cache.states.extend(g.npcs.iter().map(npc_state));
        }
        std::sync::Arc::clone(&self.area_cast.as_ref().unwrap().cast)
    }
}

/// A line's sound as Ogg Vorbis, with the voice styles its speaker's records
/// name.
type DecodedLine = (Vec<u8>, swtor_story::voice_effects::Speaker);

/// The voice files and in-flight background WEM->Ogg decode task for the
/// active conversation.
#[derive(Resource, Default)]
pub struct VoiceDecodeState {
    files: voice_files::VoiceFiles,
    #[allow(clippy::type_complexity)]
    pending: Option<(i64, bevy::tasks::Task<Result<DecodedLine, String>>)>,
}

/// Marker component on an active conversation voice-line audio entity so
/// skipping a line or closing a conversation stops it immediately.
#[derive(Component)]
pub struct VoiceLineAudio;

/// Active install language for dialogue text and voice banks (`OPENHERO_LANG`,
/// defaulting to `"en-us"`).
pub fn active_lang() -> String {
    std::env::var("OPENHERO_LANG")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "en-us".into())
}

/// Maps a gameplay loadout class key (such as `"jedi_consular"` or `"agent"`)
/// to SWTOR's internal conversation story-class key (`"jedi_wizard"`, `"spy"`).
fn conversation_class_for_loadout(loadout: &str) -> &'static str {
    match loadout {
        "jedi_knight" => "jedi_knight",
        "jedi_consular" | "jedi_wizard" => "jedi_wizard",
        "trooper" => "trooper",
        "smuggler" => "smuggler",
        "sith_warrior" => "sith_warrior",
        "sith_inquisitor" | "sith_sorcerer" => "sith_sorcerer",
        "bounty_hunter" => "bounty_hunter",
        "agent" | "spy" => "spy",
        _ => "jedi_knight",
    }
}

/// The player's class as conversations name it. A run started as
/// `jedi_consular` is the data's `jedi_wizard` (the Consular's hologram
/// talks gate every node on it).
fn conversation_class(game: &Game) -> String {
    let active_loadout = input::options::LOADOUTS
        .get(game.menu.gameplay.loadout)
        .map(|(key, _)| *key)
        .unwrap_or("jedi_knight");
    match viewer::run_env::var("OPENHERO_CLASS")
        .ok()
        .filter(|s| !s.trim().is_empty())
    {
        Some(c) if matches!(c.as_str(), "jedi_consular" | "sith_inquisitor" | "agent") => {
            conversation_class_for_loadout(&c).into()
        }
        Some(c) => c,
        None => conversation_class_for_loadout(active_loadout).into(),
    }
}

/// Whether the game's own text is shown (`OPENHERO_CNV_TEXT=1`).
fn shows_text() -> bool {
    std::env::var("OPENHERO_CNV_TEXT").is_ok_and(|v| v == "1")
}

/// One string from the install's string tables, by reference.
pub fn resolve_string(install: &tor_vfs::Install, table: &str, id: u64) -> Option<String> {
    resolve_strings(install, table, [id]).pop().flatten()
}

/// Strings from one of the install's string tables, in the order of `ids`. The
/// table is read once for all of them. The one with the names of people has
/// those of everyone in the game.
fn resolve_strings(
    install: &tor_vfs::Install,
    table: &str,
    ids: impl IntoIterator<Item = u64>,
) -> Vec<Option<String>> {
    let ids: Vec<u64> = ids.into_iter().collect();
    let owners: std::collections::HashSet<u64> = ids.iter().map(|id| id >> 32).collect();
    let t = table.strip_prefix("str.").unwrap_or(table);
    let bytes = install
        .read(&fmt_swtor::stb::path(&active_lang(), t))
        .and_then(|bytes| bytes.ok())
        .unwrap_or_default();
    let entries =
        fmt_swtor::stb::read_where(&bytes, |id| owners.contains(&(id >> 32))).unwrap_or_default();
    let text = |id| {
        let found = fmt_swtor::stb::lookup(&entries, id);
        found.first().map(|entry| entry.text.to_string())
    };
    ids.into_iter().map(text).collect()
}

/// The player's generic lines ([`fmt_swtor::cnv::GENERIC_LINES`]), read once.
fn generic_lines<'a>(
    catalog: &viewer::talk::PrototypeCatalog,
    install: &tor_vfs::Install,
) -> Option<&'a fmt_swtor::cnv::Conversation> {
    static LINES: std::sync::OnceLock<Option<fmt_swtor::cnv::Conversation>> =
        std::sync::OnceLock::new();
    LINES
        .get_or_init(|| {
            let fields = catalog
                .fields_by_name(install, fmt_swtor::cnv::GENERIC_LINES)
                .ok()?;
            fmt_swtor::cnv::read(&fields)
        })
        .as_ref()
}

/// Each node's spoken line and optional short dialogue wheel paraphrase from
/// the install's string tables. Real text is returned only when `show_text`
/// is true; otherwise a stand-in gives the line's number and length. A line
/// whose spoken string is empty (the player's unspoken replies, which carry
/// only their wheel paraphrase) or that the install lacks gets no spoken
/// entry: it says nothing ([`viewer::talk::Walk::mute`]).
pub fn node_lines(
    install: &tor_vfs::Install,
    c: &fmt_swtor::cnv::Conversation,
    show_text: bool,
) -> (
    std::collections::HashMap<i64, String>,
    std::collections::HashMap<i64, String>,
) {
    lines_of(install, c.nodes.iter(), show_text)
}

/// [`node_lines`] for some nodes only.
fn lines_of<'n>(
    install: &tor_vfs::Install,
    nodes: impl Iterator<Item = &'n fmt_swtor::cnv::Node> + Clone,
    show_text: bool,
) -> (
    std::collections::HashMap<i64, String>,
    std::collections::HashMap<i64, String>,
) {
    use std::collections::{HashMap, HashSet};
    let lang = active_lang();
    let name = |table: &'n str| table.strip_prefix("str.").unwrap_or(table);
    // A table can have many more lines than these nodes say.
    let mut wanted: HashMap<&str, HashSet<u64>> = HashMap::new();
    for (table, id) in nodes.clone().filter_map(|n| n.line.as_ref()) {
        wanted.entry(name(table)).or_default().insert(*id);
    }
    type ParsedTable = HashMap<u64, (String, Option<String>)>;
    let read = |table: &str, ids: &HashSet<u64>| {
        let bytes = install.read(&fmt_swtor::stb::path(&lang, table))?.ok()?;
        let entries = fmt_swtor::stb::read_where(&bytes, |id| ids.contains(&id)).ok()?;
        let mut map: ParsedTable = HashMap::with_capacity(ids.len());
        for entry in entries {
            match map.entry(entry.id) {
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert((entry.text.to_string(), None));
                }
                std::collections::hash_map::Entry::Occupied(mut o) => {
                    if o.get().1.is_none() && !entry.text.is_empty() {
                        o.get_mut().1 = Some(entry.text.to_string());
                    }
                }
            }
        }
        Some(map)
    };
    let tables: HashMap<&str, ParsedTable> = wanted
        .iter()
        .filter_map(|(table, ids)| Some((*table, read(table, ids)?)))
        .collect();
    let mut spoken_out = HashMap::new();
    let mut wheel_out = HashMap::new();
    for n in nodes {
        let Some((table, id)) = &n.line else { continue };
        let found = tables.get(name(table)).and_then(|map| map.get(id));
        let Some((spoken, paraphrase)) = found else {
            continue;
        };
        let shown = if show_text {
            spoken.clone()
        } else {
            format!("(line {id}, {} characters)", spoken.chars().count())
        };
        if !spoken.trim().is_empty() {
            spoken_out.insert(n.id, shown);
        }
        if let Some(short) = paraphrase.as_deref() {
            let shown_short = if show_text {
                short.to_string()
            } else {
                format!("(reply {id}, {} characters)", short.chars().count())
            };
            wheel_out.insert(n.id, shown_short);
        }
    }
    (spoken_out, wheel_out)
}

/// Tells a walk which lines say nothing and which replies have no text for the
/// wheel, from the texts [`node_lines`] found.
fn note_missing_texts(
    walk: &mut viewer::talk::Walk,
    lines: &std::collections::HashMap<i64, String>,
    wheel_lines: &std::collections::HashMap<i64, String>,
) {
    let nodes = &walk.conversation.nodes;
    let mute = nodes
        .iter()
        .filter(|n| n.line.is_some() && !lines.contains_key(&n.id))
        .map(|n| n.id)
        .collect();
    let unprompted = nodes
        .iter()
        .filter(|n| n.speaker.is_none() && n.line.is_some() && n.generic.is_none())
        .map(|n| n.id)
        .filter(|id| !wheel_lines.contains_key(id))
        .collect();
    walk.mute = mute;
    walk.unprompted = unprompted;
}

/// The kind of weapon an `Equip Weapon` name asks for. A name that says
/// neither is the actor's own weapon, which is whichever one the record gives.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WeaponKind {
    Melee,
    Ranged,
    Any,
}

pub fn weapon_kind(name: &str) -> WeaponKind {
    let lower = name.to_ascii_lowercase();
    if ["melee", "saber", "blade", "sword", "staff", "vibro"]
        .iter()
        .any(|word| lower.contains(word))
    {
        return WeaponKind::Melee;
    }
    if ["ranged", "rifle", "blaster", "pistol", "gun", "cannon"]
        .iter()
        .any(|word| lower.contains(word))
    {
        return WeaponKind::Ranged;
    }
    WeaponKind::Any
}

/// `OPENHERO_CNV=<name or 16-hex id>`: finds a conversation in the
/// install and reports where it starts for the player's quest log (read
/// from `quests.txt` in the settings folder; `OPENHERO_QUEST_STEP=<n>` puts
/// every quest it checks at step n first). Node numbers and speakers only.
pub fn show_conversation(mut game: ResMut<Game>) {
    let from = game.log.len();
    report_conversation(&mut game);
    // Also to the terminal: the HUD log scrolls.
    for line in &game.log[from..] {
        println!("{line}");
    }
}

/// The player's gender for a conversation's voice and gender-gated lines:
/// `OPENHERO_FEMALE` when set, else the character's saved look.
pub fn player_female() -> bool {
    match std::env::var("OPENHERO_FEMALE") {
        Ok(v) => v == "1",
        Err(_) => viewer_bodies::player_look_female().unwrap_or(false),
    }
}

pub fn report_conversation(game: &mut Game) {
    // `OPENHERO_TALK_TO=<spawner>` talks to that NPC as the interact key
    // would, wherever the player stands, so a run with no one at it can
    // watch an NPC say its lines.
    if let Ok(wanted) = viewer::run_env::var("OPENHERO_TALK_TO") {
        let found = game
            .npcs
            .iter()
            .find(|npc| npc.name == wanted.trim())
            .map(|npc| (npc.name.clone(), npc.conversation.clone()));
        match found {
            Some((name, spec)) => open_npc_conversation(game, &name, spec.as_deref()),
            None => {
                let names: Vec<&str> = game.npcs.iter().map(|npc| npc.name.as_str()).collect();
                let line = format!(
                    "OPENHERO_TALK_TO: no spawner named {wanted} in the area; it has {}",
                    names.join(", ")
                );
                game.log.push(line);
            }
        }
        return;
    }
    let Ok(spec) = viewer::run_env::var("OPENHERO_CNV") else {
        return;
    };
    open_conversation(game, &spec);
}

/// Open the conversation the spawner's data linked to, in the same Talk
/// panel the environment path uses.
pub fn open_npc_conversation(game: &mut Game, npc: &str, spec: Option<&str>) {
    open_npc_conversation_with(game, npc, spec, None, None);
}

/// The step `OPENHERO_QUEST_STEP` puts every quest a conversation checks at,
/// for a demo run with no character of its own (talking to C2-N2 on the
/// ship plays his full introduction). A story run (`OPENHERO_STORY`) or a
/// saved character (`OPENHERO_TOON`) keeps its own log: the defaults' step
/// would hand out every mission a conversation merely asks about (the
/// Bounty Hunter's Braden grants The Last Flight and Mako Big Chief, both at
/// their empty first step) and put held ones back to step 1.
pub fn quest_step_override() -> Option<i64> {
    if viewer::run_env::var("OPENHERO_STORY").is_ok()
        || viewer::run_env::var("OPENHERO_TOON").is_ok()
    {
        return None;
    }
    viewer::run_env::var("OPENHERO_QUEST_STEP")
        .ok()
        .and_then(|v| v.trim().parse().ok())
}

/// Open an NPC conversation reusing an already-opened install and prototype catalog.
pub fn open_npc_conversation_with(
    game: &mut Game,
    npc: &str,
    spec: Option<&str>,
    shared_install: Option<&tor_vfs::Install>,
    shared_catalog: Option<&viewer::talk::PrototypeCatalog>,
) {
    open_npc_conversation_ahead(game, npc, spec, shared_install, shared_catalog, None);
}

/// [`open_npc_conversation_with`], with what a worker has read already.
pub fn open_npc_conversation_ahead(
    game: &mut Game,
    npc: &str,
    spec: Option<&str>,
    shared_install: Option<&tor_vfs::Install>,
    shared_catalog: Option<&viewer::talk::PrototypeCatalog>,
    ahead: Option<&mut TalkAhead>,
) {
    let Some(spec) = spec else {
        return game
            .log
            .push(format!("interact {npc}: no conversation link"));
    };
    open_at(game, spec, None, shared_install, shared_catalog, ahead);
    if let Some(talk) = &mut game.talk {
        talk.npc = Some(npc.to_string());
    }
}

/// Opens an NPC's conversation at `node` if none of its starts is for this
/// player.
pub fn open_npc_conversation_at(
    game: &mut Game,
    npc: &str,
    spec: &str,
    node: i64,
    shared_install: Option<&tor_vfs::Install>,
    shared_catalog: Option<&viewer::talk::PrototypeCatalog>,
) {
    open_at(game, spec, Some(node), shared_install, shared_catalog, None);
    if let Some(talk) = &mut game.talk {
        talk.npc = Some(npc.to_string());
    }
}

pub fn open_conversation(game: &mut Game, spec: &str) {
    open_conversation_with(game, spec, None, None);
}

pub fn open_conversation_with(
    game: &mut Game,
    spec: &str,
    shared_install: Option<&tor_vfs::Install>,
    shared_catalog: Option<&viewer::talk::PrototypeCatalog>,
) {
    open_at(game, spec, None, shared_install, shared_catalog, None);
}

/// Opens a conversation where it starts for this player. If no start applies,
/// it opens at the node `otherwise`. What a worker has read `ahead` is used.
fn open_at(
    game: &mut Game,
    spec: &str,
    otherwise: Option<i64>,
    shared_install: Option<&tor_vfs::Install>,
    shared_catalog: Option<&viewer::talk::PrototypeCatalog>,
    ahead: Option<&mut TalkAhead>,
) {
    let begun = std::time::Instant::now();
    let owned_install;
    let install: &tor_vfs::Install = if let Some(inst) = shared_install {
        inst
    } else {
        let root = match tor_vfs::Install::find() {
            Some(r) => r,
            None => return game.log.push("conversation: no game install found".into()),
        };
        owned_install = match tor_vfs::Install::open(&root) {
            Ok(i) => i,
            Err(e) => return game.log.push(format!("conversation: {e}")),
        };
        &owned_install
    };
    let owned_catalog;
    let catalog: &viewer::talk::PrototypeCatalog = if let Some(cat) = shared_catalog {
        cat
    } else {
        owned_catalog = viewer::talk::PrototypeCatalog::new(install);
        &owned_catalog
    };
    let ahead = ahead.and_then(|ahead| ahead.take(game, spec, install));
    let read_ahead = ahead.is_some();
    let mut reading = match ahead.map_or_else(|| Reading::new(install, catalog, spec), Ok) {
        Ok(reading) => reading,
        Err(e) => return game.log.push(format!("conversation {spec}: {e}")),
    };
    // The saved log, unless the run already holds one: a conversation must
    // not undo what the last one did.
    if game.world.quests.is_empty()
        && let Some(text) =
            input::settings_dir().and_then(|d| std::fs::read_to_string(d.join("quests.txt")).ok())
    {
        let (log, bad) = sim::quests::Log::from_text(&text);
        game.world.quests = log;
        for line in bad {
            game.log.push(format!("quests.txt: can't read {line:?}"));
        }
    }
    // A caller that records something first, such as a greeting, has begun the
    // scene already.
    game.begin_scene();
    let checked = viewer::talk::quests_checked(&reading.conversation);
    // The defaults' `quest_step` only starts a mission the log doesn't hold
    // yet: put on held ones it moved the player's own mission back to step 1
    // whenever its conversation opened (answering Derrin Weller's holocom
    // call at step 5). Set in the run's environment, it still forces each.
    let forced = viewer::run_env::var(viewer::run_env::QUEST_STEP_FROM_DEFAULTS).is_err();
    if let Some(step) = quest_step_override() {
        for q in &checked {
            if !forced && game.world.quests.progress(*q).is_some() {
                continue;
            }
            game.world.quests.take(*q);
            game.world.quests.set_step(*q, step);
        }
    }
    let class = conversation_class(game);
    let female = player_female();
    let (quests, names) = (&reading.objects.quests, &reading.objects.names);
    let short = |id: u64| {
        names.get(&id).map_or_else(
            || format!("{id:016x}"),
            |n| n.rsplit('.').next().unwrap_or(n).to_string(),
        )
    };
    let (name, c) = (reading.name.clone(), &reading.conversation);
    game.log
        .push(format!("conversation {name}: {} nodes", c.nodes.len()));
    for q in &checked {
        let at = match game.world.quests.progress(*q) {
            None => "not taken".to_string(),
            Some(sim::quests::Progress::Done) => "done".to_string(),
            Some(sim::quests::Progress::At(s)) => format!("at step {s}"),
        };
        game.log.push(format!("  checks quest {}: {at}", short(*q)));
    }
    let start = viewer::talk::start(c, quests, &game.world.quests, &class, female);
    match start.or_else(|| otherwise.filter(|id| c.resolve(*id).is_some())) {
        Some(id) => {
            let speaker = c
                .node(id)
                .and_then(|n| n.speaker)
                .map_or("the player".into(), short);
            game.log
                .push(format!("  starts at node {id}, spoken by {speaker}"));
            let texts = reading.texts(install, catalog, &class, female);
            let in_install = |there: bool| if there { "found" } else { "not in the install" };
            let (generic_path, there) = texts.generic_bank;
            if !texts.generic.is_empty() {
                game.log.push(format!(
                    "  generic replies: {} ({generic_path}: {})",
                    texts.generic.len(),
                    in_install(there)
                ));
            }
            let generic_bank = (there && !texts.generic.is_empty()).then_some(generic_path);
            game.log.push(format!(
                "  speakers' on-screen names: {} of {} found{}",
                texts.named,
                texts.asked,
                if shows_text() {
                    ""
                } else {
                    " (shown with OPENHERO_CNV_TEXT=1)"
                }
            ));
            let (bank, there) = texts.bank;
            game.log
                .push(format!("  voice bank: {}", in_install(there)));
            let bank = there.then_some(bank);
            let film = match texts.stage {
                Ok(stage) => {
                    let stage = stage.placed(&player_placement(game));
                    game.log.push(format!(
                        "  stage {}: {} camera marks",
                        stage.name,
                        stage.marks.len()
                    ));
                    Some(viewer::talk::Camera::new(stage))
                }
                Err(why) => {
                    game.log.push(format!("  stage camera: {why}"));
                    None
                }
            };
            let (lines, wheel_lines) = (texts.lines, texts.wheel_lines);
            let mut walk = viewer::talk::Walk::new(reading.conversation, id);
            note_missing_texts(&mut walk, &lines, &wheel_lines);
            walk.know(&game.world.quests);
            walk.know_starting_values(&reading.objects.quests);
            walk.skip_silent_routing(&class, female);
            let parts: Vec<String> = reading
                .took
                .iter()
                .map(|(part, ms)| format!("{part} {ms:.0} ms"))
                .collect();
            info!(
                "perf: conversation {name} opened in {:.0} ms ({}: {})",
                begun.elapsed().as_secs_f32() * 1000.0,
                if read_ahead {
                    "read by a worker before"
                } else {
                    "read now"
                },
                parts.join(", ")
            );
            if walk.ended() {
                let nodes: Vec<fmt_swtor::cnv::Node> = walk
                    .entered
                    .iter()
                    .filter_map(|nid| walk.conversation.node(*nid).cloned())
                    .collect();
                game.talk_tail.extend(nodes);
                game.log.push(format!("  {name}: no lines to play"));
                return;
            }
            game.talk = Some(Talk {
                walk,
                selected: 0,
                lit_at: None,
                name,
                bank,
                voiced: None,
                voice: VoiceState::default(),
                unvoiced: 0.0,
                stop_voice: false,
                speakers: texts.speakers,
                speaker_fqns: texts.speaker_fqns,
                lines,
                wheel_lines,
                generic: texts.generic,
                generic_bank,
                class,
                female,
                director: None,
                film,
                shot: None,
                framed: None,
                npc: None,
                npc_position: None,
                faced: None,
                held: false,
            });
        }
        None => game.log.push("  no start node applies".into()),
    }
}

/// Where the player stands, as a conversation's stage is placed by it: game
/// space (metres, Z up), facing the way the character faces.
pub fn player_placement(g: &Game) -> swtor_prep::camera::Placement {
    let p = g.world.unit(PLAYER).map_or([0, 0, 0], |u| u.position);
    swtor_prep::camera::Placement {
        position: swtor_prep::math::V3::new(
            p[0] as f32 / 100.0,
            p[1] as f32 / 100.0,
            p[2] as f32 / 100.0,
        ),
        facing: swtor_prep::math::V3::new(g.facing.sin(), g.facing.cos(), 0.0),
    }
}

/// Voices each conversation node once, as it is reached: its sound from the
/// conversation's bank, turned into Ogg Vorbis and played. Silent cinematic
/// beats (nodes with no dialogue line) are skipped quietly. The player's
/// class (`OPENHERO_CLASS`, else `jedi_knight`) and gender pick among a
/// line's versions. A line is played with the effect of the speaker's helmet
/// or hologram ([`voice`]). The effect stays the same until the line ends.
pub fn speak(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut scaled: ResMut<Assets<viewer_music::sfx::ScaledAudio>>,
    mut effected: ResMut<Assets<voice::VoiceAudio>>,
    mut voice_decode: ResMut<VoiceDecodeState>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    cutscene: Res<CutsceneState>,
    bodies: Query<(&Body, &SkinnedBody, &Visibility)>,
    voice_lines: Query<(Entity, Option<&AudioSink>), With<VoiceLineAudio>>,
) {
    let stop_all = |commands: &mut Commands| {
        for (entity, sink) in &voice_lines {
            if let Some(sink) = sink {
                sink.stop();
            }
            commands.entity(entity).despawn();
        }
    };
    let g = &mut *game;
    let Some(t) = &mut g.talk else {
        stop_all(&mut commands);
        voice_decode.pending = None;
        voice_decode.files.only_of("");
        return;
    };
    voice_decode.files.only_of(&t.name);
    if let Some(install) = &install {
        // The talk needs both soon, so they are read from its start on.
        for path in [&t.bank, &t.generic_bank].into_iter().flatten() {
            voice_decode.files.ask(path, &install.0);
        }
    }
    if std::mem::take(&mut t.stop_voice) {
        stop_all(&mut commands);
        voice_decode.pending = None;
        t.voice.playing = false;
        commands.queue(viewer_bodies::stop_scene_faces);
    }
    // Poll any background WEM->Ogg decode in flight for the current node.
    // While the scene is still being read, nobody knows who is a hologram, and
    // a scene behind the loading screen has yet to begin. So the line waits, as
    // its face does.
    let waits = t.held || (cutscene.active && cutscene.loading && cutscene.conversation == t.name);
    let mut just_spawned_voice = false;
    if !waits && let Some((pending_node, mut task)) = voice_decode.pending.take() {
        if let Some(result) =
            bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(&mut task))
        {
            if t.walk.at == Some(pending_node) {
                match result {
                    Ok((ogg, styles)) => {
                        let node = t.walk.node();
                        let helmet_off = bodies.iter().any(|(who, body, seen)| {
                            who.0 == PLAYER
                                && body.helmet_hidden
                                && !matches!(seen, Visibility::Hidden)
                        });
                        let effect = voice::effect(&line_speaker(
                            styles,
                            node,
                            t.director.as_ref(),
                            helmet_off,
                        ));
                        let msg = format!(
                            "voice: node {pending_node}, {} KB{}",
                            ogg.len() / 1024,
                            if effect.is_some() {
                                ", with an effect"
                            } else {
                                ""
                            }
                        );
                        println!("{msg}");
                        g.log.push(msg);
                        let source = AudioSource { bytes: ogg.into() };
                        t.voice.playing = true;
                        just_spawned_voice = true;
                        let mut line = commands.spawn((PlaybackSettings::DESPAWN, VoiceLineAudio));
                        match effect {
                            Some(effect) => {
                                line.insert(AudioPlayer(effected.add(voice::VoiceAudio {
                                    source,
                                    effect,
                                    gain: 1.0,
                                })))
                            }
                            None => line.insert(AudioPlayer(
                                scaled.add(viewer_music::sfx::ScaledAudio { source, gain: 1.0 }),
                            )),
                        };
                    }
                    Err(e) => {
                        let msg = format!("voice: node {pending_node}: {e}");
                        println!("{msg}");
                        g.log.push(msg);
                        t.voice.playing = false;
                    }
                }
            }
        } else {
            voice_decode.pending = Some((pending_node, task));
        }
    }
    // The line's player despawns itself when the audio ends, so an empty
    // voice list (with no decode in flight and nothing just spawned this frame)
    // means the line has finished, unless it still waits for its file.
    let waits_for_file = t.voiced.is_none() && t.walk.at.is_some();
    if !just_spawned_voice
        && !waits_for_file
        && voice_decode.pending.is_none()
        && t.voice.playing
        && voice_lines.is_empty()
    {
        t.voice.playing = false;
        t.voice.finished = t.voice.node;
    }
    if t.voiced == t.walk.at {
        return;
    }
    // Cut off the previous line immediately when advancing or skipping.
    stop_all(&mut commands);
    voice_decode.pending = None;
    t.voiced = t.walk.at;
    let (Some(node_id), Some(node)) = (t.walk.at, t.walk.node()) else {
        return;
    };
    t.voice = VoiceState {
        node: Some(node_id),
        ..VoiceState::default()
    };
    t.unvoiced = 0.0;
    if !t.walk.says_something(node) {
        return;
    }
    // A reply said with a generic line is voiced from the class's generic
    // bank, an alien's line from its language's shared bank, and any other
    // line from the conversation's own.
    let shared = node
        .shared_voice()
        .filter(|_| !t.generic.contains_key(&node_id));
    let (path, wanted) = match (t.generic.get(&node_id), shared) {
        (None, Some((name, sound))) => (
            Some(fmt_swtor::cnv::shared_bank_path(name)),
            fmt_swtor::cnv::voice_entries(name, sound, &t.class, t.female),
        ),
        (Some(&said), _) => (
            t.generic_bank.clone(),
            vec![fmt_swtor::cnv::generic_voice_entry(
                said, &t.class, t.female,
            )],
        ),
        (None, None) => (
            t.bank.clone(),
            fmt_swtor::cnv::voice_entries(&t.name, node_id, &t.class, t.female),
        ),
    };
    // Who says it, for the effect their records give their voice.
    let who = match node.speaker {
        None => Some(voice::Voice::Player(voice::player_helmet())),
        Some(id) => t
            .speaker_fqns
            .get(&id)
            .cloned()
            .map(voice::Voice::Character),
    };
    let (Some(path), Some(from)) = (path, &install) else {
        return;
    };
    voice_decode.files.ask(&path, &from.0);
    let Some(file) = voice_decode.files.get(&path) else {
        // The line waits for its file, as it does for its decoding. `t.voiced`
        // stays unset, so the next frame looks for the file again.
        t.voiced = None;
        t.voice.playing = true;
        return;
    };
    let Some(file) = file else {
        println!("voice bank unreadable");
        return g.log.push("voice bank unreadable".into());
    };
    let Some((name, wem)) = wanted.iter().find_map(|w| Some((w, file.sound(w)?))) else {
        let msg = format!(
            "voice: node {node_id} has none (wanted {}, bank has e.g. {:?})",
            wanted[0], file.first
        );
        println!("{msg}");
        return g.log.push(msg);
    };
    println!("voice: node {node_id} plays {name}");
    let wem = wem.to_vec();
    t.voice.playing = true;
    let records = install
        .zip(catalog)
        .map(|(i, c)| (i.0.clone(), c.0.clone()));
    let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
        let ogg = with_tables_read(fmt_swtor::wwise::to_ogg(&wem)?);
        let styles = records
            .zip(who)
            .map(|((install, catalog), who)| voice::read_styles(&install, &catalog, &who))
            .unwrap_or_default();
        Ok((ogg, styles))
    });
    voice_decode.pending = Some((node_id, task));
}

/// What decides the effect of the line `node`, once its scene stands.
/// `styles` is what the speaker's records say. `helmet_off` is whether the
/// scene took the player's helmet off.
fn line_speaker(
    styles: swtor_story::voice_effects::Speaker,
    node: Option<&fmt_swtor::cnv::Node>,
    director: Option<&swtor_story::cutscene::Director>,
    helmet_off: bool,
) -> swtor_story::voice_effects::Speaker {
    use swtor_story::cutscene::ActorTarget;
    let hologram = director.zip(node).is_some_and(|(d, node)| {
        let who = match node.speaker {
            None => Some(ActorTarget::Player),
            Some(id) => d.speaker_of(id),
        };
        // The caller of a personal holocall is one for the whole call.
        who.is_some_and(|who| {
            d.holograms.contains(&who) || d.holocall.as_ref().is_some_and(|h| h.caller == who)
        })
    });
    swtor_story::voice_effects::Speaker {
        node: node.and_then(|n| n.voice_effect),
        hologram,
        helmet: styles.helmet.filter(|_| !helmet_off),
        look: styles.look,
    }
}

/// The cast (lower-case `npc.` names) the nodes reachable from `from` use:
/// their speakers and listeners, the actors their tracks act on and the
/// members of their stage groups.
fn reachable_cast(
    c: &fmt_swtor::cnv::Conversation,
    from: Vec<i64>,
    speakers: &std::collections::HashMap<u64, String>,
) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let mut seen = std::collections::HashSet::new();
    let mut queue = std::collections::VecDeque::from(from);
    while let Some(id) = queue.pop_front() {
        if seen.len() > 4000 || !seen.insert(id) {
            continue;
        }
        let Some(n) = c.resolve(id) else {
            continue;
        };
        for who in [n.speaker, n.listener].into_iter().flatten() {
            if let Some(f) = speakers.get(&who) {
                out.insert(f.to_ascii_lowercase());
            }
        }
        for a in n
            .timelines
            .iter()
            .flat_map(|t| &t.keyframes)
            .flat_map(|k| &k.actions)
        {
            if let Some(f) = c.cast_fqn(a.actor) {
                out.insert(f.to_ascii_lowercase());
            }
        }
        if let Some(g) = n.stage_group.and_then(|g| c.stage_group(g)) {
            for (npc, _) in &g.npcs {
                if let Some(f) = speakers.get(npc) {
                    out.insert(f.to_ascii_lowercase());
                }
            }
        }
        queue.extend(n.next.iter().copied());
    }
    out
}

/// How long a line's voice may keep its node open past the node's track:
/// a guard against a voice that never reports its end.
const VOICE_OVERRUN_LIMIT_S: f32 = 20.0;

/// Whether node `node`'s voice is still to be heard, `over` seconds after
/// its track ended: it is playing or being decoded for this node.
fn voice_holds_line(voice: &viewer::state::VoiceState, node: i64, over: f32) -> bool {
    voice.node == Some(node)
        && voice.playing
        && voice.finished != Some(node)
        && over < VOICE_OVERRUN_LIMIT_S
}

/// The clip a conversation actor stands in between gestures.
const DIALOGUE_IDLE: &str = "dl_idle";

/// Hands the camera shakes a scene asked for to the effect camera shake
/// (`viewer_bodies::fx::FxCameraShake`), which moves whichever camera is
/// drawing. A custom shake lasts until its stop (magnitude 0).
fn scene_shakes(
    mut cutscene: ResMut<CutsceneState>,
    mut shake: ResMut<viewer_bodies::fx::FxCameraShake>,
    time: Res<Time>,
) {
    for (magnitude, seconds) in std::mem::take(&mut cutscene.shakes) {
        if magnitude <= 0.0 {
            shake.active.retain(|s| s.duration < 30.0);
            continue;
        }
        shake.active.push(viewer_bodies::fx::ActiveShake::new(
            magnitude,
            seconds.clamp(0.05, 30.0),
            0.0,
            2,
            (time.elapsed_secs() * 1000.0) as u32,
        ));
    }
}

/// A scene's sound event for the effect sound player: a start, which its
/// `Stop_` twin ends, or a stop. An endless sound ends with its `owner`, which
/// is the scene.
fn scene_sound(
    event: &str,
    stop: bool,
    owner: Option<Entity>,
) -> viewer_bodies::fx::AttenuatedSoundEvent {
    if stop {
        viewer_bodies::fx::AttenuatedSoundEvent::stop_only(event.to_string(), 0.4)
    } else {
        viewer_bodies::fx::AttenuatedSoundEvent {
            start_event: event.to_string(),
            stop_event: stop_event_of(event),
            gain: 1.0,
            fade_in: 0.0,
            fade_out: 0.4,
            is_3d: false,
            world_pos: None,
            source_entity: None,
            min_distance: 0.0,
            max_distance: 0.0,
            cutoff_distance: 0.0,
            volume_outside_cones: 1.0,
            delay: 0.0,
            always_play: true,
            owner,
        }
    }
}

/// A sound dummy that a cutscene plays on no actor and no mark. Its sounds
/// play without a position, as the scene's own sound commands do, so they
/// are heard wherever the camera is.
fn unplaced_sound(
    mut spec: swtor_combat_data::fx::ResolvedFx,
) -> swtor_combat_data::fx::ResolvedFx {
    for sound in &mut spec.sounds {
        sound.is_3d = false;
    }
    spec
}

/// `Play_cine_custom_ship_idle` is ended by `Stop_cine_custom_ship_idle`.
fn stop_event_of(event: &str) -> String {
    match event.get(..5) {
        Some(head) if head.eq_ignore_ascii_case("play_") => format!("Stop_{}", &event[5..]),
        _ => event.to_string(),
    }
}

/// A movement clip, playing or held on its last frame, stops at once when
/// the actor is set on a new mark: it walks the actor from the mark it began
/// on, so it means nothing from another (the Knight's climb from the pad
/// carried on from Derrin's side and took the player past him).
fn release_held_walk(anim: &mut CutsceneAnim) {
    if anim.gesture.as_ref().is_some_and(|g| g.holds) {
        anim.gesture = None;
        anim.capture = false;
        anim.snapshot = None;
    }
}

/// Whether a cast entry is the name of an object in the area's rooms rather
/// than a record. Every record name has a dot in it (`npc.…`, `plc.…`).
fn is_room_node_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.contains(['.', ':'])
}

/// The effect id of the marker at the area's object `name`. The marker is put
/// there the first time a scene asks for it.
fn room_node(
    commands: &mut Commands,
    nodes: &mut std::collections::HashMap<String, Option<(Entity, play::EntityId)>>,
    area: Option<&swtor_world::areas::ParsedArea>,
    name: &str,
    near: [f32; 3],
) -> Option<play::EntityId> {
    if let Some(known) = nodes.get(name) {
        return known.map(|(_, id)| id);
    }
    let area = area?;
    let node = swtor_story::cutscene::named_place(area, name, near).map(|place| {
        let marker = commands
            .spawn((
                Transform::from_translation(Vec3::from(place.position))
                    .with_rotation(viewer::model::bevy_turn(place.rotation)),
                Visibility::default(),
            ))
            .id();
        let id = viewer_bodies::fx::actor_fx_id(commands, marker, None);
        (marker, id)
    });
    if node.is_none() {
        println!("cutscene: the area's rooms place nothing named {name}");
    }
    nodes.insert(name.to_string(), node);
    node.map(|(_, id)| id)
}

/// Where an effect plays that is meant for someone who stands at `pose` and
/// has no body: turned the way the body would be.
fn mark_place(pose: &swtor_story::cutscene::ActorPose) -> Transform {
    Transform::from_translation(Vec3::from(pose.position))
        .with_rotation(Quat::from_rotation_y(pose.model_yaw()))
}

/// Applies what the last node of a scene would still have changed among the
/// placeables' pieces, when the player skipped past it. A scene the player
/// left part way changes nothing.
fn finish_pieces(
    g: &Game,
    preload: &mut CutscenePreloadState,
    effects: &mut piece_effects::PieceEffects,
) {
    let (scene, left) = std::mem::take(&mut preload.pieces_left);
    if scene.is_none() || g.scene.cancelled().map(|c| c.from) == scene {
        return;
    }
    for event in left {
        if let swtor_story::cutscene::CutsceneEvent::PlaceablePiece {
            record,
            piece,
            shown,
        } = event
        {
            effects.set(scene, record, piece, shown);
        }
    }
}

/// Restores player and NPC transforms, visibility, and gestures after a
/// cutscene closes.
pub fn restore_cutscene(
    commands: &mut Commands,
    g: &mut Game,
    cutscene: &mut CutsceneState,
    music: &mut MusicPlayer,
    preload: &mut CutscenePreloadState,
    fx_sounds: &mut viewer_bodies::fx::FxSoundQueue,
    actors: &mut Query<(
        Entity,
        &mut SkinnedBody,
        Option<&Body>,
        &mut Transform,
        &mut Visibility,
    )>,
) {
    if let Some((_, saved_facing)) = cutscene.saved_player.take() {
        g.facing = saved_facing;
    }
    for (_, effect) in cutscene.effects.drain(..) {
        viewer_bodies::fx::stop_world_fx(commands, effect);
    }
    // The scene's loops end with it, however it ended. A sound that plays
    // once is heard to its end.
    if let Some(owner) = preload.sound_owner.take() {
        fx_sounds
            .0
            .push(viewer_bodies::fx::AttenuatedSoundEvent::end_loops_of(
                owner, 0.4,
            ));
        commands.entity(owner).try_despawn();
    }
    for (node, _) in preload.room_nodes.drain().filter_map(|(_, node)| node) {
        commands.entity(node).try_despawn();
    }
    for node in preload.mark_nodes.drain(..) {
        commands.entity(node).try_despawn();
    }
    preload.mark_poses.clear();
    let borrowed = std::mem::take(&mut preload.borrowed);
    let mut despawned = std::collections::HashSet::new();
    for (_, entity) in cutscene.spawned_cast.drain(..) {
        // One of the area's own goes back to its post below.
        if borrowed.contains(&entity) {
            continue;
        }
        despawned.insert(entity);
        commands.entity(entity).try_despawn();
    }
    cutscene.loading = false;
    cutscene.scene_hidden.clear();
    for (entity, (saved_transform, saved_vis)) in cutscene.saved_npcs.drain() {
        if despawned.contains(&entity) {
            continue;
        }
        if let Ok((_, _, _, mut transform, mut vis)) = actors.get_mut(entity) {
            *transform = saved_transform;
            *vis = saved_vis;
        }
    }
    for (entity, mut body, _, _, _) in actors.iter_mut() {
        if despawned.contains(&entity) {
            continue;
        }
        commands
            .entity(entity)
            .remove::<viewer::hologram::HologramActor>()
            .remove::<viewer::force_ghost::ForceGhostActor>();
        body.cutscene_anim.clear();
        body.look_at_target = None;
        body.weapon_drawn = true;
        body.helmet_hidden = false;
        // The record's melee weapon is the one in hand after a conversation.
        let melee = !body.melee_pieces.is_empty();
        for piece in &body.melee_pieces {
            commands.entity(*piece).try_insert(Visibility::Inherited);
        }
        for piece in &body.ranged_pieces {
            commands.entity(*piece).try_insert(if melee {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            });
        }
        for piece in &body.helmet_pieces {
            commands.entity(*piece).try_insert(Visibility::Inherited);
        }
        // That showed every detail level of the helmet at once.
        commands
            .entity(entity)
            .entry::<SkinnedBodyLods>()
            .and_modify(|mut lods| lods.refresh(false));
    }
    music.drop_waiting_cue();
    if music.in_cutscene_cue {
        music.in_cutscene_cue = false;
        music.pending_cue = None;
        music.cue_name = None;
        music.cue_restart = false;
        music.resume_zone = true;
    }
    commands.queue(viewer_bodies::stop_scene_faces);
    *cutscene = CutsceneState::default();
}

/// The area's NPCs as a scene may cast them, near ones being those close
/// enough for their bodies to load (the NPC streaming radius, 65 m). One drawn
/// by another's body (`aliases`) goes by that body's name.
fn area_cast(
    g: &viewer::Game,
    aliases: Option<&SpeakerAliases>,
) -> swtor_story::cutscene::AreaCast {
    let me = g.world.unit(PLAYER).map(|u| u.position);
    let near = |at: [i32; 3]| {
        me.is_none_or(|me| {
            let dx = f64::from(at[0]) - f64::from(me[0]);
            let dy = f64::from(at[1]) - f64::from(me[1]);
            let dz = f64::from(at[2]) - f64::from(me[2]);
            dx * dx + dy * dy + dz * dz < 6_500.0 * 6_500.0
        })
    };
    let drawn_as = |n: &viewer::Npc| aliases.and_then(|a| a.0.get(&n.name));
    let mut cast = swtor_story::cutscene::AreaCast::new(g.npcs.iter().map(|n| {
        (
            drawn_as(n).unwrap_or(&n.name).as_str(),
            n.record.as_str(),
            n.phased_out,
            near(n.position),
        )
    }));
    // The body drawn for someone in sight is not its own spawner's alone.
    for kept in g.npcs.iter().filter(|n| !n.phased_out).filter_map(drawn_as) {
        for n in g.npcs.iter().filter(|n| n.name == *kept) {
            cast.twins.remove(&n.record);
        }
    }
    cast
}

/// Tells the director where the area's own body of each speaker stands, so an
/// automatic shot can film one whom the scene sets on no mark. A body that is
/// not shown is left out.
#[allow(clippy::type_complexity)]
fn stand_speakers(
    director: &mut swtor_story::cutscene::Director,
    actors: &Query<(
        Entity,
        &mut SkinnedBody,
        Option<&Body>,
        &mut Transform,
        &mut Visibility,
    )>,
    homes: &Query<&NpcSpawner>,
    borrowed: &[(String, Entity)],
) {
    let mut standing = std::collections::HashMap::new();
    for record in director.speaker_names.values() {
        let bodies = actors.iter().filter_map(|(e, body, _, at, shown)| {
            let home = homes.get(e).ok().map(|h| h.0.as_str());
            Some((body.spawner.as_deref()?, home, (at, shown)))
        });
        let borrowed = borrowed.iter().filter_map(|(record, e)| {
            let (_, _, _, at, shown) = actors.get(*e).ok()?;
            Some((record.as_str(), (at, shown)))
        });
        let found = director
            .area
            .scene_body(record, &director.cast_names, false, bodies, borrowed);
        let Some((at, shown)) = found else { continue };
        if matches!(*shown, Visibility::Hidden) {
            continue;
        }
        let facing = at.rotation * Vec3::Z;
        let len = facing.x.hypot(facing.z).max(1e-5);
        standing.insert(
            record.clone(),
            swtor_story::cutscene::ActorPose {
                position: at.translation.to_array(),
                facing: [facing.x / len, 0.0, facing.z / len],
            },
        );
    }
    director.standing = standing;
}

/// Picks the area actor entity whose spawner name matches, preferring the
/// entity closest to `near` when multiple encounter slots share one spawner
/// name (for example `enc_asara_initial` in the Esseles lounge, where
/// Ambassador Asara and six passengers share one encounter spawner name).
fn pick_spawner_entity(
    candidates: impl IntoIterator<Item = (Entity, Vec3)>,
    near: Option<Vec3>,
) -> Option<Entity> {
    let mut iter = candidates.into_iter();
    let Some(pos) = near else {
        return iter.next().map(|(e, _)| e);
    };
    iter.min_by(|(_, a), (_, b)| a.distance_squared(pos).total_cmp(&b.distance_squared(pos)))
        .map(|(e, _)| e)
}

/// The `npc.…` record of each encounter slot, by the encounter's record and
/// the slot. `None` is a slot whose record could not be read.
type SlotRecords = std::collections::HashMap<(String, String), Option<String>>;

/// Someone an encounter placed in the area, as a scene may cast them. The body
/// goes by its encounter's name, and so do the others of that encounter, so
/// only the slot's own record tells who it is.
struct EncounterPerson<T> {
    body: T,
    /// The `npc.…` record the slot stands there.
    record: String,
    /// The encounter's record. A story's later parts can place the same people
    /// again by other encounters.
    encounter: String,
    at: Vec3,
    /// Whether they are there to be seen: alive, and not kept away by the
    /// player's missions.
    present: bool,
}

/// The encounter's person who plays the record `wanted`, unless they are one
/// of `taken`. `beside` is the encounter of the scene's main NPC. If it places
/// `wanted`, nobody of another encounter is chosen, because that would be the
/// same character from another part of the story. The one nearest `near` comes
/// first.
fn encounter_body<T: Copy + PartialEq>(
    wanted: &str,
    people: &[EncounterPerson<T>],
    beside: Option<&str>,
    taken: &[T],
    near: Vec3,
) -> Option<T> {
    let plays = |p: &&EncounterPerson<T>| p.record.eq_ignore_ascii_case(wanted);
    let own = beside.filter(|enc| {
        people
            .iter()
            .filter(plays)
            .any(|p| p.encounter.as_str() == *enc)
    });
    people
        .iter()
        .filter(plays)
        .filter(|p| p.present && !taken.contains(&p.body))
        .filter(|p| own.is_none_or(|enc| p.encounter.as_str() == enc))
        .min_by(|a, b| {
            a.at.distance_squared(near)
                .total_cmp(&b.at.distance_squared(near))
        })
        .map(|p| p.body)
}

/// The record of the person `spawner`'s encounter slot places, read once.
fn slot_record(
    records: &mut SlotRecords,
    spawner: &viewer::model::Spawner,
    (install, catalog): (&tor_vfs::Install, &viewer::talk::PrototypeCatalog),
) -> Option<String> {
    let slot = spawner.encounter.as_ref()?;
    records
        .entry((slot.fqn.clone(), slot.slot.clone()))
        .or_insert_with(|| {
            // The first row is the one the area draws.
            let rows = catalog.spawned_records(install, spawner).ok()?;
            rows.into_iter().next().map(|(record, _)| record)
        })
        .clone()
}

/// Everyone near `around` whom an encounter placed and whose body has loaded.
#[allow(clippy::type_complexity)]
fn encounter_people(
    g: &Game,
    actors: &Query<(
        Entity,
        &mut SkinnedBody,
        Option<&Body>,
        &mut Transform,
        &mut Visibility,
    )>,
    placements: &Query<&NpcPlacement>,
    records: &mut SlotRecords,
    data: (&tor_vfs::Install, &viewer::talk::PrototypeCatalog),
    around: Vec3,
) -> Vec<EncounterPerson<Entity>> {
    let mut out = Vec::new();
    for (entity, _, sim, at, shown) in actors.iter() {
        let Ok(NpcPlacement(spawner)) = placements.get(entity) else {
            continue;
        };
        // The NPC streaming radius.
        if spawner.encounter.is_none() || at.translation.distance(around) > 65.0 {
            continue;
        }
        let Some(record) = slot_record(records, spawner, data) else {
            continue;
        };
        let post = Vec3::from(spawner.position);
        let phased_out = g
            .npcs
            .iter()
            .filter(|n| n.record == spawner.fqn)
            .min_by(|a, b| {
                let far = |n: &viewer::Npc| viewer::to_bevy(n.position).distance_squared(post);
                far(a).total_cmp(&far(b))
            })
            .is_some_and(|n| n.phased_out);
        let alive = sim.is_none_or(|b| g.world.unit(b.0).is_some_and(|u| u.alive()));
        out.push(EncounterPerson {
            body: entity,
            record,
            encounter: spawner.fqn.clone(),
            at: at.translation,
            present: alive && !phased_out && !matches!(*shown, Visibility::Hidden),
        });
    }
    out
}

/// What the area NPC `name` goes by, the surest first: the `npc.…` records its
/// spawner stands there, then its own name and its spawner's record. A
/// spawner's name need not say who it is. When `near` is given, prefers the
/// matching entry closest to that position so multi-area encounters with the
/// same short name resolve to the local room's record. `placed` is how the area
/// placed its body, where that is known: an encounter's name and record are the
/// same for all its people, and only the slot says which of them this is.
fn npc_names(
    npcs: &[viewer::Npc],
    name: &str,
    near: Option<[i32; 3]>,
    game_data: Option<(&tor_vfs::Install, &viewer::talk::PrototypeCatalog)>,
    placed: Option<&viewer::model::Spawner>,
) -> Vec<String> {
    let spawner_record = if let Some(pos) = near {
        npcs.iter()
            .filter(|n| n.name == name)
            .min_by_key(|n| {
                (0..3)
                    .map(|i| (i64::from(n.position[i]) - i64::from(pos[i])).pow(2))
                    .sum::<i64>()
            })
            .map(|n| &n.record)
    } else {
        npcs.iter().find(|n| n.name == name).map(|n| &n.record)
    };
    let mut out = Vec::new();
    if let (Some(record), Some((install, catalog))) = (spawner_record, game_data) {
        let by_name = || viewer::model::Spawner {
            name: name.to_string(),
            path: String::new(),
            fqn: record.clone(),
            kind: swtor_world::spawners::SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: None,
            position: [0.0; 3],
            rotation: fmt_swtor::math::Quat::IDENTITY,
        };
        let spawner = placed
            .filter(|s| s.encounter.is_some())
            .cloned()
            .unwrap_or_else(by_name);
        if let Ok(records) = catalog.spawned_records(install, &spawner) {
            out.extend(records.into_iter().map(|(record, _)| record));
        }
    }
    out.push(name.to_string());
    out.extend(spawner_record.cloned());
    out
}

/// Drives the active cutscene: loads placed area stages into the cutscene
/// director, runs per-node timelines (camera cuts, auto cameras, stage actor
/// placement, timed body gestures, and fade-to-black transitions), advances
/// non-choice nodes automatically when their timeline ends, and restores
/// actors cleanly when the conversation closes.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn film(
    mut commands: Commands,
    time: Res<Time>,
    mut game: ResMut<Game>,
    walk: Res<Walk>,
    stages: Res<AreaStages>,
    // Bundled: the system is at Bevy's 16-parameter limit.
    (props, mut fx_sounds, parsed_area, mut piece_effects): (
        Option<Res<viewer::AreaPropSpawners>>,
        ResMut<viewer_bodies::fx::FxSoundQueue>,
        Option<Res<openhero_state::ParsedAreaCache>>,
        ResMut<piece_effects::PieceEffects>,
    ),
    (mut cutscene, mut gestures, mut preload, mut face_preload): (
        ResMut<CutsceneState>,
        ResMut<GestureCache>,
        ResMut<CutscenePreloadState>,
        ResMut<viewer_bodies::PreloadedFaceLines>,
    ),
    mut music: ResMut<MusicPlayer>,
    area: Option<Res<AreaMaterials>>,
    aliases: Option<Res<SpeakerAliases>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    mut builder: Option<ResMut<TestBodyBuilder>>,
    (mut meshes, mut materials, mut images): (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<StandardMaterial>>,
        ResMut<Assets<Image>>,
    ),
    mut actors: Query<(
        Entity,
        &mut SkinnedBody,
        Option<&Body>,
        &mut Transform,
        &mut Visibility,
    )>,
    (joints, homes, placements, arrivals): (
        Query<&GlobalTransform>,
        Query<&NpcSpawner>,
        Query<&NpcPlacement>,
        Query<(Entity, &NpcPlacement), Added<NpcPlacement>>,
    ),
) {
    let now = time.elapsed_secs();
    // Which part of a slow frame took the time, said when it was slow.
    let mut steps = FilmSteps::new();
    let g = &mut *game;
    let held = g.talk.as_ref().is_some_and(|t| t.held);
    // The same step the actors' cutscene clips take, so they keep time.
    let dt = if held {
        0.0
    } else {
        time.delta_secs().min(viewer_bodies::CUTSCENE_MAX_STEP)
    };
    if g.talk.is_some() {
        cutscene.clock += dt;
    }
    if g.talk.is_none() {
        finish_pieces(g, &mut preload, &mut piece_effects);
        if cutscene.active {
            restore_cutscene(
                &mut commands,
                g,
                &mut cutscene,
                &mut music,
                &mut preload,
                &mut fx_sounds,
                &mut actors,
            );
        }
        preload.clear();
        face_preload.lines.clear();
        return;
    }
    // A body the area took away meanwhile plays no one.
    if !preload.borrowed.is_empty() {
        let gone: Vec<Entity> = preload
            .borrowed
            .iter()
            .copied()
            .filter(|e| actors.get(*e).is_err())
            .collect();
        for entity in gone {
            preload.borrowed.remove(&entity);
            cutscene.spawned_cast.retain(|(_, e)| *e != entity);
        }
    }
    // Someone of an encounter whose body loads after the scene dressed its own
    // copy of them stays out of sight until the scene is over.
    if cutscene.active
        && g.holocall.is_none()
        && !arrivals.is_empty()
        && let Some(area) = area.as_deref()
        && let Some(catalog) = builder
            .as_deref()
            .map(|b| &*b.catalog)
            .or(shared_catalog.as_deref().map(|c| &*c.0))
    {
        for (entity, NpcPlacement(spawner)) in &arrivals {
            let data = (&*area.install, catalog);
            let Some(record) = slot_record(&mut preload.slot_records, spawner, data) else {
                continue;
            };
            let copied = cutscene
                .spawned_cast
                .iter()
                .any(|(r, e)| r.eq_ignore_ascii_case(&record) && !preload.borrowed.contains(e));
            if copied && let Ok((_, _, _, at, mut shown)) = actors.get_mut(entity) {
                cutscene.saved_npcs.entry(entity).or_insert((*at, *shown));
                cutscene.scene_hidden.insert(entity);
                *shown = Visibility::Hidden;
            }
        }
    }
    // Drain completed background gesture/FaceFX preload tasks.
    if let Some(mut task) = preload.pending_assets.take() {
        if let Some(done) =
            bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(&mut task))
        {
            let cur_name = g.talk.as_ref().map(|t| t.name.as_str()).unwrap_or("");
            if done.conversation == cur_name {
                for (key, clip) in done.gestures {
                    gestures.clips.entry(key).or_insert(clip);
                }
                for (key, line) in done.face_lines {
                    face_preload.lines.entry(key).or_insert(line);
                }
            }
            for bt in done.missing_fxa {
                face_preload.missing_fxa.insert(bt);
            }
        } else {
            preload.pending_assets = Some(task);
        }
    }
    // Check if a new conversation opened (or replaced a previous one).
    let talk_name = g.talk.as_ref().map(|t| t.name.clone()).unwrap_or_default();
    if !cutscene.active || cutscene.conversation != talk_name {
        finish_pieces(g, &mut preload, &mut piece_effects);
        if cutscene.active {
            restore_cutscene(
                &mut commands,
                g,
                &mut cutscene,
                &mut music,
                &mut preload,
                &mut fx_sounds,
                &mut actors,
            );
        }
        preload.clear();
        face_preload.lines.clear();
        preload.conversation = talk_name.clone();
        cutscene.active = true;
        cutscene.conversation = talk_name.clone();
        // Weapons are holstered in a conversation until the scene draws one.
        for (_, mut body, _, _, _) in actors.iter_mut() {
            body.weapon_drawn = false;
        }

        // Match player gender to the active dressed player body when
        // neither `OPENHERO_FEMALE` nor the character's saved look says.
        if std::env::var("OPENHERO_FEMALE").is_err()
            && viewer_bodies::player_look_female().is_none()
            && let Some((_, body, _, _, _)) = actors.iter().find(|(_, _, sim, _, vis)| {
                sim.is_some_and(|b| b.0 == PLAYER) && !matches!(**vis, Visibility::Hidden)
            })
            && let Some(t) = &mut g.talk
        {
            t.female = body.body_type.starts_with("bf");
        }

        // Resolve the primary NPC entity in the area. A holocom call's
        // primary is its caller's projection, spawned below: the caller's
        // own body in the area (Derrin Weller at the Retreat) is someone
        // the player meets in person, and the call must not touch it.
        let holocall_open = g.holocall.is_some();
        let (speakers, cast_records, cast) = {
            let t = g.talk.as_ref().unwrap();
            let c = &t.walk.conversation;
            let records: Vec<String> = c
                .cast
                .iter()
                .map(|(_, f)| f.clone())
                .filter(|f| f.starts_with("npc."))
                .collect();
            let cast =
                swtor_story::cutscene::cast_names(records.iter().chain(t.speaker_fqns.values()));
            let speakers = swtor_story::cutscene::scene_speakers(c, t.walk.at, &t.speaker_fqns);
            (speakers, records, cast)
        };
        let npc_names =
            |name: &str, near: Option<[i32; 3]>, placed: Option<&viewer::model::Spawner>| {
                let catalog = builder
                    .as_deref()
                    .map(|b| &*b.catalog)
                    .or(shared_catalog.as_deref().map(|c| &*c.0));
                npc_names(
                    &g.npcs,
                    name,
                    near,
                    area.as_deref().map(|a| &*a.install).zip(catalog),
                    placed,
                )
            };
        // Those the area's encounters placed near here, each by the record
        // their slot stands there.
        let people = if holocall_open {
            Vec::new()
        } else {
            let catalog = builder
                .as_deref()
                .map(|b| &*b.catalog)
                .or(shared_catalog.as_deref().map(|c| &*c.0));
            let around = walk.feet(&g.world).unwrap_or(Vec3::ZERO);
            match area.as_deref().zip(catalog) {
                Some((area, catalog)) => encounter_people(
                    g,
                    &actors,
                    &placements,
                    &mut preload.slot_records,
                    (&*area.install, catalog),
                    around,
                ),
                None => Vec::new(),
            }
        };
        let area_cast = preload.area_cast(g, aliases.as_ref());
        let twin = |body: Entity| {
            homes
                .get(body)
                .is_ok_and(|home| area_cast.twins.contains(&home.0))
        };
        let primary_npc = if holocall_open {
            None
        } else {
            let t = g.talk.as_ref().unwrap();
            let resolve_spawner = |name: &str, near: Option<Vec3>| -> Option<Entity> {
                let target = aliases
                    .as_deref()
                    .and_then(|a| a.0.get(name).map(String::as_str))
                    .unwrap_or(name);
                pick_spawner_entity(
                    actors
                        .iter()
                        .filter(|(e, body, _, _, _)| {
                            body.spawner.as_deref() == Some(target) && !twin(*e)
                        })
                        .map(|(e, _, _, tr, _)| (e, tr.translation)),
                    near,
                )
            };
            let interact_near = t
                .npc_position
                .map(viewer::to_bevy)
                .or_else(|| walk.feet(&g.world));
            let by_interact = t
                .npc
                .as_deref()
                .and_then(|name| resolve_spawner(name, interact_near));
            let by_link = by_interact.or_else(|| {
                // Not one whose own scenes are others of this conversation.
                let here = reachable_cast(
                    &t.walk.conversation,
                    t.walk.at.into_iter().collect(),
                    &t.speaker_fqns,
                );
                let all: Vec<String> = cast_records
                    .iter()
                    .chain(t.speaker_fqns.values())
                    .cloned()
                    .collect();
                let elsewhere = |name: &str, pos: [i32; 3]| {
                    // The body that stands at that very spot, if it has loaded.
                    let post = viewer::to_bevy(pos);
                    let placed = placements
                        .iter()
                        .map(|p| &p.0)
                        .filter(|s| s.name == name)
                        .find(|s| Vec3::from(s.position).distance(post) < 0.1);
                    let names = npc_names(name, Some(pos), placed);
                    let names: Vec<&str> = names.iter().map(String::as_str).collect();
                    !here.is_empty()
                        && swtor_story::cutscene::main_record(&names, &[], &all, |_| true)
                            .is_some_and(|who| !here.contains(&who.to_ascii_lowercase()))
                };
                let linked = |same: fn(&str, &str) -> bool| {
                    g.npcs
                        .iter()
                        .filter(|npc| {
                            npc.conversation
                                .as_deref()
                                .is_some_and(|c| !c.is_empty() && same(c, &t.name))
                        })
                        .filter(|npc| !elsewhere(&npc.name, npc.position))
                        .find_map(|npc| {
                            resolve_spawner(&npc.name, Some(viewer::to_bevy(npc.position)))
                        })
                };
                linked(|a, b| a.eq_ignore_ascii_case(b))
                    .or_else(|| linked(|a, b| a.ends_with(b) || b.ends_with(a)))
            });
            by_link.or_else(|| {
                // A door or a script opened it: whoever speaks first in the
                // scene that starts here, not in the whole conversation.
                let first = speakers.first().or_else(|| cast_records.first())?;
                area_cast.body_of(
                    first,
                    &cast,
                    actors
                        .iter()
                        .filter(|(e, ..)| !twin(*e))
                        .filter_map(|(e, body, _, _, _)| Some((body.spawner.as_deref()?, e))),
                )
            })
        };
        cutscene.primary_npc = primary_npc;
        // The record that body plays, so only its own lines go to it, and no
        // second body is dressed for it below.
        let mut led_by = primary_npc
            .and_then(|e| actors.get(e).ok()?.1.spawner.clone())
            .or_else(|| g.talk.as_ref()?.npc.clone().filter(|_| !holocall_open));
        let led_near = primary_npc
            .and_then(|e| actors.get(e).ok())
            .map(|(_, _, _, tr, _)| viewer::from_bevy(tr.translation).map(|x| x.round() as i32))
            .or_else(|| g.talk.as_ref()?.npc_position);
        let mut primary_fqn = led_by.as_deref().and_then(|name| {
            let placed = primary_npc
                .and_then(|e| placements.get(e).ok())
                .map(|p| &p.0);
            let names = npc_names(name, led_near, placed);
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            swtor_story::cutscene::main_record(&names, &speakers, &cast_records, |record| {
                let others = actors.iter().filter_map(|(e, b, _, _, _)| {
                    let name = b.spawner.as_deref()?;
                    (Some(e) != primary_npc).then_some((name, ()))
                });
                swtor_story::cutscene::body_of(record, &cast, others).is_some()
                    || people.iter().any(|p| {
                        p.present
                            && Some(p.body) != primary_npc
                            && p.record.eq_ignore_ascii_case(record)
                    })
            })
            // One the conversation does not name leads under its own record.
            .or_else(|| names.first().map(|own| (*own).to_string()))
        });
        // Someone spoken to in person stands there solid; only a stage
        // group's holocall role or a timeline's hologram action makes them
        // a projection again.
        if let Some(npc) = primary_npc {
            commands
                .entity(npc)
                .remove::<viewer::hologram::HologramActor>()
                .remove::<viewer::force_ghost::ForceGhostActor>();
        }

        steps.mark("primary NPC");
        // Spawn temporary cutscene-only cast members (such as holocall speakers
        // like Bengel Morr on the ship's data library) that are not physically
        // placed in the area.
        if let (Some(t), Some(area), Some(b)) =
            (g.talk.as_ref(), area.as_deref(), builder.as_deref_mut())
        {
            let norm = swtor_story::cutscene::actor_name;
            // A holocom call stands only its caller: the conversation's other
            // cast belong to the caller's own scenes elsewhere, and the call
            // shows the caller alone, projected on the player's holocom stage.
            let caller_short = g.holocall.and(g.holocall_caller.as_deref()).map(norm);
            let mut candidate_fqns: Vec<String> = Vec::new();
            let mut dressed: Vec<(String, Entity)> = Vec::new();
            for (_, fqn) in &t.walk.conversation.cast {
                if !fqn.is_empty() && !candidate_fqns.iter().any(|c| c.eq_ignore_ascii_case(fqn)) {
                    candidate_fqns.push(fqn.clone());
                }
            }
            for fqn in t.speaker_fqns.values() {
                if !fqn.is_empty() && !candidate_fqns.iter().any(|c| c.eq_ignore_ascii_case(fqn)) {
                    candidate_fqns.push(fqn.clone());
                }
            }
            // Only those the scene can reach from where it starts: a
            // conversation holding a story's every scene (Master Orgus
            // Din's, 16 cast) dressed them all at once, a 21 s freeze as
            // the council door's scene opened.
            let reach = reachable_cast(
                &t.walk.conversation,
                t.walk.at.into_iter().collect(),
                &t.speaker_fqns,
            );
            if !reach.is_empty() {
                candidate_fqns.retain(|f| reach.contains(&f.to_ascii_lowercase()));
            }
            if let Some(caller) = caller_short.as_deref() {
                candidate_fqns.retain(|f| norm(f) == caller);
                if candidate_fqns.is_empty()
                    && let Some(fqn) = g.holocall_caller.clone()
                {
                    candidate_fqns.push(fqn);
                }
            }
            // Who the scene's stages have a mark for.
            let marked: std::collections::HashSet<String> = t
                .walk
                .conversation
                .stage_groups
                .iter()
                .flat_map(|group| &group.npcs)
                .filter_map(|(npc, _)| b.catalog.name_by_id(&area.install, *npc))
                .collect();
            let fallback_pos = walk.feet(&g.world).unwrap_or(Vec3::ZERO);
            // Resolve companion slots `CC 1`..`CC 4` from the player's roster,
            // respecting `ExcludeFromCinematics` so ship droids stay out.
            let preload_state = &mut *preload;
            let exclusions = preload_state.companion_exclusions.get_or_insert_with(|| {
                swtor_story::cutscene::companion_cinematic_exclusions(&area.install, &b.catalog)
            });
            for slot in 1..=4u8 {
                let idx = usize::from(slot - 1);
                let Some(spec_id) = swtor_story::cutscene::resolve_companion_slot(
                    slot,
                    g.world.companions(),
                    exclusions,
                ) else {
                    continue;
                };
                let Some(fqn) = b.catalog.name_by_id(&area.install, spec_id) else {
                    continue;
                };
                preload_state.companion_fqns[idx] = Some(fqn.clone());
                let short = norm(&fqn);
                // One of exactly that name, chosen as the face and the
                // gestures choose, so all of them use the same copy.
                let named = actors.iter().filter_map(|(e, body, _, _, _)| {
                    let name = body.spawner.as_deref().filter(|s| norm(s) == short)?;
                    Some((name, homes.get(e).ok().map(|h| h.0.as_str()), e))
                });
                let existing = area_cast.scene_body(&fqn, &cast, false, named, []);
                if let Some(ent) = existing {
                    preload_state.companion_entities[idx] = Some(ent);
                } else if let Some(ent) = viewer_bodies::dress_cutscene_actor(
                    &mut commands,
                    g,
                    &area.install,
                    &b.catalog,
                    &mut b.sets,
                    &mut b.clip_names,
                    &mut b.library,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    &fqn,
                    fallback_pos,
                ) {
                    // Stay hidden until `PlaceActor` puts the companion on its
                    // stage mark (`CC1`..`CC4`), so scenes without companion
                    // marks do not show an unplaced companion at the player.
                    commands.entity(ent).try_insert(Visibility::Hidden);
                    cutscene.spawned_cast.push((fqn, ent));
                    preload_state.companion_entities[idx] = Some(ent);
                }
            }
            // A holocom caller is projected in front of the player, facing
            // them (the pose the call's cameras frame below).
            let caller_yaw = -g.facing + std::f32::consts::PI;
            let caller_spot = fallback_pos
                + Vec3::new(caller_yaw.sin(), 0.0, caller_yaw.cos()) * HOLOCALL_DISTANCE;
            let caller_turn = Quat::from_rotation_y(caller_yaw + std::f32::consts::PI);
            for fqn in candidate_fqns {
                if fqn.starts_with("unknown:") || !fqn.starts_with("npc.") {
                    continue;
                }
                let short = norm(&fqn);
                if short.is_empty() {
                    continue;
                }
                // An NPC the area places stands in once dressed (the story
                // intro dresses its cast before the scene opens): a copy
                // spawned beside it was a duplicate.
                // An area spawner of that name counts only when it is near
                // enough to be dressed (the NPC streaming radius, 65 m): the
                // Knight's intro talks to `benor_unaw` by holocall, whose own
                // spawner stands across Tython and is never drawn there.
                let me = g.world.unit(PLAYER).map(|u| u.position);
                let near = |p: [i32; 3]| {
                    me.is_none_or(|m| {
                        let d = |i: usize| f64::from(p[i] - m[i]);
                        (d(0) * d(0) + d(1) * d(1) + d(2) * d(2)).sqrt() < 6_500.0
                    })
                };
                let stands_in = |name: &str| {
                    name == short || swtor_story::cutscene::is_variant(name, &short, &cast)
                };
                // The main NPC is standing there, under whatever name.
                if primary_npc.is_some()
                    && primary_fqn
                        .as_deref()
                        .is_some_and(|main| norm(main) == short)
                {
                    continue;
                }
                // Someone an encounter placed goes by the encounter's name. The
                // scene plays them with that very body, unless one of their
                // own name is in sight.
                let is_companion = preload
                    .companion_fqns
                    .iter()
                    .flatten()
                    .any(|c| norm(c) == short);
                let in_sight = area_cast.here.contains(&short)
                    || actors.iter().any(|(_, body, _, _, _)| {
                        body.spawner
                            .as_deref()
                            .is_some_and(|s| !area_cast.away.contains(s) && norm(s) == short)
                    });
                if caller_short.is_none() && !is_companion && !in_sight {
                    let beside = people
                        .iter()
                        .find(|p| Some(p.body) == primary_npc)
                        .map(|p| p.encounter.as_str());
                    let mut taken: Vec<Entity> = preload.borrowed.iter().copied().collect();
                    taken.extend(primary_npc);
                    if let Some(body) = encounter_body(&fqn, &people, beside, &taken, fallback_pos)
                    {
                        println!("cutscene cast: {fqn} is {body}, whom an encounter placed");
                        preload.borrowed.insert(body);
                        dressed.push((fqn.clone(), body));
                        cutscene.spawned_cast.push((fqn, body));
                        continue;
                    }
                }
                let already_present = actors.iter().any(|(_, body, _, _, _)| {
                    body.spawner.as_deref().is_some_and(|s| stands_in(&norm(s)))
                }) || is_companion
                    || g.npcs
                        .iter()
                        .any(|n| stands_in(&norm(&n.name)) && near(n.position));
                // The caller's projection is its own copy, whether or not its
                // body stands somewhere in the area.
                if already_present && caller_short.is_none() {
                    continue;
                }
                if let Some(ent) = viewer_bodies::dress_cutscene_actor(
                    &mut commands,
                    g,
                    &area.install,
                    &b.catalog,
                    &mut b.sets,
                    &mut b.clip_names,
                    &mut b.library,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    &fqn,
                    if caller_short.is_some() {
                        caller_spot
                    } else {
                        fallback_pos
                    },
                ) {
                    let msg = format!("cutscene cast: spawned {fqn} as {ent}");
                    println!("{msg}");
                    g.log.push(msg);
                    if caller_short.is_some() {
                        commands
                            .entity(ent)
                            .insert(viewer::hologram::HologramActor)
                            .queue(move |mut e: EntityWorldMut| {
                                if let Some(mut t) = e.get_mut::<Transform>() {
                                    t.translation = caller_spot;
                                    t.rotation = caller_turn;
                                }
                            });
                        println!("cutscene holocall: caller projected at {caller_spot}");
                    } else if marked.contains(&fqn) {
                        // Hidden until `PlaceActor` puts them on their mark, as
                        // the companions above: T7's recording at the Tech Cache
                        // comes late in its scene, and until then the Flesh
                        // Raider in it stood where the player does.
                        commands.entity(ent).try_insert(Visibility::Hidden);
                    }
                    dressed.push((fqn.clone(), ent));
                    cutscene.spawned_cast.push((fqn, ent));
                }
            }
            // With no NPC of the area to lead the scene, its first speaker
            // among those just dressed does.
            if cutscene.primary_npc.is_none() {
                let leader = primary_fqn
                    .iter()
                    .chain(&speakers)
                    .find_map(|who| dressed.iter().find(|(f, _)| f.eq_ignore_ascii_case(who)))
                    .or_else(|| dressed.first());
                if let Some((record, entity)) = leader {
                    cutscene.primary_npc = Some(*entity);
                    led_by = Some(record.clone());
                    // A caller nobody's lines name says the first speaker's:
                    // no one else is on the call.
                    primary_fqn = swtor_story::cutscene::main_record(
                        &[record],
                        &speakers,
                        &cast_records,
                        |_| false,
                    );
                }
            }
        }
        steps.mark("cutscene-only cast");
        let primary_npc = cutscene.primary_npc;

        if let (Some(t), Some(area)) = (&mut g.talk, area.as_deref())
            && t.director.is_none()
        {
            let feet = walk.feet(&g.world).unwrap_or(Vec3::ZERO);
            let player_yaw = -g.facing + std::f32::consts::PI;
            let player_pose = swtor_story::cutscene::ActorPose {
                position: feet.to_array(),
                facing: [player_yaw.sin(), 0.0, player_yaw.cos()],
            };
            // A holocom call plays on the player's own holocom stage, where
            // they stand: the caller is projected in front of them, however
            // far away the caller's own spawner is, and no stage the area
            // places elsewhere is used.
            let holocall = g.holocall.is_some();
            let placed_stages: &[swtor_story::cutscene::PlacedStage] =
                if holocall { &[] } else { &stages.0 };
            // The personal holocom stage is centred on the player: its
            // marks and cameras are laid out from where the player stands.
            let npc_pose = primary_npc
                .filter(|_| !holocall)
                .and_then(|e| actors.get(e).ok())
                .map(|(_, _, _, tr, _)| {
                    let f = tr.rotation * Vec3::Z;
                    let len = (f.x * f.x + f.z * f.z).sqrt().max(1e-5);
                    swtor_story::cutscene::ActorPose {
                        position: tr.translation.to_array(),
                        facing: [f.x / len, 0.0, f.z / len],
                    }
                })
                // On a personal holocall the caller is projected in front of
                // the player, facing them: the fallback pose below.
                .unwrap_or_else(|| swtor_story::cutscene::ActorPose {
                    position: [
                        player_pose.position[0] + player_pose.facing[0] * 2.0,
                        player_pose.position[1],
                        player_pose.position[2] + player_pose.facing[2] * 2.0,
                    ],
                    facing: [-player_pose.facing[0], 0.0, -player_pose.facing[2]],
                });
            // Spoken to in person, the player and the NPC turn to face each
            // other as the conversation opens, as SWTOR's do, and the scene's
            // own cameras and auto cameras frame that pair. Facing whichever
            // way they stood, an over-the-shoulder shot taken behind the
            // player could stand behind or inside the NPC instead.
            let (player_pose, npc_pose) = match primary_npc.filter(|_| !holocall) {
                Some(npc) => {
                    let dx = npc_pose.position[0] - player_pose.position[0];
                    let dz = npc_pose.position[2] - player_pose.position[2];
                    let len = (dx * dx + dz * dz).sqrt();
                    if len > 0.3 {
                        let to_npc = [dx / len, 0.0, dz / len];
                        let player_pose = swtor_story::cutscene::ActorPose {
                            facing: to_npc,
                            ..player_pose
                        };
                        let npc_pose = swtor_story::cutscene::ActorPose {
                            facing: [-to_npc[0], 0.0, -to_npc[2]],
                            ..npc_pose
                        };
                        if cutscene.saved_player.is_none()
                            && let Some(u) = g.world.unit(PLAYER)
                        {
                            cutscene.saved_player = Some((u.position, g.facing));
                        }
                        g.facing = player_pose.sim_facing();
                        if let Ok((_, body, _, mut tr, vis)) = actors.get_mut(npc) {
                            cutscene.saved_npcs.entry(npc).or_insert((*tr, *vis));
                            // As a placement turns it: the visual's own turn
                            // on top of the facing.
                            tr.rotation = Quat::from_rotation_y(npc_pose.model_yaw())
                                * body.placement.rotation;
                        }
                        (player_pose, npc_pose)
                    } else {
                        (player_pose, npc_pose)
                    }
                }
                None => (player_pose, npc_pose),
            };
            println!(
                "cutscene {}: {} leads as {}; speaking here: {}",
                t.name,
                led_by.as_deref().unwrap_or("nobody"),
                primary_fqn.as_deref().unwrap_or("nobody"),
                speakers.join(", ")
            );
            // The main NPC's lines can come under an id nothing names. The
            // subtitle then has the main NPC's name, as the director has them
            // speak.
            if let Some(main) = primary_fqn.as_deref()
                && let Some(id) = swtor_story::cutscene::unnamed_lead(
                    &t.walk.conversation,
                    &t.speaker_fqns,
                    Some(main),
                )
            {
                let catalog = builder
                    .as_deref()
                    .map(|b| &*b.catalog)
                    .or(shared_catalog.as_deref().map(|c| &*c.0));
                let record = swtor_story::cutscene::record_id(main);
                let shown = catalog
                    .filter(|_| shows_text())
                    .and_then(|c| c.objects(&area.install, &[record]).display.remove(&record))
                    .and_then(|(table, sid)| resolve_string(&area.install, &table, sid))
                    .unwrap_or_else(|| main.rsplit('.').next().unwrap_or(main).to_string());
                t.speakers.insert(id, shown);
            }
            // When `SharedCatalog` is present, load `Director` (and any personal
            // holocall stage) asynchronously on `AsyncComputeTaskPool` to avoid
            // main-thread hitches when a conversation opens.
            if let Some(cat) = shared_catalog.as_deref()
                && preload.pending_director.is_none()
            {
                let cat_arc = std::sync::Arc::clone(&cat.0);
                let install_arc = std::sync::Arc::clone(&area.install);
                let conv = t.walk.conversation.clone();
                let placed = placed_stages.to_vec();
                let conv_name = t.name.clone();
                let holo_body = if holocall {
                    actors
                        .iter()
                        .find(|(_, _, sim, _, vis)| {
                            sim.is_some_and(|b| b.0 == PLAYER)
                                && !matches!(**vis, Visibility::Hidden)
                        })
                        .map(|(_, b, _, _, _)| b.body_type.clone())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let holo_want = if holocall {
                    swtor_story::cutscene::personal_holo_stage(&holo_body)
                } else {
                    String::new()
                };
                let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                    let started = std::time::Instant::now();
                    let director = swtor_story::cutscene::Director::load(
                        &cat_arc,
                        &install_arc,
                        &conv,
                        &placed,
                        player_pose,
                        npc_pose,
                        primary_fqn,
                    );
                    let holo_stage = if !holo_want.is_empty() {
                        cat_arc.stage(&install_arc, &holo_want)
                    } else {
                        None
                    };
                    PreloadedDirector {
                        conversation: conv_name,
                        director,
                        holo_stage,
                        holo_body,
                        holo_want,
                        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                    }
                });
                preload.pending_director = Some(task);
                cutscene.loading = true;
                return;
            }
            let director_started = std::time::Instant::now();
            let director = if let Some(b) = builder.as_deref() {
                swtor_story::cutscene::Director::load(
                    &b.catalog,
                    &area.install,
                    &t.walk.conversation,
                    placed_stages,
                    player_pose,
                    npc_pose,
                    primary_fqn,
                )
            } else {
                let catalog = viewer::talk::PrototypeCatalog::new(&area.install);
                swtor_story::cutscene::Director::load(
                    &catalog,
                    &area.install,
                    &t.walk.conversation,
                    placed_stages,
                    player_pose,
                    npc_pose,
                    primary_fqn,
                )
            };
            let director_ms = director_started.elapsed().as_secs_f64() * 1000.0;
            if director_ms > 20.0 {
                info!(
                    "perf: cutscene director for {} read in {director_ms:.0} ms",
                    t.name
                );
            }
            let msg = format!(
                "cutscene {}: {} stage(s) ready, primary NPC {}",
                t.name,
                director.stages.len(),
                primary_npc
                    .and_then(|e| actors.get(e).ok())
                    .and_then(|(_, b, _, _, _)| b.spawner.clone())
                    .unwrap_or_else(|| "none".into())
            );
            println!("{msg}");
            g.log.push(msg);
            let mut director = director;
            director.set_companion_fqns(preload.companion_fqns.clone());
            // An answered holocom call plays on the player's personal holocom
            // stage, the one SWTOR's holocom stage table names for their body
            // type: they hold the holocom on its `PC1` and the caller is
            // projected, small, on its `NPC1`.
            if holocall {
                let body = actors
                    .iter()
                    .find(|(_, _, sim, _, vis)| {
                        sim.is_some_and(|b| b.0 == PLAYER) && !matches!(**vis, Visibility::Hidden)
                    })
                    .map(|(_, b, _, _, _)| b.body_type.clone())
                    .unwrap_or_default();
                let want = swtor_story::cutscene::personal_holo_stage(&body);
                let found = if let Some(b) = builder.as_deref() {
                    b.catalog.stage(&area.install, &want)
                } else if let Some(cat) = shared_catalog.as_deref() {
                    cat.0.stage(&area.install, &want)
                } else {
                    viewer::talk::PrototypeCatalog::new(&area.install).stage(&area.install, &want)
                };
                let caller = g
                    .holocall_caller
                    .clone()
                    .map(swtor_story::cutscene::ActorTarget::CastNpc)
                    .unwrap_or(swtor_story::cutscene::ActorTarget::PrimaryNpc);
                match found {
                    Some((name, stage)) => {
                        director.stage_personal_holocall(&name, stage, caller);
                        g.log.push(format!("cutscene holocall: on {name} ({body})"));
                    }
                    None => warn!("holocall: no personal holocom stage {want}"),
                }
            }
            // A cast placeable plays from the area's spawner of its name,
            // the one nearest the scene.
            // The overlays its timeline can fade to are loaded as the
            // conversation begins, as the game asks its overlay window to.
            g.overlay_preload = director.overlays_used(&t.walk.conversation);
            if let Some(props) = props.as_deref() {
                for (_, fqn) in &t.walk.conversation.cast {
                    if !fqn.starts_with("plc.") {
                        continue;
                    }
                    let short = fqn.rsplit('.').next().unwrap_or(fqn);
                    // The spawner of this very record (`spn.location.hutta.
                    // class.bounty_hunter.gauntlet.intro_transport` for `plc.…`),
                    // not another class's placeable of the same short name.
                    let tail = |s: &str| {
                        let s = s.to_ascii_lowercase();
                        s.split_once('.').map_or(s.clone(), |(_, t)| t.to_string())
                    };
                    let record = tail(fqn);
                    let same = |p: &&swtor_story::cutscene::PlacedStage| tail(&p.fqn) == record;
                    let exact = props.0.iter().any(|p| same(&p));
                    let matching = props.0.iter().filter(|p| {
                        if exact {
                            same(p)
                        } else {
                            p.fqn
                                .rsplit('.')
                                .next()
                                .unwrap_or(&p.fqn)
                                .eq_ignore_ascii_case(short)
                        }
                    });
                    for p in matching {
                        // A spawner faces its own -Z, as an NPC's does: the
                        // dropship's flight then starts over the temple in
                        // front of the opening shot, not behind it.
                        let f = p.rotation.rotate(fmt_swtor::math::V3::new(0.0, 0.0, -1.0));
                        let len = (f.x * f.x + f.z * f.z).sqrt().max(1e-5);
                        let anchor = swtor_story::cutscene::ActorPose {
                            position: p.position,
                            facing: [f.x / len, 0.0, f.z / len],
                        };
                        println!("cutscene anchor: {short} at {:?}", p.position);
                        director
                            .prop_anchors
                            .entry(fqn.clone())
                            .or_default()
                            .push(anchor);
                    }
                }
            }
            // Which states of each cast placeable draw its rig, for the
            // scene's state changes.
            for (_, fqn) in &t.walk.conversation.cast {
                if !fqn.starts_with("plc.") {
                    continue;
                }
                let read = |catalog: &viewer::talk::PrototypeCatalog| {
                    let source = swtor_world::catalog::InstallSource {
                        catalog,
                        install: &area.install,
                    };
                    (
                        swtor_story::placeables::rig_state_shows(&source, fqn),
                        swtor_story::cutscene::rig_piece(&source, fqn),
                    )
                };
                let (states, rig) = if let Some(b) = builder.as_deref() {
                    read(&b.catalog)
                } else if let Some(cat) = shared_catalog.as_deref() {
                    read(&cat.0)
                } else {
                    read(&viewer::talk::PrototypeCatalog::new(&area.install))
                };
                if !states.is_empty() {
                    director.prop_states.insert(fqn.clone(), states);
                }
                if let Some(rig) = rig {
                    director.prop_rigs.insert(fqn.clone(), rig);
                }
            }
            director.park_idle_props();
            t.director = Some(director);
        }
    }

    // Complete an asynchronously loaded `Director` if one is in flight.
    if let Some(mut task) = preload.pending_director.take() {
        if let Some(done) =
            bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(&mut task))
        {
            cutscene.loading = false;
            if let (Some(t), Some(area)) = (&mut g.talk, area.as_deref())
                && done.conversation == t.name
                && t.director.is_none()
            {
                if done.elapsed_ms > 20.0 {
                    info!(
                        "perf: cutscene director for {} read async in {:.0} ms",
                        t.name, done.elapsed_ms
                    );
                }
                let mut director = done.director;
                director.set_companion_fqns(preload.companion_fqns.clone());
                let primary_npc = cutscene.primary_npc;
                let msg = format!(
                    "cutscene {}: {} stage(s) ready, primary NPC {}",
                    t.name,
                    director.stages.len(),
                    primary_npc
                        .and_then(|e| actors.get(e).ok())
                        .and_then(|(_, b, _, _, _)| b.spawner.clone())
                        .unwrap_or_else(|| "none".into())
                );
                println!("{msg}");
                g.log.push(msg);
                if g.holocall.is_some() {
                    let caller = g
                        .holocall_caller
                        .clone()
                        .map(swtor_story::cutscene::ActorTarget::CastNpc)
                        .unwrap_or(swtor_story::cutscene::ActorTarget::PrimaryNpc);
                    match done.holo_stage {
                        Some((name, stage)) => {
                            director.stage_personal_holocall(&name, stage, caller);
                            g.log
                                .push(format!("cutscene holocall: on {name} ({})", done.holo_body));
                        }
                        None if !done.holo_want.is_empty() => {
                            warn!("holocall: no personal holocom stage {}", done.holo_want);
                        }
                        None => {}
                    }
                }
                g.overlay_preload = director.overlays_used(&t.walk.conversation);
                if let Some(props) = props.as_deref() {
                    for (_, fqn) in &t.walk.conversation.cast {
                        if !fqn.starts_with("plc.") {
                            continue;
                        }
                        let short = fqn.rsplit('.').next().unwrap_or(fqn);
                        let tail = |s: &str| {
                            let s = s.to_ascii_lowercase();
                            s.split_once('.').map_or(s.clone(), |(_, t)| t.to_string())
                        };
                        let record = tail(fqn);
                        let same = |p: &&swtor_story::cutscene::PlacedStage| tail(&p.fqn) == record;
                        let exact = props.0.iter().any(|p| same(&p));
                        let matching = props.0.iter().filter(|p| {
                            if exact {
                                same(p)
                            } else {
                                p.fqn
                                    .rsplit('.')
                                    .next()
                                    .unwrap_or(&p.fqn)
                                    .eq_ignore_ascii_case(short)
                            }
                        });
                        for p in matching {
                            let f = p.rotation.rotate(fmt_swtor::math::V3::new(0.0, 0.0, -1.0));
                            let len = (f.x * f.x + f.z * f.z).sqrt().max(1e-5);
                            let anchor = swtor_story::cutscene::ActorPose {
                                position: p.position,
                                facing: [f.x / len, 0.0, f.z / len],
                            };
                            director
                                .prop_anchors
                                .entry(fqn.clone())
                                .or_default()
                                .push(anchor);
                        }
                    }
                }
                for (_, fqn) in &t.walk.conversation.cast {
                    if !fqn.starts_with("plc.") {
                        continue;
                    }
                    let read = |catalog: &viewer::talk::PrototypeCatalog| {
                        let source = swtor_world::catalog::InstallSource {
                            catalog,
                            install: &area.install,
                        };
                        (
                            swtor_story::placeables::rig_state_shows(&source, fqn),
                            swtor_story::cutscene::rig_piece(&source, fqn),
                        )
                    };
                    let (states, rig) = if let Some(b) = builder.as_deref() {
                        read(&b.catalog)
                    } else if let Some(cat) = shared_catalog.as_deref() {
                        read(&cat.0)
                    } else {
                        read(&viewer::talk::PrototypeCatalog::new(&area.install))
                    };
                    if !states.is_empty() {
                        director.prop_states.insert(fqn.clone(), states);
                    }
                    if let Some(rig) = rig {
                        director.prop_rigs.insert(fqn.clone(), rig);
                    }
                }
                director.park_idle_props();
                t.director = Some(director);
            }
        } else {
            preload.pending_director = Some(task);
            return;
        }
    }

    // Preload one node ahead on `AsyncComputeTaskPool`: upcoming gesture clips,
    // FaceFX lines, and reachable cast catalog records.
    if let (Some(t), Some(area)) = (g.talk.as_ref(), area.as_deref())
        && preload.last_node != t.walk.at
        && preload.pending_assets.is_none()
    {
        preload.last_node = t.walk.at;
        let mut node_ids: Vec<i64> = Vec::new();
        if let Some(cur) = t.walk.at {
            node_ids.push(cur);
            if let Some(node) = t.walk.conversation.node(cur) {
                for &nxt in &node.next {
                    if !node_ids.contains(&nxt) {
                        node_ids.push(nxt);
                    }
                }
            }
        }
        // Snapshot active cast (folder, skeleton, body_type) for off-thread decode.
        let mut cast_rigs: Vec<(String, std::sync::Arc<fmt_swtor::gr2::Model>, String)> =
            Vec::new();
        let mut player_bt: Option<(String, bool)> = None;
        let mut npc_bts: Vec<String> = Vec::new();
        for (entity, body, sim, _, vis) in actors.iter() {
            if matches!(*vis, Visibility::Hidden) {
                continue;
            }
            let is_player = sim.is_some_and(|b| b.0 == PLAYER);
            let is_cast = is_player
                || cutscene.primary_npc == Some(entity)
                || cutscene.saved_npcs.contains_key(&entity)
                || cutscene.spawned_cast.iter().any(|(_, e)| *e == entity);
            if !is_cast {
                continue;
            }
            if is_player {
                let female = if body.body_type.starts_with("bf") {
                    true
                } else if body.body_type.starts_with("bm") {
                    false
                } else {
                    t.female
                };
                player_bt = Some((body.body_type.clone(), female));
            } else if !npc_bts.contains(&body.body_type) {
                npc_bts.push(body.body_type.clone());
            }
            if !cast_rigs.iter().any(|(f, _, _)| f == &body.set.folder) {
                cast_rigs.push((
                    body.set.folder.clone(),
                    body.set.skeleton.clone(),
                    body.body_type.clone(),
                ));
            }
        }
        // Collect upcoming gesture/posture action names not yet cached.
        let mut gesture_jobs: Vec<(String, std::sync::Arc<fmt_swtor::gr2::Model>, String)> =
            Vec::new();
        let mut action_names: Vec<String> = vec![DIALOGUE_IDLE.to_string()];
        for &nid in &node_ids {
            if let Some(node) = t.walk.conversation.node(nid) {
                for tl in &node.timelines {
                    for kf in &tl.keyframes {
                        for act in &kf.actions {
                            if act.ignored() {
                                continue;
                            }
                            if (act.kind.eq_ignore_ascii_case("Play Animation")
                                || act.kind.eq_ignore_ascii_case("Queue Animation")
                                || act.kind.eq_ignore_ascii_case("Set Posture"))
                                && !act.arg.trim().is_empty()
                                && !action_names
                                    .iter()
                                    .any(|a| a.eq_ignore_ascii_case(&act.arg))
                            {
                                action_names.push(act.arg.clone());
                            }
                        }
                    }
                }
            }
        }
        for (folder, skel, _) in &cast_rigs {
            for action in &action_names {
                let key = (folder.clone(), action.trim().to_ascii_lowercase());
                if !gestures.clips.contains_key(&key) {
                    gesture_jobs.push((folder.clone(), skel.clone(), action.clone()));
                }
            }
        }
        // Collect upcoming FaceFX line jobs not yet preloaded or known missing `.fxa`.
        let mut face_jobs: Vec<(String, i64, String, String, bool)> = Vec::new();
        for &nid in &node_ids {
            let Some(node) = t.walk.conversation.node(nid) else {
                continue;
            };
            if node.line.is_none() {
                continue;
            }
            let (conv, line_node) = t.voice_source(nid);
            if node.speaker.is_none() {
                if let Some((bt, female)) = &player_bt
                    && !face_preload.missing_fxa.contains(bt)
                    && !face_preload.lines.contains_key(&(
                        conv.clone(),
                        line_node,
                        bt.clone(),
                        *female,
                    ))
                {
                    face_jobs.push((conv, line_node, bt.clone(), t.class.clone(), *female));
                }
            } else {
                for bt in &npc_bts {
                    if !face_preload.missing_fxa.contains(bt)
                        && !face_preload.lines.contains_key(&(
                            conv.clone(),
                            line_node,
                            bt.clone(),
                            false,
                        ))
                    {
                        face_jobs.push((
                            conv.clone(),
                            line_node,
                            bt.clone(),
                            t.class.clone(),
                            false,
                        ));
                    }
                }
            }
        }
        let reach_fqns: Vec<String> =
            reachable_cast(&t.walk.conversation, node_ids, &t.speaker_fqns)
                .into_iter()
                .collect();
        if !gesture_jobs.is_empty() || !face_jobs.is_empty() || !reach_fqns.is_empty() {
            let install_arc = std::sync::Arc::clone(&area.install);
            let cat_arc = shared_catalog
                .as_deref()
                .map(|c| std::sync::Arc::clone(&c.0));
            let conv_name = t.name.clone();
            let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                if let Some(cat) = cat_arc.as_deref() {
                    for fqn in &reach_fqns {
                        if fqn.starts_with("npc.") {
                            let _ = cat.fields_by_name(&install_arc, fqn);
                        }
                    }
                }
                let mut decoded_gestures = Vec::with_capacity(gesture_jobs.len());
                for (folder, skel, action) in gesture_jobs {
                    let clip = viewer_bodies::decode_gesture_clip_off_thread(
                        &install_arc,
                        &folder,
                        &skel,
                        &action,
                    );
                    let key = (folder, action.trim().to_ascii_lowercase());
                    decoded_gestures.push((key, clip));
                }
                let mut missing_fxa = Vec::new();
                let mut decoded_faces = Vec::with_capacity(face_jobs.len());
                for (conv, line_node, bt, class, female) in face_jobs {
                    if missing_fxa.contains(&bt) {
                        continue;
                    }
                    if install_arc
                        .read(&fmt_swtor::facefx::actor_path(&bt))
                        .is_none()
                    {
                        missing_fxa.push(bt);
                        continue;
                    }
                    let res = swtor_world::face::spoken_line_for(
                        &install_arc,
                        &conv,
                        line_node,
                        &bt,
                        &class,
                        female,
                    );
                    decoded_faces.push(((conv, line_node, bt, female), res));
                }
                PreloadedAssets {
                    conversation: conv_name,
                    gestures: decoded_gestures,
                    face_lines: decoded_faces,
                    missing_fxa,
                }
            });
            preload.pending_assets = Some(task);
        }
    }

    // Each speaker's head height above its feet, measured on the live body,
    // so automatic shots frame the face whatever the body's size and pose.
    let head_height = |e: Entity| -> Option<f32> {
        let (_, body, _, tr, _) = actors.get(e).ok()?;
        let head = joints.get(viewer_bodies::head_joint(body)?).ok()?;
        let h = head.translation().y - tr.translation.y;
        (0.3..3.0).contains(&h).then_some(h)
    };
    let npc_head = cutscene.primary_npc.and_then(head_height);
    let player_head = actors
        .iter()
        .find(|(_, _, sim, _, vis)| {
            sim.is_some_and(|b| b.0 == PLAYER) && !matches!(**vis, Visibility::Hidden)
        })
        .and_then(|(e, _, _, _, _)| head_height(e));

    steps.mark("scene set up");
    // Step the cutscene director and collect timed events for this frame.
    let mut events = Vec::new();
    let mut fallback_log = None;
    let area_cast = preload.area_cast(g, aliases.as_ref());
    let borrowed: Vec<(String, Entity)> = cutscene
        .spawned_cast
        .iter()
        .filter(|(_, e)| preload.borrowed.contains(e))
        .cloned()
        .collect();
    {
        let Some(t) = &mut g.talk else { return };
        if let Some(director) = t.director.as_mut() {
            // The face looks its speaker up through the director as well.
            director.area = std::sync::Arc::clone(&area_cast);
            if npc_head.is_some() {
                director.npc_head_height = npc_head;
            }
            if player_head.is_some() {
                director.player_head_height = player_head;
            }
            director.camera_anchor_drop = viewer::tune::Talk::current().camera_anchor_drop;
            director.ots_side_scale = viewer::tune::Talk::current().ots_side_scale;
            if let Some(node) = t.walk.node().cloned() {
                if !director.has_entered(node.id) {
                    stand_speakers(director, &actors, &homes, &borrowed);
                }
                events.extend(director.enter_node(&t.walk.conversation, &node, &t.class, t.female));
                events.extend(director.advance(dt));
                // Automatically advance non-choice nodes (including silent
                // intro beats and spoken responses) when their timeline ends.
                // A line with no timeline has nothing to time it, so it is
                // done when its voice ends, or after a short reading pause
                // when the install has no audio for it.
                let mut line_done = director.node_finished();
                let says = t.walk.says_something(&node);
                if director.node_duration <= 0.0 && says {
                    if t.voice.finished == Some(node.id) {
                        line_done = true;
                    } else if !t.voice.playing {
                        t.unvoiced += dt;
                        line_done =
                            t.unvoiced >= viewer::tune::Talk::current().unvoiced_line_seconds;
                    }
                } else if line_done
                    && says
                    && voice_holds_line(
                        &t.voice,
                        node.id,
                        director.node_time - director.node_duration,
                    )
                {
                    // A spoken line outlasting its track (or still being
                    // decoded when a short track ends) is heard to its end:
                    // the next node would cut it off.
                    line_done = false;
                }
                // The last line (no node follows) ends the conversation the
                // same way, so control returns to the player on its own.
                if !t.walk.is_choice_for(&t.class, t.female)
                    && line_done
                    && t.walk.pick_for(&t.class, t.female, 0)
                {
                    t.voice.finished = None;
                    t.unvoiced = 0.0;
                    t.walk.skip_silent_routing(&t.class, t.female);
                    t.selected = 0;
                    if let Some(next_node) = t.walk.node().cloned() {
                        stand_speakers(director, &actors, &homes, &borrowed);
                        events.extend(director.enter_node(
                            &t.walk.conversation,
                            &next_node,
                            &t.class,
                            t.female,
                        ));
                    }
                }
            }
            preload.pieces_left = (g.scene.open(), director.piece_changes_left());
        } else if t.framed != t.walk.at && t.film.is_some() {
            t.framed = t.walk.at;
            if let Some(node) = t.walk.node() {
                let actions = if node.camera.is_empty() {
                    if t.shot.is_some() {
                        Vec::new()
                    } else {
                        t.walk.conversation.camera.clone()
                    }
                } else {
                    node.camera.clone()
                };
                if !actions.is_empty()
                    && let Some(camera) = t.film.as_mut()
                    && let Some((shot, what)) = camera.shot_for(&actions)
                {
                    t.shot = Some((shot, now));
                    fallback_log = Some(format!("camera: {what}"));
                }
            }
        }
        // Without a director a spoken line is done when its voice ends (or
        // after the reading pause when it has none), then the walk moves on,
        // past the last line to the end of the conversation.
        if t.director.is_none()
            && let Some(node_id) = t
                .walk
                .node()
                .filter(|n| t.walk.says_something(n))
                .map(|n| n.id)
            && !t.walk.is_choice_for(&t.class, t.female)
        {
            let done = if t.voice.finished == Some(node_id) {
                true
            } else if !t.voice.playing {
                t.unvoiced += dt;
                t.unvoiced >= viewer::tune::Talk::current().unvoiced_line_seconds
            } else {
                false
            };
            if done && t.walk.pick_for(&t.class, t.female, 0) {
                t.voice.finished = None;
                t.unvoiced = 0.0;
                t.walk.skip_silent_routing(&t.class, t.female);
                t.selected = 0;
            }
        }
    }
    if let Some(msg) = fallback_log {
        g.log.push(msg);
    }

    steps.mark("director step");
    // Helper to locate an actor entity for a cutscene target.
    // In a holocom call the caller is its projection, not its body elsewhere.
    let projection_first = g.holocall.is_some();
    let empty_cast = std::collections::HashSet::new();
    let scene_cast = g
        .talk
        .as_ref()
        .and_then(|t| t.director.as_ref())
        .map_or(&empty_cast, |d| &d.cast_names);
    let find_target = |target: &swtor_story::cutscene::ActorTarget,
                       primary: Option<Entity>,
                       spawned_cast: &[(String, Entity)],
                       companion_entities: &[Option<Entity>],
                       actors: &Query<(
        Entity,
        &mut SkinnedBody,
        Option<&Body>,
        &mut Transform,
        &mut Visibility,
    )>|
     -> Option<Entity> {
        match target {
            swtor_story::cutscene::ActorTarget::Player => actors
                .iter()
                .find(|(_, _, sim, _, vis)| {
                    sim.is_some_and(|b| b.0 == PLAYER) && !matches!(**vis, Visibility::Hidden)
                })
                .map(|(e, _, _, _, _)| e),
            swtor_story::cutscene::ActorTarget::PrimaryNpc => primary,
            swtor_story::cutscene::ActorTarget::Companion(slot) => slot
                .checked_sub(1)
                .and_then(|idx| companion_entities.get(idx as usize).copied().flatten()),
            swtor_story::cutscene::ActorTarget::Party(_) => None,
            swtor_story::cutscene::ActorTarget::CastNpc(fqn) => {
                // The actor of exactly that name first: by a name that only
                // contains it, the Knight intro's `rep_dropship` was as often
                // `repdropship_hidden` (whichever the query met first), and
                // the flying ship froze or vanished once the hidden one was
                // dressed. A name that contains it is the fallback (a stage's
                // own variant, `overseer_harkun_intro` for `overseer_harkun`).
                let area = actors.iter().filter_map(|(e, body, _, _, _)| {
                    let record = homes.get(e).ok().map(|h| h.0.as_str());
                    Some((body.spawner.as_deref()?, record, e))
                });
                let spawned = spawned_cast.iter().map(|(s, e)| (s.as_str(), *e));
                area_cast.scene_body(fqn, scene_cast, projection_first, area, spawned)
            }
        }
    };

    // Every actor in the conversation stands in the dialogue idle
    // (`dl_idle`) while it holds no other posture. The conversation gestures
    // start and end in that pose: 15 of Kira's 16 are within 0.2 degrees of
    // it, and 26 degrees from the standing idle the body has outside a
    // conversation. Without it, each gesture ends by pulling the body over
    // to a pose the gesture was not made for.
    if let Some(area) = area.as_deref() {
        let mut cast: Vec<Entity> = cutscene.saved_npcs.keys().copied().collect();
        cast.extend(cutscene.primary_npc);
        cast.extend(preload.companion_entities.iter().flatten().copied());
        cast.extend(
            actors
                .iter()
                .filter(|(_, _, sim, _, vis)| {
                    sim.is_some_and(|b| b.0 == PLAYER) && !matches!(**vis, Visibility::Hidden)
                })
                .map(|(e, _, _, _, _)| e),
        );
        for entity in cast {
            let Ok((_, mut body, _, _, _)) = actors.get_mut(entity) else {
                continue;
            };
            if body.cutscene_anim.has_own_posture() {
                continue;
            }
            let folder = body.set.folder.clone();
            let skeleton = body.set.skeleton.clone();
            let mut local_names = None;
            let names_ref = builder
                .as_deref_mut()
                .map(|b| &mut b.clip_names)
                .unwrap_or(&mut local_names);
            if let Some((clip, bone_map)) = load_gesture_clip(
                &mut gestures,
                &area.install,
                names_ref,
                &folder,
                &skeleton,
                DIALOGUE_IDLE,
            ) {
                body.cutscene_anim.set_posture(
                    clip,
                    bone_map,
                    false,
                    &swtor_story::cutscene::Playback::default(),
                );
            }
        }
    }

    steps.mark("dialogue idle");
    // Events that waited go first: those for a cast member that was not
    // dressed yet, now that it may be, and the sounds and effects of a scene
    // that stood still. Those that still have to wait do so again.
    let mut events: Vec<(swtor_story::cutscene::CutsceneEvent, f32)> = {
        let now = cutscene.clock;
        let mut all = std::mem::take(&mut cutscene.waiting);
        all.extend(events.into_iter().map(|e| (e, now)));
        all
    };
    events.retain(|(event, came)| {
        use swtor_story::cutscene::{ActorTarget, CutsceneEvent};
        if held && runs_by_itself(event) {
            cutscene.waiting.push((event.clone(), *came));
            return false;
        }
        let target = match event {
            CutsceneEvent::PlaceActor { target, .. }
            | CutsceneEvent::PlayGesture { target, .. }
            | CutsceneEvent::SetPosture { target, .. }
            | CutsceneEvent::EquipWeapon { target, .. } => target,
            _ => return true,
        };
        // Only the cast a conversation dresses for itself is waited for; a
        // utility stand-in that only carries effects never comes.
        let dressed_later = matches!(target, ActorTarget::CastNpc(fqn)
            if (fqn.starts_with("npc.") || fqn.starts_with("plc.")) && !fqn.contains(".utility."));
        if !dressed_later
            || find_target(
                target,
                cutscene.primary_npc,
                &cutscene.spawned_cast,
                &preload.companion_entities,
                &actors,
            )
            .is_some()
        {
            return true;
        }
        if cutscene.waiting.len() < 128 {
            cutscene.waiting.push((event.clone(), *came));
        }
        false
    });
    // A clip for a cast member dressed after its action came starts as far
    // in as it would be by now, so a late dropship joins its flight where
    // the scene is (and lands on the pad) instead of flying it all again,
    // or sitting still if it came later than the clip.
    let clock = cutscene.clock;
    let events: Vec<swtor_story::cutscene::CutsceneEvent> = events
        .into_iter()
        .map(|(mut event, came)| {
            if let swtor_story::cutscene::CutsceneEvent::PlayGesture { play, .. }
            | swtor_story::cutscene::CutsceneEvent::SetPosture { play, .. } = &mut event
            {
                start_late(play, clock - came);
            }
            event
        })
        .collect();
    // Where each actor was set this frame, the last mark winning: a stage
    // group's default and a timeline's own mark can both come in one frame.
    let mut placed_now: Vec<(Option<Entity>, Vec3)> = Vec::new();
    steps.mark("late cast events");
    // Apply cutscene events to actors, camera log, and gestures.
    for event in events {
        let _slow_event = SlowEvent::new(&event);
        match event {
            swtor_story::cutscene::CutsceneEvent::Camera { shot, label } => {
                let fwd = viewer::model::bevy_turn(shot.rotation) * Vec3::NEG_Z;
                let msg = format!(
                    "cutscene camera: {label} eye=[{:.2}, {:.2}, {:.2}] fwd=[{:.2}, {:.2}, {:.2}] fov={:.1}",
                    shot.eye[0], shot.eye[1], shot.eye[2], fwd.x, fwd.y, fwd.z, shot.fov_degrees
                );
                println!("{msg}");
                g.log.push(msg);
                // `OPENHERO_POSE_LOG=1`: each visible actor's head height
                // beside the camera's, to check the shot frames the faces.
                if std::env::var_os("OPENHERO_POSE_LOG").is_some() {
                    for (_, body, _, _, vis) in actors.iter() {
                        if matches!(*vis, Visibility::Hidden) {
                            continue;
                        }
                        if let Some(head) =
                            viewer_bodies::head_joint(body).and_then(|j| joints.get(j).ok())
                        {
                            let h = head.translation();
                            println!(
                                "cutscene head: {} at [{:.2}, {:.2}, {:.2}]",
                                body.spawner.as_deref().unwrap_or("player"),
                                h.x,
                                h.y,
                                h.z
                            );
                        }
                    }
                }
            }
            swtor_story::cutscene::CutsceneEvent::Sound { event, stop } => {
                if event.is_empty() {
                    continue;
                }
                println!(
                    "cutscene sound: {} {event}",
                    if stop { "stop" } else { "play" }
                );
                let owner = *preload
                    .sound_owner
                    .get_or_insert_with(|| commands.spawn_empty().id());
                fx_sounds.0.push(scene_sound(&event, stop, Some(owner)));
            }
            swtor_story::cutscene::CutsceneEvent::Effect { target, fx, stop } => {
                let Some(area) = area.as_deref() else {
                    continue;
                };
                let key = format!("{target:?}|{}", fx.to_ascii_lowercase());
                if stop {
                    cutscene.effects.retain(|(k, e)| {
                        let keep = *k != key;
                        if !keep {
                            viewer_bodies::fx::stop_world_fx(&mut commands, *e);
                        }
                        keep
                    });
                    continue;
                }
                // The actor it plays on: its nodes sit on that actor's bones
                // and move with it. One not drawn yet plays where its mark is.
                let on = match &target {
                    swtor_story::cutscene::ActorTarget::Player => Some(PLAYER),
                    other => find_target(
                        other,
                        cutscene.primary_npc,
                        &cutscene.spawned_cast,
                        &preload.companion_entities,
                        &actors,
                    )
                    .and_then(|e| {
                        let (_, _, body, _, _) = actors.get(e).ok()?;
                        Some(viewer_bodies::fx::actor_fx_id(&mut commands, e, body))
                    }),
                };
                let at = match &target {
                    swtor_story::cutscene::ActorTarget::CastNpc(fqn) => {
                        preload.mark_poses.get(fqn).copied()
                    }
                    swtor_story::cutscene::ActorTarget::Player => cutscene.player_pose,
                    _ => None,
                };
                // A scene also aims effects at objects the area's rooms place
                // under a name of their own (`vfx_node_hyperspace`). They have
                // no body, so the effect plays on a marker put there.
                let node = match &target {
                    swtor_story::cutscene::ActorTarget::CastNpc(name)
                        if on.is_none() && at.is_none() && is_room_node_name(name) =>
                    {
                        let near = g
                            .talk
                            .as_ref()
                            .and_then(|t| t.director.as_ref())
                            .map_or([0.0; 3], |d| d.npc_pose.position);
                        room_node(
                            &mut commands,
                            &mut preload.room_nodes,
                            parsed_area.as_deref().map(|p| &*p.0),
                            name,
                            near,
                        )
                    }
                    _ => None,
                };
                // An effect starts its own sounds when its nodes start. A
                // sound dummy (`Cinematics/audio_dummies/…`) has no effect
                // graph, so it plays as an effect that holds only its sound
                // node. Stopping the effect plays the node's stop event.
                let spec = if swtor_world::sfx::is_sound_dummy(&fx) {
                    swtor_combat_data::fx::resolve_sound_dummy(&area.install, &fx, false, &[])
                } else {
                    swtor_combat_data::fx::resolve(&area.install, &fx, false)
                };
                if let Some(spec) = spec {
                    let effect = match (node, on, at) {
                        (Some(id), _, _) => {
                            println!("cutscene effect: {fx} on {target:?}");
                            Some(viewer_bodies::fx::spawn_room_fx(&mut commands, spec, id))
                        }
                        (None, Some(id), _) => {
                            println!("cutscene effect: {fx} on {target:?}");
                            Some(viewer_bodies::fx::spawn_actor_fx(&mut commands, spec, id))
                        }
                        (None, None, Some(at)) => {
                            println!(
                                "cutscene effect: {fx} at [{:.1}, {:.1}, {:.1}]",
                                at.position[0], at.position[1], at.position[2]
                            );
                            let marker = commands
                                .spawn((mark_place(&at), Visibility::default()))
                                .id();
                            preload.mark_nodes.push(marker);
                            let id = viewer_bodies::fx::actor_fx_id(&mut commands, marker, None);
                            Some(viewer_bodies::fx::spawn_actor_fx(&mut commands, spec, id))
                        }
                        (None, None, None) if swtor_world::sfx::is_sound_dummy(&fx) => {
                            println!("cutscene sound dummy: {fx}, with no place");
                            Some(viewer_bodies::fx::spawn_world_fx(
                                &mut commands,
                                unplaced_sound(spec),
                                Vec3::ZERO,
                            ))
                        }
                        (None, None, None) => None,
                    };
                    if let Some(effect) = effect {
                        cutscene.effects.push((key, effect));
                    }
                }
            }
            swtor_story::cutscene::CutsceneEvent::PlaceActor { target, pose } => match target {
                swtor_story::cutscene::ActorTarget::Player => {
                    if cutscene.saved_player.is_none()
                        && let Some(u) = g.world.unit(PLAYER)
                    {
                        cutscene.saved_player = Some((u.position, g.facing));
                    }
                    println!(
                        "cutscene place: player -> [{:.2}, {:.2}, {:.2}] yaw={:.1} deg (node {:?})",
                        pose.position[0],
                        pose.position[1],
                        pose.position[2],
                        pose.model_yaw().to_degrees(),
                        g.talk.as_ref().and_then(|t| t.walk.at)
                    );
                    placed_now.push((None, Vec3::from(pose.position)));
                    cutscene.player_pose = Some(pose);
                    g.facing = pose.sim_facing();
                }
                other => {
                    if let swtor_story::cutscene::ActorTarget::CastNpc(fqn) = &other {
                        preload.mark_poses.insert(fqn.clone(), pose);
                    }
                    let entity = find_target(
                        &other,
                        cutscene.primary_npc,
                        &cutscene.spawned_cast,
                        &preload.companion_entities,
                        &actors,
                    );
                    if let Some(entity) = entity {
                        cutscene.scene_hidden.remove(&entity);
                    }
                    if let Some(entity) = entity
                        && actors.get(entity).is_err()
                    {
                        // Newly spawned temporary cast actor whose components
                        // have not been flushed by `ApplyDeferred` yet.
                        commands.entity(entity).insert((
                            Transform::from_translation(Vec3::from(pose.position))
                                .with_rotation(Quat::from_rotation_y(pose.model_yaw())),
                            Visibility::Inherited,
                        ));
                    } else if let Some(entity) = entity
                        && let Ok((_, mut body, _, mut transform, mut vis)) = actors.get_mut(entity)
                    {
                        body.cutscene_anim.root_turn = 0.0;
                        let who = body.spawner.as_deref().unwrap_or("npc").to_string();
                        println!(
                            "cutscene place: {who} -> [{:.2}, {:.2}, {:.2}] yaw={:.1} deg",
                            pose.position[0],
                            pose.position[1],
                            pose.position[2],
                            pose.model_yaw().to_degrees()
                        );
                        cutscene
                            .saved_npcs
                            .entry(entity)
                            .or_insert((*transform, *vis));
                        // A conversation brings its own cast: one the
                        // player's missions keep out of the area (hidden by
                        // phasing) or an earlier node's `Hide Actor true`
                        // is shown when a stage group places it on a mark.
                        if *vis == Visibility::Hidden {
                            println!("cutscene show: {who} (placed by the scene)");
                            *vis = Visibility::Inherited;
                        }
                        let melee = !body.melee_pieces.is_empty();
                        for piece in &body.melee_pieces {
                            commands.entity(*piece).try_insert(Visibility::Inherited);
                        }
                        for piece in &body.ranged_pieces {
                            commands.entity(*piece).try_insert(if melee {
                                Visibility::Hidden
                            } else {
                                Visibility::Inherited
                            });
                        }
                        placed_now.push((Some(entity), Vec3::from(pose.position)));
                        transform.translation = Vec3::from(pose.position);
                        transform.rotation = Quat::from_rotation_y(pose.model_yaw());
                        // A placeable's visual stands off its mark by its own
                        // offset and turn. The offset is in the area's units
                        // (decimetres, as spawner positions are) and in the
                        // spawner's own frame, which faces +Z where the clips'
                        // frame (`pose`) faces -Z: the Bounty Hunter's transport
                        // stands ~500 m off its spawner, on the landing pad the
                        // arrival cameras frame.
                        let p = body.placement;
                        let frame =
                            transform.rotation * Quat::from_rotation_y(std::f32::consts::PI);
                        let shift = frame * (p.translation * 10.0);
                        transform.translation += shift;
                        transform.rotation *= p.rotation;
                    }
                }
            },
            swtor_story::cutscene::CutsceneEvent::PlayGesture {
                target,
                action,
                play,
                looping,
                queued,
            } => {
                let Some(area) = area.as_deref() else {
                    continue;
                };
                let Some(entity) = find_target(
                    &target,
                    cutscene.primary_npc,
                    &cutscene.spawned_cast,
                    &preload.companion_entities,
                    &actors,
                ) else {
                    continue;
                };
                let player_mark = cutscene.player_pose.map(|p| Vec3::from(p.position));
                if let Ok((_, mut body, sim, mut actor, _)) = actors.get_mut(entity) {
                    let mark = if sim.is_some_and(|b| b.0 == PLAYER) {
                        player_mark.unwrap_or(actor.translation)
                    } else {
                        actor.translation
                    };
                    let folder = body.set.folder.clone();
                    let skeleton = body.set.skeleton.clone();
                    // A weapon-type role plays the clip of the weapon the
                    // actor carries.
                    let action = match action.strip_prefix(swtor_story::cutscene::WEAPON_ROLE) {
                        Some(role) => swtor_story::cutscene::weapon_role_clip(
                            role,
                            body.weapon.unwrap_or(swtor_world::clipset::Weapon::Unarmed),
                        )
                        .unwrap_or_default(),
                        None => action,
                    };
                    let mut local_names = None;
                    let names_ref = builder
                        .as_deref_mut()
                        .map(|b| &mut b.clip_names)
                        .unwrap_or(&mut local_names);
                    // A placeable's state change plays the resting clip its
                    // folder holds for the state.
                    let (action, loaded) = if let Some(state) =
                        action.strip_prefix(swtor_story::cutscene::PLACEABLE_STATE)
                    {
                        let mut found = (action.clone(), None);
                        for name in swtor_story::cutscene::placeable_state_clips(state) {
                            if let Some(clip) = load_gesture_clip(
                                &mut gestures,
                                &area.install,
                                names_ref,
                                &folder,
                                &skeleton,
                                &name,
                            ) {
                                found = (name, Some(clip));
                                break;
                            }
                        }
                        found
                    } else {
                        let loaded = load_gesture_clip(
                            &mut gestures,
                            &area.install,
                            names_ref,
                            &folder,
                            &skeleton,
                            &action,
                        );
                        (action, loaded)
                    };
                    // An action that names no clip may set the body's
                    // control parameters instead: the dropship's `RampDown`
                    // eases its `ad_ramp` pose in.
                    if loaded.is_none()
                        && let Some(path) = swtor_world::clips::body_folder(&area.install, &folder)
                    {
                        let stem = action.rsplit('.').next().unwrap_or(&action);
                        for (name, value, speed) in
                            swtor_world::clips::action_controls(&area.install, &path, stem)
                        {
                            let pose = format!("ad_{}", name.to_ascii_lowercase());
                            if let Some((clip, map)) = load_gesture_clip(
                                &mut gestures,
                                &area.install,
                                names_ref,
                                &folder,
                                &skeleton,
                                &pose,
                            ) {
                                println!(
                                    "cutscene control: {} {stem}: {name} -> {value} at {speed}/s ({pose})",
                                    body.spawner.as_deref().unwrap_or("player")
                                );
                                body.cutscene_anim
                                    .set_control(&name, clip, map, value, speed);
                            }
                        }
                    }
                    if !queued {
                        let clipless = loaded.is_none().then_some(&play);
                        body.cutscene_anim.turn_without_clip(&mut actor, clipless);
                    }
                    if let Some((clip, bone_map)) = loaded {
                        let who = body.spawner.as_deref().unwrap_or("player");
                        let verb = if queued { "queue" } else { "gesture" };
                        let msg = format!(
                            "cutscene {verb}: {who} ({folder}) -> {action} ({:.1} s)",
                            clip.length
                        );
                        println!("{msg}");
                        g.log.push(msg);
                        // `OPENHERO_GESTURE_PLAYBACK=<parameters>` (written as an
                        // action writes them, `speed=0.5;rotation=20;`) plays
                        // every gesture that way, to test parameters the
                        // conversations at hand do not use.
                        let play = match std::env::var("OPENHERO_GESTURE_PLAYBACK") {
                            Ok(params) => swtor_story::cutscene::Playback::of(
                                &fmt_swtor::cnv::TimelineAction {
                                    kind: "Play Animation".into(),
                                    arg: action.clone(),
                                    actor: 0,
                                    params,
                                    flag: None,
                                },
                            ),
                            Err(_) => play,
                        };
                        println!("cutscene playback: {who} {action}: {play:?}");
                        let mut next =
                            ActiveGesture::new(clip, bone_map, 0.0, looping).with_playback(&play);
                        // A movement clip the action cuts into starts at once,
                        // with no fade from the pose before it.
                        // A walk, and a vehicle's flight, end where they took
                        // the actor and hold there: a landed ship eased back
                        // into its folder's hover idle.
                        let movement =
                            action.contains(".movement.") || action.starts_with("vehicle.");
                        next.holds = movement && !looping;
                        next.origin = Some(mark);
                        let cut = play.cut && movement;
                        if cut {
                            next.blend = Some(0.0);
                            next.weight = 1.0;
                        }
                        if queued {
                            body.cutscene_anim.enqueue(next);
                        } else {
                            body.cutscene_anim.play(next);
                        }
                        if cut && !queued {
                            body.cutscene_anim.outgoing = None;
                            body.cutscene_anim.snapshot = None;
                            body.cutscene_anim.capture = false;
                        }
                    }
                }
            }
            swtor_story::cutscene::CutsceneEvent::SetPosture {
                target,
                posture,
                snap,
                play,
            } => {
                let Some(area) = area.as_deref() else {
                    continue;
                };
                let Some(entity) = find_target(
                    &target,
                    cutscene.primary_npc,
                    &cutscene.spawned_cast,
                    &preload.companion_entities,
                    &actors,
                ) else {
                    continue;
                };
                if let Ok((_, mut body, _, _, _)) = actors.get_mut(entity) {
                    let who = body.spawner.clone().unwrap_or_else(|| "player".into());
                    // "Normal" is the dialogue idle, the pose the gestures
                    // start and end in. A body without one stands normally.
                    let action = match posture {
                        swtor_story::cutscene::Posture::Normal => DIALOGUE_IDLE.to_string(),
                        swtor_story::cutscene::Posture::Clip(name) => name,
                    };
                    let folder = body.set.folder.clone();
                    let skeleton = body.set.skeleton.clone();
                    let mut local_names = None;
                    let names_ref = builder
                        .as_deref_mut()
                        .map(|b| &mut b.clip_names)
                        .unwrap_or(&mut local_names);
                    if let Some((clip, bone_map)) = load_gesture_clip(
                        &mut gestures,
                        &area.install,
                        names_ref,
                        &folder,
                        &skeleton,
                        &action,
                    ) {
                        let msg = format!(
                            "cutscene posture: {who} ({folder}) -> {action} ({:.1} s{})",
                            clip.length,
                            if snap { ", snapped" } else { "" }
                        );
                        println!("{msg}");
                        g.log.push(msg);
                        body.cutscene_anim.set_posture(clip, bone_map, snap, &play);
                    }
                }
            }
            swtor_story::cutscene::CutsceneEvent::EquipWeapon { target, weapon } => {
                let Some(entity) = find_target(
                    &target,
                    cutscene.primary_npc,
                    &cutscene.spawned_cast,
                    &preload.companion_entities,
                    &actors,
                ) else {
                    continue;
                };
                if let Ok((_, mut body, _, _, _)) = actors.get_mut(entity) {
                    let who = body.spawner.clone().unwrap_or_else(|| "player".into());
                    let (drawn, name) = match &weapon {
                        swtor_story::cutscene::Weapon::None => (false, "none".to_string()),
                        swtor_story::cutscene::Weapon::Drawn(Some(name)) => (true, name.clone()),
                        swtor_story::cutscene::Weapon::Drawn(None) => {
                            (true, "its weapon".to_string())
                        }
                    };
                    // A record can name a melee item and a ranged item. The
                    // action chooses which one is in hand.
                    // Put away, a weapon stays on its hip or back
                    // (`holster_weapons` moves it there).
                    let (show_melee, show_ranged) = if !drawn {
                        let melee = !body.melee_pieces.is_empty();
                        (melee, !melee)
                    } else {
                        match weapon_kind(&name) {
                            WeaponKind::Melee => (true, false),
                            WeaponKind::Ranged => (false, true),
                            // A bare `true` draws whichever the record gives,
                            // and the melee item wins when it gives both.
                            WeaponKind::Any => {
                                let melee = !body.melee_pieces.is_empty();
                                (melee, !melee)
                            }
                        }
                    };
                    let changed = body.weapon_drawn != drawn;
                    body.weapon_drawn = drawn;
                    for piece in &body.melee_pieces {
                        commands.entity(*piece).try_insert(if show_melee {
                            Visibility::Inherited
                        } else {
                            Visibility::Hidden
                        });
                    }
                    for piece in &body.ranged_pieces {
                        commands.entity(*piece).try_insert(if show_ranged {
                            Visibility::Inherited
                        } else {
                            Visibility::Hidden
                        });
                    }
                    let count = body.melee_pieces.len() + body.ranged_pieces.len();
                    let msg = format!(
                        "cutscene weapon: {who} -> {name} ({count} piece{}{})",
                        if count == 1 { "" } else { "s" },
                        if changed { "" } else { ", already so" }
                    );
                    println!("{msg}");
                    g.log.push(msg);
                }
            }
            swtor_story::cutscene::CutsceneEvent::HideHelmet { target, hidden } => {
                let Some(entity) = find_target(
                    &target,
                    cutscene.primary_npc,
                    &cutscene.spawned_cast,
                    &preload.companion_entities,
                    &actors,
                ) else {
                    continue;
                };
                if let Ok((_, mut body, _, _, _)) = actors.get_mut(entity) {
                    let who = body.spawner.clone().unwrap_or_else(|| "player".into());
                    // A look with no head part has only the helmet where a head
                    // would be, so hiding it would leave a hole.
                    let hide = hidden && !body.head_pieces.is_empty();
                    let changed = body.helmet_hidden != hide;
                    body.helmet_hidden = hide;
                    for piece in &body.helmet_pieces {
                        commands.entity(*piece).try_insert(if hide {
                            Visibility::Hidden
                        } else {
                            Visibility::Inherited
                        });
                    }
                    // That showed or hid every detail level of the helmet.
                    commands
                        .entity(entity)
                        .entry::<SkinnedBodyLods>()
                        .and_modify(move |mut lods| lods.refresh(hide));
                    let msg = format!(
                        "cutscene helmet: {who} -> {} ({} piece{}{}{})",
                        if hide { "hidden" } else { "shown" },
                        body.helmet_pieces.len(),
                        if body.helmet_pieces.len() == 1 {
                            ""
                        } else {
                            "s"
                        },
                        if changed { "" } else { ", already so" },
                        if hidden && body.head_pieces.is_empty() {
                            ", no bare head, kept"
                        } else {
                            ""
                        }
                    );
                    println!("{msg}");
                    g.log.push(msg);
                }
            }
            swtor_story::cutscene::CutsceneEvent::LookAt { target, look_at } => {
                let Some(entity) = find_target(
                    &target,
                    cutscene.primary_npc,
                    &cutscene.spawned_cast,
                    &preload.companion_entities,
                    &actors,
                ) else {
                    continue;
                };
                let resolved = match look_at {
                    swtor_story::cutscene::LookAtTarget::Off => None,
                    swtor_story::cutscene::LookAtTarget::Actor(ref whom) => find_target(
                        whom,
                        cutscene.primary_npc,
                        &cutscene.spawned_cast,
                        &preload.companion_entities,
                        &actors,
                    ),
                };
                if let Ok((_, mut body, _, _, _)) = actors.get_mut(entity) {
                    body.look_at_target = Some(resolved);
                }
            }
            swtor_story::cutscene::CutsceneEvent::HideActor { target, hidden } => {
                let entity = find_target(
                    &target,
                    cutscene.primary_npc,
                    &cutscene.spawned_cast,
                    &preload.companion_entities,
                    &actors,
                );
                if let Some(entity) = entity {
                    if hidden {
                        cutscene.scene_hidden.insert(entity);
                    } else {
                        cutscene.scene_hidden.remove(&entity);
                    }
                }
                if let Some(entity) = entity
                    && actors.get(entity).is_err()
                {
                    // A temporary cast actor not flushed yet.
                    commands.entity(entity).try_insert(if hidden {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    });
                } else if let Some(entity) = entity
                    && let Ok((_, body, _, transform, mut vis)) = actors.get_mut(entity)
                {
                    cutscene
                        .saved_npcs
                        .entry(entity)
                        .or_insert((*transform, *vis));
                    println!(
                        "cutscene {}: {}",
                        if hidden { "hide" } else { "show" },
                        body.spawner.as_deref().unwrap_or("player")
                    );
                    *vis = if hidden {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    };
                    // Weapons hang on the hands from outside the body, so
                    // they go with it: the two Masters' sabers stayed lit on
                    // the deck after the scene hid the Masters.
                    let melee = !body.melee_pieces.is_empty();
                    for piece in &body.melee_pieces {
                        commands.entity(*piece).try_insert(if hidden {
                            Visibility::Hidden
                        } else {
                            Visibility::Inherited
                        });
                    }
                    for piece in &body.ranged_pieces {
                        commands.entity(*piece).try_insert(if hidden || melee {
                            Visibility::Hidden
                        } else {
                            Visibility::Inherited
                        });
                    }
                }
            }
            swtor_story::cutscene::CutsceneEvent::Fade { to_black, seconds } => {
                let kind = if to_black { "to black" } else { "from black" };
                let msg = format!("cutscene fade: {kind} ({seconds:.2} s)");
                println!("{msg}");
                g.log.push(msg);
            }
            swtor_story::cutscene::CutsceneEvent::Overlay {
                screen,
                overlay,
                on,
                seconds,
            } => {
                let msg = format!(
                    "cutscene overlay: {} {screen} ({seconds:.2} s){}",
                    if on { "in" } else { "out" },
                    overlay
                        .as_ref()
                        .map_or(" - no such screen".to_string(), |o| format!(
                            " = bwaui_overlay_{}",
                            o.swf
                        ))
                );
                println!("{msg}");
                g.log.push(msg);
                if let Some(overlay) = overlay {
                    g.overlay_requests.push(viewer::OverlayRequest {
                        overlay,
                        on,
                        seconds,
                    });
                }
            }
            swtor_story::cutscene::CutsceneEvent::PlayMusic { cue } => {
                music.pending_cue = Some(cue);
            }
            swtor_story::cutscene::CutsceneEvent::CameraShake {
                preset,
                intensity,
                duration,
            } => {
                g.log.push(format!(
                    "cutscene camera shake: {preset} ({intensity:.2}, {duration:.2} s)"
                ));
                cutscene.shakes.push((intensity, duration));
            }
            swtor_story::cutscene::CutsceneEvent::ScaleActor { target, scale } => {
                let entity = find_target(
                    &target,
                    cutscene.primary_npc,
                    &cutscene.spawned_cast,
                    &preload.companion_entities,
                    &actors,
                );
                println!(
                    "cutscene scale: {target:?} -> {scale} ({})",
                    if entity.is_some() { "found" } else { "missing" }
                );
                if let Some(entity) = entity
                    && let Ok((_, _, _, mut transform, vis)) = actors.get_mut(entity)
                {
                    let saved = *cutscene
                        .saved_npcs
                        .entry(entity)
                        .or_insert((*transform, *vis));
                    transform.scale = saved.0.scale * scale;
                } else if let Some(entity) = entity {
                    // A cast actor dressed this frame: its transform is not
                    // there to read yet, so the size goes on once it is, and
                    // its saved size is its spawned life size (a cast actor is
                    // despawned at the end, never restored), so later lines
                    // scale from that rather than from the size set here.
                    cutscene
                        .saved_npcs
                        .entry(entity)
                        .or_insert((Transform::IDENTITY, Visibility::Inherited));
                    commands.entity(entity).queue(move |mut e: EntityWorldMut| {
                        if let Some(mut t) = e.get_mut::<Transform>() {
                            t.scale = Vec3::splat(scale);
                        }
                    });
                }
            }
            swtor_story::cutscene::CutsceneEvent::Appearance { target, script } => {
                let (Some(area), Some(catalog)) = (area.as_deref(), shared_catalog.as_deref())
                else {
                    continue;
                };
                let Ok(fields) = catalog.0.fields_by_name(&area.install, &script) else {
                    continue;
                };
                let parsed = fmt_swtor::gom::epp::read(&fields.fields);
                let at = match &target {
                    swtor_story::cutscene::ActorTarget::Player => cutscene
                        .player_pose
                        .map(|p| Vec3::from(p.position) + Vec3::Y),
                    other => find_target(
                        other,
                        cutscene.primary_npc,
                        &cutscene.spawned_cast,
                        &preload.companion_entities,
                        &actors,
                    )
                    .and_then(|e| actors.get(e).ok())
                    .map(|(_, _, _, tr, _)| tr.translation + Vec3::Y),
                };
                for fx in &parsed.effects {
                    // A sound dummy has no effect graph of its own: it plays
                    // as an effect that holds only its sound node, with the
                    // dummy's distances, delays and stop event.
                    let spec = if swtor_world::sfx::is_sound_dummy(&fx.fx) {
                        swtor_combat_data::fx::resolve_sound_dummy(
                            &area.install,
                            &fx.fx,
                            false,
                            &fx.params,
                        )
                    } else {
                        swtor_combat_data::fx::resolve_with_params(
                            &area.install,
                            &fx.fx,
                            false,
                            &fx.params,
                        )
                    };
                    let placed = match (at, spec) {
                        (Some(at), Some(spec)) => Some((spec, at)),
                        (None, Some(spec)) if swtor_world::sfx::is_sound_dummy(&fx.fx) => {
                            Some((unplaced_sound(spec), Vec3::ZERO))
                        }
                        _ => None,
                    };
                    if let Some((spec, at)) = placed {
                        let effect = viewer_bodies::fx::spawn_world_fx(&mut commands, spec, at);
                        cutscene
                            .effects
                            .push((format!("{target:?}|{script}"), effect));
                    }
                }
                for shake in &parsed.camera_shakes {
                    cutscene.shakes.push((shake.magnitude, shake.duration));
                }
            }
            swtor_story::cutscene::CutsceneEvent::HologramMode {
                target,
                enabled,
                ghost,
            } => {
                if let Some(entity) = find_target(
                    &target,
                    cutscene.primary_npc,
                    &cutscene.spawned_cast,
                    &preload.companion_entities,
                    &actors,
                ) {
                    let is_force_ghost = ghost
                        || g.talk.as_ref().is_some_and(|t| {
                            t.walk
                                .at
                                .and_then(|id| t.walk.conversation.node(id))
                                .and_then(|n| n.holocom_scale.as_deref())
                                .is_some_and(|s| s.to_ascii_lowercase().contains("ghost"))
                                || t.name.to_ascii_lowercase().contains("ghost")
                        });
                    if enabled {
                        if is_force_ghost {
                            commands
                                .entity(entity)
                                .insert(viewer::force_ghost::ForceGhostActor);
                        } else {
                            commands
                                .entity(entity)
                                .insert(viewer::hologram::HologramActor);
                        }
                    } else {
                        commands
                            .entity(entity)
                            .remove::<viewer::hologram::HologramActor>()
                            .remove::<viewer::force_ghost::ForceGhostActor>();
                    }
                }
                let msg = format!(
                    "cutscene hologram: {target:?} -> {enabled} (actor {})",
                    if find_target(
                        &target,
                        cutscene.primary_npc,
                        &cutscene.spawned_cast,
                        &preload.companion_entities,
                        &actors,
                    )
                    .is_some()
                    {
                        "found"
                    } else {
                        "missing"
                    }
                );
                println!("{msg}");
                g.log.push(msg);
            }
            swtor_story::cutscene::CutsceneEvent::Lighting(change) => {
                use swtor_story::cutscene::LightingChange;
                let light = &mut cutscene.lighting;
                match change {
                    LightingChange::Css {
                        enabled,
                        key_direction,
                        key_color,
                        ambient_direction,
                        ambient_color,
                        environment_intensity,
                    } => {
                        light.css = enabled;
                        if enabled {
                            light.key_direction = key_direction.or(light.key_direction);
                            light.key_color = key_color.or(light.key_color);
                            light.ambient_direction = ambient_direction.or(light.ambient_direction);
                            light.ambient_color = ambient_color.or(light.ambient_color);
                            light.environment_intensity =
                                environment_intensity.or(light.environment_intensity);
                        }
                    }
                    LightingChange::Auto { enabled } => light.auto_off = !enabled,
                    LightingChange::AutoAdjust {
                        horizontal_deg,
                        vertical_deg,
                        intensity,
                    } => light.auto_adjust = Some(([horizontal_deg, vertical_deg], intensity)),
                }
            }
            swtor_story::cutscene::CutsceneEvent::ClothSimulation { enabled } => {
                cutscene.cloth_off = !enabled;
            }
            swtor_story::cutscene::CutsceneEvent::PlaceableState {
                target,
                state,
                queued,
            } => {
                let who = format!("{target:?}");
                g.log.push(format!(
                    "cutscene placeable state: {who} -> {state}{}",
                    if queued { " (queued)" } else { "" }
                ));
                cutscene.placeable_states.retain(|(w, _)| *w != who);
                cutscene.placeable_states.push((who, state));
            }
            swtor_story::cutscene::CutsceneEvent::PlaceablePiece {
                record,
                piece,
                shown,
            } => piece_effects.set(g.scene.open(), record, piece, shown),
            swtor_story::cutscene::CutsceneEvent::DynGroupVisible {
                target,
                group,
                visible,
            } => {
                let key = if group.is_empty() {
                    format!("{target:?}")
                } else {
                    group
                };
                // A group the scene names by its actor hides that actor's
                // body; a named group is kept for the placeables it covers.
                if let Some(entity) = find_target(
                    &target,
                    cutscene.primary_npc,
                    &cutscene.spawned_cast,
                    &preload.companion_entities,
                    &actors,
                ) && let Ok((_, _, _, transform, mut vis)) = actors.get_mut(entity)
                {
                    cutscene
                        .saved_npcs
                        .entry(entity)
                        .or_insert((*transform, *vis));
                    *vis = if visible {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    };
                }
                cutscene.hidden_dyn_groups.retain(|g| *g != key);
                if !visible {
                    cutscene.hidden_dyn_groups.push(key);
                }
            }
            swtor_story::cutscene::CutsceneEvent::Foley { target, on } => {
                let who = format!("{target:?}");
                cutscene.foley_off.retain(|w| *w != who);
                if !on {
                    cutscene.foley_off.push(who);
                }
            }
        }
    }
    steps.mark("events");
    // A personal holocom call holds its caller's projection on the stage's
    // `NPC1`, at the mark's size, every frame: a caller still being dressed
    // when the call opened is put there once dressed.
    if let Some(h) = g
        .talk
        .as_ref()
        .and_then(|t| t.director.as_ref())
        .and_then(|d| d.holocall.as_ref())
        && let Some(pose) = h.caller_pose
        && let Some(entity) = find_target(
            &h.caller,
            cutscene.primary_npc,
            &cutscene.spawned_cast,
            &preload.companion_entities,
            &actors,
        )
        && let Ok((_, _, _, mut transform, _)) = actors.get_mut(entity)
    {
        let at = Vec3::from(pose.position);
        let turn = Quat::from_rotation_y(pose.model_yaw());
        let size = Vec3::splat(h.caller_scale);
        if transform.translation.distance(at) > 1e-3
            || transform.scale.distance(size) > 1e-4
            || transform.rotation.angle_between(turn) > 1e-3
        {
            transform.translation = at;
            transform.rotation = turn;
            transform.scale = size;
        }
    }
    // A held walk lets go when its actor ends the frame on a mark other
    // than the one the walk began from.
    let mut last: Vec<(Option<Entity>, Vec3)> = Vec::new();
    for (who, at) in placed_now {
        last.retain(|(w, _)| *w != who);
        last.push((who, at));
    }
    for (who, at) in last {
        for (entity, mut body, sim, _, _) in actors.iter_mut() {
            let is = match who {
                None => sim.is_some_and(|b| b.0 == PLAYER),
                Some(e) => e == entity,
            };
            let away = body
                .cutscene_anim
                .gesture
                .as_ref()
                .and_then(|g| g.origin)
                .is_some_and(|o| o.distance(at) > 0.5);
            if is && away {
                release_held_walk(&mut body.cutscene_anim);
            }
        }
    }
}

/// Whether the event starts something that the scene then leaves to itself,
/// such as a sound or an effect. In a scene that stands still it would be over
/// before anybody sees or hears it.
fn runs_by_itself(event: &swtor_story::cutscene::CutsceneEvent) -> bool {
    use swtor_story::cutscene::CutsceneEvent;
    matches!(
        event,
        CutsceneEvent::Sound { .. }
            | CutsceneEvent::Effect { .. }
            | CutsceneEvent::Appearance { .. }
            | CutsceneEvent::PlayMusic { .. }
            | CutsceneEvent::CameraShake { .. }
    )
}

/// Keys and pad buttons while a conversation is open: 1-9 pick directly, the
/// arrows move the focus and Enter/Space pick it. The D-pad (or the left stick,
/// which the HUD reads) lights a reply and A picks the lit one. Space also skips
/// a line with no choices. `pad` holds the gamepad presses that belong to the
/// conversation (`openhero_state::PadFrame`). It is empty while a menu above the
/// conversation has the gamepad. Answers whether Escape or B/Menu closes the
/// conversation.
pub fn talk_input(t: &mut Talk, keys: &ButtonInput<KeyCode>, pad: &[PadButton]) -> bool {
    const DIGITS: [KeyCode; 9] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    // The player cannot see yet what these would skip.
    if t.held {
        return false;
    }
    let mut closed = keys.just_pressed(KeyCode::Escape);
    if t.wheel_visible() {
        let count = t.walk.options_for(&t.class, t.female).len();
        let mut step = 0isize;
        if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::ArrowLeft) {
            step -= 1;
        }
        if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::ArrowRight) {
            step += 1;
        }
        let mut pick = DIGITS.iter().position(|k| keys.just_pressed(*k));
        if keys.just_pressed(KeyCode::Enter)
            || keys.just_pressed(KeyCode::NumpadEnter)
            || keys.just_pressed(KeyCode::Space)
        {
            pick = pick.or(Some(t.selected));
        }
        for b in pad {
            match b {
                PadButton::DPadUp | PadButton::DPadLeft => t.light_next(-1),
                PadButton::DPadDown | PadButton::DPadRight => t.light_next(1),
                PadButton::South => pick = pick.or(t.lit()),
                PadButton::East | PadButton::Start => closed = true,
                _ => {}
            }
        }
        if count > 0 {
            t.selected = (t.selected as isize + step).rem_euclid(count as isize) as usize;
        }
        if let Some(i) = pick
            && t.walk.pick_for(&t.class, t.female, i)
        {
            t.walk.skip_silent_routing(&t.class, t.female);
            t.selected = 0;
        }
    } else {
        let mut next = keys.just_pressed(KeyCode::Space);
        for b in pad {
            match b {
                PadButton::South => next = true,
                PadButton::East | PadButton::Start => closed = true,
                _ => {}
            }
        }
        if next && !t.walk.ended() {
            if t.walk.is_choice_for(&t.class, t.female) {
                // On a choice node whose NPC line is still playing, Space
                // skips straight to the end of the line so the reaction shot
                // and dialogue wheel appear immediately.
                if let Some(director) = t.director.as_mut() {
                    let _ = director.skip_to_end();
                }
                t.stop_voice = true;
            } else {
                t.walk.pick_for(&t.class, t.female, 0);
                t.walk.skip_silent_routing(&t.class, t.female);
                t.selected = 0;
            }
        }
    }
    closed
}

/// Moves a clip's start on by `late` seconds of the scene, at its own
/// speed, for an action applied after it came (its actor was dressed late):
/// the clip then shows where the scene would have it by now. A held frame
/// stays put; a clip running backwards goes back, not below its start.
fn start_late(play: &mut swtor_story::cutscene::Playback, late: f32) {
    if late <= 0.05 || play.freeze {
        return;
    }
    let into = late * play.speed;
    play.start = if play.backwards {
        (play.start - into).max(0.0)
    } else {
        play.start + into
    };
}

#[cfg(test)]
mod tests {
    use super::{
        EncounterPerson, VOICE_OVERRUN_LIMIT_S, encounter_body, mark_place, pick_spawner_entity,
        reachable_cast, scene_sound, start_late, voice_holds_line,
    };
    use bevy::prelude::{Entity, Vec3};
    use swtor_story::cutscene::Playback;

    /// A conversation with one node that is open and set up. Its scene plays a
    /// sound at once and ends after two seconds.
    fn open_scene() -> super::Talk {
        use fmt_swtor::cnv::{Conversation, Keyframe, Node, Timeline, TimelineAction};
        let key = |time: f32, kind: &str, arg: &str| Keyframe {
            time,
            actions: vec![TimelineAction {
                kind: kind.into(),
                arg: arg.into(),
                actor: 0,
                params: String::new(),
                flag: None,
            }],
        };
        let node = Node {
            id: 1,
            line: Some(("str.cnv.test".into(), 5)),
            timelines: vec![Timeline {
                keyframes: vec![
                    key(0.0, "Play SFX", "Play_door"),
                    key(0.0, "Fade to Black", "0.0"),
                    key(2.0, "Fade from Black", "1.0"),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let pose = swtor_story::cutscene::ActorPose {
            position: [0.0; 3],
            facing: [0.0, 0.0, 1.0],
        };
        super::Talk {
            walk: viewer::talk::Walk::new(
                Conversation {
                    nodes: vec![node],
                    root: vec![1],
                    ..Default::default()
                },
                1,
            ),
            selected: 0,
            lit_at: None,
            name: "cnv.test".into(),
            bank: None,
            voiced: None,
            voice: Default::default(),
            unvoiced: 0.0,
            stop_voice: false,
            speakers: Default::default(),
            speaker_fqns: Default::default(),
            lines: Default::default(),
            wheel_lines: Default::default(),
            generic: Default::default(),
            generic_bank: None,
            class: "jedi_knight".into(),
            female: false,
            director: Some(swtor_story::cutscene::Director::new(
                Default::default(),
                vec![],
                pose,
                pose,
                None,
            )),
            film: None,
            shot: None,
            framed: None,
            npc: None,
            npc_position: None,
            faced: None,
            held: false,
        }
    }

    fn scene_world(talk: super::Talk) -> super::World {
        use super::*;
        let mut world = World::new();
        world.init_resource::<Time>();
        let mut game = openhero_state::new_game(false);
        let name = talk.name.clone();
        game.talk = Some(talk);
        world.insert_resource(game);
        world.insert_resource(CutsceneState {
            active: true,
            conversation: name,
            ..default()
        });
        world.init_resource::<Walk>();
        world.init_resource::<AreaStages>();
        world.init_resource::<viewer_bodies::fx::FxSoundQueue>();
        world.init_resource::<piece_effects::PieceEffects>();
        world.init_resource::<GestureCache>();
        world.init_resource::<CutscenePreloadState>();
        world.init_resource::<viewer_bodies::PreloadedFaceLines>();
        world.init_resource::<MusicPlayer>();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<viewer_music::sfx::ScaledAudio>>();
        world.init_resource::<Assets<voice::VoiceAudio>>();
        world.init_resource::<VoiceDecodeState>();
        world
    }

    /// Plays some frames of 50 ms and answers the sounds they started.
    fn play(
        world: &mut super::World,
        schedule: &mut bevy::ecs::schedule::Schedule,
        frames: usize,
    ) -> Vec<String> {
        for _ in 0..frames {
            world
                .resource_mut::<super::Time>()
                .advance_by(std::time::Duration::from_millis(50));
            schedule.run(world);
        }
        let mut sounds = world.resource_mut::<viewer_bodies::fx::FxSoundQueue>();
        sounds.0.drain(..).map(|sound| sound.start_event).collect()
    }

    /// The loading screen hides the scene, so it must not go on meanwhile.
    #[test]
    fn a_scene_behind_the_loading_screen_waits_at_its_first_moment() {
        let mut world = scene_world(super::Talk {
            held: true,
            ..open_scene()
        });
        let mut schedule = bevy::ecs::schedule::Schedule::default();
        schedule.add_systems(super::film);
        let scene = |world: &super::World| {
            let clock = world.resource::<super::CutsceneState>().clock;
            let talk = world.resource::<super::Game>().talk.as_ref().unwrap();
            let director = talk.director.as_ref().unwrap();
            (clock, director.node_time, director.fade.alpha)
        };
        assert!(play(&mut world, &mut schedule, 100).is_empty());
        assert_eq!(
            scene(&world),
            (0.0, 0.0, 1.0),
            "the first picture is there, and no time went by"
        );

        let mut game = world.resource_mut::<super::Game>();
        game.talk.as_mut().unwrap().held = false;
        assert_eq!(play(&mut world, &mut schedule, 1), ["Play_door"]);
        assert!(play(&mut world, &mut schedule, 9).is_empty());
        let (clock, node_time, alpha) = scene(&world);
        assert!((clock - 0.5).abs() < 1e-3 && (node_time - 0.5).abs() < 1e-3);
        assert_eq!(alpha, 1.0);
    }

    #[test]
    fn a_line_behind_the_loading_screen_is_neither_heard_nor_skipped() {
        use super::*;
        bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let mut talk = Talk {
            held: true,
            ..open_scene()
        };
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::Space);
        keys.press(KeyCode::Escape);
        assert!(!talk_input(
            &mut talk,
            &keys,
            &[PadButton::South, PadButton::East]
        ));
        assert_eq!(talk.walk.at, Some(1));

        // The line is decoded already.
        talk.voiced = Some(1);
        talk.voice.node = Some(1);
        talk.voice.playing = true;
        let mut world = scene_world(talk);
        world.resource_mut::<VoiceDecodeState>().pending = Some((
            1,
            bevy::tasks::AsyncComputeTaskPool::get()
                .spawn(async { Ok((vec![0; 8], Default::default())) }),
        ));
        let mut schedule = bevy::ecs::schedule::Schedule::default();
        schedule.add_systems(speak);
        let heard = |world: &mut World| {
            let mut lines = world.query::<&VoiceLineAudio>();
            lines.iter(world).count()
        };
        std::thread::sleep(std::time::Duration::from_millis(20));
        play(&mut world, &mut schedule, 20);
        assert_eq!(heard(&mut world), 0);
        world.resource_mut::<Game>().talk.as_mut().unwrap().held = false;
        for _ in 0..200 {
            play(&mut world, &mut schedule, 1);
            if heard(&mut world) > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(heard(&mut world), 1);

        // Now the player can skip it, or close the conversation.
        let mut game = world.resource_mut::<Game>();
        let talk = game.talk.as_mut().unwrap();
        assert!(talk_input(talk, &keys, &[]));
        assert!(talk.walk.ended());
    }

    #[test]
    fn pick_spawner_entity_disambiguates_shared_encounter_slots_by_position() {
        // In the Esseles lounge, `enc_asara_initial` places Ambassador Asara in
        // slot A and six passengers in slots B..G under the same spawner name.
        let passenger_b = Entity::from_bits(10);
        let passenger_c = Entity::from_bits(11);
        let asara_slot_a = Entity::from_bits(12);
        let candidates = vec![
            (passenger_b, Vec3::new(-78.6, -50.0, 105.3)),
            (passenger_c, Vec3::new(-82.0, -50.0, 109.0)),
            (asara_slot_a, Vec3::new(-84.6, -49.9, 120.5)),
        ];

        // Even when another passenger appears first in entity iteration order,
        // matching against Asara's spawner position selects Asara.
        let picked = pick_spawner_entity(
            candidates.iter().copied(),
            Some(Vec3::new(-84.6, -49.9, 120.5)),
        );
        assert_eq!(picked, Some(asara_slot_a));

        // Without a position hint, falls back to the first matching candidate.
        assert_eq!(
            pick_spawner_entity(candidates.iter().copied(), None),
            Some(passenger_b)
        );
    }

    #[test]
    fn an_effect_on_someone_without_a_body_faces_as_their_mark_does() {
        let pose = swtor_story::cutscene::ActorPose {
            position: [1.0, 2.0, 3.0],
            facing: [1.0, 0.0, 0.0],
        };
        let place = mark_place(&pose);
        assert_eq!(place.translation, Vec3::new(1.0, 2.0, 3.0));
        // A model faces +Z before it is turned.
        assert!((place.rotation * Vec3::Z - Vec3::X).length() < 1e-5);
    }

    /// The bridge of the Esseles as First Officer Haken's first scene finds
    /// it: an encounter's four people, all under the encounter's name.
    fn bridge() -> Vec<EncounterPerson<u32>> {
        [
            (1, "npc.test.first_officer_haken", 0.0),
            (2, "npc.test.navigator_plex", 2.0),
            (3, "npc.test.communications_officer_raste", 4.0),
            (4, "npc.test.captain_tyrus_dead", 6.0),
        ]
        .map(|(body, record, x)| EncounterPerson {
            body,
            record: record.into(),
            encounter: "enc.test.haken_intro_initial".into(),
            at: Vec3::new(x, 0.0, 0.0),
            present: true,
        })
        .into()
    }

    const HERE: Option<&str> = Some("enc.test.haken_intro_initial");
    const RASTE: &str = "npc.test.communications_officer_raste";

    #[test]
    fn a_scene_casts_the_encounters_own_people() {
        let people = bridge();
        let find = |who: &str| encounter_body(who, &people, HERE, &[1], Vec3::ZERO);
        assert_eq!(find(RASTE), Some(3));
        assert_eq!(find("NPC.Test.Navigator_Plex"), Some(2));
        assert_eq!(find("npc.test.captain_tyrus_dead"), Some(4));
        // Neither the main NPC nor one who already has a part is given two.
        assert_eq!(find("npc.test.first_officer_haken"), None);
        // Someone the encounter does not place gets a body of the scene's.
        assert_eq!(find("npc.test.ambassador_asara"), None);
    }

    #[test]
    fn a_scene_casts_nobody_who_is_dead_or_away() {
        let mut people = bridge();
        people[2].present = false;
        // The same officer stands nearer by, for a later part of the story.
        people.push(EncounterPerson {
            body: 9,
            record: RASTE.into(),
            encounter: "enc.test.haken_final".into(),
            at: Vec3::ZERO,
            present: true,
        });
        assert_eq!(encounter_body(RASTE, &people, HERE, &[1], Vec3::ZERO), None);
        people[2].present = true;
        assert_eq!(
            encounter_body(RASTE, &people, HERE, &[1], Vec3::ZERO),
            Some(3)
        );
        // With no main NPC of an encounter, the nearest one plays the part.
        assert_eq!(
            encounter_body(RASTE, &people, None, &[], Vec3::ZERO),
            Some(9)
        );
    }

    #[test]
    fn everyone_in_a_scene_finds_the_same_encounter_body() {
        // The area's bodies go by the encounter's name, and the scene keeps
        // the one it cast under the record it plays. The face, the gestures
        // and the camera all ask `scene_body`.
        let enc = "enc_haken_intro_initial";
        let record = "enc.test.haken_intro_initial";
        let area = swtor_story::cutscene::AreaCast::new([(enc, record, false, true)]);
        let records = [RASTE.to_string()];
        let cast = swtor_story::cutscene::cast_names(&records);
        let bodies = [1, 2, 3, 4].map(|e| (enc, Some(record), e));
        assert_eq!(area.scene_body(RASTE, &cast, false, bodies, []), None);
        assert_eq!(
            area.scene_body(RASTE, &cast, false, bodies, [(RASTE, 3)]),
            Some(3)
        );
    }

    #[test]
    fn a_scenes_sounds_belong_to_the_scene() {
        let scene = Entity::from_bits(7);
        let start = scene_sound("Play_cine_custom_alarm", false, Some(scene));
        assert_eq!(start.owner, Some(scene));
        assert_eq!(start.stop_event, "Stop_cine_custom_alarm");
        // The scene's own stop ends only that sound, not all of the scene's.
        assert_eq!(
            scene_sound("Stop_cine_custom_alarm", true, Some(scene)).owner,
            None
        );
    }

    #[test]
    fn a_scene_dresses_only_the_cast_its_nodes_reach() {
        use fmt_swtor::cnv::{Conversation, Keyframe, Node, Timeline, TimelineAction};
        let acting = |actor: i64| Timeline {
            keyframes: vec![Keyframe {
                time: 0.0,
                actions: vec![TimelineAction {
                    kind: "Play Animation".into(),
                    arg: String::new(),
                    actor,
                    params: String::new(),
                    flag: None,
                }],
            }],
            ..Default::default()
        };
        let c = Conversation {
            nodes: vec![
                Node {
                    id: 738,
                    next: vec![118],
                    speaker: Some(1),
                    ..Default::default()
                },
                Node {
                    id: 118,
                    timelines: vec![acting(7)],
                    ..Default::default()
                },
                // Another chapter's scene, not reachable from 738.
                Node {
                    id: 564,
                    speaker: Some(2),
                    timelines: vec![acting(8)],
                    ..Default::default()
                },
            ],
            cast: vec![(7, "npc.x.t7".into()), (8, "npc.x.kira".into())],
            ..Default::default()
        };
        let speakers = [(1, "npc.x.Orgus".to_string()), (2, "npc.x.bela".into())]
            .into_iter()
            .collect();
        let reach = reachable_cast(&c, vec![738], &speakers);
        let mut got: Vec<_> = reach.into_iter().collect();
        got.sort();
        assert_eq!(got, ["npc.x.orgus", "npc.x.t7"]);
    }

    /// The installed game's Relnex and Flesh Raider corpse, walked with the
    /// texts a real conversation gets.
    #[test]
    fn live_single_replies_are_voiced_or_asked_for() {
        use super::{node_lines, note_missing_texts};
        use std::collections::HashMap;
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open the install");
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let read = |name: &str| {
            let (_, c) = catalog.find_conversation(&install, name).expect(name);
            let texts = node_lines(&install, &c, false);
            (c, texts)
        };
        type Read = (
            fmt_swtor::cnv::Conversation,
            (HashMap<i64, String>, HashMap<i64, String>),
        );
        let at = |(c, (lines, wheel_lines)): &Read, node: i64| {
            let mut walk = viewer::talk::Walk::new(c.clone(), node);
            note_missing_texts(&mut walk, lines, wheel_lines);
            walk
        };
        // Each silent reply, picked on its menu, goes on by itself to the line
        // that voices it.
        let relnex = &read("cnv.location.tython.world.early_lessons.relnex");
        for (menu, reply, voiced) in [
            (306, 327, 323),
            (326, 352, 323),
            (326, 354, 321),
            (326, 359, 331),
        ] {
            let picked = ["jedi_knight", "jedi_wizard"]
                .into_iter()
                .find_map(|class| {
                    let mut walk = at(relnex, menu);
                    assert!(walk.is_choice_for(class, false), "{menu} is a menu");
                    let options = walk.options_for(class, false);
                    let i = options.iter().position(|o| o.id == reply)?;
                    walk.pick_for(class, false, i).then_some((walk, class))
                });
            let (mut walk, class) = picked.unwrap_or_else(|| panic!("nobody can pick {reply}"));
            assert!(!walk.says_something(walk.node().unwrap()), "{reply}");
            walk.skip_silent_routing(class, false);
            // A silent node with a picture of its own passes by itself.
            while !walk.says_something(walk.node().expect("not the end")) {
                assert!(!walk.is_choice_for(class, false), "a menu after {reply}");
                walk.pick_for(class, false, 0);
                walk.skip_silent_routing(class, false);
            }
            eprintln!("relnex, {class}: {:?}", walk.entered);
            assert_eq!(walk.at, Some(voiced), "after {reply}");
        }
        // A prompt waits for the player.
        let corpse = read("cnv.location.tython.bronze.flesh_eating_baby.fleshraider_parent_corpse");
        let walk = at(&corpse, 1);
        assert!(walk.is_choice_for("jedi_wizard", false));
    }

    #[test]
    fn a_line_is_heard_to_its_end_past_its_track() {
        let voice = viewer::state::VoiceState {
            node: Some(103),
            playing: true,
            ..Default::default()
        };
        assert!(voice_holds_line(&voice, 103, 0.4));
        // Another node's voice, a voice done, or one that never ends.
        assert!(!voice_holds_line(&voice, 114, 0.4));
        let done = viewer::state::VoiceState {
            finished: Some(103),
            ..voice
        };
        assert!(!voice_holds_line(&done, 103, 0.4));
        assert!(!voice_holds_line(&voice, 103, VOICE_OVERRUN_LIMIT_S + 1.0));
    }

    #[test]
    fn a_late_clip_starts_as_far_in_as_the_scene_is() {
        let mut play = Playback {
            start: 7.0,
            speed: 0.5,
            ..Playback::default()
        };
        start_late(&mut play, 4.0);
        assert_eq!(play.start, 9.0, "4 s late at half speed is 2 s further in");
    }

    #[test]
    fn on_time_held_and_backwards_clips() {
        let mut on_time = Playback {
            start: 1.0,
            ..Playback::default()
        };
        start_late(&mut on_time, 0.0);
        assert_eq!(on_time.start, 1.0);

        let mut held = Playback {
            start: 2.0,
            freeze: true,
            ..Playback::default()
        };
        start_late(&mut held, 5.0);
        assert_eq!(held.start, 2.0, "a frozen frame is not moved");

        let mut back = Playback {
            start: 3.0,
            speed: 1.0,
            backwards: true,
            ..Playback::default()
        };
        start_late(&mut back, 5.0);
        assert_eq!(back.start, 0.0, "backwards stops at the clip's start");
    }

    #[test]
    fn companion_speaker_and_voice_entries_use_conversation_bank_path() {
        let conv = "cnv.location.player_ships.republic.jedi_knight.ship_droid_intro";
        let node_id = 12;
        let entries = fmt_swtor::cnv::voice_entries(conv, node_id, "jedi_knight", false);
        assert!(entries.iter().any(|e| {
            e == "cnv_location_player_ships_republic_jedi_knight_ship_droid_intro_12_m.wem"
        }));
        assert_eq!(
            fmt_swtor::cnv::voice_bank_path("en-us", conv),
            "/resources/en-us/bnk2/cnv_location_player_ships_republic_jedi_knight_ship_droid_intro.acb"
        );
    }
}

/// [`film`]'s steps' times, said in the log when the frame's filming took
/// more than 50 ms.
struct FilmSteps {
    started: std::time::Instant,
    last: std::time::Instant,
    parts: Vec<(&'static str, f64)>,
}

impl FilmSteps {
    fn new() -> Self {
        let now = std::time::Instant::now();
        Self {
            started: now,
            last: now,
            parts: Vec::new(),
        }
    }

    fn mark(&mut self, what: &'static str) {
        let now = std::time::Instant::now();
        self.parts
            .push((what, now.duration_since(self.last).as_secs_f64() * 1000.0));
        self.last = now;
    }
}

impl Drop for FilmSteps {
    fn drop(&mut self) {
        let ms = self.started.elapsed().as_secs_f64() * 1000.0;
        if ms > 50.0 {
            let parts: Vec<String> = self
                .parts
                .iter()
                .map(|(what, ms)| format!("{what} {ms:.0} ms"))
                .collect();
            info!("perf: film took {ms:.0} ms ({})", parts.join(", "));
        }
    }
}

/// One cutscene event's handling, said in the log when it took over 20 ms.
struct SlowEvent(std::time::Instant, String);

impl SlowEvent {
    fn new(event: &swtor_story::cutscene::CutsceneEvent) -> Self {
        let mut what = format!("{event:?}");
        what.truncate(160);
        Self(std::time::Instant::now(), what)
    }
}

impl Drop for SlowEvent {
    fn drop(&mut self) {
        let ms = self.0.elapsed().as_secs_f64() * 1000.0;
        if ms > 20.0 {
            info!("perf: cutscene event took {ms:.0} ms: {}", self.1);
        }
    }
}
