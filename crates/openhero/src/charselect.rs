//! The front end's character select, as SWTOR shows it: the game's own
//! `bwaui_character_select` movie (the character list, Play, Create,
//! Delete, the origin stories and the button bar) over the chosen
//! character standing aboard their class's ship.
//!
//! A run that names no area, story or other direct entry opens here instead
//! of the testing main menu (`OPENHERO_CHARSELECT=0` turns it off). Each
//! character is a file in the settings folder's `characters/`:
//!
//! ```text
//! name Vekra
//! class bounty_hunter
//! level 1
//! planet Hutta
//! look C:/.../characters/2.look
//! played 1765100000
//! ```
//!
//! Play starts the character's class story wearing their look; Create runs
//! the New Game flow (class, then the character creator), whose save adds
//! the character here ([`register_created`]); Delete removes the file.
//! Choosing a character on another class's ship restarts into that ship.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use flash_hud::Value;
use viewer::wheel_places::WheelSlot;

use crate::flash::Overlay;
use crate::{Game, MainCamera};

pub(crate) mod ahead;

pub(crate) use ahead::{being_dressed, dresses_for_select};

/// One playable class: its data key, how it is named, the area of its
/// ship, its origin-story icon (under `gfx/icons/larger/`), where its story
/// starts, and whether it is the Republic's.
pub(crate) use openhero_state::{CLASSES, ClassInfo, class_info};

/// Where a class's character stands in the front end, in Bevy metres, and
/// the way they face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Spot {
    pub at: Vec3,
    pub facing: Vec3,
}

/// The spots that were read, by class.
static SPOTS: Mutex<Option<std::collections::HashMap<&'static str, Option<Spot>>>> =
    Mutex::new(None);

/// A class's spot in the front end's "Character Selection" area, read once
/// from its room (`Char_Select_<room>`), by [`RIG_STAND`].
pub(crate) fn spot(class: &str) -> Option<Spot> {
    let info = CLASSES.iter().find(|c| c.key == class)?;
    let mut spots = SPOTS.lock().ok()?;
    let spots = spots.get_or_insert_with(Default::default);
    *spots.entry(info.key).or_insert_with(|| {
        let started = std::time::Instant::now();
        let spot = read_spot(info);
        eprintln!(
            "character select: {} stands at {:?} ({:.0} ms)",
            info.label,
            spot.map(|s| s.at),
            started.elapsed().as_secs_f32() * 1000.0
        );
        spot
    })
}

/// Where a character stands in the rig of lights a room has for them, from
/// its barrel in metres, and the way to the camera.
///
/// Each class room, and each hangar the character creator films in, holds
/// the same rig: a hidden barrel (`zak_item_container_barrel_01`) and the
/// lamps set up around it that light characters alone, a key (its ramp
/// `255_255_255.tiny`) and fills (`fill_000_000_100`). No class room says
/// where its character stands, but the creator's stages do: their mark is
/// 11.5 m to the barrel's right and 0.9 m before it, at its height, in both
/// hangars to within 5 cm. The same spot is where the class rooms' lamps
/// cross, over a block of floor put there for it in seven of the eight.
/// The way to the camera is the creator's too, from the mark to its first.
const RIG_STAND: Vec3 = Vec3::new(11.5, 0.0, 0.9);
const RIG_CAMERA: Vec3 = Vec3::new(-0.82, 0.0, -0.57);

fn read_spot(info: &ClassInfo) -> Option<Spot> {
    static AREA: std::sync::OnceLock<Option<(tor_vfs::Install, fmt_swtor::area::Area)>> =
        std::sync::OnceLock::new();
    let base = swtor_world::areas::area_folder(crate::ccs::FRONT_END_AREA);
    let (install, area) = AREA
        .get_or_init(|| {
            let install = tor_vfs::Install::open(&tor_vfs::Install::find()?).ok()?;
            let dat = install.read(&format!("{base}/area.dat"))?.ok()?;
            let area = fmt_swtor::area::read_area(&dat).ok()?;
            Some((install, area))
        })
        .as_ref()?;
    let assets = area.asset_map();
    let room = install
        .read(&format!("{base}/Char_Select_{}.dat", info.room))?
        .ok()?;
    let objects = fmt_swtor::area::read_room(&room).ok()?;
    let barrel = objects.iter().find(|o| {
        assets
            .get(&o.asset)
            .is_some_and(|a| a.ends_with("zak_item_container_barrel_01.gr2"))
    })?;
    let turn = viewer::model::placement_rotation(barrel.rotation().unwrap_or_default());
    Some(Spot {
        at: Vec3::from(barrel.position()?) * viewer::model::GR2_TO_METRES + turn * RIG_STAND,
        facing: (turn * RIG_CAMERA).with_y(0.0).normalize(),
    })
}

/// Character select's lens in the front end: its vertical field of view in
/// degrees. The data names none. It and the aim in [`frame`] are measured on
/// a screenshot of SWTOR's Jedi Knight, by the window, the steps and the rail
/// behind them, whose places are known.
const LENS: f32 = 21.0;

/// How high a body's head joint is when it has none to ask, in metres.
const TALL: f32 = 1.72;

/// The lens while character select stands in the front end, else 0, the
/// viewer's own.
pub(crate) fn lens() -> f32 {
    if active() && SHOWN_SPOT.lock().is_ok_and(|s| s.is_some()) {
        LENS
    } else {
        0.0
    }
}

/// Character select's depth of field. These are the game's own tuning values
/// for the screen, in units of ten metres.
pub(crate) fn focus() -> Option<swtor_prep::camera::Focus> {
    (lens() > 0.0).then(|| swtor_prep::camera::Focus::new(0.2, 2.0, 0.1, 0.35))
}

/// The room of the spot shown now, for its lighting. The front end's rooms lie
/// within the bounds of others spread over the whole area, so where the
/// character stands does not tell it.
pub(crate) fn shown_room() -> Option<String> {
    shown_spot()?;
    let class = viewer::run_env::var("OPENHERO_CLASS").ok()?;
    Some(room_of(&class))
}

/// The front end's room for characters of `class`.
fn room_of(class: &str) -> String {
    format!("Char_Select_{}", class_info(class).room)
}

/// The effects of the front end's room on show (the Knight's reactor, steam,
/// a holotable), played while it is: each rides an unseen marker turned and
/// scaled as the room places it.
pub(crate) fn room_effects(
    mut commands: Commands,
    parsed: Option<Res<crate::armory::ParsedAreaCache>>,
    install: Option<Res<viewer::SharedInstall>>,
    lighting: Option<Res<viewer_lighting::AreaLighting>>,
    transition: Option<Res<viewer_lighting::RoomTransition>>,
    ahead: Res<ahead::Ahead>,
    mut playing: Local<(Option<String>, Vec<(Entity, Entity)>)>,
) {
    let room = (active() || crate::ccs::active())
        .then(|| {
            let zone = transition.as_deref()?.active_zone?;
            Some(lighting.as_deref()?.zones.get(zone)?.zone.room.clone())
        })
        .flatten();
    if playing.0 == room {
        return;
    }
    let (Some(parsed), Some(install)) = (parsed, install) else {
        return;
    };
    for (marker, effect) in std::mem::take(&mut playing.1) {
        // Another area may have taken them already.
        if let Ok(mut e) = commands.get_entity(effect) {
            e.try_insert(viewer_bodies::fx::FxStopNow);
        }
        if let Ok(mut e) = commands.get_entity(marker) {
            e.try_despawn();
        }
    }
    let placed = room
        .as_deref()
        .map_or(vec![], |room| ahead.effects(&install.0, &parsed.0, room));
    for (fx, resolved) in placed {
        let marker = commands
            .spawn(
                Transform::from_translation(Vec3::from(fx.position))
                    .with_rotation(viewer::model::placement_rotation(fx.rotation))
                    .with_scale(Vec3::from(fx.scale)),
            )
            .id();
        let id = viewer_bodies::fx::actor_fx_id(&mut commands, marker, None);
        let effect = viewer_bodies::fx::spawn_room_fx(&mut commands, resolved, id);
        playing.1.push((marker, effect));
    }
    playing.0 = room;
}

/// The spot shown now (the selected character's class), when character
/// select stands in the front end.
static SHOWN_SPOT: Mutex<Option<Spot>> = Mutex::new(None);

fn shown_spot() -> Option<Spot> {
    SHOWN_SPOT.lock().ok().and_then(|spot| *spot)
}

/// How far the player has turned the character round, in millionths of a
/// radian. The mouse turns them by dragging (`cssDoRotate`), and a gamepad
/// with its right stick. So fine a unit loses nothing of a slow turn at a
/// high frame rate.
static TURN: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
const TURN_UNITS: f64 = 1_000_000.0;

/// How fast a fully tilted right stick turns the character, in radians a
/// second.
const STICK_TURN_SPEED: f32 = 2.5;

/// Turns the character by this many radians.
fn add_turn(radians: f64) {
    TURN.fetch_add((radians * TURN_UNITS).round() as i64, Ordering::Relaxed);
}

/// How far the character is turned, in radians within one whole turn.
fn player_turn() -> f32 {
    let radians = TURN.load(Ordering::Relaxed) as f64 / TURN_UNITS;
    radians.rem_euclid(std::f64::consts::TAU) as f32
}

/// How far the right stick turns the character in this time, in radians.
fn stick_turn(tilt: f32, seconds: f32) -> f64 {
    f64::from(tilt.clamp(-1.0, 1.0) * STICK_TURN_SPEED * seconds)
}

/// Turns the character with the right stick. A tilt to the right turns them
/// the same way as dragging to the right.
pub(crate) fn turn_with_stick(tilt: f32, seconds: f32) {
    if active() && tilt != 0.0 {
        add_turn(stick_turn(tilt, seconds));
    }
}

pub(crate) use swtor_world::loadout_slots::{
    Loadouts as LoadoutState, OPEN_LOADOUT_SLOTS, SECOND_STYLE_LEVEL, StyleRefusal,
};
pub(crate) use swtor_world::save::{MAX_LOADOUT_SLOTS, SavedLoadoutSlot as LoadoutSlot};

/// The loadouts and combat styles of the character played, or of a practice
/// session.
static LOADOUT_STATE: Mutex<Option<LoadoutState>> = Mutex::new(None);

/// Resolves `(loadout_key, discipline_key)` into `(loadout_idx, discipline_idx)`.
pub(crate) fn indices_for_keys(loadout_key: &str, discipline_key: &str) -> (usize, usize) {
    let li = input::options::LOADOUTS
        .iter()
        .position(|(k, _)| *k == loadout_key)
        .unwrap_or(0);
    let di = input::options::DISCIPLINES[li]
        .iter()
        .position(|d| d.key == discipline_key)
        .unwrap_or(0);
    (li, di)
}

/// A kit nothing else is known of: its own bar order, and no gear or outfit
/// to change into.
pub(crate) fn bare_kit(loadout: usize, discipline: usize, utilities: [u8; 8]) -> LoadoutSlot {
    let (loadout_key, discipline_key) = kit_keys(loadout, discipline);
    LoadoutSlot {
        slot: 1,
        name: "Loadout 1".to_string(),
        loadout_key,
        discipline_key,
        utilities,
        quickbar: Vec::new(),
        wheel: Vec::new(),
        gear: Vec::new(),
        outfit: None,
    }
}

/// The combat style a saved kit fights as (`sorcerer`).
pub(crate) fn style_of_kit(kit: &LoadoutSlot) -> &'static str {
    let (li, di) = indices_for_keys(&kit.loadout_key, &kit.discipline_key);
    input::options::DISCIPLINES[li][di].advanced
}

/// Sets the loadouts of `toon`, who fights with the given kit, or those of a
/// practice session.
pub(crate) fn init_loadout_state(
    toon: Option<&Toon>,
    loadout: usize,
    discipline: usize,
    utilities: [u8; 8],
) {
    let kit = bare_kit(loadout, discipline, utilities);
    let mut state = match toon {
        Some(t) => LoadoutState {
            first_style: t.first_style.clone(),
            second_style: t.second_style.clone(),
            second_style_unlocked: t.second_style_unlocked,
            active_loadout: t.active_loadout.clamp(1, MAX_LOADOUT_SLOTS),
            slots: t.loadouts.clone(),
        },
        None => LoadoutState::default(),
    };
    if state.get(state.active_loadout).is_none() {
        state.keep(&kit);
    }
    state.find_first_style(style_of_kit(&kit), |s| style_of_kit(s).to_string());
    if let Ok(mut guard) = LOADOUT_STATE.lock() {
        *guard = Some(state);
    }
}

/// Runs `with` on the played character's loadouts, started from the kit in
/// use when none were set.
fn with_loadouts<T>(game: &Game, with: impl FnOnce(&mut LoadoutState) -> Option<T>) -> Option<T> {
    let g = &game.menu.gameplay;
    let _ = current_loadout_state(g.loadout, g.discipline, g.utilities);
    with(LOADOUT_STATE.lock().ok()?.as_mut()?)
}

/// Returns a snapshot of the active `LoadoutState`, seeding slot 1 from
/// `(loadout, discipline, utilities)` if not yet initialized.
pub(crate) fn current_loadout_state(
    loadout: usize,
    discipline: usize,
    utilities: [u8; 8],
) -> LoadoutState {
    let Ok(mut guard) = LOADOUT_STATE.lock() else {
        return LoadoutState::default();
    };
    guard
        .get_or_insert_with(|| {
            let mut state = LoadoutState::default();
            state.keep(&bare_kit(loadout, discipline, utilities));
            state
        })
        .clone()
}

/// Everything a loadout keeps, as the character has it now. `gear` is
/// `PlayerInventory::worn_gear`.
pub(crate) fn worn_kit(game: &Game, gear: Vec<String>) -> LoadoutSlot {
    let g = &game.menu.gameplay;
    LoadoutSlot {
        quickbar: bar_text(&game.bar_layout),
        wheel: (game.wheel_places.layout.iter().map(|place| place.text())).collect(),
        gear,
        outfit: crate::flash::outfitter::shown_outfit(),
        ..bare_kit(g.loadout, g.discipline, g.utilities)
    }
}

/// A bar as a save keeps it, and back.
fn bar_text(bar: &[play::AbilityId]) -> Vec<String> {
    bar.iter().map(|id| format!("{:x}", id.0)).collect()
}

pub(crate) fn bar_of(kit: &LoadoutSlot) -> Vec<play::AbilityId> {
    kit.quickbar
        .iter()
        .filter_map(|id| u64::from_str_radix(id, 16).ok())
        .map(play::AbilityId)
        .collect()
}

/// The ability wheel's places as a save keeps them.
pub(crate) fn wheel_of(kit: &LoadoutSlot) -> Vec<WheelSlot> {
    kit.wheel
        .iter()
        .filter_map(|t| WheelSlot::parse(t))
        .collect()
}

/// Keeps the kit and bar in use as the active loadout's. Its gear and outfit
/// are kept as it is put away: until then they are the character's own.
pub(crate) fn keep_active_kit(game: &Game) {
    with_loadouts(game, |state| {
        let mut kit = worn_kit(game, Vec::new());
        if let Some(saved) = state.get(state.active_loadout) {
            kit.gear.clone_from(&saved.gear);
        }
        state.keep(&kit);
        Some(())
    });
}

/// Makes a new loadout of what the character has on, and uses it.
pub(crate) fn create_player_loadout(
    game: &Game,
    name: Option<&str>,
    gear: Vec<String>,
) -> Option<u8> {
    with_loadouts(game, |state| state.create(name, &worn_kit(game, gear)))
}

/// Copies what the character has on into loadout `slot`.
pub(crate) fn copy_active_to_loadout(game: &Game, slot: u8, gear: Vec<String>) -> bool {
    with_loadouts(game, |state| {
        state.copy_to(slot, &worn_kit(game, gear)).then_some(())
    })
    .is_some()
}

/// Changes to loadout `slot` and returns it to be put on. Nothing changes
/// when the character's origin cannot use its combat style.
pub(crate) fn switch_to_loadout(game: &Game, slot: u8, gear: Vec<String>) -> Option<LoadoutSlot> {
    with_loadouts(game, |state| {
        let style = style_of_kit(state.get(slot)?);
        if origin_key().is_some_and(|o| !crate::flash::style_matches_origin(o, style)) {
            return None;
        }
        state.activate(slot, &worn_kit(game, gear))
    })
}

