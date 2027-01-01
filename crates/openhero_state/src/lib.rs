//! Shared OpenHero state resources, coordinate helpers, and cross-plugin
//! request types so `viewer_area`, `viewer_combat`, and `openhero` share one
//! acyclic contract.

use bevy::prelude::*;

pub mod menu_pad;
pub mod phases;

pub use menu_pad::{
    ButtonChanges, MenuPadGate, PadFrame, PadScreen, START_HOLD_SECONDS, pad_button,
    pad_button_is_down, pad_screen,
};
pub use viewer::{
    FoeWalk, Game, MainCamera, PLAYER, SharedCatalog, SharedInstall, Walk, area_to_bevy,
    bevy_to_area, from_bevy, to_bevy,
};

/// Every mission the install holds, read the first time a fight or an
/// interaction needs one. A session that never touches a quest pays
/// nothing for the data, and the read happens once.
#[derive(Resource, Default)]
pub struct QuestIndex {
    pub missions: Option<swtor_story::quests::Missions>,
    /// The install's missions being read on a worker thread, waited for the
    /// first time one is needed. The read is 2.2 s of the launch, and nothing
    /// needs it until a mission ticks or a conversation asks for its step.
    pub pending: Option<std::sync::Mutex<std::sync::mpsc::Receiver<swtor_story::quests::Missions>>>,
    /// Missions a reset or a test command took out of the log since the
    /// story last looked: started over, not abandoned, so their failure
    /// scripts don't run.
    pub started_over: Vec<u64>,
}

impl QuestIndex {
    /// The install's missions, waiting for the background read when it has not
    /// finished. `None` when none was ever started.
    pub fn missions(&mut self) -> Option<&swtor_story::quests::Missions> {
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
    pub fn loaded(&mut self) -> Option<&swtor_story::quests::Missions> {
        if self.missions.is_none() {
            use std::sync::mpsc::TryRecvError;
            let read = self
                .pending
                .as_ref()
                .and_then(|p| p.lock().ok().map(|r| r.try_recv()));
            match read {
                Some(Ok(missions)) => {
                    self.missions = Some(missions);
                    self.pending = None;
                }
                // The read broke off, so there is nothing left to wait for.
                Some(Err(TryRecvError::Disconnected)) => self.pending = None,
                Some(Err(TryRecvError::Empty)) | None => {}
            }
        }
        self.missions.as_ref()
    }

    /// The missions that decide what stands in the area `area_id`, waiting for
    /// the background read like [`Self::missions`]. No mission plays in the
    /// front end, so nothing waits for them there.
    pub fn for_area(&mut self, area_id: &str) -> Option<&swtor_story::quests::Missions> {
        if area_id == FRONT_END_AREA {
            self.loaded()
        } else {
            self.missions()
        }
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
            let _ = send.send(swtor_story::quests::Missions::load(
                &install, &catalog, "en-us",
            ));
        });
        self.pending = Some(std::sync::Mutex::new(waiting));
    }
}

/// SWTOR's front-end area, "Character Selection": the class ships' rooms,
/// and the creator's backdrops and stages.
pub const FRONT_END_AREA: &str = "livecontent/systemgenerated/3758002374";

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

/// How long a body takes to dissolve, just before its foe comes back
/// (estimate).
pub const CORPSE_FADE_MS: u64 = 2_000;

