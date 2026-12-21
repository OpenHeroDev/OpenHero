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
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;
use flash_hud::Value;

use crate::flash::Overlay;
use crate::{Game, MainCamera};

/// One playable class: its data key, how it is named, the area of its
/// ship, its origin-story icon (under `gfx/icons/larger/`), where its story
/// starts, and whether it is the Republic's.
pub(crate) struct ClassInfo {
    pub key: &'static str,
    pub label: &'static str,
    pub ship: &'static str,
    pub icon: &'static str,
    pub planet: &'static str,
    pub republic: bool,
    /// Where character select stands them on the ship: how far to turn
    /// from the way the ship's arrival faces (degrees), and how many metres
    /// to step out that way, picked ship by ship for an open view. Used
    /// only when the front end's own rooms cannot be read.
    pub stand: (f32, f32),
    /// Their room in the front end's "Character Selection" area
    /// (`Char_Select_<room>`): a set of their ship's interior where SWTOR
    /// shows them.
    pub room: &'static str,
}

/// The eight classes in the Origin Stories panel's order: the Republic's
/// down its left side, then the Empire's down its right.
pub(crate) const CLASSES: [ClassInfo; 8] = [
    ClassInfo {
        key: "jedi_knight",
        label: "Jedi Knight",
        ship: "4611686051284476033",
        icon: "jediknight",
        planet: "Tython",
        republic: true,
        stand: (0.0, 0.0),
        room: "Knight",
    },
    ClassInfo {
        key: "jedi_wizard",
        label: "Jedi Consular",
        ship: "4611686051284471420",
        icon: "jediconsular",
        planet: "Tython",
        republic: true,
        stand: (0.0, 0.0),
        room: "Consular",
    },
    ClassInfo {
        key: "trooper",
        label: "Trooper",
        ship: "4611686053134031672",
        icon: "trooper",
        planet: "Ord Mantell",
        republic: true,
        stand: (0.0, 0.0),
        room: "Trooper",
    },
    ClassInfo {
        key: "smuggler",
        label: "Smuggler",
        ship: "4611686053487831502",
        icon: "smuggler",
        planet: "Ord Mantell",
        republic: true,
        stand: (270.0, 0.0),
        room: "Smuggler",
    },
    ClassInfo {
        key: "sith_warrior",
        label: "Sith Warrior",
        ship: "4611686051284477081",
        icon: "sithwarrior",
        planet: "Korriban",
        republic: false,
        stand: (90.0, 0.0),
        room: "Warrior",
    },
    ClassInfo {
        key: "sith_sorcerer",
        label: "Sith Inquisitor",
        ship: "4611686051284477465",
        icon: "sithsorcerer",
        planet: "Korriban",
        republic: false,
        stand: (90.0, 0.0),
        room: "Inquisitor",
    },
    ClassInfo {
        key: "spy",
        label: "Imperial Agent",
        ship: "4611686051849071159",
        icon: "spy",
        planet: "Hutta",
        republic: false,
        stand: (270.0, 0.0),
        room: "Agent",
    },
    ClassInfo {
        key: "bounty_hunter",
        label: "Bounty Hunter",
        ship: "4611686051849071023",
        icon: "bountyhunter",
        planet: "Hutta",
        republic: false,
        stand: (180.0, 0.0),
        room: "BountyHunter",
    },
];

pub(crate) fn class_info(key: &str) -> &'static ClassInfo {
    CLASSES.iter().find(|c| c.key == key).unwrap_or(&CLASSES[0])
}

/// Where a class's character stands in the front end, in Bevy metres, and
/// the way they face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Spot {
    pub at: Vec3,
    pub facing: Vec3,
}