/// Renames loadout `slot`.
pub(crate) fn rename_loadout(game: &Game, slot: u8, name: &str) -> bool {
    with_loadouts(game, |state| state.rename(slot, name).then_some(())).is_some()
}

/// Fights as another combat style in the active loadout
/// ([`LoadoutState::take_style`]).
pub(crate) fn take_style(
    game: &Game,
    style: &str,
    gear: Vec<String>,
) -> Result<Option<LoadoutSlot>, StyleRefusal> {
    let now = game.menu.gameplay.chosen().advanced;
    let worn = worn_kit(game, gear);
    with_loadouts(game, |state| {
        Some(state.take_style(style, now, &worn, |s| style_of_kit(s).to_string()))
    })
    .unwrap_or(Ok(None))
}

/// The options' (loadout, discipline) indices of a combat style's discipline.
fn indices_of_discipline(style: &str, key: &str) -> Option<(usize, usize)> {
    input::options::DISCIPLINES
        .iter()
        .enumerate()
        .find_map(|(li, list)| {
            let di = list
                .iter()
                .position(|d| d.advanced == style && d.key == key)?;
            Some((li, di))
        })
}

/// Each Force discipline and the one that plays the same in the other
/// faction's style: `(style, discipline, mirror style, mirror discipline)`.
/// Only Force styles have mirrors in the scripts.
const MIRRORS: [(&str, &str, &str, &str); 12] = [
    ("guardian", "defense", "juggernaut", "immortal"),
    ("guardian", "focus", "juggernaut", "rage"),
    ("guardian", "vigilance", "juggernaut", "vengeance"),
    ("sentinel", "combat", "marauder", "carnage"),
    ("sentinel", "concentration", "marauder", "fury"),
    ("sentinel", "watchman", "marauder", "annihilation"),
    ("sage", "balance", "sorcerer", "madness"),
    ("sage", "seer", "sorcerer", "corruption"),
    ("sage", "telekinetics", "sorcerer", "lightning"),
    ("shadow", "combat", "assassin", "darkness"),
    ("shadow", "infiltration", "assassin", "deception"),
    ("shadow", "serenity", "assassin", "hatred"),
];

/// The mirror of a discipline, as (style, discipline).
fn mirror_of(style: &str, key: &str) -> Option<(&'static str, &'static str)> {
    MIRRORS.iter().find_map(|&(s, d, ms, md)| {
        if (s, d) == (style, key) {
            Some((ms, md))
        } else {
            ((ms, md) == (style, key)).then_some((s, d))
        }
    })
}

/// Makes `style` the second one of a character who fights as `now`. `false`
/// when both are chosen or it is theirs already.
fn put_second_style(state: &mut LoadoutState, style: &str, now: &str) -> bool {
    if state.second_style.is_some() || now == style || state.first_style.as_deref() == Some(style) {
        return false;
    }
    state.first_style = Some(now.into());
    state.second_style = Some(style.into());
    state.second_style_unlocked = true;
    true
}

/// Gives the character a second combat style, as a mission does. They go on
/// fighting with the one in use.
pub(crate) fn add_second_style(game: &Game, style: &str) -> bool {
    let fits = kit_of_style(style).is_some()
        && origin_key().is_none_or(|o| crate::flash::style_matches_origin(o, style));
    let now = game.menu.gameplay.chosen().advanced;
    fits && with_loadouts(game, |state| {
        put_second_style(state, style, now).then_some(())
    })
    .is_some()
}

/// Turns the combat style `style` and its loadouts into the mirror style.
/// Their bars are left empty, which gives the mirror's default bar. `false`
/// when the character does not have the style or has its mirror too.
fn put_mirror_style(state: &mut LoadoutState, style: &str, now: &str) -> bool {
    let Some(other) = MIRRORS.iter().find_map(|&(s, _, m, _)| match style {
        x if x == s => Some(m),
        x if x == m => Some(s),
        _ => None,
    }) else {
        return false;
    };
    let has = |wanted: &str| {
        now == wanted
            || state.first_style.as_deref() == Some(wanted)
            || state.second_style.as_deref() == Some(wanted)
    };
    if !has(style) || has(other) {
        return false;
    }
    for chosen in [&mut state.first_style, &mut state.second_style] {
        if chosen.as_deref() == Some(style) {
            *chosen = Some(other.into());
        }
    }
    for kit in &mut state.slots {
        if style_of_kit(kit) != style {
            continue;
        }
        if let Some((li, di)) = mirror_of(style, &kit.discipline_key)
            .and_then(|(style, key)| indices_of_discipline(style, key))
        {
            (kit.loadout_key, kit.discipline_key) = kit_keys(li, di);
            kit.quickbar.clear();
            kit.wheel.clear();
        }
    }
    true
}

/// Swaps a combat style of the character for its mirror. Returns whether the
/// style in use changed, or `None` when nothing did.
pub(crate) fn mirror_style(game: &mut Game, style: &str) -> Option<bool> {
    keep_active_kit(game);
    let now = game.menu.gameplay.chosen();
    with_loadouts(game, |state| {
        put_mirror_style(state, style, now.advanced).then_some(())
    })?;
    if now.advanced != style {
        return Some(false);
    }
    let (style, key) = mirror_of(now.advanced, now.key)?;
    let (loadout, discipline) = indices_of_discipline(style, key)?;
    game.menu.gameplay.loadout = loadout;
    game.menu.gameplay.discipline = discipline;
    game.bar_layout.clear();
    game.wheel_places.layout.clear();
    Some(true)
}

/// Changes to another discipline of the style in use.
pub(crate) fn set_discipline(game: &mut Game, style: &str, key: &str) -> bool {
    let now = game.menu.gameplay.chosen();
    if now.advanced != style || now.key == key {
        return false;
    }
    let Some((loadout, discipline)) = indices_of_discipline(style, key) else {
        return false;
    };
    game.menu.gameplay.loadout = loadout;
    game.menu.gameplay.discipline = discipline;
    game.menu.gameplay.reset_utilities();
    game.bar_layout.clear();
    game.wheel_places.layout.clear();
    true
}

/// The level a raise to `level` ends at, and how many levels it adds. `None`
/// when the character is that high already.
fn raise_from(now: u8, level: u8) -> Option<(u8, u8)> {
    let highest = sim::progression::ProgressionTable::shared()
        .xp_to_next
        .len();
    let level = level.min(u8::try_from(highest).unwrap_or(u8::MAX));
    let gained = level.checked_sub(now).filter(|n| *n > 0)?;
    Some((level, gained))
}

/// Raises the character to `level`, one level after another, so that each
/// level's abilities open. A character already that high stays as they are.
pub(crate) fn raise_level(game: &mut Game, level: u8) {
    let Some((level, gained)) = raise_from(game.player_level, level) else {
        return;
    };
    game.player_xp = 0;
    // One point fills each level here, so the points are the levels gained.
    crate::experience::grant_with_needs(game, u32::from(gained), "level boost", level, |_| 1);
}

/// Writes the kit in use and the loadouts into `toon`.
fn put_loadouts(toon: &mut Toon, game: &Game) {
    let g = &game.menu.gameplay;
    toon.kit = Some(kit_keys(g.loadout, g.discipline));
    keep_active_kit(game);
    let state = current_loadout_state(g.loadout, g.discipline, g.utilities);
    toon.first_style = state.first_style;
    toon.second_style = state.second_style;
    toon.second_style_unlocked = state.second_style_unlocked;
    toon.active_loadout = state.active_loadout;
    toon.loadouts = state.slots;
    toon.rules = Some(g.rules());
}

/// Writes the level and experience into `toon`, once they are the character's
/// own (read back as they start: `crate::experience::load_toon_progress`).
fn put_progress(toon: &mut Toon, game: &Game) {
    if game.progress_toon != Some(toon.id) {
        return;
    }
    toon.level = u32::from(game.player_level.max(1));
    toon.xp = game.player_xp;
    if game.player_rested_ready {
        toon.rested = swtor_world::save::Rested {
            xp: game.player_rested_xp,
            at: now(),
            in_area: game.player_is_resting,
        };
    }
}

/// Saves the played character's loadouts and progress at once. The gear they
/// wear is saved as soon as it changes, so the loadout it belongs to must be
/// too.
/// During a conversation or cutscene they wait for [`autosave`], which writes
/// the same as soon as the scene is over.
pub(crate) fn save_loadouts(game: &Game) {
    if game.saves_held() {
        return;
    }
    let Some(id) = crate::story::current_toon() else {
        return;
    };
    if let Some(mut toon) = roster().into_iter().find(|t| t.id == id) {
        put_progress(&mut toon, game);
        put_loadouts(&mut toon, game);
        save(&toon);
    }
}

/// The listed character whose saves are kept under `char_id`.
pub(crate) fn toon_of(char_id: &str) -> Option<Toon> {
    let id = char_id.parse::<u32>().ok()?;
    roster().into_iter().find(|t| t.id == id)
}

/// Gives the game `toon`'s own combat style, choices, bar and loadouts.
pub(crate) fn take_up_kit(game: &mut Game, toon: &Toon) {
    let (loadout, discipline) = toon.kit_indices();
    let active = toon.loadouts.iter().find(|s| s.slot == toon.active_loadout);
    let utilities = active.map_or([input::options::UTILITY_DEFAULT; 8], |s| s.utilities);
    init_loadout_state(Some(toon), loadout, discipline, utilities);
    game.menu.gameplay.loadout = loadout;
    game.menu.gameplay.discipline = discipline;
    game.menu.gameplay.utilities = utilities;
    game.bar_layout = active.map(bar_of).unwrap_or_default();
    game.wheel_places.layout = active.map(wheel_of).unwrap_or_default();
}

/// One saved character.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Toon {
    pub id: u32,
    pub name: String,
    pub class: String,
    pub level: u32,
    /// Experience towards their next level.
    pub xp: u32,
    pub rested: swtor_world::save::Rested,
    pub planet: String,
    pub look: Option<PathBuf>,
    pub played: u64,
    /// Where they were last: the area, and the spot as
    /// `OPENHERO_SPAWN_AT` takes it (`x,y,z` metres). None until played.
    pub area: Option<String>,
    pub at: Option<String>,
    /// Their combat kit: the class loadout and the discipline
    /// (`input::options::LOADOUTS` and `DISCIPLINES` keys), as SWTOR keeps a
    /// combat style for each character apart from their origin story. None
    /// for a character saved before kits were (see [`Toon::kit_indices`]).
    pub kit: Option<(String, String)>,
    /// The game mode picked as they were made, as the creator's movie
    /// numbers it (`GAMEMODE_*`): 1 the full campaign, 2 and 3 a Classic
    /// and an Expert Venture.
    pub mode: u32,
    /// The combat style chosen first, kept once there is a second.
    pub first_style: Option<String>,
    /// Optional second unlocked Combat Style key (e.g. `"sorcerer"`).
    pub second_style: Option<String>,
    /// Whether the character has unlocked their second Combat Style slot.
    pub second_style_unlocked: bool,
    /// 1-based active loadout slot (`1..=10`).
    pub active_loadout: u8,
    /// Saved loadout slots.
    pub loadouts: Vec<LoadoutSlot>,
    /// How hard their fights are and how they come by their abilities. `None`
    /// for a character who has not been played since these are per character
    /// (see [`Toon::own_rules`]).
    pub rules: Option<input::options::Rules>,
}

impl Toon {
    /// Their rules, or for a character without any the ones that every
    /// character shared before, which are the options' saved ones.
    pub(crate) fn own_rules(&self) -> input::options::Rules {
        self.rules
            .unwrap_or_else(|| crate::config::load_gameplay().rules())
    }

    /// Their kit as the options' indices: (loadout, discipline). A
    /// character saved before kits were per character keeps the one every
    /// character shared then (the options' saved kit), and has it as their
    /// own from then on.
    pub(crate) fn kit_indices(&self) -> (usize, usize) {
        let Some((loadout, discipline)) = &self.kit else {
            let shared = crate::config::load_gameplay();
            return (shared.loadout, shared.discipline);
        };
        let li = input::options::LOADOUTS
            .iter()
            .position(|(k, _)| *k == loadout.as_str())
            .unwrap_or(0);
        let di = input::options::DISCIPLINES[li]
            .iter()
            .position(|d| d.key == discipline.as_str())
            .unwrap_or(0);
        (li, di)
    }

    /// The combat style they fight as (an advanced class, `sorcerer`).
    pub(crate) fn style(&self) -> &'static str {
        let (li, di) = self.kit_indices();
        let list = input::options::DISCIPLINES[li.min(input::options::DISCIPLINES.len() - 1)];
        list.get(di).or(list.first()).map_or("", |d| d.advanced)
    }

    fn info(&self) -> &'static ClassInfo {
        class_info(&self.class)
    }

    /// The look record the player wears (`look:<file>`), when there is one.
    pub fn record(&self) -> Option<String> {
        self.look
            .as_ref()
            .filter(|p| p.is_file())
            .map(|p| format!("{}{}", viewer_bodies::LOOK_PREFIX, p.display()))
    }

    fn to_profile(
        &self,
        existing: Option<&swtor_world::save::SaveProfile>,
    ) -> swtor_world::save::SaveProfile {
        let mut profile = existing.cloned().unwrap_or_else(|| {
            swtor_world::save::SaveProfile::new(
                self.id.to_string(),
                self.class.clone(),
                self.name.clone(),
            )
        });
        profile.schema_version = swtor_world::save::SCHEMA_VERSION;
        profile.char_id = self.id.to_string();
        profile.name = self.name.clone();
        profile.class = self.class.clone();
        profile.level = self.level;
        profile.xp = self.xp;
        profile.rested = self.rested;
        profile.planet = self.planet.clone();
        profile.look = self.look.clone();
        profile.played = self.played;
        profile.area = self.area.clone();
        profile.at = self.at.clone();
        profile.kit = self.kit.clone();
        profile.mode = self.mode;
        profile.first_style = self.first_style.clone();
        profile.second_style = self.second_style.clone();
        profile.second_style_unlocked = self.second_style_unlocked;
        profile.active_loadout = self.active_loadout;
        profile.loadouts = self.loadouts.clone();
        profile.rules = self.rules.map(input::options::Rules::to_text);
        profile
    }

    fn from_profile(id: u32, p: swtor_world::save::SaveProfile) -> Self {
        let mut toon = Self {
            id,
            name: p.name,
            class: p.class,
            level: p.level,
            xp: p.xp,
            rested: p.rested,
            planet: p.planet,
            look: p.look,
            played: p.played,
            area: p.area,
            at: p.at,
            kit: p.kit,
            mode: p.mode,
            first_style: p.first_style,
            second_style: p.second_style,
            second_style_unlocked: p.second_style_unlocked,
            active_loadout: p.active_loadout,
            loadouts: p.loadouts,
            rules: p
                .rules
                .as_deref()
                .and_then(input::options::Rules::from_text),
        };
        if toon.name.is_empty() {
            toon.name = toon.info().label.to_string();
        }
        if toon.planet.is_empty() {
            toon.planet = toon.info().planet.to_string();
        }
        toon
    }

    #[allow(dead_code)]
    fn write(&self) -> String {
        self.to_profile(None).to_text()
    }

    #[allow(dead_code)]
    fn read(id: u32, text: &str) -> Option<Toon> {
        let profile = swtor_world::save::SaveProfile::from_text(&id.to_string(), text).ok()?;
        Some(Self::from_profile(id, profile))
    }

    /// The seventeen values the movie's `createCharacterButtons` reads for one
    /// character: name, id, Republic or not, where they are, their origin
    /// story's icon, level, the "Level n Style" line, refundable, boosted,
    /// needs a new name, origin server, active, character type, preferred
    /// difficulty, pending, season character, and their origin's name for the
    /// search box. One value too few shifts every row after the first.
    fn row(&self) -> Vec<Value> {
        let info = self.info();
        vec![
            Value::String(self.name.clone()),
            Value::Number(f64::from(self.id)),
            Value::Bool(info.republic),
            Value::String(self.location(crate::elevators::area_names())),
            Value::String(format!("larger/{}", info.icon)),
            Value::Number(f64::from(self.level)),
            Value::String(format!("Level {} {}", self.level, self.style_name())),
            Value::Bool(false),
            Value::Bool(false),
            Value::Bool(false),
            Value::String(String::new()),
            Value::Bool(true),
            Value::Number(if self.mode == MODE_CAMPAIGN {
                CHARACTER_TYPE_STANDARD
            } else {
                CHARACTER_TYPE_VENTURE
            }),
            Value::Number(f64::from(self.mode)),
            Value::Bool(false),
            Value::Bool(false),
            Value::String(info.label.to_string()),
        ]
    }

    /// Where they are, as the list shows it: the area they were last in,
    /// else the planet they start on.
    fn location(&self, names: &std::collections::HashMap<String, String>) -> String {
        self.area
            .as_ref()
            .and_then(|id| names.get(id))
            .unwrap_or(&self.planet)
            .clone()
    }

    /// The combat style they fight with ("Sentinel"), as the list names it
    /// under an origin story's icon; their origin's name for a character
    /// saved before kits were.
    fn style_name(&self) -> &'static str {
        self.kit
            .as_ref()
            .and_then(|(loadout, discipline)| {
                input::options::disciplines_of(loadout)
                    .iter()
                    .find(|d| d.key == discipline.as_str())
            })
            .map_or(self.info().label, |d| d.advanced_name)
    }
}