/// How far a dead foe's body has dissolved (0 whole, 1 gone). A body stays
/// whole, looted or not, until the last [`CORPSE_FADE_MS`] before its foe
/// comes back at `respawn_at`. One whose foe never comes back stays.
pub fn corpse_fade(respawn_at: Option<u64>, now: u64) -> f32 {
    respawn_at.map_or(0.0, |at| {
        1.0 - (at.saturating_sub(now) as f32 / CORPSE_FADE_MS as f32).min(1.0)
    })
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

/// With `OPENHERO_HITCHES=1`, names each step of a system that took more than
/// 12 ms, for a system whose [`SlowSystem`] line does not say enough.
pub struct SlowSteps(&'static str, std::time::Instant);

impl SlowSteps {
    pub fn new(system: &'static str) -> Self {
        SlowSteps(system, std::time::Instant::now())
    }

    /// Ends the step called `step` and starts the next one.
    pub fn mark(&mut self, step: &str) {
        let now = std::time::Instant::now();
        let ms = now.duration_since(self.1).as_secs_f64() * 1000.0;
        self.1 = now;
        if hitch_log_enabled() && ms > 12.0 {
            eprintln!("slow step: {}, {step}, took {ms:.0} ms", self.0);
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
    /// Low thud when a dodge, a bash, a break free or a sprint is not ready yet.
    NotReadyThud,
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
    use swtor_combat_data::combat_audio as ca;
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
        ActionSoundCue::NotReadyThud => (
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

/// Placed area NPC entities awaiting hostility check and `Brain::swtor` wiring.
#[derive(Resource, Default)]
pub struct PendingAreaEnemies {
    pub queue: Vec<(Entity, viewer::model::Spawner)>,
    pub encounter_groups: std::collections::HashMap<u64, u32>,
    pub next_group: u32,
    pub armed_count: usize,
    pub logged_summary: bool,
    /// Placed NPCs a mission has the player defeat that stand peaceful
    /// until then (their faction is friendly), with the names a kill task
    /// may give them (spawner, encounter, NPC record): Callef, who talks
    /// first.
    pub dormant: Vec<(Entity, viewer::model::Spawner, [String; 3])>,
    /// Queued again when a mission task activates: armed as a mission's
    /// target whatever their faction, and set on the player at once.
    pub forced: std::collections::HashSet<Entity>,
    /// Optional per-entity faction override (`npcFaction` / `nppFaction`)
    /// applied when arming pending enemies.
    pub faction_overrides: std::collections::HashMap<Entity, i64>,
}

impl PendingAreaEnemies {
    pub fn group_for(&mut self, encounter_instance: Option<u64>) -> Option<u32> {
        let inst = encounter_instance?;
        if let Some(&group) = self.encounter_groups.get(&inst) {
            return Some(group);
        }
        self.next_group = self.next_group.saturating_add(1).max(1);
        let group = self.next_group;
        self.encounter_groups.insert(inst, group);
        Some(group)
    }
}

#[derive(Resource, Clone)]
pub struct ParsedAreaCache(pub std::sync::Arc<swtor_world::areas::ParsedArea>);

/// Named times inside one loading step, printed as one `perf:` line at its
/// end. A step whose total is surprising then says which phase grew, instead
/// of leaving it inside the total.
pub struct Marks {
    pub started: std::time::Instant,
    pub last: std::time::Instant,
    pub parts: Vec<(&'static str, f64)>,
}

impl Marks {
    pub fn new() -> Self {
        let now = std::time::Instant::now();
        Self {
            started: now,
            last: now,
            parts: Vec::new(),
        }
    }

    /// Records the time since the previous mark under this name.
    pub fn mark(&mut self, name: &'static str) {
        let now = std::time::Instant::now();
        self.parts
            .push((name, now.duration_since(self.last).as_secs_f64() * 1000.0));
        self.last = now;
    }

    pub fn line(&self, what: &str) -> String {
        let parts: Vec<String> = self
            .parts
            .iter()
            .map(|(name, ms)| format!("{name} {ms:.0} ms"))
            .collect();
        format!(
            "perf: {what} took {:.0} ms in all ({})",
            self.started.elapsed().as_secs_f64() * 1000.0,
            parts.join(", ")
        )
    }
}

impl Default for Marks {
    fn default() -> Self {
        Self::new()
    }
}

/// The story this run was started for, until its intro has played.
#[derive(Resource)]
pub struct StoryRun {
    pub start: swtor_story::story::ClassStart,
    pub since: std::time::Instant,
}

/// Late-bound callbacks registered by `openhero` at startup so plugin crates
/// (`viewer_area`, `viewer_combat`) never depend back on `openhero`.
#[derive(Clone, Copy)]
pub struct OpenHeroHooks {
    pub save_quests: fn(&mut Game),
    pub current_toon: fn() -> Option<u32>,
    pub task_line: fn(&swtor_story::quests::Missions, u64, i64) -> String,
    pub report_mission_changes:
        fn(&mut Game, &swtor_story::quests::Missions, Vec<swtor_story::quests::Change>),
    pub train_pending_abilities: fn(&mut Game, &mut i64) -> Vec<(play::AbilityId, String, u32)>,
    pub settings_camera_components:
        fn(&bevy::ecs::world::World) -> Vec<bevy::ecs::component::ComponentId>,
    pub armory_wait_state: fn(&bevy::ecs::world::World) -> (bool, bool, bool, bool),
    pub inventory_items: fn(&bevy::ecs::world::World) -> (Vec<String>, Vec<String>),
    pub begin_story: fn(&mut Commands, String),
    pub run_on_interact: fn(
        &str,
        &str,
        &tor_vfs::Install,
        &swtor_world::catalog::PrototypeCatalog,
        Option<[f32; 3]>,
    ),
    pub run_on_use: fn(
        &mut Game,
        &str,
        &str,
        &swtor_story::quests::Missions,
        &tor_vfs::Install,
        &swtor_world::catalog::PrototypeCatalog,
        Option<[f32; 3]>,
    ) -> bool,
    pub use_taxi_pad: fn([f32; 3]),
    pub complete_mission_reward:
        fn(&mut Game, &swtor_story::quests::Mission, &swtor_story::quests::Missions, (i64, i64)),
    pub grant_for_kill: fn(&mut Game, &mut QuestIndex, play::EntityId),
    pub set_player_first_person: fn(bool),
    pub charselect_lens: fn() -> f32,
    pub aura_slot_id: fn(play::AbilityId, play::EntityId, play::EntityId) -> u32,
    pub refusal_message: fn(sim::Refusal, swtor_combat_data::arsenal::Resource) -> &'static str,
    pub set_proc_abilities_from_kit: fn(&swtor_combat_data::arsenal::Kit),
    pub set_player_interrupt: fn(Option<play::AbilityId>),
    pub set_style: fn(&mut Game, viewer::options::CombatStyle, bool),
    pub save_gameplay: fn(&mut Game),
    pub save_profiles: fn(&mut Game),
    pub has_pending_intro: fn(&str) -> bool,
    pub quests_path: fn() -> Option<std::path::PathBuf>,
    pub reopen_intro: fn(
        &mut Game,
        &str,
        Option<&tor_vfs::Install>,
        Option<&swtor_world::catalog::PrototypeCatalog>,
    ) -> bool,
    pub scripted_press: fn(KeyCode) -> bool,
    pub grant_bag_items: fn(&mut Commands, Vec<String>),
    pub open_mailbox_hud: fn(&mut Commands, swtor_story::mail::MailInbox),
    pub request_hud_layout: fn(&mut Commands, usize),
    pub request_hud_scale: fn(&mut Commands, f32),
    pub flash_hud_compiled: bool,
}

impl Default for OpenHeroHooks {
    fn default() -> Self {
        Self {
            save_quests: |_| {},
            current_toon: || None,
            task_line: |_, _, _| String::new(),
            report_mission_changes: |_, _, _| {},
            train_pending_abilities: |_, _| Vec::new(),
            settings_camera_components: |_| Vec::new(),
            armory_wait_state: |_| (false, false, false, false),
            inventory_items: |_| (Vec::new(), Vec::new()),
            begin_story: |_, _| {},
            run_on_interact: |_, _, _, _, _| {},
            run_on_use: |_, _, _, _, _, _, _| false,
            use_taxi_pad: |_| {},
            complete_mission_reward: |_, _, _, _| {},
            grant_for_kill: |_, _, _| {},
            set_player_first_person: |_| {},
            charselect_lens: || 0.75,
            aura_slot_id: |_, _, _| 0,
            refusal_message: |_, _| "",
            set_proc_abilities_from_kit: |_| {},
            set_player_interrupt: |_| {},
            set_style: |_, _, _| {},
            save_gameplay: |_| {},
            save_profiles: |_| {},
            has_pending_intro: |_| false,
            quests_path: || None,
            reopen_intro: |_, _, _, _| false,
            scripted_press: |_| false,
            grant_bag_items: |_, _| {},
            open_mailbox_hud: |_, _| {},
            request_hud_layout: |_, _| {},
            request_hud_scale: |_, _| {},
            flash_hud_compiled: false,
        }
    }
}

static HOOKS: std::sync::RwLock<Option<OpenHeroHooks>> = std::sync::RwLock::new(None);

/// Registers the `openhero` runtime callbacks once during startup.
pub fn register_hooks(hooks: OpenHeroHooks) {
    if let Ok(mut slot) = HOOKS.write() {
        *slot = Some(hooks);
    }
}

/// Returns the registered `openhero` callbacks, or no-op defaults in unit tests.
pub fn hooks() -> OpenHeroHooks {
    HOOKS.read().ok().and_then(|slot| *slot).unwrap_or_default()
}

/// The record catalog being built on a worker (`start_catalog_build`). While
/// it is present, an area's start-up waits for it with the loading screen
/// drawing, instead of building it again on the main thread.
#[derive(Resource)]
pub struct CatalogBuild(
    pub bevy::tasks::Task<std::sync::Arc<swtor_world::catalog::PrototypeCatalog>>,
);

pub fn start_catalog_build(commands: &mut Commands, install: std::sync::Arc<tor_vfs::Install>) {
    let task = viewer::loaders::pool().spawn(async move {
        let started = std::time::Instant::now();
        let catalog = swtor_world::catalog::PrototypeCatalog::for_game(&install);
        info!(
            "perf: the list of the game's records took {:.1} ms on a worker, from {}",
            started.elapsed().as_secs_f64() * 1000.0,
            if catalog.from_cache_folder() {
                "the cache folder"
            } else {
                "the archives"
            }
        );
        std::sync::Arc::new(catalog)
    });
    commands.insert_resource(CatalogBuild(task));
}

pub fn build_or_shared_catalog(
    commands: &mut Commands,
    shared: Option<&viewer::SharedCatalog>,
    install: &tor_vfs::Install,
) -> std::sync::Arc<swtor_world::catalog::PrototypeCatalog> {
    if let Some(shared) = shared {
        return shared.0.clone();
    }
    let started = std::time::Instant::now();
    let catalog = std::sync::Arc::new(swtor_world::catalog::PrototypeCatalog::with_abilities(
        install,
    ));
    info!(
        "perf: PrototypeCatalog::with_abilities took {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    commands.insert_resource(viewer::SharedCatalog(catalog.clone()));
    catalog
}

/// The UI sound banks being read on a background worker at start-up.
#[derive(Resource)]
pub struct UiBanksLoad(pub bevy::tasks::Task<Result<swtor_world::sfx::SoundBanks, String>>);

/// Every enemy record, read once when the abilities are read.
#[derive(Resource, Default)]
pub struct EnemyList {
    pub records: Vec<String>,
}

/// An enemy to place, as the spawner asks.
#[derive(Resource)]
pub struct SpawnRequest(pub String);

/// Opens the enemy spawner list, as the options screen asks.
#[derive(Resource)]
pub struct OpenRequest;

/// Removes every enemy, as the options screen asks.
#[derive(Resource)]
pub struct RemoveRequest;

/// The records the spawner list offers: every `npc.` record with an `enemy` part.
pub fn enemy_records(catalog: &swtor_world::catalog::PrototypeCatalog) -> Vec<String> {
    catalog
        .names_starting_with("npc.")
        .into_iter()
        .filter(|n| n.split('.').any(|part| part == "enemy"))
        .collect()
}

/// Allocates a unique `EntityId` not used by any unit in `world` or previously allocated.
pub fn free_id(world: &sim::World) -> play::EntityId {
    static HIGHEST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(99);
    let most = world.units.iter().map(|u| u.id.0).max().unwrap_or(0);
    let next = most.max(HIGHEST.load(std::sync::atomic::Ordering::Relaxed)) + 1;
    HIGHEST.fetch_max(next, std::sync::atomic::Ordering::Relaxed);
    play::EntityId(next)
}

/// Requests opening the character creator screen.
#[derive(Resource)]
pub struct CreatorRequest;

/// Origin of the off-stage character creator studio room.
pub const STUDIO_ORIGIN: Vec3 = Vec3::new(0.0, -500.0, 0.0);

/// The extra combat rules the simulation uses. The action style uses the ones
/// the player switched on. The other styles use none of them.
pub fn action_rules(
    style: viewer::options::CombatStyle,
    gameplay: &input::options::Gameplay,
) -> sim::Rules {
    if style != viewer::options::CombatStyle::Action {
        return sim::Rules::default();
    }
    sim::Rules {
        dodge: gameplay.action_dodge,
        block: gameplay.action_block,
        light_heavy: gameplay.action_light_heavy,
        bash: gameplay.action_bash,
        break_free: gameplay.action_break_free,
        off_balance: gameplay.action_off_balance,
        sprint: gameplay.action_sprint,
        free_aim: gameplay.action_free_aim,
        aim_bonus: gameplay.action_aim_bonus,
        headshots: gameplay.action_headshots,
    }
}

/// Builds a fresh `Game` resource for startup or unit tests.
pub fn new_game(scripted: bool) -> Game {
    use viewer::options::CombatStyle;
    let mut log = vec![];
    let style = if scripted && std::env::var("OPENHERO_SHOT_ACTION").is_ok_and(|v| v == "1") {
        CombatStyle::Action
    } else {
        CombatStyle::saved()
    };
    let action = style == CombatStyle::Action;
    let (mut world, rotation) = viewer::demo_world();
    if scripted {
        world.units[0].position = [0, 550, 0];
    }
    let return_to = world
        .units
        .iter()
        .find(|u| u.id == PLAYER)
        .map_or([0, 0, 0], |u| u.position);
    let (keys, pad) = viewer::options::defaults(style);
    let defaults = [keys, pad];
    let mut profiles: Vec<input::Profile> = if let Some(dir) = input::settings_dir() {
        let paths = style.profile_files().map(|f| dir.join(f));
        paths
            .iter()
            .zip(defaults)
            .map(|(path, d)| {
                let (mut p, warning) = input::Profile::load_or(path, d);
                if let Some(w) = warning {
                    log.push(format!("controls: {w}"));
                }
                if action && p.migrate_action() {
                    let _ = p.save(path);
                }
                p
            })
            .collect()
    } else {
        defaults.to_vec()
    };
    let subtitle = input::settings_dir()
        .map(|d| d.join("subtitles.txt"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map_or_else(viewer::options::SubtitleStyle::default, |s| {
            viewer::options::SubtitleStyle::from_text(&s)
        });
    let saved = input::settings_dir()
        .map(|d| d.join("gameplay.txt"))
        .and_then(|p| std::fs::read_to_string(p).ok());
    let mut gameplay = input::options::Gameplay::load(saved.as_deref(), action);
    if let Ok(v) = std::env::var("OPENHERO_CLOTH_PHYSICS") {
        gameplay.cloth_physics = v != "0" && !v.eq_ignore_ascii_case("false");
    }
    if let Ok(v) = std::env::var("OPENHERO_SIM_POP") {
        gameplay.sim_pop = match v.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "false" => 0,
            "low" => 1,
            "1" | "true" | "med" | "medium" => 2,
            "high" => 3,
            _ => gameplay.sim_pop,
        };
    }
    if let Ok(v) = std::env::var("OPENHERO_GOD_MODE") {
        gameplay.god_mode = v == "1" || v.eq_ignore_ascii_case("true");
    }
    if let Ok(v) = std::env::var("OPENHERO_AUTOPLAY") {
        gameplay.autoplay = v == "1" || v.eq_ignore_ascii_case("true");
    }
    if let Ok(v) = std::env::var("OPENHERO_LOADOUT")
        && let Some(i) = input::options::LOADOUTS.iter().position(|(k, _)| *k == v)
    {
        gameplay.loadout = i;
    }
    if let Ok(v) = std::env::var("OPENHERO_DISCIPLINE")
        && let Some(i) = input::options::DISCIPLINES[gameplay.loadout]
            .iter()
            .position(|d| d.key == v)
    {
        gameplay.discipline = i;
    }
    world.set_rules(action_rules(style, &gameplay));
    // A saved profile from before the ability wheel has no key for it.
    if gameplay.ability_wheel
        && let Some(dir) = input::settings_dir()
    {
        for (profile, file) in profiles.iter_mut().zip(style.profile_files()) {
            if profile.add_wheel_key() {
                let _ = profile.save(&dir.join(file));
            }
        }
    }
    let hud_scale = std::env::var("OPENHERO_HUD_SCALE")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .map(|s| s.clamp(0.5, 1.5))
        .unwrap_or_else(|| {
            input::settings_dir()
                .map(|d| d.join("hud_scale.txt"))
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|s| s.trim().parse::<f32>().ok())
                .map(|s| s.clamp(0.5, 1.5))
                .unwrap_or(0.0)
        });
    let combat_log_file = if std::env::var("OPENHERO_COMBAT_LOG").is_ok_and(|v| v == "1") {
        let dir = std::path::PathBuf::from("CombatLogs");
        let _ = std::fs::create_dir_all(&dir);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        std::fs::File::create(dir.join(format!("combat_{ts}.txt"))).ok()
    } else {
        None
    };
    Game {
        world,
        rotation,
        mapper: input::Mapper::new(profiles),
        rig: {
            let mut r = play::camera::Rig::default();
            if action {
                r.toggle();
            }
            r
        },
        soft: {
            let mut s = play::targeting::Soft::default();
            s.range = 3_000.0;
            s.capsule_radius = 40.0;
            s.capsule_height = 190.0;
            s
        },
        repeat: play::repeat::Repeater::default(),
        queue: play::queue::Queue::default(),
        style,
        tactical: Default::default(),
        queued: vec![],
        movement: (0.0, 0.0),
        frame: input::Frame::default(),
        facing: 0.0,
        sprinting: false,
        walking: false,
        holster: false,
        sit: false,
        talk_left: false,
        talk_tail: Vec::new(),
        scene: Default::default(),
        escape: false,
        autorun: false,
        focus_target: None,
        camera_height: play::camera::HeightSmoother::default(),
        camera_boom: play::camera::BoomState::default(),
        hover: None,
        interactables: vec![],
        interact_channel: None,
        item_cast: None,
        combat_log_file,
        steer_keys: Default::default(),
        picked_npc: None,
        steered: false,
        turn_rate: 0.0,
        log,
        caption: String::new(),
        talk: None,
        respawn: vec![],
        alignment_flash: vec![],
        defeat: None,
        revive_choice: None,
        holocall: None,
        holocall_caller: None,
        talk_object: None,
        return_to,
        med_centers: vec![],
        orbit: false,
        mouse_steer: false,
        mouse_run: false,
        zoom_target: play::camera::Rig::default().distance,
        body_yaw: 0.0,
        loco_bearing: 0.0,
        npcs: vec![],
        foe_names: std::collections::HashMap::new(),
        companion_records: std::collections::HashMap::new(),
        overlay_requests: Vec::new(),
        overlay_preload: Vec::new(),
        foe_records: std::collections::HashMap::new(),
        foe_respawns: std::collections::HashMap::new(),
        foe_spawners: std::collections::HashMap::new(),
        npc_attitudes: std::collections::HashMap::new(),
        phased_units: vec![],
        foe_died_at: std::collections::HashMap::new(),
        corpse_loot: std::collections::HashMap::new(),
        loot_request: None,
        interact_target: None,
        answer_call: false,
        player_level: 1,
        player_xp: 0,
        player_xp_needed: 0,
        player_rested_xp: 0,
        player_is_resting: false,
        player_rested_ready: false,
        progress_toon: None,
        used_object: None,
        destroyed_objects: Default::default(),
        destroyed_spots: vec![],
        stats_level: 0,
        kit_level: 0,
        area_level_cap: None,
        area_level_floor: None,
        foe_levels: std::collections::HashMap::new(),
        foe_toughness: std::collections::HashMap::new(),
        player_weapons: None,
        bar_layout: vec![],
        bar: viewer::DEMO_SLOTS
            .iter()
            .map(|n| play::rotation::ability(n))
            .collect(),
        bar_keys: Vec::new(),
        hud_pointer: false,
        hud_clicks: Vec::new(),
        hud_cancel_effects: Vec::new(),
        basic: play::rotation::ability(viewer::BASIC_ATTACK),
        known: vec![],
        ground_aim: None,
        ground_point: None,
        ground_last_press: None,
        interact: false,
        creating: false,
        flash_hud: false,
        flash_prefs_open: false,
        flash_window_open: false,
        hud_hidden: false,
        menu: viewer::options::Menu {
            style,
            subtitle,
            gameplay,
            hud_scale,
            window_sizes: input::window_sizes::WindowSizes::saved(),
            ..viewer::options::Menu::default()
        },
        attack_charge: play::attack::AttackCharge::default(),
        action_bars: play::bar::ActionBars::default(),
        action_bar_pool: Vec::new(),
        action_fov_kick: play::camera::FovKick::default(),
        aim_zoom: play::camera::AimZoom::default(),
        weapon_feel: play::weapon_feel::WeaponFeel::default(),
        reticle_bloom: 0.0,
        cover_mark: None,
        ability_wheel: play::wheel::Wheel::default(),
        action_camera_shake: 0.0,
        action_camera_shake_phase: 0.0,
        action_hitstop_secs: 0.0,
        action_reticle_pulse: 0.0,
        action_soft_aim_yaw: None,
        free_shot: None,
        crosshair: None,
        struck_along: None,
        action_weapon_drawn: false,
        action_double_tap: viewer::DoubleTapDodge::default(),
        action_ground_held: None,
        action_telegraphs: Vec::new(),
        action_suspicious_until: 0,
    }
}

/// Snapshot of Flash HUD typing and character-select input-capture state,
/// mirrored from `openhero` before `combat_input::read_input` runs.
#[derive(Resource, Default, Clone, Copy)]
pub struct FlashInputState {
    pub typing: bool,
    pub charselect_active: bool,
}

/// Snapshot of the active character creator camera and player stand state,
/// read by `combat_input::sync` without depending on `creator::CreatorScreen`.
#[derive(Resource, Clone, Copy)]
pub struct CreatorCameraSnapshot {
    pub stand: Vec3,
    pub hidden: bool,
    pub shot: Option<(Transform, f32)>,
    pub fallback_camera: Transform,
}

/// The weapons the player holds without any of their own: the ones a new
/// character of their style starts with (`item:<main>+<off>`).
pub fn weapon_record(class: swtor_combat_data::arsenal::ClassKit) -> String {
    let (main, off) = swtor_combat_data::arsenal::starter_weapons(class.advanced);
    format!("item:{main}+{off}")
}

/// The looks the area's practice foes wear: melee foes first, then ranged
/// ones, used in turn. Each record names a humanoid with a weapon, so the
/// animation driver has a stance to fight in.
pub const FOE_LOOKS_MELEE: [&str; 2] = [
    "npc.location.flashpoint.republic.revan.enemy.prison_sith_warrior",
    "npc.location.flashpoint.imperial.revan.enemy.foundry_jedi_knight",
];
pub const FOE_LOOKS_RANGED: [&str; 1] =
    ["npc.location.flashpoint.imperial.revan.enemy.foundry_trooper_ranged_v01"];

/// Whether a setting asks for the practice foes in areas. They always stand in
/// the practice arena, and areas have none by default.
pub fn practice_foes_in_areas() -> bool {
    std::env::var("OPENHERO_PRACTICE_FOES").is_ok_and(|v| v == "1")
        || std::env::var("OPENHERO_FOES_AT_START").is_ok()
}

/// A record's last name part in words: `prison_sith_warrior` becomes
/// "Prison Sith Warrior", and a version suffix such as `_v01` is dropped.
pub fn foe_label(record: &str) -> String {
    let tail = record.rsplit('.').next().unwrap_or(record);
    tail.split('_')
        .filter(|w| !w.is_empty())
        .filter(|w| {
            !(w.starts_with('v') && w[1..].chars().all(|c| c.is_ascii_digit()) && w.len() > 1)
        })
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Walks a test capsule `distance` metres from `from` along `dir`. Returns
/// where it ends when it got at least 85% of the way, stands on a floor and
/// never dropped further than a step, so a foe placed there can walk back
/// the same way.
pub fn probe_walk(
    collision: &viewer::collision::Collision,
    body: &viewer::collision::Body,
    from: Vec3,
    dir: Vec3,
    distance: f32,
) -> Option<Vec3> {
    let dt = 1.0 / 60.0;
    let mut motion = viewer::collision::Motion {
        feet: bevy_to_area(from),
        grounded: true,
        ..Default::default()
    };
    let still = bevy_to_area(Vec3::ZERO);
    for _ in 0..10 {
        collision.step(body, &mut motion, still, dt);
    }
    let start = area_to_bevy(motion.feet);
    let stride = 0.2;
    let mut lowest = start.y;
    for _ in 0..(distance / stride).ceil() as usize {
        collision.step(body, &mut motion, bevy_to_area(dir * stride), dt);
        lowest = lowest.min(motion.feet.y);
    }
    for _ in 0..20 {
        collision.step(body, &mut motion, still, dt);
    }
    let end = area_to_bevy(motion.feet);
    let walked = Vec3::new(end.x - start.x, 0.0, end.z - start.z).length();
    let dropped = start.y.min(end.y) - lowest;
    (motion.grounded && walked >= distance * 0.85 && dropped <= body.step).then_some(end)
}

/// Spots the capsule can walk to from `arrival`, found by hops of 3 metres
/// in 16 directions, breadth first, up to eight hops out. Each spot is
/// listed with how many hops it took.
pub fn walkable_spots(walk: &Walk, arrival: Vec3) -> Vec<(Vec3, usize)> {
    let hop = 3.0;
    let mut found: Vec<(Vec3, usize)> = vec![(arrival, 0)];
    let mut next = 0;
    while next < found.len() && found.len() < 150 {
        let (from, depth) = found[next];
        next += 1;
        if depth >= 8 {
            continue;
        }
        for k in 0..16 {
            let angle = k as f32 * std::f32::consts::TAU / 16.0;
            let dir = Vec3::new(angle.sin(), 0.0, -angle.cos());
            if let Some(at) = probe_walk(&walk.collision, &walk.body, from, dir, hop)
                && found.iter().all(|(s, _)| s.distance(at) > 1.5)
            {
                found.push((at, depth + 1));
            }
        }
    }
    found.remove(0);
    found
}

/// How many practice foes stand together and pull as one encounter group,
/// as SWTOR's enemies come in small groups. This is our choice.
pub const FOE_GROUP_SIZE: usize = 2;
/// How far apart the practice foes' groups stand, in metres, when the floor
/// has room. A gap this wide lets the player pull one group at a time.
pub const FOE_GROUP_GAP: f32 = 15.0;

/// Picks a spot for each of `count` foes from `spots`, in groups of
/// [`FOE_GROUP_SIZE`].
pub fn group_spots(spots: &[Vec3], centre: Vec3, count: usize, gap: f32) -> Vec<Vec3> {
    let free = |at: Vec3, taken: &[Vec3]| {
        at.distance(centre) >= 2.5 && taken.iter().all(|s| s.distance(at) >= 2.5)
    };
    let mut gap = gap;
    loop {
        let mut taken: Vec<Vec3> = vec![];
        let mut leaders: Vec<Vec3> = vec![];
        while taken.len() < count {
            let Some(&leader) = spots
                .iter()
                .find(|&&at| free(at, &taken) && leaders.iter().all(|l| l.distance(at) >= gap))
            else {
                break;
            };
            leaders.push(leader);
            taken.push(leader);
            for _ in 1..FOE_GROUP_SIZE {
                if taken.len() == count {
                    break;
                }
                if let Some(&near) = spots
                    .iter()
                    .find(|&&at| free(at, &taken) && at.distance(leader) <= 6.0)
                {
                    taken.push(near);
                }
            }
        }
        if taken.len() == count || gap <= 2.5 {
            return taken;
        }
        gap = (gap * 0.75).max(2.5);
    }
}

/// Moves the fight's hostile units to floor near `centre`, each on its own
/// capsule, and makes that spot the place they return to.
pub fn place_foes(game: &mut Game, walk: &mut Walk, centre: Vec3) -> Vec<play::EntityId> {
    let ranged = |u: &sim::Unit| u.brain.as_ref().is_some_and(|b| b.reach > 1_000);
    let melee: Vec<play::EntityId> = game
        .world
        .units
        .iter()
        .filter(|u| u.hostile && !ranged(u))
        .map(|u| u.id)
        .collect();
    let shooters: Vec<play::EntityId> = game
        .world
        .units
        .iter()
        .filter(|u| u.hostile && ranged(u))
        .map(|u| u.id)
        .collect();
    let mut hostile = vec![];
    for i in 0..melee.len().max(shooters.len()) {
        hostile.extend(melee.get(i));
        hostile.extend(shooters.get(i));
    }
    let floor: Vec<Vec3> = walkable_spots(walk, centre)
        .into_iter()
        .map(|(at, _)| at)
        .collect();
    let spots = group_spots(&floor, centre, hostile.len(), FOE_GROUP_GAP);
    let unplaced: Vec<play::EntityId> = hostile.iter().skip(spots.len()).copied().collect();
    game.world.units.retain(|u| !unplaced.contains(&u.id));
    let mut placed = vec![];
    for (i, (id, at)) in hostile.into_iter().zip(spots).enumerate() {
        let sim = viewer::from_bevy(at).map(|x| x.round() as i32);
        if let Some(u) = game.world.units.iter_mut().find(|u| u.id == id) {
            u.position = sim;
            if let Some(brain) = u.brain.as_mut() {
                brain.home = sim;
                brain.aggro_group = Some((i / FOE_GROUP_SIZE) as u32 + 1);
            }
        }
        walk.foes.insert(
            id,
            FoeWalk {
                motion: viewer::collision::Motion {
                    feet: bevy_to_area(at),
                    ..Default::default()
                },
                moving: false,
                ..Default::default()
            },
        );
        placed.push(id);
    }
    if std::env::var("OPENHERO_DRIVER_LOG").is_ok() {
        for u in game.world.units.iter().filter(|u| u.hostile) {
            if let Some(b) = &u.brain {
                println!(
                    "foe #{} at {:?} group {:?} pull radius {} cm",
                    u.id.0, u.position, b.aggro_group, b.aggro
                );
            }
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Missions that a worker hands over after a moment.
    fn being_read() -> QuestIndex {
        let (send, waiting) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let _ = send.send(swtor_story::quests::Missions::default());
        });
        QuestIndex {
            pending: Some(std::sync::Mutex::new(waiting)),
            ..Default::default()
        }
    }

    #[test]
    fn character_selection_does_not_wait_for_the_missions() {
        let mut quests = being_read();
        assert!(quests.for_area(FRONT_END_AREA).is_none());
        assert!(quests.pending.is_some(), "the worker still reads them");
        assert!(quests.for_area("4611686019802843831").is_some(), "a planet");
        assert!(
            quests.for_area(FRONT_END_AREA).is_some(),
            "once they are read"
        );
    }
}