/// A class's spot in the front end's "Character Selection" area, read once
/// from its room (`Char_Select_<room>`), by [`RIG_STAND`].
pub(crate) fn spot(class: &str) -> Option<Spot> {
    static SPOTS: Mutex<Option<std::collections::HashMap<&'static str, Option<Spot>>>> =
        Mutex::new(None);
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

/// The room of the spot shown now, for its lighting. The front end's rooms lie
/// within the bounds of others spread over the whole area, so where the
/// character stands does not tell it.
pub(crate) fn shown_room() -> Option<String> {
    SHOWN_SPOT.lock().ok().and_then(|s| *s)?;
    let class = viewer::run_env::var("OPENHERO_CLASS").ok()?;
    Some(format!("Char_Select_{}", class_info(&class).room))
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
    let placed = room.as_deref().map_or(vec![], |room| {
        swtor_world::lighting::placed_effects_from(&parsed.0, room)
    });
    for fx in placed {
        let Some(resolved) = swtor_world::fx::resolve(&install.0, &fx.spec, false) else {
            eprintln!("character select: effect {} did not resolve", fx.spec);
            continue;
        };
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

/// How far the player has turned the character round by dragging, in
/// thousandths of a radian (`cssDoRotate`).
static TURN: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// One saved character loadout slot (style, discipline, utilities,
/// quickbar, gear, and outfit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoadoutSlot {
    pub slot: u8,
    pub name: String,
    pub loadout_key: String,
    pub discipline_key: String,
    pub utilities: [u8; 8],
    pub quickbar: Vec<String>,
    pub gear: Vec<String>,
    pub outfit: Option<u32>,
}

/// In-memory multi-slot loadout and second combat style state for the
/// currently active character (or practice session).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoadoutState {
    pub second_style: Option<String>,
    pub second_style_unlocked: bool,
    pub active_loadout: u8,
    pub slots: Vec<LoadoutSlot>,
}

impl Default for LoadoutState {
    fn default() -> Self {
        Self {
            second_style: None,
            second_style_unlocked: true,
            active_loadout: 1,
            slots: Vec::new(),
        }
    }
}

pub(crate) const MAX_LOADOUT_SLOTS: u8 = 10;
pub(crate) const OPEN_LOADOUT_SLOTS: u8 = 4;

static LOADOUT_STATE: Mutex<Option<LoadoutState>> = Mutex::new(None);

fn parse_utilities(s: &str) -> [u8; 8] {
    let mut out = [input::options::UTILITY_DEFAULT; 8];
    for (i, part) in s.split(',').take(8).enumerate() {
        if let Ok(v) = part.trim().parse::<u8>() {
            out[i] = v;
        }
    }
    out
}

fn format_utilities(u: &[u8; 8]) -> String {
    u.iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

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

/// Initializes the active `LoadoutState` from a `Toon` (or current gameplay
/// settings if playing without a `.toon`).
pub(crate) fn init_loadout_state(
    toon: Option<&Toon>,
    loadout: usize,
    discipline: usize,
    utilities: [u8; 8],
) {
    let (lk, dk) = kit_keys(loadout, discipline);
    let state = match toon {
        Some(t) => {
            let mut slots = t.loadouts.clone();
            if slots.is_empty() {
                slots.push(LoadoutSlot {
                    slot: 1,
                    name: "Loadout 1".to_string(),
                    loadout_key: lk,
                    discipline_key: dk,
                    utilities,
                    quickbar: Vec::new(),
                    gear: Vec::new(),
                    outfit: None,
                });
            }
            LoadoutState {
                second_style: t.second_style.clone(),
                second_style_unlocked: t.second_style_unlocked,
                active_loadout: t.active_loadout.clamp(1, MAX_LOADOUT_SLOTS),
                slots,
            }
        }
        None => LoadoutState {
            second_style: None,
            second_style_unlocked: true,
            active_loadout: 1,
            slots: vec![LoadoutSlot {
                slot: 1,
                name: "Loadout 1".to_string(),
                loadout_key: lk,
                discipline_key: dk,
                utilities,
                quickbar: Vec::new(),
                gear: Vec::new(),
                outfit: None,
            }],
        },
    };
    if let Ok(mut guard) = LOADOUT_STATE.lock() {
        *guard = Some(state);
    }
}

/// Returns a snapshot of the active `LoadoutState`, seeding slot 1 from
/// `(loadout, discipline, utilities)` if not yet initialized.
pub(crate) fn current_loadout_state(
    loadout: usize,
    discipline: usize,
    utilities: [u8; 8],
) -> LoadoutState {
    if let Ok(mut guard) = LOADOUT_STATE.lock() {
        let state = guard.get_or_insert_with(|| {
            let (lk, dk) = kit_keys(loadout, discipline);
            LoadoutState {
                second_style: None,
                second_style_unlocked: true,
                active_loadout: 1,
                slots: vec![LoadoutSlot {
                    slot: 1,
                    name: "Loadout 1".to_string(),
                    loadout_key: lk,
                    discipline_key: dk,
                    utilities,
                    quickbar: Vec::new(),
                    gear: Vec::new(),
                    outfit: None,
                }],
            }
        });
        return state.clone();
    }
    LoadoutState::default()
}

/// Updates the currently active loadout slot's kit and utilities.
pub(crate) fn sync_active_loadout_kit(loadout: usize, discipline: usize, utilities: [u8; 8]) {
    let (lk, dk) = kit_keys(loadout, discipline);
    if let Ok(mut guard) = LOADOUT_STATE.lock() {
        let state = guard.get_or_insert_with(LoadoutState::default);
        let active = state.active_loadout.clamp(1, MAX_LOADOUT_SLOTS);
        if let Some(slot) = state.slots.iter_mut().find(|s| s.slot == active) {
            slot.loadout_key = lk;
            slot.discipline_key = dk;
            slot.utilities = utilities;
        } else {
            state.slots.push(LoadoutSlot {
                slot: active,
                name: format!("Loadout {active}"),
                loadout_key: lk,
                discipline_key: dk,
                utilities,
                quickbar: Vec::new(),
                gear: Vec::new(),
                outfit: None,
            });
        }
    }
}

/// Creates a new loadout in the first free open slot (`1..=OPEN_LOADOUT_SLOTS`)
/// copying the active kit, utilities, and gear, and makes it active.
pub(crate) fn create_player_loadout(
    name: Option<&str>,
    loadout: usize,
    discipline: usize,
    utilities: [u8; 8],
    gear: Vec<String>,
) -> Option<u8> {
    let (lk, dk) = kit_keys(loadout, discipline);
    let mut guard = LOADOUT_STATE.lock().ok()?;
    let state = guard.get_or_insert_with(LoadoutState::default);
    let free = (1..=OPEN_LOADOUT_SLOTS).find(|idx| !state.slots.iter().any(|s| s.slot == *idx))?;
    let label = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("Loadout {free}"), str::to_string);
    state.slots.push(LoadoutSlot {
        slot: free,
        name: label,
        loadout_key: lk,
        discipline_key: dk,
        utilities,
        quickbar: Vec::new(),
        gear,
        outfit: None,
    });
    state.slots.sort_by_key(|s| s.slot);
    state.active_loadout = free;
    Some(free)
}

/// Copies the active loadout's kit, utilities, and gear into `target_slot`.
pub(crate) fn copy_active_to_loadout(
    target_slot: u8,
    loadout: usize,
    discipline: usize,
    utilities: [u8; 8],
    gear: Vec<String>,
) -> bool {
    if !(1..=OPEN_LOADOUT_SLOTS).contains(&target_slot) {
        return false;
    }
    let (lk, dk) = kit_keys(loadout, discipline);
    let Ok(mut guard) = LOADOUT_STATE.lock() else {
        return false;
    };
    let state = guard.get_or_insert_with(LoadoutState::default);
    if let Some(slot) = state.slots.iter_mut().find(|s| s.slot == target_slot) {
        slot.loadout_key = lk;
        slot.discipline_key = dk;
        slot.utilities = utilities;
        slot.gear = gear;
    } else {
        state.slots.push(LoadoutSlot {
            slot: target_slot,
            name: format!("Loadout {target_slot}"),
            loadout_key: lk,
            discipline_key: dk,
            utilities,
            quickbar: Vec::new(),
            gear,
            outfit: None,
        });
        state.slots.sort_by_key(|s| s.slot);
    }
    true
}

/// Switches the active loadout to `target_slot`, returning its
/// `(loadout_idx, discipline_idx, utilities, gear)` if it exists.
pub(crate) fn switch_to_loadout(target_slot: u8) -> Option<(usize, usize, [u8; 8], Vec<String>)> {
    let mut guard = LOADOUT_STATE.lock().ok()?;
    let state = guard.as_mut()?;
    let slot = state.slots.iter().find(|s| s.slot == target_slot)?.clone();
    state.active_loadout = target_slot;
    let (li, di) = indices_for_keys(&slot.loadout_key, &slot.discipline_key);
    Some((li, di, slot.utilities, slot.gear))
}

/// Renames `target_slot` to `name`.
pub(crate) fn rename_loadout(target_slot: u8, name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(mut guard) = LOADOUT_STATE.lock() else {
        return false;
    };
    let Some(state) = guard.as_mut() else {
        return false;
    };
    if let Some(slot) = state.slots.iter_mut().find(|s| s.slot == target_slot) {
        slot.name = trimmed.to_string();
        true
    } else {
        false
    }
}

/// Sets or updates the character's second combat style.
pub(crate) fn set_second_style(style: &str) {
    if let Ok(mut guard) = LOADOUT_STATE.lock() {
        let state = guard.get_or_insert_with(LoadoutState::default);
        state.second_style = Some(style.to_string());
        state.second_style_unlocked = true;
    }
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
    /// Optional second unlocked Combat Style key (e.g. `"sorcerer"`).
    pub second_style: Option<String>,
    /// Whether the character has unlocked their second Combat Style slot.
    pub second_style_unlocked: bool,
    /// 1-based active loadout slot (`1..=10`).
    pub active_loadout: u8,
    /// Saved loadout slots.
    pub loadouts: Vec<LoadoutSlot>,
}

impl Toon {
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

    fn write(&self) -> String {
        let mut out = format!(
            "name {}\nclass {}\nlevel {}\nplanet {}\nplayed {}\n",
            self.name, self.class, self.level, self.planet, self.played
        );
        if self.xp > 0 {
            out.push_str(&format!("xp {}\n", self.xp));
        }
        if let Some(look) = &self.look {
            out.push_str(&format!("look {}\n", look.display()));
        }
        if let (Some(area), Some(at)) = (&self.area, &self.at) {
            out.push_str(&format!("area {area}\nat {at}\n"));
        }
        if let Some((loadout, discipline)) = &self.kit {
            out.push_str(&format!("kit {loadout} {discipline}\n"));
        }
        if self.mode != MODE_CAMPAIGN {
            out.push_str(&format!("mode {}\n", self.mode));
        }
        if let Some(style) = &self.second_style {
            out.push_str(&format!("second_style {style}\n"));
        }
        if self.second_style_unlocked {
            out.push_str("second_style_unlocked true\n");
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
                out.push_str(&format!("loadout_gear {} {}\n", slot.slot, slot.gear.join("|")));
            }
            if !slot.quickbar.is_empty() {
                out.push_str(&format!(
                    "loadout_bar {} {}\n",
                    slot.slot,
                    slot.quickbar.join("|")
                ));
            }
            if let Some(outfit) = slot.outfit {
                out.push_str(&format!("loadout_outfit {} {}\n", slot.slot, outfit));
            }
        }
        out
    }

    fn read(id: u32, text: &str) -> Option<Toon> {
        let mut toon = Toon {
            id,
            name: String::new(),
            class: "jedi_knight".into(),
            level: 1,
            xp: 0,
            planet: String::new(),
            look: None,
            played: 0,
            area: None,
            at: None,
            kit: None,
            mode: MODE_CAMPAIGN,
            second_style: None,
            second_style_unlocked: false,
            active_loadout: 1,
            loadouts: Vec::new(),
        };
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            let value = value.trim();
            match key {
                "name" => toon.name = value.to_string(),
                "class" => toon.class = value.to_string(),
                "level" => toon.level = value.parse().unwrap_or(1),
                "xp" => toon.xp = value.parse().unwrap_or(0),
                "planet" => toon.planet = value.to_string(),
                "look" if !value.is_empty() => toon.look = Some(PathBuf::from(value)),
                "played" => toon.played = value.parse().unwrap_or(0),
                "area" if !value.is_empty() => toon.area = Some(value.to_string()),
                "at" if !value.is_empty() => toon.at = Some(value.to_string()),
                "mode" => toon.mode = value.parse().unwrap_or(MODE_CAMPAIGN),
                "kit" => {
                    if let Some((l, d)) = value.split_once(' ') {
                        toon.kit = Some((l.trim().to_string(), d.trim().to_string()));
                    }
                }
                "second_style" if !value.is_empty() => {
                    toon.second_style = Some(value.to_string());
                }
                "second_style_unlocked" => {
                    toon.second_style_unlocked = value == "true" || value == "1";
                }
                "active_loadout" => {
                    toon.active_loadout = value.parse::<u8>().unwrap_or(1).clamp(1, MAX_LOADOUT_SLOTS);
                }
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
                        toon.loadouts.push(LoadoutSlot {
                            slot,
                            name: name.trim().to_string(),
                            loadout_key: lk.to_string(),
                            discipline_key: dk.to_string(),
                            utilities: parse_utilities(util_s),
                            quickbar: Vec::new(),
                            gear: Vec::new(),
                            outfit: None,
                        });
                    }
                }
                "loadout_gear" => {
                    if let Some((slot_s, items)) = value.split_once(' ')
                        && let Ok(slot) = slot_s.parse::<u8>()
                        && let Some(entry) = toon.loadouts.iter_mut().find(|s| s.slot == slot)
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
                        && let Some(entry) = toon.loadouts.iter_mut().find(|s| s.slot == slot)
                    {
                        entry.quickbar = items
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
                        && let Some(entry) = toon.loadouts.iter_mut().find(|s| s.slot == slot)
                    {
                        entry.outfit = Some(outfit);
                    }
                }
                _ => {}
            }
        }
        if toon.name.is_empty() {
            toon.name = toon.info().label.to_string();
        }
        if toon.planet.is_empty() {
            toon.planet = toon.info().planet.to_string();
        }
        Some(toon)
    }

    /// The sixteen values the movie's `createCharacterButtons` reads for one
    /// character: name, id, Republic or not, where they are, their origin
    /// story's icon, level, the "Level n Style" line, refundable, boosted,
    /// needs a new name, origin server, active, character type, preferred
    /// difficulty, pending, and season character.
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