/// `CharacterData.CHARACTER_TYPE_STANDARD`: a character on no Venture.
const CHARACTER_TYPE_STANDARD: f64 = 1.0;
/// `CharacterData.CHARACTER_TYPE_DIFFICULTY_CHALLENGE`: one on a Venture,
/// whose row has the frame of its difficulty.
const CHARACTER_TYPE_VENTURE: f64 = 2.0;
/// `CharacterCreateDataProvider.GAMEMODE_NONE`: on no Venture, which is also
/// the preferred difficulty such a character is listed with.
pub(crate) const MODE_CAMPAIGN: u32 = 1;

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Every saved character, the last played first. The look the character
/// creator saved before there was a roster becomes the first character.
pub(crate) fn roster() -> Vec<Toon> {
    let Some(dir) = input::settings_dir() else {
        return vec![];
    };
    let _ = swtor_world::save::migrate_legacy_saves(&dir);
    let mut toons = listed(&dir);
    if toons.is_empty()
        && let Some(look) = viewer_bodies::character_file().filter(|p| p.is_file())
    {
        let toon = Toon {
            id: 1,
            name: "Hero".into(),
            class: "jedi_knight".into(),
            level: 1,
            xp: 0,
            rested: Default::default(),
            planet: "Tython".into(),
            look: Some(look),
            played: now(),
            area: None,
            at: None,
            kit: None,
            mode: MODE_CAMPAIGN,
            first_style: None,
            second_style: None,
            second_style_unlocked: false,
            active_loadout: 1,
            loadouts: Vec::new(),
            rules: None,
        };
        save(&toon);
        toons.push(toon);
    }
    toons.sort_by(|a, b| b.played.cmp(&a.played).then(a.id.cmp(&b.id)));
    toons
}

/// The characters saved in `settings_dir/saves/`, as they are on disk.
fn listed(settings_dir: &Path) -> Vec<Toon> {
    swtor_world::save::load_all_profiles(settings_dir)
        .into_iter()
        .filter_map(|profile| {
            let id: u32 = profile.char_id.parse().ok()?;
            Some(Toon::from_profile(id, profile))
        })
        .collect()
}

/// The name of the character a run plays when no character was picked at
/// character select: the listed one it names (`OPENHERO_TOON`), else the
/// one wearing the creator's own `character.look` (the look such a run
/// wears), else "Hero", the name the roster gives that look.
pub(crate) fn unpicked_name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let toons = input::settings_dir()
            .map(|d| listed(&d))
            .unwrap_or_default();
        let picked = crate::story::current_toon().and_then(|id| toons.iter().find(|t| t.id == id));
        // A settings folder may be a copy: its characters keep the paths
        // they were saved with, so the creator's look is known by its name
        // and by not living among the characters' own looks.
        let creator_look = || {
            toons.iter().find(|t| {
                t.look.as_ref().is_some_and(|look| {
                    look.file_name().is_some_and(|n| n == "character.look")
                        && look
                            .parent()
                            .and_then(Path::file_name)
                            .is_none_or(|d| d != "characters")
                })
            })
        };
        picked
            .or_else(creator_look)
            .map_or_else(|| "Hero".to_string(), |t| t.name.clone())
    })
    .clone()
}

fn save_to(settings_dir: &Path, toon: &Toon) {
    let char_id = toon.id.to_string();
    let existing = swtor_world::save::SaveProfile::load(settings_dir, &char_id);
    let profile = toon.to_profile(existing.as_ref());
    if let Err(error) = profile.save(settings_dir) {
        eprintln!(
            "character select: {}: {error}",
            swtor_world::save::character_path(settings_dir, &char_id).display()
        );
    }
    let mut roster = swtor_world::save::LegacyRoster::load(settings_dir);
    roster.upsert(swtor_world::save::RosterEntry::from_profile(&profile));
    if let Err(error) = roster.save(settings_dir) {
        eprintln!("character select: roster.txt: {error}");
    }
}

fn save(toon: &Toon) {
    let Some(dir) = input::settings_dir() else {
        return;
    };
    save_to(&dir, toon);
}

fn remove_toon_dir(settings_dir: &Path, id: u32) {
    let char_id = id.to_string();
    let _ = std::fs::remove_dir_all(swtor_world::save::char_dir(settings_dir, &char_id));
    let mut roster = swtor_world::save::LegacyRoster::load(settings_dir);
    roster.remove(&char_id);
    let _ = roster.save(settings_dir);
}

fn next_id(settings_dir: &Path, toons: &[Toon]) -> u32 {
    let mut roster = swtor_world::save::LegacyRoster::load(settings_dir);
    let max_toon = toons.iter().map(|t| t.id).max().unwrap_or(0);
    roster.last_id = roster.last_id.max(max_toon);
    let id = roster.next_id();
    if let Err(error) = roster.save(settings_dir) {
        eprintln!("character select: roster.txt: {error}");
    }
    id
}

fn delete(toon: &Toon) {
    if let Some(dir) = input::settings_dir() {
        remove_toon_dir(&dir, toon.id);
    }
}

/// Adds the look the character creator just saved (`saved`) as a new
/// character of `class`, with its own copy of the look. Answers its id.
#[allow(dead_code)]
pub(crate) fn register_created(saved: &Path, class: &str) -> Option<u32> {
    let dir = input::settings_dir()?;
    let class = if CLASSES.iter().any(|i| i.key == class) {
        class
    } else {
        "jedi_knight"
    };
    let toons = roster();
    let id = next_id(&dir, &toons);
    let look = swtor_world::save::character_look_path(&dir, &id.to_string());
    if look
        .parent()
        .is_some_and(|p| std::fs::create_dir_all(p).is_err())
        || std::fs::copy(saved, &look).is_err()
    {
        eprintln!("character select: could not keep {}", saved.display());
        return None;
    }
    let info = class_info(class);
    let same = toons.iter().filter(|t| t.class == class).count();
    let name = if same == 0 {
        info.label.to_string()
    } else {
        format!("{} {}", info.label, same + 1)
    };
    save(&Toon {
        id,
        name,
        class: class.to_string(),
        level: 1,
        xp: 0,
        rested: Default::default(),
        planet: info.planet.to_string(),
        look: Some(look),
        played: now(),
        area: None,
        at: None,
        kit: None,
        mode: MODE_CAMPAIGN,
        first_style: None,
        second_style: None,
        second_style_unlocked: false,
        active_loadout: 1,
        loadouts: Vec::new(),
        rules: None,
    });
    Some(id)
}

/// While a saved character plays, where they are is written to their file
/// every few seconds, so Play brings them back there.
pub(crate) fn autosave(
    time: Res<Time>,
    area: Option<Res<viewer::AreaPlay>>,
    bodies: Query<(&crate::Body, &GlobalTransform)>,
    game: Res<Game>,
    mut last: Local<f32>,
) {
    if active() || crate::ccs::active() {
        return;
    }
    if game.saves_held() {
        // Saved at once when the scene is over, with all that waited for it.
        *last = time.elapsed_secs() - 5.0;
        return;
    }
    if time.elapsed_secs() - *last < 5.0 {
        return;
    }
    *last = time.elapsed_secs();
    save_place(area.as_deref(), &bodies, &game);
}

/// The options' (loadout, discipline) indices as the keys a character file
/// keeps.
fn kit_keys(loadout: usize, discipline: usize) -> (String, String) {
    let li = loadout.min(input::options::LOADOUTS.len() - 1);
    let list = input::options::DISCIPLINES[li];
    let d = list.get(discipline).or(list.first()).map_or("", |d| d.key);
    (input::options::LOADOUTS[li].0.to_string(), d.to_string())
}

/// The kit of a combat style (an advanced class, `sorcerer`): its class's
/// loadout at the style's first discipline.
pub(crate) fn kit_of_style(style: &str) -> Option<(String, String)> {
    input::options::DISCIPLINES
        .iter()
        .enumerate()
        .find_map(|(li, list)| {
            list.iter()
                .position(|d| d.advanced == style)
                .map(|di| kit_keys(li, di))
        })
}

/// Writes the played character's area and spot to their file.
fn save_place(
    area: Option<&viewer::AreaPlay>,
    bodies: &Query<(&crate::Body, &GlobalTransform)>,
    game: &Game,
) {
    let Some(id) = crate::story::current_toon() else {
        return;
    };
    let (Some(area), Some((_, body))) = (area, bodies.iter().find(|(b, _)| b.0 == crate::PLAYER))
    else {
        return;
    };
    let toons = roster();
    let legacy_open = toons.iter().any(|t| t.second_style_unlocked);
    let Some(mut toon) = toons.into_iter().find(|t| t.id == id) else {
        return;
    };
    let p = body.translation();
    toon.area = Some(area.id.clone());
    toon.at = Some(format!("{:.2},{:.2},{:.2}", p.x, p.y, p.z));
    put_progress(&mut toon, game);
    // A second style opens for every character once one has reached it, as the
    // end of a class story does in SWTOR.
    if legacy_open || toon.level >= SECOND_STYLE_LEVEL {
        with_loadouts(game, |state| {
            state.second_style_unlocked = true;
            Some(())
        });
    }
    // The kit they fight with now, changed in the options or not, is theirs.
    put_loadouts(&mut toon, game);
    toon.played = now();
    save(&toon);
}

/// Asks to leave the game for character select (the menubar's Log Out).
#[derive(Resource)]
pub(crate) struct BackToSelect;

/// Saves where the character is and their quest log, then goes back to
/// character select showing them, without starting the program again. An open
/// conversation is left first, so what it changed is undone. A character whose
/// story has yet to open is not saved, and their story starts again.
pub(crate) fn back_to_select(
    mut commands: Commands,
    mut game: ResMut<Game>,
    area: Option<Res<viewer::AreaPlay>>,
    bodies: Query<(&crate::Body, &GlobalTransform)>,
    mut waited: Local<bool>,
) {
    if game.talk.is_some() {
        game.close_talk(true);
    }
    let intro_waits = game.scene.intro_waits;
    if game.saves_held() && !intro_waits {
        *waited = true;
        return;
    }
    // One more frame, in which all that waited for the scene is written.
    if std::mem::take(&mut *waited) {
        return;
    }
    commands.remove_resource::<BackToSelect>();
    if !intro_waits {
        save_place(area.as_deref(), &bodies, &game);
        crate::story::save_quests(&mut game);
    }
    let id = crate::story::current_toon();
    commands.queue(move |world: &mut World| to_select(world, id));
}

/// Leaves the game for character select in this run, showing `id` (or the
/// first character): the area changes to the front end behind the loading
/// screen, and the HUD becomes character select's movie.
pub(crate) fn to_select(world: &mut World, id: Option<u32>) {
    crate::story::clear_toon();
    if let Ok(mut o) = ORIGIN.lock() {
        *o = None;
    }
    flash_hud::set_answer("getsOriginClassName", Value::Undefined);
    for call in ["getsPlayerName", "getsPlayerNameWithTitle"] {
        flash_hud::set_answer(call, Value::Undefined);
    }
    world.remove_resource::<crate::story::StoryRun>();
    world.remove_resource::<crate::story::StoryStart>();
    if let Some(mut game) = world.get_resource_mut::<Game>() {
        game.forget_scene();
        game.world.quests = Default::default();
        game.creating = false;
        // Whoever is played next is read from their file, the same character
        // too: the time spent here counts as time away.
        game.progress_toon = None;
    }
    let toons = roster();
    let toon = id
        .and_then(|id| toons.iter().find(|t| t.id == id))
        .or(toons.first());
    let spot = show_select(&toons, toon);
    world.insert_resource(CharSelect::default());
    crate::flash::change_root(world, flash_hud::CHARACTER_SELECT_ROOT);
    let class = toon.map_or("jedi_knight", |t| t.class.as_str());
    let choice = match spot {
        Some(spot) => crate::area_stream::AreaChoice {
            id: crate::ccs::FRONT_END_AREA.to_string(),
            spawn: crate::area_stream::saved_spot(&spot_text(spot)),
        },
        None => crate::area_stream::AreaChoice {
            id: class_info(class).ship.to_string(),
            spawn: None,
        },
    };
    crate::area_switch::switch_area(world, choice, None);
}

/// Leaves the creator for character select, on the character shown before
/// it opened (its Back and Exit).
pub(crate) fn creator_to_select(world: &mut World) {
    crate::ccs::deactivate(world);
    let id = SHOWN.lock().ok().and_then(|s| *s);
    to_select(world, id);
}

/// Opens SWTOR's character creator in this run (character select's
/// Create): the front end loads again for its studio and the movie
/// becomes the creator's. Leaving it comes back to the character shown.
fn select_to_creator(world: &mut World) {
    leave_select();
    viewer::run_env::set("OPENHERO_AREA", crate::ccs::FRONT_END_AREA);
    // The creator dresses its own character; the area need not bring one.
    viewer::run_env::set("OPENHERO_PLAYER", "none");
    for key in [
        "OPENHERO_CLASS",
        "OPENHERO_STORY",
        "OPENHERO_SPAWN_AT",
        "OPENHERO_TAXI",
    ] {
        viewer::run_env::remove(key);
    }
    crate::ccs::activate();
    let choice = crate::area_stream::AreaChoice {
        id: crate::ccs::FRONT_END_AREA.to_string(),
        spawn: None,
    };
    crate::area_switch::switch_area(world, choice, None);
}

/// Starts `toon`'s game in this run: where they were last, with their
/// quest log, or at the start of their class story when they have not
/// played yet. The HUD becomes the in-game HUD.
pub(crate) fn play(world: &mut World, toon: &Toon) {
    leave_select();
    if crate::ccs::active() {
        crate::ccs::deactivate(world);
    }
    let mut played = toon.clone();
    played.played = now();
    save(&played);
    crate::story::set_toon(toon.id);
    for key in [
        "OPENHERO_AREA",
        "OPENHERO_SPAWN_AT",
        "OPENHERO_STORY",
        "OPENHERO_TAXI",
        "OPENHERO_CHARSELECT_TOON",
        "OPENHERO_CREATE",
        "OPENHERO_CHARCREATE",
        "OPENHERO_PLAYER",
    ] {
        viewer::run_env::remove(key);
    }
    viewer::run_env::set("OPENHERO_TOON", toon.id.to_string());
    crate::area_switch::choose_class(&toon.class);
    if let Some(record) = toon.record() {
        viewer::run_env::set("OPENHERO_PLAYER", record);
    }
    // Their own quest log is read as the area starts, and they fight with
    // their own kit: each character keeps a combat style of their own.
    if let Some(mut game) = world.get_resource_mut::<Game>() {
        game.world.quests = Default::default();
        take_up_kit(&mut game, toon);
        // Not part of the kit, which a loaded save brings back: whoever loads
        // one after lowering the difficulty wants to keep it low.
        game.menu.gameplay.set_rules(toon.own_rules());
    }
    world.insert_resource(crate::LoadoutRequest);
    // Their origin is their class, whatever combat style they fight with:
    // the HUD's class line and the Character Sheet say so.
    let origin = toon.info().label;
    if let Ok(mut o) = ORIGIN.lock() {
        *o = Some(origin);
    }
    flash_hud::set_answer("getsOriginClassName", Value::String(origin.to_string()));
    // Their name on the unit frame and wherever the HUD asks for it.
    crate::story::set_toon_name(Some(toon.name.clone()));
    for call in ["getsPlayerName", "getsPlayerNameWithTitle"] {
        flash_hud::set_answer(call, Value::String(toon.name.clone()));
    }
    crate::flash::change_root(world, flash_hud::HUD_ROOT);
    eprintln!("character select: playing {} ({})", toon.name, toon.class);
    match (
        &toon.area,
        toon.at.as_deref().and_then(crate::area_stream::saved_spot),
    ) {
        (Some(area), Some(spawn)) => {
            let choice = crate::area_stream::AreaChoice {
                id: area.clone(),
                spawn: Some(spawn),
            };
            crate::area_switch::switch_area(world, choice, None);
        }
        _ => crate::area_switch::switch_to_story(world, toon.class.clone()),
    }
}

