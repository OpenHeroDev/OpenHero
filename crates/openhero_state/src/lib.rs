//! Shared OpenHero state resources, coordinate helpers, and cross-plugin
//! request types so `viewer_area`, `viewer_combat`, and `openhero` share one
//! acyclic contract.

use bevy::prelude::*;

pub use viewer::{
    FoeWalk, Game, MainCamera, PLAYER, SharedCatalog, SharedInstall, Walk, area_to_bevy,
    bevy_to_area, from_bevy, to_bevy,
};

/// Every mission the install holds, read the first time a fight or an
/// interaction needs one. A session that never touches a quest pays
/// nothing for the data, and the read happens once.
#[derive(Resource, Default)]
pub struct QuestIndex {
    pub missions: Option<swtor_world::quests::Missions>,
    /// The install's missions being read on a worker thread, waited for the
    /// first time one is needed. The read is 2.2 s of the launch, and nothing
    /// needs it until a mission ticks or a conversation asks for its step.
    pub pending: Option<std::sync::Mutex<std::sync::mpsc::Receiver<swtor_world::quests::Missions>>>,
}

impl QuestIndex {
    /// The install's missions, waiting for the background read when it has not
    /// finished. `None` when none was ever started.
    pub fn missions(&mut self) -> Option<&swtor_world::quests::Missions> {
        if self.missions.is_none()
            && let Some(pending) = self.pending.take()
            && let Ok(waiting) = pending.into_inner()
        {
            self.missions = waiting.recv().ok();
        }
        self.missions.as_ref()
    }

    /// The install's missions once the background read has finished, without
    /// waiting for it.
    pub fn loaded(&mut self) -> Option<&swtor_world::quests::Missions> {
        if self.missions.is_none() {
            let read = self
                .pending
                .as_ref()
                .and_then(|p| p.lock().ok().and_then(|r| r.try_recv().ok()));
            if read.is_some() {
                self.missions = read;
                self.pending = None;
            }
        }
        self.missions.as_ref()
    }

    /// Starts reading the install's missions on a worker thread, once.
    pub fn start(
        &mut self,
        install: std::sync::Arc<tor_vfs::Install>,
        catalog: std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
    ) {
        if self.missions.is_some() || self.pending.is_some() {
            return;
        }
        let (send, waiting) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(swtor_world::quests::Missions::load(
                &install, &catalog, "en-us",
            ));
        });
        self.pending = Some(std::sync::Mutex::new(waiting));
    }
}

/// Asks for the player's weapon and ability bar to be rebuilt for the
/// loadout the options screen chose.
#[derive(Resource)]
pub struct LoadoutRequest;

/// Asks for the player's body model to be swapped to `g.menu.player`.
#[derive(Resource)]
pub struct PlayerModelRequest;

/// Asks for the viewer to restart in the Bounty Hunter ship test area.
#[derive(Resource)]
pub struct TestAreaRequest;

/// When the last start-up step ended (`perf_mark`).
#[derive(Resource, Default)]
pub struct StartupClock(pub Option<std::time::Instant>);

/// Present while the program shows the area picker. Nothing is built behind
/// the picker, so the window shows a plain dark background, and the sim does
/// not run.
#[derive(Resource)]
pub struct Picking;

/// Requests opening the area/map picker (`viewer::chooser::Picker`).
#[derive(Resource)]
pub struct OpenPickerRequest;

/// Marker for the fullscreen loading overlay shown while an area builds.
#[derive(Component)]
pub struct LoadingScreen;

/// What a run loads: an area by its id (with an optional taxi spawn point).
/// A plain run chooses in the area picker; `OPENHERO_AREA` chooses at start-up.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct AreaChoice {
    pub id: String,
    pub spawn: Option<swtor_world::areas::TaxiPoint>,
}

/// What the run asked for at start-up, if anything: `OPENHERO_AREA`.
/// `None` opens the area picker.
pub fn start_choice() -> Option<AreaChoice> {
    match viewer::run_env::var("OPENHERO_AREA") {
        Ok(id) if !id.trim().is_empty() => Some(AreaChoice {
            id: id.trim().to_string(),
            spawn: None,
        }),
        _ => None,
    }
}

/// Counts the areas loaded this run: systems that keep something about the
/// area they last saw (a spot, a cache) start again when it changes.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq)]
pub struct AreaGeneration(pub u32);

/// Marks a mesh entity that belongs to a destroyable mission object at the
/// given Bevy world position so `hide_destroyed` can hide it on destruction.
#[derive(Component)]
pub struct DestroyablePart(pub Vec3);

/// How long a corpse with nothing to loot stays before it goes (estimate).
pub const CORPSE_UNLOOTED_MS: u64 = 30_000;

/// How long an abandoned corpse still holding loot stays before it despawns (estimate).
pub const CORPSE_ABANDONED_MS: u64 = 180_000;

/// How long a looted corpse takes to fade away (estimate).
pub const CORPSE_LOOTED_FADE_MS: u64 = 2_000;