/// The folder the characters are kept in.
fn roster_dir() -> Option<PathBuf> {
    input::settings_dir().map(|d| d.join("characters"))
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Every saved character, the last played first. The look the character
/// creator saved before there was a roster becomes the first character.
pub(crate) fn roster() -> Vec<Toon> {
    let Some(dir) = roster_dir() else {
        return vec![];
    };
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
            planet: "Tython".into(),
            look: Some(look),
            played: now(),
            area: None,
            at: None,
            kit: None,
            mode: MODE_CAMPAIGN,
            second_style: None,
            second_style_unlocked: false,
            active_loadout: 1,
            loadouts: Vec::new(),
        };
        save(&toon);
        toons.push(toon);
    }
    toons.sort_by(|a, b| b.played.cmp(&a.played).then(a.id.cmp(&b.id)));
    toons
}

/// The characters saved in `dir`, as they are on disk.
fn listed(dir: &Path) -> Vec<Toon> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("toon") {
                return None;
            }
            let id: u32 = path.file_stem()?.to_str()?.parse().ok()?;
            Toon::read(id, &std::fs::read_to_string(&path).ok()?)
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
        let toons = roster_dir().map(|d| listed(&d)).unwrap_or_default();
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

fn toon_path(id: u32) -> Option<PathBuf> {
    roster_dir().map(|d| d.join(format!("{id}.toon")))
}