/// Tells the armory which level and which weapon the character has who plays
/// from now on, just before a loading reads their abilities.
///
/// The game reads both with the rest of what the character saved, a moment
/// later ([`crate::experience::load_toon_progress`] and
/// [`PlayerInventory::ensure_seeded`]). That was too late. The loading read the
/// abilities for the level and the weapon of the character before, and the main
/// thread had to read the right ones again when the area started.
///
/// [`PlayerInventory::ensure_seeded`]: crate::flash::inventory_ui::PlayerInventory::ensure_seeded
pub(crate) fn tell_armory_who_plays(
    mut game: ResMut<Game>,
    inventory: Res<crate::flash::inventory_ui::PlayerInventory>,
) {
    use crate::flash::inventory_ui;
    let toon = crate::story::current_toon();
    if toon != game.progress_toon
        && let Some(toon) = toon.and_then(load_toon_by_id)
    {
        game.player_level = u8::try_from(toon.level.max(1)).unwrap_or(u8::MAX);
    }
    let main_hand = if inventory.holds_gear_of(&inventory_ui::seed_key()) {
        inventory.main_hand_record()
    } else {
        inventory_ui::main_hand_to_be()
    };
    crate::armory::set_equipped_mainhand_record(main_hand);
}

/// Starts a listed character's game ([`play`]) once this frame's systems
/// have run.
pub(crate) fn play_id(commands: &mut Commands, id: u32) {
    commands.queue(move |world: &mut World| {
        if let Some(toon) = roster().into_iter().find(|t| t.id == id) {
            play(world, &toon);
        }
    });
}

/// The origin story (`Jedi Knight`) of the character being played, apart
/// from the combat style their kit is (a Jedi Knight may fight as a
/// Sorcerer, as in SWTOR).
static ORIGIN: Mutex<Option<&'static str>> = Mutex::new(None);

/// The played character's origin, for what names their class. With no
/// listed character played (a run started straight into an area), the run's
/// story class, else its `OPENHERO_CLASS`: a Jedi Knight story played with a
/// Sith Warrior kit is still a Jedi Knight.
pub(crate) fn origin_label() -> Option<&'static str> {
    if let Some(origin) = ORIGIN.lock().ok().and_then(|o| *o) {
        return Some(origin);
    }
    let class =
        crate::story::requested_class().or_else(|| viewer::run_env::var("OPENHERO_CLASS").ok())?;
    origin_of_class(&class)
}

/// The played character's origin as a data class name (`jedi_knight`):
/// [`origin_label`]'s.
pub(crate) fn origin_key() -> Option<&'static str> {
    let label = origin_label()?;
    CLASSES.iter().find(|c| c.label == label).map(|c| c.key)
}

/// The played character's combat style (`sorcerer`). With no listed character
/// played, it is their origin's first one.
pub(crate) fn style() -> &'static str {
    crate::story::current_toon()
        .and_then(load_toon_by_id)
        .map_or_else(
            || {
                swtor_world::arsenal::default_advanced_for_class(
                    origin_key().unwrap_or("jedi_knight"),
                )
            },
            |t| t.style(),
        )
}

/// The origin label (`Jedi Knight`) of a data class name (`jedi_knight`).
pub(crate) fn origin_of_class(class: &str) -> Option<&'static str> {
    let class = class.trim().to_ascii_lowercase();
    CLASSES.iter().find(|c| c.key == class).map(|c| c.label)
}

/// The data class name (`jedi_knight`) of a class's origin, as
/// [`origin_key`] gives the played one's.
pub(crate) fn origin_key_of(class: &str) -> Option<&'static str> {
    let label = origin_of_class(class)?;
    CLASSES.iter().find(|c| c.label == label).map(|c| c.key)
}

/// Character select is no longer up: its systems stop, and its room is
/// forgotten.
fn leave_select() {
    ACTIVE.store(false, Ordering::Relaxed);
    if let Ok(mut s) = SHOWN_SPOT.lock() {
        *s = None;
    }
    TURN.store(0, Ordering::Relaxed);
    PLAY_ASKED.store(false, Ordering::Relaxed);
    set_listed(None);
    if let Ok(mut i) = INBOX.lock() {
        i.clear();
    }
}

/// A spot as `OPENHERO_SPAWN_AT` takes it.
fn spot_text(spot: Spot) -> String {
    format!("{},{},{}", spot.at.x, spot.at.y, spot.at.z)
}

/// Whether this run is the front end's character select.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The character shown when the run started.
static SHOWN: Mutex<Option<u32>> = Mutex::new(None);

pub(crate) fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// The character shown now, as the front end last set it.
pub(crate) fn shown() -> Option<u32> {
    SHOWN.lock().ok().and_then(|s| *s)
}

/// Looks up a saved character by its numeric id.
pub(crate) fn load_toon_by_id(id: u32) -> Option<Toon> {
    roster().into_iter().find(|t| t.id == id)
}

/// The currently selected character on the Character Select screen.
pub(crate) fn selected_toon() -> Option<Toon> {
    let id = shown()?;
    load_toon_by_id(id)
}

/// A character of the movie's list.
#[derive(Clone, Debug, PartialEq)]
struct Listed {
    id: u32,
    name: String,
    class: String,
    /// Their saved look ([`Toon::record`]).
    record: Option<String>,
}

/// The characters the movie's list was last given. `None` until it has them.
static LISTED: Mutex<Option<Arc<[Listed]>>> = Mutex::new(None);

fn set_listed(toons: Option<&[Toon]>) {
    let of = |toon: &Toon| Listed {
        id: toon.id,
        name: toon.name.clone(),
        class: toon.class.clone(),
        record: toon.record(),
    };
    if let Ok(mut listed) = LISTED.lock() {
        *listed = toons.map(|toons| toons.iter().map(of).collect());
    }
}

fn given_list() -> Option<Arc<[Listed]>> {
    LISTED.lock().ok()?.clone()
}

/// How many characters the movie's list was given. `None` while it still
/// waits for them.
pub(crate) fn listed_count() -> Option<usize> {
    Some(given_list()?.len())
}

/// The character whose row of the list shows this text.
pub(crate) fn id_in_row(text: &str) -> Option<u32> {
    let listed = given_list()?;
    named_in_row(listed.iter().map(|toon| (toon.id, &toon.name[..])), text)
}

/// A row says the name first, then the place and then the level. A name can
/// be the start of a longer one, so the longest that fits is the right one.
fn named_in_row<'a>(names: impl IntoIterator<Item = (u32, &'a str)>, text: &str) -> Option<u32> {
    let words = |text: &str| -> Vec<String> {
        let words = text.split_whitespace();
        words.map(str::to_lowercase).collect()
    };
    let row = words(text);
    let mut best: Option<(usize, u32)> = None;
    for (id, name) in names {
        let name = words(name);
        let longer = best.is_none_or(|(length, _)| name.len() > length);
        if !name.is_empty() && longer && row.starts_with(&name) {
            best = Some((name.len(), id));
        }
    }
    best.map(|(_, id)| id)
}

/// The name of the RESUME button among the targets of the menu focus.
pub(crate) const RESUME_TARGET: &str = "resume";

/// Set by a gamepad's A on the selected row. The code of the RESUME button
/// takes it.
static PLAY_ASKED: AtomicBool = AtomicBool::new(false);

/// Asks to play the selected character, as a press of RESUME does.
pub(crate) fn ask_to_play() {
    PLAY_ASKED.store(true, Ordering::Relaxed);
}

/// Whether [`ask_to_play`] was called since the last call of this.
pub(crate) fn take_play_request() -> bool {
    PLAY_ASKED.swap(false, Ordering::Relaxed)
}

/// Queues launching straight into the world with `toon`.
pub(crate) fn queue_play_toon(commands: &mut Commands, toon: Toon) {
    commands.queue(move |world: &mut World| {
        play(world, &toon);
    });
}

/// Commands the movie sent (`cssSelect`, `login`, `ccsCreate`, ...), which
/// the HUD's command loop hands over here.
static INBOX: Mutex<Vec<(String, Vec<Value>)>> = Mutex::new(Vec::new());

/// Called by the HUD's command loop with each command it does not know.
/// Answers whether it was character select's.
pub(crate) fn take_command(name: &str, args: &[Value]) -> bool {
    if !active() {
        return false;
    }
    // Today's movie picks a character by name (`cssGuiSelect`), plays and
    // deletes them by name (`cssDoLoginSelectedCharacter`,
    // `cssDoDeleteCharacter`, after its typed "DELETE"), and creates from
    // its "Create Character" dialog (`cssDoCreateNewCharacter`, 0 for a
    // level 1 character); older ones sent `cssSelect` with an id, `login`,
    // `cssDelete` and `ccsCreate`.
    let (name, args): (&str, Vec<Value>) = match name {
        "cssGuiSelect" => {
            let Some(id) = text(args.first())
                .and_then(|who| roster().into_iter().find(|t| t.name == who))
                .map(|t| t.id)
            else {
                return true;
            };
            ("cssSelect", vec![Value::Number(f64::from(id))])
        }
        "cssDoCreateNewCharacter" => ("ccsCreate", args.to_vec()),
        "cssDoLoginSelectedCharacter" => ("login", args.to_vec()),
        // Dragging the character round: turned at once, nothing queued.
        "cssDoRotate" => {
            if let Some(by) = number(args.first()) {
                if std::env::var_os("OPENHERO_CHARSELECT_DEBUG").is_some() {
                    eprintln!("character select: rotate {by}");
                }
                // A fraction of a whole turn: 0.08 for a 200-pixel drag.
                add_turn(by * std::f64::consts::TAU);
            }
            return true;
        }
        "cssDoDeleteCharacter" => ("cssDelete", args.to_vec()),
        _ => (name, args.to_vec()),
    };
    let ours = matches!(
        name,
        "cssSelect"
            | "login"
            | "ccsCreate"
            | "create"
            | "cssDelete"
            | "quitgame"
            | "cssShardSelect"
    );
    if ours && let Ok(mut inbox) = INBOX.lock() {
        inbox.push((name.to_string(), args));
    }
    ours
}