/// Whether a dead foe's body has gone: its corpse lingers a while first.
/// `loot` is its entry in `Game::corpse_loot`: an unlooted corpse holding
/// loot stays until `CORPSE_ABANDONED_MS` elapses, and one emptied goes
/// once it has faded.
pub fn corpse_gone(died_at: Option<u64>, loot: Option<Option<u64>>, now: u64) -> bool {
    match loot {
        Some(None) => died_at.is_some_and(|at| now >= at + CORPSE_ABANDONED_MS),
        Some(Some(emptied)) => now >= emptied + CORPSE_LOOTED_FADE_MS,
        None => died_at.is_some_and(|at| now >= at + CORPSE_UNLOOTED_MS),
    }
}

/// Pairs of 1x and 2x texture handles for the player and NPCs so conversations
/// can swap in 2x upscaled textures and restore 1x when the conversation ends.
#[derive(Resource, Default)]
pub struct CharacterUpscalePairs(pub Vec<viewer::materials::UpscalePair>);

fn hitch_log_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("OPENHERO_HITCHES").is_ok_and(|v| v == "1"))
}

/// With `OPENHERO_HITCHES=1`, a system that took more than 12 ms in one
/// frame says so when it returns (`let _slow = SlowSystem::new("name");`
/// at its top), so a hitch while walking names its cause.
pub struct SlowSystem(&'static str, std::time::Instant);

impl SlowSystem {
    pub fn new(name: &'static str) -> Self {
        SlowSystem(name, std::time::Instant::now())
    }
}

impl Drop for SlowSystem {
    fn drop(&mut self) {
        if hitch_log_enabled() {
            let ms = self.1.elapsed().as_secs_f64() * 1000.0;
            if ms > 12.0 {
                eprintln!("slow: {} took {ms:.0} ms", self.0);
            }
        }
    }
}

/// Reuses the shared `tor_vfs::Install` resource or opens it once and inserts it.
pub fn open_or_shared_install(
    commands: &mut Commands,
    shared: Option<&viewer::SharedInstall>,
) -> Option<std::sync::Arc<tor_vfs::Install>> {
    if let Some(shared) = shared {
        return Some(shared.0.clone());
    }
    let started = std::time::Instant::now();
    let root = tor_vfs::Install::find()?;
    let install = std::sync::Arc::new(tor_vfs::Install::open(&root).ok()?);
    info!(
        "perf: Install::open took {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    commands.insert_resource(viewer::SharedInstall(install.clone()));
    Some(install)
}

/// What the front end knows about each of the eight origin classes: its
/// ship, its origin-story icon (under `gfx/icons/larger/`), where its story
/// starts, and whether it is the Republic's.
pub struct ClassInfo {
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
pub const CLASSES: [ClassInfo; 8] = [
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

pub fn class_info(key: &str) -> &'static ClassInfo {
    CLASSES.iter().find(|c| c.key == key).unwrap_or(&CLASSES[0])
}

/// Action Mode tactile audio cues mapped to verified SWTOR Wwise sound events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionSoundCue {
    /// Standard directional block impact.
    BlockClash,
    /// Timed Perfect Block (within 250 ms): clash plus resonant deflect chime.
    PerfectBlockChime,
    /// Bash hit that interrupted an enemy cast or channel.
    BashInterruptChime,
    /// Bash hit without an interrupt.
    BashHit,
    /// Roll Dodge cloth/air whoosh.
    RollDodgeWhoosh,
    /// Low thud when attempting a dodge, bash, or break-free without enough stamina.
    StaminaLowThud,
    /// Distinct shatter cue when breaking free of crowd control.
    BreakFreeShatter,
    /// Crisp weapon-shift cue on Dual 5+1 Bar Swap.
    BarSwapShift,
}

/// Returns the `(ui_event, spatial_event, spatial_gain)` tuple for an
/// [`ActionSoundCue`], using verified SWTOR Wwise bank event names.
pub fn action_cue_events(
    cue: ActionSoundCue,
) -> (Option<&'static str>, Option<(&'static str, f32)>) {
    use swtor_world::combat_audio as ca;
    match cue {
        ActionSoundCue::BlockClash => (None, Some((ca::SABER_CLASH, 0.70))),
        ActionSoundCue::PerfectBlockChime => (
            Some("play_gui_interface_buttonclick"),
            Some((ca::DEFLECTION_CAST, 0.85)),
        ),
        ActionSoundCue::BashInterruptChime => (
            Some("play_gui_interface_windowtab"),
            Some((ca::SHIELD_ABSORB, 0.80)),
        ),
        ActionSoundCue::BashHit => (None, Some((ca::CHOKE_CRUNCH, 0.55))),
        ActionSoundCue::RollDodgeWhoosh => (None, Some((ca::ARMOR_FOLEY, 0.50))),
        ActionSoundCue::StaminaLowThud => (
            Some("play_gui_interface_error"),
            Some((ca::BODY_LAND, 0.45)),
        ),
        ActionSoundCue::BreakFreeShatter => (
            Some("play_gui_interface_generalwindowopen"),
            Some((ca::DEFLECTION_CAST, 0.90)),
        ),
        ActionSoundCue::BarSwapShift => (
            Some("play_gui_interface_windowtab"),
            Some((ca::ARMOR_FOLEY, 0.35)),
        ),
    }
}