fn save(toon: &Toon) {
    let Some(path) = toon_path(toon.id) else {
        return;
    };
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, toon.write()));
    if let Err(error) = written {
        eprintln!("character select: {}: {error}", path.display());
    }
}

/// Every file a character keeps beside their `.toon` in the roster folder
/// (`story::quests_path`, `outfitter::gear_path`, `taxi::discovered_path`
/// and `taxi::credits_path` name them): a deleted character takes all of
/// them, or the next character to get their id would inherit them.
const TOON_FILES: [&str; 5] = ["toon", "quests", "gear", "taxis", "credits"];

/// Removes a character's own files from `dir`.
fn remove_toon_files(dir: &Path, id: u32) {
    for ext in TOON_FILES {
        let _ = std::fs::remove_file(dir.join(format!("{id}.{ext}")));
    }
}

/// The file keeping the last id a character was given.
const LAST_ID: &str = "last_id.txt";

/// The id a new character gets: one past every id given before, whether
/// its character is kept, was deleted, or left files behind. An id is
/// never given twice (as SWTOR's character ids are not), so nothing kept
/// for a deleted character, on disk or in this run, reaches a new one.
fn next_id(dir: &Path, toons: &[Toon]) -> u32 {
    let given = std::fs::read_to_string(dir.join(LAST_ID))
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0);
    let files = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.path().file_stem()?.to_str()?.parse::<u32>().ok());
    let id = toons.iter().map(|t| t.id).chain(files).fold(given, u32::max) + 1;
    let kept = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(dir.join(LAST_ID), id.to_string()));
    if let Err(error) = kept {
        eprintln!("character select: {LAST_ID}: {error}");
    }
    id
}