/// Decides, before anything reads the environment, whether this run opens
/// on character select, and if so stands the chosen character on their
/// ship: `OPENHERO_AREA` is the ship, `OPENHERO_PLAYER` their look and
/// `OPENHERO_CLASS` their class, and the HUD starts the character select
/// movie instead of the in-game HUD.
fn should_show_front_end() -> bool {
    let direct_envs = [
        "OPENHERO_STORY",
        "OPENHERO_AREA",
        "OPENHERO_CNV",
        "OPENHERO_CREATE",
        "OPENHERO_DEMO",
        "OPENHERO_CONSOLE",
        "OPENHERO_SCRIPT",
        "OPENHERO_SHOT_KEYS",
        "OPENHERO_CONTROL_SOCKET",
    ];
    if direct_envs
        .iter()
        .any(|k| viewer::run_env::var(k).is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0"))
    {
        return false;
    }
    let direct_args = ["--area", "--cnv", "--create", "--demo", "--script"];
    !std::env::args().any(|a| direct_args.iter().any(|f| a == *f))
}

pub(crate) fn prepare() {
    let off = std::env::var("OPENHERO_CHARSELECT")
        .is_ok_and(|v| matches!(v.trim(), "0" | "false" | "off"));
    let hud_off = std::env::var("OPENHERO_FLASH_HUD").is_ok_and(|v| v.trim() == "0");
    if off || hud_off || !should_show_front_end() {
        return;
    }
    // Character select needs the game's files; without them the run keeps
    // to the setup screen and the main menu (`main` opens setup first).
    if tor_vfs::Install::find().is_none() {
        return;
    }
    let toons = roster();
    let wanted: Option<u32> = viewer::run_env::var("OPENHERO_CHARSELECT_TOON")
        .ok()
        .and_then(|v| v.trim().parse().ok());
    let toon = wanted
        .and_then(|id| toons.iter().find(|t| t.id == id))
        .or(toons.first());
    let class = toon.map_or("jedi_knight", |t| t.class.as_str());
    if let Ok(mut shown) = SHOWN.lock() {
        *shown = toon.map(|t| t.id);
    }
    // Create restarts into SWTOR's creator, on the same ship.
    if crate::ccs::prepare(class_info(class).ship) {
        return;
    }
    show_select(&toons, toon);
    flash_hud::use_root(flash_hud::CHARACTER_SELECT_ROOT);
}

/// Sets character select up showing `toon`: the area and spot the next area
/// load reads from the environment, their look and class, and what the
/// movie is told as it loads. Answers their room's spot in the front end.
fn show_select(toons: &[Toon], toon: Option<&Toon>) -> Option<Spot> {
    let class = toon.map_or("jedi_knight", |t| t.class.as_str());
    if let Ok(mut shown) = SHOWN.lock() {
        *shown = toon.map(|t| t.id);
    }
    // SWTOR shows every character in one area, the front end's "Character
    // Selection", each class in a room of its own: picking another moves
    // there at once. Without its rooms, the character's own ship.
    let spot = spot(class);
    if let Ok(mut shown) = SHOWN_SPOT.lock() {
        *shown = spot;
    }
    TURN.store(0, Ordering::Relaxed);
    match spot {
        Some(spot) => {
            viewer::run_env::set("OPENHERO_AREA", crate::ccs::FRONT_END_AREA);
            viewer::run_env::set("OPENHERO_SPAWN_AT", spot_text(spot));
            viewer::run_env::remove("OPENHERO_TAXI");
        }
        None => viewer::run_env::set("OPENHERO_AREA", class_info(class).ship),
    }
    crate::area_switch::choose_class(class);
    match toon.and_then(Toon::record) {
        Some(record) => viewer::run_env::set("OPENHERO_PLAYER", record),
        None => viewer::run_env::remove("OPENHERO_PLAYER"),
    }
    for key in ["OPENHERO_TOON", "OPENHERO_STORY"] {
        viewer::run_env::remove(key);
    }
    set_listed(None);
    // The movie asks for the slots, the legacy and the origin stories as it
    // loads, before the list is sent.
    flash_hud::set_front_end(front_end(toons));
    ACTIVE.store(true, Ordering::Relaxed);
    eprintln!(
        "character select: {} character(s), showing {}",
        toons.len(),
        toon.map_or("none".to_string(), |t| format!("{} ({})", t.name, t.class))
    );
    spot
}

/// What the movie has been told, so it is told once.
#[derive(Resource, Default)]
pub(crate) struct CharSelect {
    fed: bool,
    /// When the movie was fed, for `OPENHERO_CHARSELECT_SHOT`.
    fed_at: Option<f32>,
    shot: bool,
}

/// Gives the movie the account and its characters once it is ready.
pub(crate) fn feed(
    mut state: ResMut<CharSelect>,
    overlay: Option<Res<Overlay>>,
    time: Res<Time>,
    load: Option<Res<crate::AreaLoad>>,
) {
    if state.fed || !active() || load.is_some() {
        return;
    }
    let Some(overlay) = overlay else { return };
    if !overlay.thread.status().ready {
        return;
    }
    state.fed = true;
    state.fed_at = Some(time.elapsed_secs());
    send_roster(&overlay, &roster());
}

/// `OPENHERO_CHARSELECT_SHOT=<file.png>`: a picture of character select
/// six seconds after it was filled, then the run ends; how the screen is
/// checked with no one at the window.
pub(crate) fn shot(
    mut commands: Commands,
    mut state: ResMut<CharSelect>,
    time: Res<Time>,
    mut exit: MessageWriter<AppExit>,
) {
    let Ok(path) = std::env::var("OPENHERO_CHARSELECT_SHOT") else {
        return;
    };
    let Some(at) = state.fed_at else { return };
    let waited = time.elapsed_secs() - at;
    if !state.shot && waited > 6.0 {
        state.shot = true;
        commands
            .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
            .observe(bevy::render::view::screenshot::save_to_disk(path));
    }
    if waited > 8.0 {
        exit.write(AppExit::Success);
    }
}

/// How many characters the account may have on this server ("15/50
/// Active Characters"). The movie turns away Create at this many.
const MAX_CHARACTERS: u32 = 50;

/// The account as the movie is told it: the legacy is named after the
/// first character made, as SWTOR asks for it then.
fn front_end(toons: &[Toon]) -> flash_hud::FrontEnd {
    let legacy = toons
        .iter()
        .min_by_key(|t| t.id)
        .map_or_else(|| "OpenHero".to_string(), |t| t.name.to_uppercase());
    flash_hud::FrontEnd {
        legacy,
        characters: toons.len() as u32,
        max_characters: MAX_CHARACTERS,
        stories: CLASSES
            .iter()
            .map(|c| (c.icon.to_string(), [false; 3]))
            .collect(),
    }
}

fn send_roster(overlay: &Overlay, toons: &[Toon]) {
    flash_hud::set_front_end(front_end(toons));
    let rows: Vec<Value> = toons.iter().flat_map(Toon::row).collect();
    overlay.thread.invoke("createCharacterButtons", rows);
    set_listed(Some(toons));
    // How many boosted characters may still be made: none without a server
    // to buy them from.
    overlay
        .thread
        .invoke("onCharacterBoostCount", vec![Value::Number(0.0)]);
    overlay.thread.call(
        "_global",
        "setShardName",
        vec![Value::String("OpenHero".into())],
    );
    overlay.thread.invoke("guiLocaleStringTableLoaded", vec![]);
    let shown = SHOWN.lock().ok().and_then(|s| *s);
    if let Some((id, gone)) = selection(toons, shown) {
        overlay
            .thread
            .invoke("setSelectedCharacter", vec![Value::Number(f64::from(id))]);
        // When the character shown was deleted the first one is picked in
        // their place, and stands there instead.
        if gone && let Ok(mut inbox) = INBOX.lock() {
            inbox.push(("cssSelect".into(), vec![Value::Number(f64::from(id))]));
        }
    }
}

/// Which row of `toons` is lit after the list is sent: the character
/// `shown`, else (they were deleted) the first one, which is then picked
/// (`true`). `None` when nothing is shown or the list is empty.
fn selection(toons: &[Toon], shown: Option<u32>) -> Option<(u32, bool)> {
    let shown = shown?;
    if toons.iter().any(|t| t.id == shown) {
        Some((shown, false))
    } else {
        toons.first().map(|t| (t.id, true))
    }
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => Some(*n),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Restarts into character select showing `id`, on its ship.
/// Adds a character made in the creator to the list, under `name`, with
/// `look` (a saved look's text) as theirs, and starts their story.
/// Adds a character made in the creator to the list, under `name`, with
/// `look` (a saved look's text) as theirs. Answers their id.
/// `style` is the combat style picked on the Origin page (an advanced
/// class, `sorcerer`), which becomes their kit; `mode` the game mode, and
/// `rules` the difficulty and the way of learning picked with it.
pub(crate) fn create_toon(
    name: &str,
    class: &str,
    style: &str,
    mode: u32,
    rules: input::options::Rules,
    look: &str,
) -> Result<u32, String> {
    let dir = input::settings_dir().ok_or("no settings folder")?;
    let toons = roster();
    if toons.iter().any(|t| t.name.eq_ignore_ascii_case(name)) {
        return Err(format!("{name} is taken"));
    }
    let id = next_id(&dir, &toons);
    let path = swtor_world::save::character_look_path(&dir, &id.to_string());
    swtor_world::save::atomic_write_str(
        &path,
        &format!("# {name}, made in the character creator.\n{look}"),
    )
    .map_err(|e| e.to_string())?;
    let class = if CLASSES.iter().any(|i| i.key == class) {
        class
    } else {
        "jedi_knight"
    };
    let toon = Toon {
        id,
        name: name.to_string(),
        class: class.to_string(),
        level: 1,
        xp: 0,
        rested: Default::default(),
        planet: class_info(class).planet.to_string(),
        look: Some(path.clone()),
        played: now(),
        area: None,
        at: None,
        kit: kit_of_style(style),
        mode,
        first_style: None,
        second_style: None,
        second_style_unlocked: false,
        active_loadout: 1,
        loadouts: Vec::new(),
        rules: Some(rules),
    };
    save(&toon);
    eprintln!(
        "character select: created {} ({class}) as {}",
        toon.name,
        path.display()
    );
    Ok(id)
}

/// Whether a listed character has this name.
pub(crate) fn name_taken(name: &str) -> bool {
    roster().iter().any(|t| t.name.eq_ignore_ascii_case(name))
}

/// Moves character select to `class`'s room in the front end at once: the
/// spot the body stands on and the camera frames, and the player there, so
/// the room's lights and props are the ones about them. The character
/// faces the camera again.
fn move_to_spot(game: &mut Game, walk: Option<&mut viewer::Walk>, class: &str) {
    let Some(spot) = spot(class) else { return };
    if let Ok(mut shown) = SHOWN_SPOT.lock() {
        *shown = Some(spot);
    }
    TURN.store(0, Ordering::Relaxed);
    let sim = viewer::from_bevy(spot.at).map(|x| x.round() as i32);
    if let Some(player) = game
        .world
        .units
        .iter_mut()
        .find(|u| u.id == sim::demo::PLAYER)
    {
        player.position = sim;
    }
    if let Some(walk) = walk {
        walk.motion.feet = viewer::bevy_to_area(spot.at);
    }
    crate::area_switch::choose_class(class);
}

/// Shows `toon` on their own ship, which is another area than the one up:
/// their look and class are what the next area's player is built from, and
/// the area changes behind the loading screen (`area_switch`), without
/// starting the program again.
fn switch_ship(commands: &mut Commands, toon: &Toon) {
    if let Ok(mut shown) = SHOWN.lock() {
        *shown = Some(toon.id);
    }
    let info = class_info(&toon.class);
    crate::area_switch::choose_class(&toon.class);
    match toon.record() {
        Some(record) => viewer::run_env::set("OPENHERO_PLAYER", record),
        None => viewer::run_env::remove("OPENHERO_PLAYER"),
    }
    let choice = crate::area_stream::AreaChoice {
        id: info.ship.to_string(),
        spawn: None,
    };
    let name = format!("{}'s ship", toon.name);
    eprintln!(
        "character select: showing {} on their ship ({})",
        toon.name, info.ship
    );
    commands
        .queue(move |world: &mut World| crate::area_switch::switch_area(world, choice, Some(name)));
}

/// Acts on what the player did in the movie.
pub(crate) fn act(
    mut commands: Commands,
    mut game: ResMut<Game>,
    overlay: Option<Res<Overlay>>,
    mut players: Option<ResMut<viewer_bodies::TestPlayers>>,
    mut ahead: ResMut<ahead::Ahead>,
    mut exit: MessageWriter<AppExit>,
) {
    if !active() {
        return;
    }
    let inbox: Vec<(String, Vec<Value>)> = INBOX
        .lock()
        .map(|mut i| std::mem::take(&mut *i))
        .unwrap_or_default();
    for (name, args) in inbox {
        let toons = roster();
        match name.as_str() {
            "cssSelect" => {
                let Some(id) = number(args.first()).map(|n| n as u32) else {
                    continue;
                };
                let shown = SHOWN.lock().ok().and_then(|s| *s);
                if shown == Some(id) {
                    continue;
                }
                let (Some(toon), current) = (
                    toons.iter().find(|t| t.id == id),
                    shown.and_then(|s| toons.iter().find(|t| t.id == s)),
                ) else {
                    continue;
                };
                // In the front end every class has a room in the same area.
                let in_front_end = shown_spot().is_some();
                let same_ship = in_front_end
                    || current.is_some_and(|c| class_info(&c.class).ship == toon.info().ship);
                if same_ship
                    && let Some(players) = players.as_deref_mut()
                    && let Some(record) = toon.record()
                {
                    let index = ahead::slot_of(players, &mut game, &toon.name, &record);
                    if let Ok(mut s) = SHOWN.lock() {
                        *s = Some(id);
                    }
                    if in_front_end {
                        ahead.choose(&toon.class, index, &record, shown);
                    } else {
                        // The same ship: only the body changes.
                        game.menu.player = index;
                        commands.insert_resource(crate::PlayerModelRequest);
                    }
                } else {
                    // Another ship: the game changes areas while it runs.
                    switch_ship(&mut commands, toon);
                }
            }
            "login" => {
                let name = text(args.first()).unwrap_or_default();
                let shown = SHOWN.lock().ok().and_then(|s| *s);
                let Some(toon) = toons
                    .iter()
                    .find(|t| t.name == name)
                    .or_else(|| shown.and_then(|id| toons.iter().find(|t| t.id == id)))
                else {
                    continue;
                };
                let toon = toon.clone();
                commands.queue(move |world: &mut World| play(world, &toon));
            }
            "ccsCreate" | "create" => {
                // SWTOR's creator; its Play adds the character to this
                // list and starts them.
                commands.queue(select_to_creator);
            }
            "cssDelete" => {
                let name = text(args.first()).unwrap_or_default();
                if let Some(toon) = toons.iter().find(|t| t.name == name) {
                    delete(toon);
                    if let Some(overlay) = overlay.as_deref() {
                        send_roster(overlay, &roster());
                    }
                }
            }
            "quitgame" => {
                exit.write(AppExit::Success);
            }
            _ => {}
        }
    }
}

/// Keeps the character standing where the ship put them while character
/// select is up: no walking, no turning.
pub(crate) fn hold_still(mut game: ResMut<Game>) {
    if active() {
        game.movement = (0.0, 0.0);
    }
}

/// Films the character from the front, as SWTOR frames its character
/// select: nearly straight on from chest height about a metre and a half
/// out, the body filling the picture from the knees to just above the head,
/// near the middle. Which way they face is read from the body
/// itself: from the ankles to the toes.
/// `OPENHERO_CHARSELECT_SCRIPT="wait:6;click:0.9,0.6;shot:a.png;quit"`: plays
/// the screen by itself for testing: waits, clicks at a fraction of the HUD,
/// screenshots and quits, one step after another.
pub(crate) fn script(
    mut commands: Commands,
    overlay: Option<Res<Overlay>>,
    time: Res<Time>,
    mut exit: MessageWriter<AppExit>,
    mut state: Local<(usize, f32, bool)>,
    mut drag: Local<Option<(f64, f64, f64, f64, u32)>>,
    mut game: Option<ResMut<Game>>,
    loading: Query<(), With<crate::LoadingScreen>>,
) {
    let Ok(text) = std::env::var("OPENHERO_CHARSELECT_SCRIPT") else {
        return;
    };
    // It carries on past character select (into the creator, the game and
    // back), to test the ways between them.
    let Some(overlay) = overlay else {
        return;
    };
    let now = time.elapsed_secs();
    // A drag moves a step a frame, as a hand does, then lets go.
    if let Some((x0, y0, x1, y1, done)) = *drag {
        let t = f64::from(done + 1) / 30.0;
        let (x, y) = (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
        overlay.thread.mouse(flash_hud::Mouse::Move { x, y });
        if done + 1 >= 30 {
            overlay
                .thread
                .mouse(flash_hud::Mouse::Up { x, y, right: false });
            *drag = None;
        } else {
            *drag = Some((x0, y0, x1, y1, done + 1));
        }
        return;
    }
    let (step, until, started) = &mut *state;
    if !*started {
        *started = true;
        *until = now + 2.0;
    }
    if now < *until {
        return;
    }
    let steps: Vec<&str> = text
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let Some(cmd) = steps.get(*step) else { return };
    *step += 1;
    let (verb, arg) = cmd.split_once(':').unwrap_or((cmd, ""));
    // `uiat:<path text>[&<more>]` finds a clickable HUD element; `uiat` in a later
    // step's position (`rclick:uiat`, `drag:uiat,0.1,0.5`) is its centre.
    static UI_AT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let resolved;
    let arg = if arg.contains("uiat") && verb != "uiat" {
        resolved = arg.replace("uiat", &UI_AT.lock().map(|s| s.clone()).unwrap_or_default());
        resolved.as_str()
    } else {
        arg
    };
    // `node:N`: lets a conversation play (each wheel takes its first reply)
    // until it reaches node N, for a shot of that line in tests; gives up
    // after 300 s.
    static NODE_SINCE: std::sync::Mutex<Option<f32>> = std::sync::Mutex::new(None);
    if verb == "node"
        && let Ok(want) = arg.trim().parse::<i64>()
        && let Ok(mut since) = NODE_SINCE.lock()
    {
        let started = *since.get_or_insert(now);
        let talk = game.as_mut().and_then(|g| g.talk.as_mut());
        if now - started < 300.0 && talk.as_ref().is_none_or(|t| t.walk.at != Some(want)) {
            if let Some(t) = talk
                && t.wheel_visible()
                && t.walk.pick_for(&t.class, t.female, 0)
            {
                t.walk.skip_silent_routing(&t.class, t.female);
                t.selected = 0;
                t.stop_voice = true;
            }
            *step -= 1;
            *until = now + 0.05;
            return;
        }
        *since = None;
    }
    // `ready`: waits until no loading screen is up.
    if verb == "ready" && !loading.is_empty() {
        *step -= 1;
        *until = now + 0.1;
        return;
    }
    eprintln!("character select script: {cmd}");
    match verb {
        "wait" => *until = now + arg.parse::<f32>().unwrap_or(1.0),
        "click" => {
            let v: Vec<f64> = arg
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if v.len() == 2 {
                let (x, y) = (
                    v[0] * f64::from(overlay.size.0),
                    v[1] * f64::from(overlay.size.1),
                );
                overlay.thread.mouse(flash_hud::Mouse::Move { x, y });
                overlay
                    .thread
                    .mouse(flash_hud::Mouse::Down { x, y, right: false });
                overlay
                    .thread
                    .mouse(flash_hud::Mouse::Up { x, y, right: false });
            }
            *until = now + 0.5;
        }
        // `rclick:x,y`: the right button pressed there; `rup:x,y` lets it
        // go (a later step, so the movie sees a press and a release).
        "rclick" | "rup" => {
            let v: Vec<f64> = arg
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if v.len() == 2 {
                let (x, y) = (
                    v[0] * f64::from(overlay.size.0),
                    v[1] * f64::from(overlay.size.1),
                );
                overlay.thread.mouse(flash_hud::Mouse::Move { x, y });
                overlay.thread.mouse(if verb == "rup" {
                    flash_hud::Mouse::Up { x, y, right: true }
                } else {
                    flash_hud::Mouse::Down { x, y, right: true }
                });
            }
            *until = now + 0.5;
        }
        // `hover:x,y`: the mouse moved there, nothing pressed.
        "hover" => {
            let v: Vec<f64> = arg
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if v.len() == 2 {
                let (x, y) = (
                    v[0] * f64::from(overlay.size.0),
                    v[1] * f64::from(overlay.size.1),
                );
                overlay.thread.mouse(flash_hud::Mouse::Move { x, y });
            }
            *until = now + 0.5;
        }
        "shot" => {
            commands
                .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
                .observe(bevy::render::view::screenshot::save_to_disk(
                    std::path::PathBuf::from(arg),
                ));
            *until = now + 0.5;
        }
        // `drag:x0,y0,x1,y1`: held down at the first point, moved to the
        // second in twenty steps, let go.
        "drag" => {
            let v: Vec<f64> = arg
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if v.len() == 4 {
                let (w, h) = (f64::from(overlay.size.0), f64::from(overlay.size.1));
                let (x0, y0) = (v[0] * w, v[1] * h);
                overlay
                    .thread
                    .mouse(flash_hud::Mouse::Move { x: x0, y: y0 });
                overlay.thread.mouse(flash_hud::Mouse::Down {
                    x: x0,
                    y: y0,
                    right: false,
                });
                *drag = Some((x0, y0, v[2] * w, v[3] * h, 0));
            }
            *until = now + 0.1;
        }
        // `send:<name>[,<text or number>...]`: as if the movie on screen
        // sent that command (`ccsRequestCancel`, `cssDoLoginSelectedCharacter,Ada`),
        // or `send:logout` for the menubar's Log Out, `send:testarea` for
        // the test area and `send:story,<class>` for the story button.
        "send" => {
            let mut parts = arg.split(',').map(str::trim);
            let name = parts.next().unwrap_or_default().to_string();
            let args: Vec<Value> = parts
                .map(|p| match p.parse::<f64>() {
                    Ok(n) => Value::Number(n),
                    Err(_) => Value::String(p.to_string()),
                })
                .collect();
            if name == "logout" {
                commands.insert_resource(BackToSelect);
            } else if name == "testarea" {
                commands.insert_resource(crate::TestAreaRequest);
            } else if name == "story" {
                let class =
                    class_info(&crate::charselect::text(args.first()).unwrap_or_default()).key;
                commands.insert_resource(crate::story::StoryTestRequest(class));
            } else if !take_command(&name, &args)
                && !crate::flash::outfitter::take_command(&name, &args)
                && !crate::flash::collections::take_command(&name, &args)
            {
                eprintln!("character select script: nothing takes {name}");
            }
            *until = now + 0.5;
        }
        // `invoke:<event>[,<text, number or true/false>...]`: a game event
        // sent to the HUD, such as `invoke:onChangedGuiCollectionsWindowEnabled,true`.
        "invoke" => {
            let mut parts = arg.split(',').map(str::trim);
            let name = parts.next().unwrap_or_default().to_string();
            let args: Vec<Value> = parts
                .map(|p| match p {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    _ => match p.parse::<f64>() {
                        Ok(n) => Value::Number(n),
                        Err(_) => Value::String(p.to_string()),
                    },
                })
                .collect();
            overlay.thread.invoke(&name, args);
            *until = now + 0.5;
        }
        // `key:escape` (or `enter`, `tab`): pressed and let go, to the movie.
        "key" => {
            let named = match arg {
                "escape" => Some((flash_hud::PhysicalKey::Escape, flash_hud::NamedKey::Escape)),
                "enter" => Some((flash_hud::PhysicalKey::Enter, flash_hud::NamedKey::Enter)),
                "tab" => Some((flash_hud::PhysicalKey::Tab, flash_hud::NamedKey::Tab)),
                _ => None,
            };
            if let Some((physical, logical)) = named {
                let key = flash_hud::KeyDescriptor {
                    physical_key: physical,
                    logical_key: flash_hud::LogicalKey::Named(logical),
                    key_location: flash_hud::KeyLocation::Standard,
                };
                overlay.thread.key(flash_hud::KeyInput::Down(key));
                overlay.thread.key(flash_hud::KeyInput::Up(key));
            }
            *until = now + 0.5;
        }
        // `text:DELETE`: typed into the movie's focused field, a character
        // at a time, as the keyboard's text arrives.
        "text" => {
            for ch in arg.chars() {
                overlay.thread.key(flash_hud::KeyInput::Text(ch));
            }
            *until = now + 0.5;
        }
        // `ui:<filter>`: the HUD's visible elements whose path holds the
        // filter, with their place and size, to the log.
        // `destroy:<CON_DRAGGER target>,<slot or id>`: as if that item were
        // dropped outside every window (2 the bag, 14 the gear slots).
        "destroy" => {
            let v: Vec<u32> = arg
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if let [target, src] = v[..] {
                crate::flash::destroy::script_drop(target, src);
            }
            *until = now + 0.5;
        }
        "uiat" => {
            let (w, h) = (f64::from(overlay.size.0), f64::from(overlay.size.1));
            // `a&b`: an element whose path holds every part.
            let parts: Vec<String> = arg.split('&').map(|s| s.to_ascii_lowercase()).collect();
            let found = overlay
                .thread
                .inspect_ui(parts.first().cloned())
                .into_iter()
                .find(|e| {
                    let path = e.path.to_ascii_lowercase();
                    e.clickable
                        && e.width > 0.0
                        && e.height > 0.0
                        && parts.iter().all(|p| path.contains(p.as_str()))
                });
            eprintln!("uiat {arg}: {found:?}");
            if let Some(e) = found
                && let Ok(mut at) = UI_AT.lock()
            {
                *at = format!(
                    "{:.4},{:.4}",
                    (e.x + e.width / 2.0) / w,
                    (e.y + e.height / 2.0) / h
                );
            }
            *until = now + 0.3;
        }
        "ui" => {
            for e in overlay.thread.inspect_ui(Some(arg.to_string())) {
                eprintln!("ui {e:?}");
            }
            *until = now + 0.5;
        }
        // `taxi:open` uses the taxi pad the player stands at; `taxi:pick:N`
        // clicks the window's terminal N.
        // `mouse:x,y`: the game's hover pointer at that fraction of the
        // window (the real one does not move).
        "mouse" => {
            let v: Vec<f32> = arg
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if let [x, y] = v[..]
                && let Ok(mut p) = crate::combat_input::SCRIPT_POINTER.lock()
            {
                *p = Some(Vec2::new(x, y));
            } else if let [x, y, z] = v[..]
                && let Ok(mut p) = crate::combat_input::SCRIPT_POINTER_AT.lock()
            {
                *p = Some(Vec3::new(x, y, z));
            }
            *until = now + 0.5;
        }
        // `pick`: targets what the hover pointer is over, as a click does.
        "pick" => {
            if let Some(g) = game.as_mut() {
                let over = crate::combat_input::hovered();
                eprintln!("character select script: the pointer is over {over:?}");
                match over {
                    Some(crate::combat_input::Pick::Npc(i)) => {
                        g.picked_npc = Some(i);
                        g.queued.push(play::Intent::SetTarget(None));
                    }
                    Some(crate::combat_input::Pick::Unit(id)) => {
                        g.picked_npc = None;
                        g.queued.push(play::Intent::SetTarget(Some(id)));
                    }
                    _ => {}
                }
            }
            *until = now + 0.5;
        }
        // `keypress:KeyZ`: a key pressed and let go in the game, through
        // the player's key bindings (Bevy's key names). Escape reaches the
        // HUD's movie too, as a real one does.
        "keypress" => {
            if let Some(g) = game.as_mut() {
                // In a conversation Escape leaves it, as `read_input` does.
                if arg == "Escape" && g.talk.is_some() {
                    g.close_talk(true);
                } else {
                    g.mapper.press(input::Source::Key(arg.to_string()));
                    g.mapper.release(input::Source::Key(arg.to_string()));
                }
            }
            if arg == "Escape" {
                let key = flash_hud::KeyDescriptor {
                    physical_key: flash_hud::PhysicalKey::Escape,
                    logical_key: flash_hud::LogicalKey::Named(flash_hud::NamedKey::Escape),
                    key_location: flash_hud::KeyLocation::Standard,
                };
                overlay.thread.key(flash_hud::KeyInput::Down(key));
                overlay.thread.key(flash_hud::KeyInput::Up(key));
            }
            *until = now + 0.5;
        }
        // `steer:-1,0,0`: holds the classic camera's movement keys (forward,
        // turn, strafe; -1 backs up) until the next `steer:`; `steer:0,0,0`
        // lets go.
        "steer" => {
            let v: Vec<f32> = arg
                .split(',')
                .filter_map(|n| n.trim().parse().ok())
                .collect();
            if let [forward, turn, strafe] = v[..]
                && let Ok(mut held) = crate::combat_input::SCRIPT_STEER.lock()
            {
                *held =
                    (forward != 0.0 || turn != 0.0 || strafe != 0.0).then_some(play::steer::Keys {
                        forward,
                        turn,
                        strafe,
                    });
            }
            *until = now + 0.5;
        }
        // `choose:1`: picks reply 1 (from the top) on an open conversation
        // wheel, as a click would. Nothing happens while no wheel shows.
        "choose" => {
            if let Some(g) = game.as_mut()
                && let Some(t) = g.talk.as_mut()
                && let Ok(n) = arg.parse::<usize>()
                && n >= 1
                && t.wheel_visible()
                && t.walk.pick_for(&t.class, t.female, n - 1)
            {
                t.walk.skip_silent_routing(&t.class, t.female);
                t.selected = 0;
                t.stop_voice = true;
            }
            *until = now + 0.5;
        }
        // `next`: Space in a conversation: the line playing ends, and a
        // wheel waiting takes its first reply (stories played through in
        // tests). Nothing happens outside a conversation.
        "node" => {}
        "next" => {
            if let Some(g) = game.as_mut()
                && let Some(t) = g.talk.as_mut()
                && !t.walk.ended()
            {
                if t.walk.is_choice_for(&t.class, t.female) {
                    if t.wheel_visible() {
                        t.walk.pick_for(&t.class, t.female, 0);
                        t.walk.skip_silent_routing(&t.class, t.female);
                        t.selected = 0;
                    } else if let Some(director) = t.director.as_mut() {
                        let _ = director.skip_to_end();
                    }
                } else {
                    t.walk.pick_for(&t.class, t.female, 0);
                    t.walk.skip_silent_routing(&t.class, t.female);
                    t.selected = 0;
                }
                t.stop_voice = true;
            }
            *until = now + 0.5;
        }
        // `press:L`: a HUD window's key, as if pressed: L (mission log),
        // C (character sheet), B (inventory) or M (map); also the defeat
        // window's H (revive here), Enter and Space (medical center).
        "press" => {
            #[cfg(feature = "flash_hud")]
            {
                let key = match arg.to_ascii_lowercase().as_str() {
                    "l" => Some(KeyCode::KeyL),
                    "c" => Some(KeyCode::KeyC),
                    "b" => Some(KeyCode::KeyB),
                    "m" => Some(KeyCode::KeyM),
                    "h" => Some(KeyCode::KeyH),
                    "enter" => Some(KeyCode::Enter),
                    "space" => Some(KeyCode::Space),
                    _ => None,
                };
                if let Some(key) = key
                    && let Ok(mut keys) = crate::flash::input::SCRIPTED_KEYS.lock()
                {
                    keys.insert(key);
                }
            }
            *until = now + 0.5;
        }
        // `tp:x,y,z`: puts the player at that spot (metres, as `tor
        // spawners` prints places), for tests that visit several objects.
        "tp" => {
            let v: Vec<f32> = arg
                .split(',')
                .filter_map(|n| n.trim().parse().ok())
                .collect();
            if let [x, y, z] = v[..]
                && let Ok(mut tp) = crate::combat_input::SCRIPT_TP.lock()
            {
                *tp = Some(viewer::from_bevy(Vec3::new(x, y + 0.5, z)).map(|c| c.round() as i32));
            }
            *until = now + 1.0;
        }
        // `loot`: a right-click on the corpse the hover pointer is over, as
        // the world's pointer takes it; with none there, on the nearest
        // corpse holding loot.
        "loot" => {
            if let Some(g) = game.as_mut() {
                let corpse = match crate::combat_input::hovered() {
                    Some(crate::combat_input::Pick::Corpse(id)) => Some(id),
                    _ => {
                        let me = g.world.unit(crate::PLAYER).map(|u| u.position);
                        g.corpse_loot
                            .iter()
                            .filter(|(_, emptied)| emptied.is_none())
                            .filter_map(|(id, _)| Some((*id, g.world.unit(*id)?.position)))
                            .min_by_key(|(_, at)| {
                                me.map_or(0, |me| {
                                    (0..3).map(|i| i64::from(at[i] - me[i]).pow(2)).sum::<i64>()
                                })
                            })
                            .map(|(id, _)| id)
                    }
                };
                eprintln!("loot: corpse {:?}", corpse.map(|c| c.0));
                g.loot_request = corpse;
            }
            *until = now + 0.5;
        }
        // `tocorpse`: puts the player beside the nearest corpse holding loot.
        "tocorpse" => {
            if let Some(g) = game.as_ref() {
                let me = g.world.unit(crate::PLAYER).map(|u| u.position);
                let at = g
                    .corpse_loot
                    .iter()
                    .filter(|(_, emptied)| emptied.is_none())
                    .filter_map(|(id, _)| g.world.unit(*id).map(|u| u.position))
                    .min_by_key(|at| {
                        me.map_or(0, |me| {
                            (0..3).map(|i| i64::from(at[i] - me[i]).pow(2)).sum::<i64>()
                        })
                    });
                eprintln!("tocorpse: {at:?}");
                if let Some(at) = at
                    && let Ok(mut tp) = crate::combat_input::SCRIPT_TP.lock()
                {
                    *tp = Some([at[0] + 150, at[1], at[2] + 50]);
                }
            }
            *until = now + 1.0;
        }
        // `interact`: uses what is in reach, as a right click does. The key can
        // also answer a holocomm call, and `keypress:KeyF` presses it.
        "interact" => {
            if let Some(g) = game.as_mut() {
                g.interact = true;
            }
            *until = now + 0.5;
        }
        // Threat test steps. `level:12`: the player fights at that level
        // (its kit and health follow).
        "level" => {
            if let (Some(g), Ok(level)) = (game.as_mut(), arg.trim().parse::<u8>()) {
                g.player_level = level.max(1);
            }
            *until = now + 1.0;
        }
        // `nearest`: targets the closest living enemy, as Tab does.
        "nearest" => {
            if let Some(g) = game.as_mut() {
                let me = g.world.unit(crate::PLAYER).map(|u| u.position);
                let foe = me.and_then(|at| {
                    g.world
                        .units
                        .iter()
                        .filter(|u| u.hostile && u.alive() && u.brain.is_some())
                        .min_by_key(|u| {
                            let d = [
                                u.position[0] - at[0],
                                u.position[1] - at[1],
                                u.position[2] - at[2],
                            ];
                            d.iter().map(|c| i64::from(*c).pow(2)).sum::<i64>()
                        })
                        .map(|u| u.id)
                });
                eprintln!("nearest enemy: {:?}", foe.map(|f| f.0));
                if let Some(me) = g.world.units.iter_mut().find(|u| u.id == crate::PLAYER) {
                    me.target = foe;
                }
                g.queued.push(play::Intent::SetTarget(foe));
            }
            *until = now + 0.5;
        }
        // `ally`: a friendly fighter beside the player, a copy of the
        // player's target (its attacks and damage, with a hundred times its
        // health), that fights that target. A stand-in for a companion.
        "ally" => {
            if let Some(g) = game.as_mut() {
                spawn_ally(&mut g.world);
            }
            *until = now + 0.5;
        }
        // `allytaunt`: the ally uses the player's taunt on its target.
        "allytaunt" => {
            if let Some(g) = game.as_mut() {
                let taunt = g
                    .bar
                    .iter()
                    .copied()
                    .find(|id| g.world.ability(*id).is_some_and(|d| d.taunt));
                let target = g.world.unit(ALLY).and_then(|u| u.target);
                if let (Some(taunt), Some(target)) = (taunt, target) {
                    // The ally's own attacks take every global cooldown, so
                    // its taunt goes between them.
                    if let Some(ally) = g.world.units.iter_mut().find(|u| u.id == ALLY) {
                        ally.gcd_until = 0;
                    }
                    let used = g.world.use_ability(ALLY, taunt, play::Aim::Target(target));
                    eprintln!("ally taunts #{}: {used:?}", target.0);
                }
            }
            *until = now + 0.5;
        }
        // `cast:taunt`: the player uses the bar ability whose name holds
        // the text on their target, or else one of the kit's other
        // abilities (the spares the bar has no room for).
        "cast" => {
            if let Some(g) = game.as_mut() {
                let want = arg.trim().to_ascii_lowercase();
                let named = |id: &play::AbilityId| {
                    crate::armory::name_of(*id)
                        .to_ascii_lowercase()
                        .contains(&want)
                };
                let ability =
                    g.bar.iter().copied().find(named).or_else(|| {
                        g.world.abilities.iter().map(|d| d.id).find(|id| {
                            named(id) && g.world.cooldown_of(crate::PLAYER, *id).is_none()
                        })
                    });
                let target = g.world.unit(crate::PLAYER).and_then(|u| u.target);
                if let (Some(ability), Some(target)) = (ability, target) {
                    g.queued.push(play::Intent::Use {
                        ability,
                        aim: play::Aim::Target(target),
                    });
                }
            }
            *until = now + 0.5;
        }
        // `sturdy:20`: the player's target gets that many times its health,
        // so a test fight lasts long enough to watch its debuffs.
        "sturdy" => {
            if let Some(g) = game.as_mut() {
                let times = arg.trim().parse::<i64>().unwrap_or(10).max(1);
                let target = g.world.unit(crate::PLAYER).and_then(|u| u.target);
                if let Some(u) = target.and_then(|t| g.world.units.iter_mut().find(|u| u.id == t)) {
                    u.max_hp *= times;
                    u.hp = u.max_hp;
                    eprintln!("sturdy #{}: {} health", u.id.0, u.max_hp / 100);
                }
            }
            *until = now + 0.2;
        }
        // `cancel:ward`: the player right-clicks off their buff whose name
        // holds the text, as the buff tray sends it (`cmdRemoveEffect`).
        "cancel" => {
            if let Some(g) = game.as_mut() {
                let want = arg.trim().to_ascii_lowercase();
                let slot = g
                    .world
                    .auras_on(crate::PLAYER)
                    .filter(|a| a.def.positive && !a.def.hidden && !a.def.permanent())
                    .find(|a| {
                        crate::armory::effect_text(a.def.id)
                            .name
                            .to_ascii_lowercase()
                            .contains(&want)
                    })
                    .map(|a| crate::hud_bridge::aura_slot_id(a.def.id, a.source, crate::PLAYER));
                eprintln!("cancel {want}: slot {slot:?}");
                g.hud_cancel_effects.extend(slot);
            }
            *until = now + 0.5;
        }
        "taxi" => {
            match arg.split_once(':') {
                Some(("pick", n)) => {
                    if let Ok(n) = n.trim().parse() {
                        crate::taxi::pick(n);
                    }
                }
                _ => crate::taxi::use_pad_here(),
            }
            *until = now + 0.5;
        }
        // `cam:<degrees>:<metres>[:<pitch>]`: the camera turned that far
        // round from behind the player, that far out, to look them over.
        "cam" => {
            let mut parts = arg.split(':').map(|p| p.trim().parse::<f32>().ok());
            if let Some(game) = game.as_deref_mut() {
                if let Some(Some(around)) = parts.next() {
                    game.rig.yaw =
                        (game.facing + around.to_radians()).rem_euclid(std::f32::consts::TAU);
                }
                if let Some(Some(out)) = parts.next() {
                    game.zoom_target = out;
                    game.rig.distance = out;
                }
                if let Some(Some(pitch)) = parts.next() {
                    game.rig.pitch = pitch;
                }
            }
            *until = now + 0.5;
        }
        "quit" => {
            exit.write(AppExit::Success);
        }
        _ => {}
    }
}

/// Where the front end's camera stands for a character at `spot`, whose head
/// joint is `head` metres high: through a long lens from further off than on a
/// ship, level with the chest whatever their height, and aimed a little past
/// their left, as SWTOR does.
fn camera_at(spot: &Spot, head: f32) -> Transform {
    let side = Quat::from_rotation_y(CAMERA_SIDE) * spot.facing;
    let right = Vec3::Y.cross(spot.facing).normalize_or(Vec3::X);
    let aim = spot.at + Vec3::Y * (head - 0.33);
    Transform::from_translation(aim + side * 3.4 + Vec3::Y * 0.05)
        .looking_at(aim + right * 0.1, Vec3::Y)
}

/// How far to the side of straight ahead the camera stands, in radians.
const CAMERA_SIDE: f32 = -6.0 * std::f32::consts::PI / 180.0;

/// The key light character select adds on the character, placed in front
/// and to the camera's left and above.
#[derive(Component)]
pub(crate) struct KeyLight;

#[allow(clippy::type_complexity)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn frame(
    mut commands: Commands,
    mut bodies: Query<
        (
            Entity,
            &viewer_bodies::SkinnedBody,
            &viewer_bodies::Body,
            &GlobalTransform,
            &mut Transform,
        ),
        (Without<MainCamera>, Without<KeyLight>),
    >,
    joints: Query<&GlobalTransform, Without<MainCamera>>,
    mut camera: Query<&mut Transform, (With<MainCamera>, Without<KeyLight>)>,
    mut key: Query<&mut Transform, (With<KeyLight>, Without<MainCamera>)>,
    mut held: Local<Option<(Vec3, Vec3, Quat, f32)>>,
    mut stand: Local<Option<(f32, f32)>>,
    generation: Res<crate::area_switch::AreaGeneration>,
    mut seen: Local<Option<crate::area_switch::AreaGeneration>>,
    mut measured: Local<Option<Entity>>,
) {
    if !active() {
        return;
    }
    // A new area (another character's ship): find their spot again.
    if *seen != Some(*generation) {
        *seen = Some(*generation);
        *held = None;
        *stand = None;
    }
    let Ok(mut eye) = camera.single_mut() else {
        return;
    };
    // The player's body: by its id, not as the one no spawner placed (the
    // front end's rooms place companion droids that no spawner placed).
    let Some((entity, body, _, root, mut placed)) = bodies
        .iter_mut()
        .find(|(_, _, id, _, _)| id.0 == sim::demo::PLAYER)
    else {
        return;
    };
    // Another body (another character, or the same one dressed again):
    // its own way of standing is measured again, since its toes need not
    // point as the last one's did.
    if *measured != Some(entity) {
        *measured = Some(entity);
        *held = None;
    }
    let joint = |name: &str| {
        let at = body
            .set
            .skeleton
            .skeleton
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(name))?;
        joints
            .get(*body.joints.get(at)?)
            .ok()
            .map(GlobalTransform::translation)
    };
    let feet = root.translation();
    let ahead = match (
        joint("LeftToe"),
        joint("RightToe"),
        joint("LeftAnkle"),
        joint("RightAnkle"),
    ) {
        (Some(lt), Some(rt), Some(la), Some(ra)) => {
            ((lt + rt) - (la + ra)).with_y(0.0).normalize_or_zero()
        }
        _ => Vec3::ZERO,
    };
    // Once found, the framing holds still while the idle sways.
    // Kept from the first frame on: the body is moved below, and reading
    // its place again would move it again. The body's turn is the one its
    // joints were last placed with: `placed` already has this frame's, which
    // on a body shown before is another, and left them facing away.
    let (feet, ahead, turned, head) = match *held {
        Some(h) => h,
        None if ahead != Vec3::ZERO => {
            if std::env::var_os("OPENHERO_CHARSELECT_DEBUG").is_some() {
                eprintln!(
                    "character select: measured {entity}: ahead {ahead:?}, joints' turn {:.0}, this frame's {:.0}",
                    root.rotation().to_euler(EulerRot::YXZ).0.to_degrees(),
                    placed.rotation.to_euler(EulerRot::YXZ).0.to_degrees()
                );
            }
            let head = joint("Head").map_or(TALL, |at| at.y - feet.y);
            *held = Some((feet, ahead, root.rotation(), head));
            (feet, ahead, root.rotation(), head)
        }
        _ => return,
    };
    // Where on their ship they stand: the ship's own turn and step
    // ([`ClassInfo::stand`]), or `OPENHERO_CHARSELECT_YAW=<degrees>` and
    // `OPENHERO_CHARSELECT_STEP=<metres>` to try another.
    let (turn_deg, step) = *stand.get_or_insert_with(|| {
        SHOWN
            .lock()
            .ok()
            .and_then(|s| *s)
            .and_then(|id| roster().into_iter().find(|t| t.id == id))
            .map_or((0.0, 0.0), |t| class_info(&t.class).stand)
    });
    let env = |name: &str| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
    };
    // In the front end: the class's spot in its room, facing its way.
    let shown_spot = shown_spot();
    let (turn_q, feet, step) = match shown_spot {
        Some(spot) => (Quat::from_rotation_arc(ahead, spot.facing), spot.at, 0.0),
        None => {
            let turn = env("OPENHERO_CHARSELECT_YAW")
                .unwrap_or(turn_deg)
                .to_radians();
            (
                Quat::from_rotation_y(turn),
                feet,
                env("OPENHERO_CHARSELECT_STEP").unwrap_or(step),
            )
        }
    };
    let ahead = turn_q * ahead;
    // The player turns the character round by dragging (`cssDoRotate`) or
    // with the right stick; the camera stays.
    let spun = Quat::from_rotation_y(player_turn());
    placed.rotation = spun * turn_q * turned;
    // The picture's right, which is their left hand.
    let right = Vec3::Y.cross(ahead).normalize_or(Vec3::X);
    let feet = feet + ahead * step;
    placed.translation = feet;
    if std::env::var_os("OPENHERO_CHARSELECT_DEBUG").is_some() {
        eprintln!(
            "character select: body local {:?} {:?}, world {:?}, held ahead {:?}, spot facing {:?}",
            placed.translation,
            placed.rotation.to_euler(EulerRot::YXZ).0.to_degrees(),
            root.translation(),
            held.map(|h| h.1),
            shown_spot.map(|s| s.facing)
        );
    }
    // As SWTOR frames it: nearly straight on from chest height, the head
    // a little below the top of the picture, the belt two thirds down and
    // the knees at the bottom, near the middle.
    let chest = feet + Vec3::Y * 1.3;
    let next_eye = match &shown_spot {
        Some(spot) => camera_at(spot, head),
        None => {
            let side = Quat::from_rotation_y(CAMERA_SIDE) * ahead;
            let look = chest + Vec3::Y * 0.12 + right * 0.03;
            Transform::from_translation(chest + side * 1.6 + Vec3::Y * 0.12)
                .looking_at(look, Vec3::Y)
        }
    };
    if *eye != next_eye {
        *eye = next_eye;
    }
    let lamp = chest + ahead * 2.2 + right * 1.6 + Vec3::Y * 1.3;
    let aim = Transform::from_translation(lamp).looking_at(chest, Vec3::Y);
    match key.single_mut() {
        Ok(mut t) => {
            if *t != aim {
                *t = aim;
            }
        }
        Err(_) => {
            commands.spawn((
                SpotLight {
                    intensity: 60_000.0,
                    range: 12.0,
                    outer_angle: 0.6,
                    inner_angle: 0.3,
                    shadow_maps_enabled: true,
                    color: Color::srgb(1.0, 0.95, 0.88),
                    ..default()
                },
                aim,
                KeyLight,
            ));
        }
    }
}

/// The front end's theme, "Clash of Destiny": the streamed
/// `/resources/bnk2/streamed/128460524.wem`. It was the login music until
/// Onslaught replaced it, so no event in the music bank names it any more;
/// it is played by its source id.
const THEME_SOURCE: u32 = 128_460_524;

/// Plays the front end's theme instead of the ship's music while character
/// select is up, over and over.
pub(crate) fn theme(mut music: ResMut<viewer_music::MusicPlayer>) {
    const LABEL: &str = "character select";
    if !(active() || crate::ccs::active()) || music.bank.is_none() || crate::ccs::crawling() {
        return;
    }
    if music.zone_label.as_deref() != Some(LABEL) {
        // The ship's own music, or nothing yet: the theme takes over.
        music.zone_label = Some(LABEL.into());
        music.zone_tracks = vec![swtor_world::music::TrackSource {
            stream_type: 1,
            source_id: THEME_SOURCE,
        }];
        music.zone_index = 0;
        music.resume_zone = true;
    }
}

/// `OPENHERO_LOGOUT_AFTER=<seconds>`: logs out to character select that
/// long into a run, as the menubar's Log Out does; for checking the way
/// back with no one at the window.
pub(crate) fn logout_after(mut commands: Commands, time: Res<Time>, mut done: Local<bool>) {
    if *done || active() {
        return;
    }
    let Some(after) = std::env::var("OPENHERO_LOGOUT_AFTER")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
    else {
        return;
    };
    if time.elapsed_secs() > after {
        *done = true;
        commands.insert_resource(BackToSelect);
    }
}