fn delete(toon: &Toon) {
    if let Some(dir) = roster_dir() {
        remove_toon_files(&dir, toon.id);
    }
    // A look kept in the roster folder goes with its character; the
    // creator's own `character.look` stays.
    if let (Some(look), Some(dir)) = (&toon.look, roster_dir())
        && look.starts_with(&dir)
    {
        let _ = std::fs::remove_file(look);
    }
}

/// Adds the look the character creator just saved (`saved`) as a new
/// character of `class`, with its own copy of the look. Answers its id.
#[allow(dead_code)]
pub(crate) fn register_created(saved: &Path, class: &str) -> Option<u32> {
    let dir = roster_dir()?;
    let class = if CLASSES.iter().any(|i| i.key == class) {
        class
    } else {
        "jedi_knight"
    };
    let toons = roster();
    let id = next_id(&dir, &toons);
    let look = dir.join(format!("{id}.look"));
    if std::fs::create_dir_all(&dir).is_err() || std::fs::copy(saved, &look).is_err() {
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
        planet: info.planet.to_string(),
        look: Some(look),
        played: now(),
        area: None,
        at: None,
        kit: None,
        mode: MODE_CAMPAIGN,
        second_style: None,
        second_style_unlocked: false,
        active_loadout: 1,
        loadouts: Vec::new(),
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
    let Some(mut toon) = roster().into_iter().find(|t| t.id == id) else {
        return;
    };
    let p = body.translation();
    toon.area = Some(area.id.clone());
    toon.at = Some(format!("{:.2},{:.2},{:.2}", p.x, p.y, p.z));
    // The kit they fight with now, changed in the options or not, is theirs.
    toon.kit = Some(kit_keys(
        game.menu.gameplay.loadout,
        game.menu.gameplay.discipline,
    ));
    sync_active_loadout_kit(
        game.menu.gameplay.loadout,
        game.menu.gameplay.discipline,
        game.menu.gameplay.utilities,
    );
    let lstate = current_loadout_state(
        game.menu.gameplay.loadout,
        game.menu.gameplay.discipline,
        game.menu.gameplay.utilities,
    );
    toon.second_style = lstate.second_style;
    toon.second_style_unlocked = lstate.second_style_unlocked;
    toon.active_loadout = lstate.active_loadout;
    toon.loadouts = lstate.slots;
    // Their level and experience are their own (read back as they start:
    // `crate::experience::load_toon_progress`).
    if game.progress_toon == Some(id) {
        toon.level = u32::from(game.player_level.max(1));
        toon.xp = game.player_xp;
    }
    toon.played = now();
    save(&toon);
}

/// Asks to leave the game for character select (the menubar's Log Out).
#[derive(Resource)]
pub(crate) struct BackToSelect;

/// Saves where the character is and their quest log, then goes back to
/// character select showing them, without starting the program again.
pub(crate) fn back_to_select(
    mut commands: Commands,
    mut game: ResMut<Game>,
    area: Option<Res<viewer::AreaPlay>>,
    bodies: Query<(&crate::Body, &GlobalTransform)>,
) {
    commands.remove_resource::<BackToSelect>();
    save_place(area.as_deref(), &bodies, &game);
    crate::story::save_quests(&mut game);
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
        game.world.quests = Default::default();
        game.creating = false;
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
    for key in [
        "OPENHERO_PLAYER",
        "OPENHERO_CLASS",
        "OPENHERO_STORY",
        "OPENHERO_SPAWN_AT",
        "OPENHERO_TAXI",
    ] {
        viewer::run_env::remove(key);
    }
    crate::ccs::activate();
    crate::flash::change_root(world, flash_hud::CHARACTER_CREATE_ROOT);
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
    viewer::run_env::set("OPENHERO_CLASS", &toon.class);
    if let Some(record) = toon.record() {
        viewer::run_env::set("OPENHERO_PLAYER", record);
    }
    // Their own quest log is read as the area starts, and they fight with
    // their own kit: each character keeps a combat style of their own.
    let (loadout, discipline) = toon.kit_indices();
    let utilities = toon
        .loadouts
        .iter()
        .find(|s| s.slot == toon.active_loadout)
        .map_or([input::options::UTILITY_DEFAULT; 8], |s| s.utilities);
    init_loadout_state(Some(toon), loadout, discipline, utilities);
    if let Some(mut game) = world.get_resource_mut::<Game>() {
        game.world.quests = Default::default();
        game.menu.gameplay.loadout = loadout;
        game.menu.gameplay.discipline = discipline;
        game.menu.gameplay.utilities = utilities;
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
                TURN.fetch_add(
                    (by * std::f64::consts::TAU * 1000.0) as i64,
                    Ordering::Relaxed,
                );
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
    viewer::run_env::set("OPENHERO_CLASS", class);
    match toon.and_then(Toon::record) {
        Some(record) => viewer::run_env::set("OPENHERO_PLAYER", record),
        None => viewer::run_env::remove("OPENHERO_PLAYER"),
    }
    for key in ["OPENHERO_TOON", "OPENHERO_STORY"] {
        viewer::run_env::remove(key);
    }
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
/// class, `sorcerer`), which becomes their kit; `mode` the game mode.
pub(crate) fn create_toon(
    name: &str,
    class: &str,
    style: &str,
    mode: u32,
    look: &str,
) -> Result<u32, String> {
    let dir = roster_dir().ok_or("no settings folder")?;
    let toons = roster();
    if toons.iter().any(|t| t.name.eq_ignore_ascii_case(name)) {
        return Err(format!("{name} is taken"));
    }
    let id = next_id(&dir, &toons);
    let path = dir.join(format!("{id}.look"));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(
        &path,
        format!(
            "# {name}, made in the character creator.
{look}"
        ),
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
        planet: class_info(class).planet.to_string(),
        look: Some(path.clone()),
        played: now(),
        area: None,
        at: None,
        kit: kit_of_style(style),
        mode,
        second_style: None,
        second_style_unlocked: false,
        active_loadout: 1,
        loadouts: Vec::new(),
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
    viewer::run_env::set("OPENHERO_CLASS", class);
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
    viewer::run_env::set("OPENHERO_CLASS", &toon.class);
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
    mut walk: Option<ResMut<viewer::Walk>>,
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
                // In the front end every class has a room in the same area:
                // the character is changed where they stand and moved there.
                let in_front_end = SHOWN_SPOT.lock().ok().and_then(|s| *s).is_some();
                let same_ship = in_front_end
                    || current.is_some_and(|c| class_info(&c.class).ship == toon.info().ship);
                if same_ship
                    && let Some(players) = players.as_deref_mut()
                    && let Some(record) = toon.record()
                {
                    // The same ship: only the body changes.
                    let index = match players.slots.iter().position(|s| s.record == record) {
                        Some(i) => i,
                        None => {
                            players.slots.push(viewer_bodies::TestSlot {
                                label: toon.name.clone(),
                                record,
                                body: None,
                            });
                            game.menu.players.push(toon.name.clone());
                            players.slots.len() - 1
                        }
                    };
                    game.menu.player = index;
                    commands.insert_resource(crate::PlayerModelRequest);
                    if let Ok(mut s) = SHOWN.lock() {
                        *s = Some(id);
                    }
                    if in_front_end {
                        move_to_spot(&mut game, walk.as_deref_mut(), &toon.class);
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
                && !crate::ccs::take_command(&name, &args)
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
            }
            *until = now + 0.5;
        }
        // `pick`: targets what the hover pointer is over, as a click does.
        "pick" => {
            if let Some(g) = game.as_mut() {
                match crate::combat_input::hovered() {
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
                        me.map_or(0, |me| (0..3).map(|i| i64::from(at[i] - me[i]).pow(2)).sum::<i64>())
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
        // `interact`: the Interact action, as its key does.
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
                let ability = g.bar.iter().copied().find(named).or_else(|| {
                    g.world
                        .abilities
                        .iter()
                        .map(|d| d.id)
                        .find(|id| named(id) && g.world.cooldown_of(crate::PLAYER, *id).is_none())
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
    let shown_spot = SHOWN_SPOT.lock().ok().and_then(|s| *s);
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
    // The player turns the character round by dragging (`cssDoRotate`);
    // the camera stays.
    let spun = Quat::from_rotation_y(TURN.load(Ordering::Relaxed) as f32 / 1000.0);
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
    let side = Quat::from_rotation_y(-6f32.to_radians()) * ahead;
    let (at, look) = match shown_spot {
        // In the front end: through a long lens from further off, level
        // with the chest whatever their height, and aimed a little past
        // their left, as SWTOR does.
        Some(_) => {
            let aim = feet + Vec3::Y * (head - 0.33);
            (aim + side * 3.4 + Vec3::Y * 0.05, aim + right * 0.1)
        }
        None => (
            chest + side * 1.6 + Vec3::Y * 0.12,
            chest + Vec3::Y * 0.12 + right * 0.03,
        ),
    };
    let next_eye = Transform::from_translation(at).looking_at(look, Vec3::Y);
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
mod origin_tests {
    use super::*;

    fn toon(id: u32) -> Toon {
        Toon {
            id,
            name: format!("T{id}"),
            class: "jedi_knight".into(),
            level: 1,
            xp: 0,
            planet: "Tython".into(),
            look: None,
            played: 0,
            area: None,
            at: None,
            kit: None,
            mode: MODE_CAMPAIGN,
            second_style: None,
            second_style_unlocked: false,
            active_loadout: 1,
            loadouts: Vec::new(),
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
    fn deleting_a_character_removes_every_file_of_theirs() {
        let dir = std::env::temp_dir().join(format!("oh-del-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for id in [3, 4] {
            for ext in TOON_FILES {
                std::fs::write(dir.join(format!("{id}.{ext}")), "x").unwrap();
            }
        }
        remove_toon_files(&dir, 4);
        for ext in TOON_FILES {
            assert!(!dir.join(format!("4.{ext}")).exists(), "4.{ext} stays");
            assert!(dir.join(format!("3.{ext}")).exists(), "3.{ext} gone");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deleted_character_s_id_is_never_given_again() {
        let dir = std::env::temp_dir().join(format!("oh-ids-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(next_id(&dir, &[]), 1);
        // Files left by a character deleted before count as theirs.
        std::fs::write(dir.join("2.toon"), "x").unwrap();
        std::fs::write(dir.join("5.gear"), "x").unwrap();
        assert_eq!(next_id(&dir, &[toon(3)]), 6);
        // Character 6 deleted with all their files: 7 comes next, not 6.
        remove_toon_files(&dir, 6);
        assert_eq!(next_id(&dir, &[toon(3)]), 7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_row_has_the_values_the_list_reads_in_their_places() {
        let mut t = toon(7);
        t.level = 52;
        t.kit = kit_of_style("sorcerer");
        let row = t.row();
        assert_eq!(row.len(), 16);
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
                gear: vec!["itm.chest.light".into()],
                outfit: Some(2),
            },
        ];
        let serialized = t.write();
        let parsed = Toon::read(11, &serialized).unwrap();
        assert_eq!(parsed, t);

        init_loadout_state(Some(&parsed), 0, 0, [input::options::UTILITY_DEFAULT; 8]);
        let (li, di, utils, gear) = switch_to_loadout(1).expect("slot 1 exists");
        assert_eq!(input::options::LOADOUTS[li].0, "jedi_knight");
        assert_eq!(input::options::DISCIPLINES[li][di].key, "defense");
        assert_eq!(utils, [0, 1, 2, 0, 1, 2, 0, 1]);
        assert_eq!(gear, vec!["itm.chest.heavy".to_string()]);

        let created = create_player_loadout(
            Some("Burst"),
            li,
            di,
            utils,
            vec!["itm.chest.heavy".into()],
        )
        .expect("slot 3 free");
        assert_eq!(created, 3);
        assert!(rename_loadout(3, "PvP Burst"));
        let state = current_loadout_state(li, di, utils);
        assert_eq!(state.active_loadout, 3);
        assert_eq!(
            state.slots.iter().find(|s| s.slot == 3).map(|s| s.name.as_str()),
            Some("PvP Burst")
        );
    }
}