/// The `ally` script step's unit.
const ALLY: play::EntityId = play::EntityId(9_001);

/// A friendly copy of the player's target beside the player, fighting it:
/// the threat test's second foe for an enemy to choose between. The target
/// gets twenty times its health for the test.
fn spawn_ally(w: &mut sim::World) {
    let Some(me) = w.unit(crate::PLAYER) else {
        return;
    };
    let (position, target) = (me.position, me.target);
    let Some(foe) = target
        .and_then(|t| w.unit(t))
        .filter(|u| u.hostile && u.brain.is_some())
    else {
        eprintln!("ally: target an enemy first");
        return;
    };
    let mut ally = foe.clone();
    ally.id = ALLY;
    ally.hostile = false;
    ally.position = [position[0] + 150, position[1], position[2]];
    ally.max_hp = foe.max_hp * 100;
    ally.hp = ally.max_hp;
    ally.target = target;
    if let Some(brain) = &mut ally.brain {
        brain.home = ally.position;
        brain.threat.clear();
        brain.forced = None;
        brain.aggro_group = None;
        brain.ready_at = 0;
    }
    // The foe gets twenty times its health, so the fight lasts long enough
    // for threat to build up.
    if let Some(t) = target
        && let Some(foe) = w.units.iter_mut().find(|u| u.id == t)
    {
        foe.max_hp *= 20;
        foe.hp = foe.max_hp;
    }
    w.units.retain(|u| u.id != ALLY);
    w.units.push(ally);
    eprintln!("ally #{} fights #{}", ALLY.0, target.map_or(0, |t| t.0));
}

#[cfg(test)]
mod armory_tests {
    use super::*;
    use crate::flash::inventory_ui::{PlayerInventory, SLOT_MAIN_HAND};
    use bevy::ecs::system::RunSystemOnce;

    /// Runs a test with a settings folder of its own.
    fn with_settings(test: impl FnOnce(&Path)) {
        // An intro waits for the played character, which this test changes.
        let _intro = crate::story::INTRO_TESTS
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _live = crate::flash::LIVE_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("openhero_armory_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("OPENHERO_SETTINGS");
        // SAFETY: Every test that moves the settings folder holds the lock.
        unsafe { std::env::set_var("OPENHERO_SETTINGS", &dir) };
        test(&dir);
        crate::story::clear_toon();
        match before {
            // SAFETY: As above.
            Some(v) => unsafe { std::env::set_var("OPENHERO_SETTINGS", v) },
            None => unsafe { std::env::remove_var("OPENHERO_SETTINGS") },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Whether the armory knows `record` as the weapon in the main hand.
    fn holds(record: &str) -> bool {
        !crate::armory::set_equipped_mainhand_record(Some(record.into()))
    }

    #[test]
    fn the_armory_knows_who_plays_before_it_reads_their_abilities() {
        with_settings(|dir| {
            for (id, level) in [(3, 12), (4, 1)] {
                save(&Toon {
                    level,
                    ..origin_tests::toon(id)
                });
            }
            let gear = swtor_world::save::gear_path(dir, "3");
            let worn = format!("equip {SLOT_MAIN_HAND} itm.test.saber\n");
            std::fs::write(gear, worn).unwrap();

            let mut world = World::new();
            world.insert_resource(crate::new_game(false));
            world.insert_resource(PlayerInventory::default());
            let told = |world: &mut World| {
                world.run_system_once(tell_armory_who_plays).unwrap();
                world.resource::<Game>().player_level
            };

            crate::armory::set_equipped_mainhand_record(Some("itm.test.before".into()));
            crate::story::set_toon(3);
            assert_eq!(told(&mut world), 12);
            assert!(holds("itm.test.saber"), "what they saved");

            // A new character has nothing saved and holds their style's own.
            crate::story::set_toon(4);
            assert_eq!(told(&mut world), 1);
            assert!(holds(
                swtor_world::arsenal::starter_weapons(origin_tests::toon(4).style()).0
            ));
        });
    }

    #[test]
    fn a_character_who_travels_keeps_what_is_not_saved_yet() {
        with_settings(|dir| {
            save(&Toon {
                level: 12,
                ..origin_tests::toon(3)
            });
            crate::story::set_toon(3);
            let assets = dir.join("install");
            std::fs::create_dir_all(assets.join("Assets")).unwrap();
            let install = tor_vfs::Install::open(&assets).unwrap();
            let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
            let mut inventory = PlayerInventory::default();
            inventory.ensure_seeded("Jedi Knight", 12, Some(&install), Some(&catalog));
            inventory.equipped[usize::from(SLOT_MAIN_HAND) - 1] =
                Some(flash_hud::panels::ItemEntry {
                    id: 5,
                    ..Default::default()
                });
            inventory.item_records.insert(5, "itm.test.found".into());
            let mut game = crate::new_game(false);
            game.progress_toon = Some(3);
            game.player_level = 13;

            let mut world = World::new();
            world.insert_resource(game);
            world.insert_resource(inventory);
            world.run_system_once(tell_armory_who_plays).unwrap();
            assert_eq!(world.resource::<Game>().player_level, 13);
            assert!(holds("itm.test.found"));
        });
    }
}

/// The rows of this many made-up characters, as the movie's list wants them.
#[cfg(test)]
pub(crate) fn test_rows(count: u32) -> Vec<Value> {
    let toons: Vec<Toon> = (1..=count).map(origin_tests::toon).collect();
    set_listed(Some(&toons));
    toons.iter().flat_map(Toon::row).collect()
}

#[cfg(test)]
mod origin_tests {
    use super::*;

    pub(super) fn toon(id: u32) -> Toon {
        Toon {
            id,
            name: format!("T{id}"),
            class: "jedi_knight".into(),
            level: 1,
            xp: 0,
            rested: Default::default(),
            planet: "Tython".into(),
            look: None,
            played: 0,
            area: None,
            at: None,
            kit: None,
            mode: MODE_CAMPAIGN,
            first_style: None,
            second_style: None,
            second_style_unlocked: false,
            active_loadout: 1,
            loadouts: Vec::new(),
            rules: None,
        }
    }

    #[test]
    fn the_class_rooms_stand_characters_where_their_lights_meet() {
        if tor_vfs::Install::find().is_none() {
            eprintln!("skipping: no SWTOR install found");
            return;
        }
        for info in &CLASSES {
            let spot = read_spot(info).unwrap_or_else(|| panic!("no spot for {}", info.label));
            assert!((spot.facing.length() - 1.0).abs() < 1e-4);
        }
        // Over the block of floor at the end of the Knight's hall, facing
        // away from the steps.
        let knight = read_spot(class_info("jedi_knight")).unwrap();
        assert!(
            knight.at.distance(Vec3::new(299.4, 4.5, 14.8)) < 0.3,
            "{:?}",
            knight.at
        );
        assert!(knight.facing.z > 0.99, "{:?}", knight.facing);
    }

    #[test]
    fn the_shown_character_stays_lit_and_a_deleted_one_gives_way_to_the_first() {
        let toons: Vec<Toon> = (1..=9).map(toon).collect();
        assert_eq!(selection(&toons, Some(8)), Some((8, false)));
        assert_eq!(selection(&toons, Some(42)), Some((1, true)));
        assert_eq!(selection(&toons, None), None);
        assert_eq!(selection(&[], Some(3)), None);
    }

    #[test]
    fn a_row_is_known_by_the_name_it_starts_with() {
        let names = [(4, "Jan"), (9, "Jan Ors"), (2, "Tython"), (5, "")];
        let id = |text| named_in_row(names, text);
        assert_eq!(id("Jan Tython Level 7 Sentinel"), Some(4));
        assert_eq!(id("Jan Ors Tython Level 7 Sentinel"), Some(9));
        assert_eq!(id("TYTHON Hutta Level 1 Vanguard"), Some(2));
        // The label of a button on the row does not matter.
        assert_eq!(id("Jan Tython PLAY Level 7 Sentinel"), Some(4));
        // Part of a word is no name.
        assert_eq!(id("Janice Tython Level 7 Sentinel"), None);
        assert_eq!(id(""), None);
        assert_eq!(named_in_row([], "Jan Tython"), None);
    }

    #[test]
    fn the_right_stick_turns_the_character_at_a_rate() {
        // One second turns as far at any frame rate.
        let slow: f64 = (0..30).map(|_| stick_turn(1.0, 1.0 / 30.0)).sum();
        let fast: f64 = (0..240).map(|_| stick_turn(1.0, 1.0 / 240.0)).sum();
        assert!((slow - f64::from(STICK_TURN_SPEED)).abs() < 1e-3);
        assert!((slow - fast).abs() < 1e-3);
        assert_eq!(stick_turn(-0.5, 0.1), -stick_turn(0.5, 0.1));
        // The slowest turn at a high frame rate is still a whole unit.
        assert!(stick_turn(0.05, 1.0 / 1000.0) * TURN_UNITS > 1.0);
    }

    #[test]
    fn deleting_a_character_removes_every_file_of_theirs() {
        let dir = std::env::temp_dir().join(format!("oh-del-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        save_to(&dir, &toon(3));
        save_to(&dir, &toon(4));
        swtor_world::save::save_quests_text(&dir, "4", "1001 1\n").unwrap();
        remove_toon_dir(&dir, 4);
        assert!(!swtor_world::save::char_dir(&dir, "4").exists());
        assert!(swtor_world::save::char_dir(&dir, "3").exists());
        let roster = swtor_world::save::LegacyRoster::load(&dir);
        assert!(roster.entries.iter().all(|e| e.id != "4"));
        assert!(roster.entries.iter().any(|e| e.id == "3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deleted_character_s_id_is_never_given_again() {
        let dir = std::env::temp_dir().join(format!("oh-ids-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(next_id(&dir, &[]), 1);
        save_to(&dir, &toon(5));
        assert_eq!(next_id(&dir, &[toon(3)]), 6);
        remove_toon_dir(&dir, 6);
        assert_eq!(next_id(&dir, &[toon(3)]), 7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_row_has_the_values_the_list_reads_in_their_places() {
        let mut t = toon(7);
        t.level = 52;
        t.kit = kit_of_style("sorcerer");
        let row = t.row();
        assert_eq!(row.len(), 17);
        assert_eq!(row[0], Value::String("T7".into()));
        assert_eq!(row[1], Value::Number(7.0));
        assert_eq!(row[2], Value::Bool(true));
        assert_eq!(row[3], Value::String("Tython".into()));
        assert_eq!(row[4], Value::String("larger/jediknight".into()));
        assert_eq!(row[5], Value::Number(52.0));
        assert_eq!(row[6], Value::String("Level 52 Sorcerer".into()));
        // Active, on no Venture, not pending.
        assert_eq!(row[11], Value::Bool(true));
        assert_eq!(row[12], Value::Number(CHARACTER_TYPE_STANDARD));
        assert_eq!(row[13], Value::Number(1.0));
        assert_eq!(row[14], Value::Bool(false));
        assert_eq!(row[16], Value::String("Jedi Knight".into()));
        // A Classic Venture character, as saved and read back.
        t.mode = 2;
        let saved = Toon::read(7, &t.write()).unwrap();
        assert_eq!(saved, t);
        assert_eq!(saved.row()[12], Value::Number(CHARACTER_TYPE_VENTURE));
        assert_eq!(saved.row()[13], Value::Number(2.0));
        // Played since: where they were last, not where they started.
        t.area = Some("4611686022825732973".into());
        let names = [("4611686022825732973".to_string(), "Korriban".to_string())];
        assert_eq!(t.location(&names.into()), "Korriban");
        assert_eq!(t.location(&Default::default()), "Tython");
        // No kit saved: the origin's own name.
        t.kit = None;
        assert_eq!(t.row()[6], Value::String("Level 52 Jedi Knight".into()));
    }

    #[test]
    fn the_account_holds_fifty_characters() {
        let toons: Vec<Toon> = (1..=20).map(toon).collect();
        let front = front_end(&toons);
        assert_eq!((front.characters, front.max_characters), (20, 50));
    }

    #[test]
    fn a_class_key_names_its_origin_whatever_kit_is_worn() {
        assert_eq!(origin_of_class("jedi_knight"), Some("Jedi Knight"));
        assert_eq!(origin_of_class(" Sith_Sorcerer "), Some("Sith Inquisitor"));
        assert_eq!(origin_of_class("spy"), Some("Imperial Agent"));
        assert_eq!(origin_of_class("nobody"), None);
    }

    #[test]
    fn a_mission_gives_the_second_style_once() {
        let mut state = LoadoutState {
            second_style_unlocked: false,
            ..Default::default()
        };
        assert!(!put_second_style(&mut state, "guardian", "guardian"));
        assert!(put_second_style(&mut state, "sorcerer", "guardian"));
        assert_eq!(state.first_style.as_deref(), Some("guardian"));
        assert_eq!(state.second_style.as_deref(), Some("sorcerer"));
        assert!(state.second_style_unlocked);
        assert!(!put_second_style(&mut state, "shadow", "guardian"));
        assert_eq!(state.second_style.as_deref(), Some("sorcerer"));
        // The style is saved with the character.
        let mut t = toon(12);
        t.first_style = state.first_style;
        t.second_style = state.second_style;
        t.second_style_unlocked = true;
        assert_eq!(Toon::read(12, &t.write()).unwrap(), t);
    }

    #[test]
    fn a_mirrored_style_takes_its_loadouts_along() {
        for (style, key, mirror, mirror_key) in MIRRORS {
            assert!(indices_of_discipline(style, key).is_some(), "{style} {key}");
            assert!(
                indices_of_discipline(mirror, mirror_key).is_some(),
                "{mirror} {mirror_key}"
            );
            assert_eq!(mirror_of(mirror, mirror_key), Some((style, key)));
        }
        let (li, di) = indices_of_discipline("guardian", "focus").unwrap();
        let mut kit = bare_kit(li, di, [1; 8]);
        kit.quickbar = vec!["7".into()];
        let mut state = LoadoutState {
            first_style: Some("guardian".into()),
            second_style: Some("sorcerer".into()),
            slots: vec![kit],
            ..Default::default()
        };
        assert!(!put_mirror_style(&mut state, "sentinel", "guardian"));
        assert!(!put_mirror_style(&mut state, "sniper", "guardian"));
        assert!(put_mirror_style(&mut state, "guardian", "guardian"));
        assert_eq!(state.first_style.as_deref(), Some("juggernaut"));
        assert_eq!(state.second_style.as_deref(), Some("sorcerer"));
        let kit = &state.slots[0];
        assert_eq!(style_of_kit(kit), "juggernaut");
        assert_eq!(kit.discipline_key, "rage");
        assert!(kit.quickbar.is_empty());
    }

    #[test]
    fn a_script_raises_the_level_and_sets_the_discipline() {
        assert_eq!(raise_from(72, 75), Some((75, 3)));
        assert_eq!(raise_from(79, 200), Some((80, 1)));
        assert_eq!(raise_from(75, 75), None);
        assert_eq!(raise_from(80, 75), None);

        let mut game = crate::new_game(true);
        let (li, di) = indices_of_discipline("guardian", "defense").unwrap();
        game.menu.gameplay.loadout = li;
        game.menu.gameplay.discipline = di;
        assert!(!set_discipline(&mut game, "sentinel", "combat"));
        assert!(set_discipline(&mut game, "guardian", "vigilance"));
        assert_eq!(game.menu.gameplay.chosen().key, "vigilance");
    }

    #[test]
    fn loadout_switch_swaps_discipline_and_bar() {
        let mut t = toon(11);
        t.second_style = Some("sorcerer".into());
        t.second_style_unlocked = true;
        t.active_loadout = 2;
        t.loadouts = vec![
            LoadoutSlot {
                slot: 1,
                name: "Tank".into(),
                loadout_key: "jedi_knight".into(),
                discipline_key: "defense".into(),
                utilities: [0, 1, 2, 0, 1, 2, 0, 1],
                quickbar: vec!["abl.jedi_knight.guardian_slash".into()],
                wheel: vec!["medpac".into(), "7".into()],
                gear: vec!["itm.chest.heavy".into()],
                outfit: Some(1),
            },
            LoadoutSlot {
                slot: 2,
                name: "Healer".into(),
                loadout_key: "sith_inquisitor".into(),
                discipline_key: "corruption".into(),
                utilities: [2, 2, 1, 1, 0, 0, 2, 1],
                quickbar: vec!["abl.sith_inquisitor.dark_infusion".into()],
                wheel: Vec::new(),
                gear: vec!["itm.chest.light".into()],
                outfit: Some(2),
            },
        ];
        let serialized = t.write();
        let parsed = Toon::read(11, &serialized).unwrap();
        assert_eq!(parsed, t);

        let mut game = crate::new_game(true);
        take_up_kit(&mut game, &parsed);
        assert_eq!(game.menu.gameplay.utilities, [2, 2, 1, 1, 0, 0, 2, 1]);
        game.bar_layout = vec![play::AbilityId(0xabc), play::AbilityId(7)];
        assert_eq!(game.wheel_places.layout, []);
        let medpacs = WheelSlot::Items(sim::consumables::ConsumableKind::Medpac);
        game.wheel_places.layout = vec![medpacs, WheelSlot::Ability(play::AbilityId(0xabc))];
        let staff = vec!["1=itm.staff".to_string()];
        let tank = switch_to_loadout(&game, 1, staff.clone()).expect("slot 1 exists");
        assert_eq!(style_of_kit(&tank), "guardian");
        assert_eq!(tank.utilities, [0, 1, 2, 0, 1, 2, 0, 1]);
        assert_eq!(tank.gear, ["itm.chest.heavy"]);
        // The loadout left keeps the gear and bar it was left with.
        let healer = switch_to_loadout(&game, 2, vec![]).expect("slot 2 exists");
        assert_eq!(healer.gear, staff);
        assert_eq!(bar_of(&healer), game.bar_layout);
        assert_eq!(wheel_of(&healer), game.wheel_places.layout);
        let first = [medpacs, WheelSlot::Ability(play::AbilityId(7))];
        assert_eq!(wheel_of(&tank), first);
        assert_eq!(create_player_loadout(&game, Some("Burst"), staff), Some(3));
        assert!(rename_loadout(&game, 3, "PvP Burst"));
        // Their progress is theirs only once it was read for them.
        let level = t.level;
        game.player_level = 33;
        game.player_rested_xp = 420;
        game.player_rested_ready = true;
        put_progress(&mut t, &game);
        assert_eq!(t.level, level);
        game.progress_toon = Some(t.id);
        put_progress(&mut t, &game);
        assert_eq!((t.level, t.rested.xp), (33, 420));
        // And all of it is saved with the character.
        put_loadouts(&mut t, &game);
        let saved = Toon::read(11, &t.write()).unwrap();
        assert_eq!(saved, t);
        assert_eq!(saved.active_loadout, 3);
        assert_eq!(saved.loadouts[2].name, "PvP Burst");
    }

    #[test]
    fn each_character_keeps_their_own_difficulty() {
        use input::options::{Difficulty, Rules};
        let mut t = toon(12);
        assert_eq!(t.rules, None, "one from an older build");
        let mut game = crate::new_game(true);
        let hard = Rules::new(Difficulty::Hard, false);
        game.menu.gameplay.set_rules(hard);
        put_loadouts(&mut t, &game);
        let text = t.write();
        assert!(text.contains("rules 75 75 75 200 0\n"), "{text}");
        let back = Toon::read(12, &text).unwrap();
        assert_eq!(back.own_rules(), hard);
        // A save that was loaded brings the kit back and not the difficulty.
        game.menu
            .gameplay
            .set_rules(Rules::new(Difficulty::Story, false));
        take_up_kit(&mut game, &back);
        assert_eq!(game.menu.gameplay.difficulty(), Difficulty::Story);
    }
}
