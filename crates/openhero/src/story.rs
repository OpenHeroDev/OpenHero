//! A class story in play: the Preferences button that starts the Jedi
//! Knight's story from its intro, the quest log following what conversations
//! do, and what the story hands on next.
//!
//! `OPENHERO_STORY=<class>` (`jedi_knight`; also `trooper`, whose intro the
//! data names the same way) starts a run as a new character of that class:
//! in the area of the class's first mission, beside the NPC its intro
//! script makes talk, with that mission at the step the intro asks for
//! (`swtor_world::story::class_start`). Once the NPC is in the area, its
//! conversation plays as the game's "ambush" does. The button restarts the
//! viewer with it, as the Bounty Hunter ship button does.
//!
//! While any conversation plays, each node it enters applies its grants,
//! its quest variable and its ends to the log (`swtor_world::story::apply_node`),
//! and a "speak to" task ticks when the conversation closes. The HUD log
//! names every change, and when a mission completes, the missions the
//! conversation that ended it hands on to. The log is saved to `quests.txt`
//! in the settings folder after each change. `tor story <class>` prints the
//! whole chain.

use bevy::prelude::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};
use swtor_world::mission_watch::{MissionWatch, Note};
use swtor_world::story::{self, ClassStart, Event, Story};

use crate::{Game, QuestIndex};

pub(crate) const STORY_ENV: &str = "OPENHERO_STORY";

/// A Preferences label's class, as the data names it (`jedi_wizard` for the
/// Jedi Consular, `spy` for the Imperial Agent).
pub(crate) fn class_of_label(label: &str) -> Option<&'static str> {
    Some(match label {
        "Jedi Knight" => "jedi_knight",
        "Jedi Consular" => "jedi_wizard",
        "Trooper" => "trooper",
        "Smuggler" => "smuggler",
        "Sith Warrior" => "sith_warrior",
        "Sith Inquisitor" => "sith_sorcerer",
        "Bounty Hunter" => "bounty_hunter",
        "Imperial Agent" => "spy",
        _ => return None,
    })
}

/// The loadout key (`input::options::LOADOUTS`) of a data class name.
pub(crate) fn loadout_of_class(class: &str) -> &str {
    match class {
        "jedi_wizard" => "jedi_consular",
        "sith_sorcerer" => "sith_inquisitor",
        "spy" => "agent",
        other => other,
    }
}

/// The class story asked for from Preferences: the run restarts into it.
#[derive(Resource)]
pub(crate) struct StoryTestRequest(pub &'static str);

pub(crate) use openhero_state::StoryRun;

/// The Preferences story button: the class's story starts in this run with
/// the chosen body.
pub(crate) fn restart_into_story(
    mut commands: Commands,
    mut game: ResMut<crate::Game>,
    request: Res<StoryTestRequest>,
    players: Option<Res<crate::TestPlayers>>,
) {
    let class = request.0;
    commands.remove_resource::<StoryTestRequest>();
    let loadout = loadout_of_class(class);
    if let Some(i) = input::options::LOADOUTS
        .iter()
        .position(|(key, _)| *key == loadout)
    {
        game.menu.gameplay.loadout = i;
        game.menu.gameplay.discipline = 0;
        crate::save_gameplay(&mut game);
    }
    let player = players.as_deref().and_then(crate::TestPlayers::record);
    start_in_process(&mut commands, &mut game, class, player);
}

/// Read the install's missions while the area's loading screen is up, so a
/// fight's first kill does not pay for it. The world's own log is read here
/// too, because a mission's step is what a conversation's start asks for.
pub(crate) fn prepare_missions(
    mut index: ResMut<crate::QuestIndex>,
    mut stories: ResMut<StoryIndex>,
    mut game: ResMut<crate::Game>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    mut settled: Local<bool>,
) {
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return;
    };
    index.start(install.0.clone(), catalog.0.clone());
    if index.loaded().is_some() {
        stories.start(install.0.clone(), catalog.0.clone());
    }
    if game.world.quests.is_empty() {
        *settled = false;
        if let Some(text) = quests_path().and_then(|p| std::fs::read_to_string(p).ok()) {
            let (log, bad) = sim::quests::Log::from_text(&text);
            game.world.quests = log;
            for line in bad {
                game.log.push(format!("quests.txt: can't read {line:?}"));
            }
        }
    }
    if *settled || game.world.quests.is_empty() {
        return;
    }
    if viewer_talk::quest_step_override().is_some() {
        *settled = true;
        return;
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    *settled = true;
    let changed = missions.settle(&mut game.world.quests);
    if changed.is_empty() {
        return;
    }
    for (quest, step) in &changed {
        let title = missions.get(*quest).map_or("?", |m| m.label());
        let line = match step {
            Some(step) => {
                format!("quest log: {title} was at its empty first step; now step {step}")
            }
            None => format!("quest log: {title} was never given (empty first step); taken out"),
        };
        info!("{line}");
    }
    save_quests(&mut game);
}

/// Starts loading a class story behind a loading screen (`story_start_progress`),
/// which then loads the area.
pub(crate) fn begin_story(commands: &mut Commands, class: String) {
    let camera = commands
        .spawn((
            Camera2d,
            Camera {
                order: 1,
                clear_color: ClearColorConfig::None,
                ..default()
            },
            StoryWait,
        ))
        .id();
    let screen = crate::area_stream::spawn_loading_screen(
        commands,
        camera,
        format!("Reading the {} story...", swtor_world::story::words(&class)),
    );
    commands.entity(screen).insert(StoryWait);
    commands.insert_resource(StoryStart { class, task: None });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn choose_start(
    mut commands: Commands,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    catalog_build: Option<ResMut<crate::CatalogBuild>>,
    mut index: ResMut<crate::QuestIndex>,
    mut stories: ResMut<StoryIndex>,
    mut game: ResMut<crate::Game>,
    drawn: Res<viewer::drawn::DrawnFrames>,
) {
    if let Some(class) = requested_class()
        && crate::open_or_shared_install(&mut commands, shared_install.as_deref()).is_some()
    {
        begin_story(&mut commands, class);
        let _ = (shared_catalog, catalog_build, &mut index, &mut stories);
        return;
    }
    match crate::start_choice() {
        Some(crate::AreaChoice { id, spawn: None })
            if viewer::run_env::var("OPENHERO_TAXI").is_err()
                && viewer::run_env::var("OPENHERO_SPAWN_AT")
                    .is_ok_and(|at| at.split(',').count() >= 3) =>
        {
            let spawn = crate::area_stream::saved_spot(
                &viewer::run_env::var("OPENHERO_SPAWN_AT").unwrap_or_default(),
            );
            crate::area_stream::begin_load(
                &mut commands,
                &drawn,
                crate::AreaChoice { id, spawn },
                None,
            );
        }
        Some(crate::AreaChoice { id, spawn: None })
            if viewer::run_env::var("OPENHERO_TAXI").is_ok_and(|t| !t.trim().is_empty()) =>
        {
            let want = viewer::run_env::var("OPENHERO_TAXI")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let spawn = crate::open_or_shared_install(&mut commands, shared_install.as_deref())
                .and_then(|install| {
                    let taxis = swtor_world::areas::taxi_points(&install, &id);
                    let squash = |s: &str| s.to_ascii_lowercase().replace([' ', '_'], "");
                    let want = squash(&want);
                    let pick = taxis
                        .iter()
                        .position(|t| squash(&t.name) == want)
                        .or_else(|| {
                            taxis
                                .iter()
                                .position(|t| squash(&t.name).starts_with(&want))
                        })
                        .or_else(|| taxis.iter().position(|t| squash(&t.name).contains(&want)));
                    pick.map(|i| taxis[i].clone())
                });
            if spawn.is_none() {
                game.log
                    .push(format!("no taxi point named like {want:?} in area {id}"));
            }
            let mut spawn = spawn;
            if let (Some(taxi), Some(turn)) = (
                spawn.as_mut(),
                viewer::run_env::var("OPENHERO_SPAWN_TURN")
                    .ok()
                    .and_then(|t| t.trim().parse::<f32>().ok()),
            ) {
                taxi.rotation[1] += turn;
            }
            if let (Some(taxi), Ok(at)) =
                (spawn.as_mut(), viewer::run_env::var("OPENHERO_SPAWN_AT"))
            {
                let v: Vec<f32> = at
                    .split(',')
                    .filter_map(|x| x.trim().parse().ok())
                    .collect();
                if v.len() >= 3 {
                    taxi.position = [v[0] / 10.0, v[1] / 10.0, v[2] / 10.0];
                    if let Some(yaw) = v.get(3) {
                        taxi.rotation[1] = *yaw;
                    }
                }
            }
            crate::area_stream::begin_load(
                &mut commands,
                &drawn,
                crate::AreaChoice { id, spawn },
                None,
            );
        }
        Some(choice) => crate::area_stream::begin_load(&mut commands, &drawn, choice, None),
        None => {
            crate::area_stream::open_picker(&mut commands, shared_install.as_deref(), &mut game);
            commands.insert_resource(crate::Picking);
        }
    }
}

/// Carries a story start ([`StoryStart`]) on: once the catalog is
/// built, reads where the story starts on a worker; once that is read, sets
/// the game up and loads its area.
#[allow(clippy::too_many_arguments)]
pub(crate) fn story_start_progress(
    mut commands: Commands,
    start: Option<ResMut<StoryStart>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    catalog_build: Option<Res<crate::CatalogBuild>>,
    mut index: ResMut<crate::QuestIndex>,
    mut stories: ResMut<StoryIndex>,
    mut game: ResMut<crate::Game>,
    drawn: Res<viewer::drawn::DrawnFrames>,
    waits: Query<Entity, With<StoryWait>>,
) {
    let Some(mut start) = start else { return };
    let Some(install) = crate::open_or_shared_install(&mut commands, shared_install.as_deref())
    else {
        return;
    };
    let catalog = match (shared_catalog.as_deref(), catalog_build.is_some()) {
        (Some(shared), _) => shared.0.clone(),
        (None, true) => return,
        (None, false) => crate::build_or_shared_catalog(&mut commands, None, &install),
    };
    let class = start.class.clone();
    let Some(task) = start.task.as_mut() else {
        start.task = Some(spawn_read(install, catalog, class));
        return;
    };
    let Some(read) = bevy::tasks::block_on(bevy::tasks::poll_once(task)) else {
        return;
    };
    commands.remove_resource::<StoryStart>();
    for entity in &waits {
        commands.entity(entity).despawn();
    }
    match read {
        Ok(found) => {
            let (id, spawn) = apply_start(
                &mut commands,
                &mut game,
                &mut index,
                &mut stories,
                &install,
                &catalog,
                &class,
                found,
            );
            crate::area_stream::begin_load(
                &mut commands,
                &drawn,
                crate::AreaChoice {
                    id,
                    spawn: Some(spawn),
                },
                None,
            );
        }
        Err(why) => {
            info!("{why}");
            game.log.push(why);
            crate::area_stream::open_picker(&mut commands, shared_install.as_deref(), &mut game);
            commands.insert_resource(crate::Picking);
        }
    }
}

/// Every conversation's quest links, read on a worker the first time a story
/// line needs them (3.5 s).
#[derive(Resource, Default)]
pub(crate) struct StoryIndex {
    story: Option<Arc<Story>>,
    pending: Option<Mutex<mpsc::Receiver<Story>>>,
    /// Where the class stories start, by class, as far as it was read.
    pub(crate) starts: HashMap<String, ClassStart>,
}

impl StoryIndex {
    pub(crate) fn start(
        &mut self,
        install: Arc<tor_vfs::Install>,
        catalog: Arc<swtor_world::catalog::PrototypeCatalog>,
    ) {
        if self.story.is_some() || self.pending.is_some() {
            return;
        }
        let (send, waiting) = mpsc::channel();
        std::thread::spawn(move || {
            tor_vfs::priority::background();
            let _ = send.send(Story::load(&install, &catalog));
        });
        self.pending = Some(Mutex::new(waiting));
    }

    /// The links when the worker has them, never waiting: read cold they
    /// took 47 s, a frozen window as a mission was turned in.
    pub(crate) fn ready(&mut self) -> Option<Arc<Story>> {
        if self.story.is_none() {
            let got = self
                .pending
                .as_ref()
                .and_then(|p| p.lock().ok()?.try_recv().ok());
            if let Some(story) = got {
                self.story = Some(Arc::new(story));
                self.pending = None;
            }
        }
        self.story.clone()
    }
}

/// The class `OPENHERO_STORY` names, if any.
pub(crate) fn requested_class() -> Option<String> {
    viewer::run_env::var(STORY_ENV)
        .ok()
        .map(|c| c.trim().to_ascii_lowercase())
        .filter(|c| !c.is_empty())
}

/// How far from the intro's NPC the player arrives, in metres.
const ARRIVE_AWAY: f32 = 2.5;

/// Where a class's story starts, as [`read_start`] finds it on a worker.
pub(crate) struct FoundStart {
    missions: swtor_world::quests::Missions,
    start: ClassStart,
    area: String,
    spawn: swtor_world::areas::TaxiPoint,
    millis: f64,
}

/// The story start being read on a worker thread: the window keeps drawing
/// its loading screen meanwhile (read cold, the missions and the class's
/// conversations took 39 s, all of it a white window that took no clicks).
#[derive(Resource)]
pub(crate) struct StoryStart {
    pub(crate) class: String,
    pub(crate) task: Option<bevy::tasks::Task<Result<FoundStart, String>>>,
}

/// The loading screen up while [`StoryStart`] reads, and its camera.
#[derive(Component)]
pub(crate) struct StoryWait;

/// Starts [`read_start`] on a worker.
pub(crate) fn spawn_read(
    install: Arc<tor_vfs::Install>,
    catalog: Arc<swtor_world::catalog::PrototypeCatalog>,
    class: String,
) -> bevy::tasks::Task<Result<FoundStart, String>> {
    viewer::loaders::pool().spawn(async move { read_start(&install, &catalog, &class) })
}

/// Reads where the class's story starts, with the spawner of the person who
/// plays its intro: the start, its area and that spawner. Of `missions` it only
/// needs the class's own.
pub(crate) fn read_class_start(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    missions: &swtor_world::quests::Missions,
    class: &str,
) -> Result<(ClassStart, String, swtor_world::spawners::Spawner), String> {
    let mut start = story::class_start(install, catalog, missions, class)
        .map_err(|why| format!("story {class}: {why}"))?;
    let Some(area) = start.area.map(|a| a.to_string()) else {
        return Err(format!("story {class}: its first mission names no area"));
    };
    let spawners = swtor_world::spawners::area_spawners(install, &area).unwrap_or_default();
    // The intro's step names whom to meet when it has a "speak to" task;
    // an intro on the mission's first step does not, and its speaker's
    // spawner is found in the area by name (`braden`, `overseer_harkun`).
    let by_name = |name: &str| {
        let key = crate::cast::norm(name.rsplit('.').next().unwrap_or(name));
        (!key.is_empty())
            .then(|| {
                spawners
                    .iter()
                    .filter(|s| s.kind == swtor_world::spawners::SpawnerKind::Creature)
                    .find(|s| crate::cast::norm(&s.name).contains(&key))
            })
            .flatten()
    };
    let found = start
        .spawner
        .as_deref()
        .and_then(|name| spawners.iter().find(|s| s.fqn == name))
        .or_else(|| by_name(&start.npc))
        .or_else(|| by_name(&start.conversation));
    let Some(npc) = found.cloned() else {
        return Err(format!(
            "story {class}: {} is not placed in area {area}",
            start.spawner.as_deref().unwrap_or("the intro's NPC")
        ));
    };
    start.spawner.get_or_insert_with(|| npc.fqn.clone());
    Ok((start, area, npc))
}

/// Reads where the class's story starts: its missions, its intro, the area
/// and the spot to arrive at. Touches nothing of the game, so it runs on a
/// worker; [`apply_start`] sets the game up from it.
pub(crate) fn read_start(
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    class: &str,
) -> Result<FoundStart, String> {
    let started = std::time::Instant::now();
    let missions = swtor_world::quests::Missions::load(install, catalog, "en-us");
    let (start, area, npc) = read_class_start(install, catalog, &missions, class)?;
    // Off the NPC's back along its turn applied to +Z, flattened: the
    // Knight's Derrin Weller works at a console, and this is the open floor
    // behind him. The intro's stage places both for the scene.
    let ahead = npc.rotation.rotate(fmt_swtor::math::V3::new(0.0, 0.0, 1.0));
    let (ax, az) = (ahead.x, ahead.z);
    let len = (ax * ax + az * az).sqrt().max(1e-3);
    let (ax, az) = (ax / len, az / len);
    let at = [
        npc.position[0] + ax * ARRIVE_AWAY,
        npc.position[1],
        npc.position[2] + az * ARRIVE_AWAY,
    ];
    // Facing back at the NPC.
    let yaw = (-ax).atan2(-az).to_degrees();
    let spawn = swtor_world::areas::TaxiPoint {
        name: format!("{} intro", story::words(class)),
        position: at.map(|v| v / swtor_world::spawners::GR2_TO_METRES),
        rotation: [0.0, yaw, 0.0],
    };
    Ok(FoundStart {
        missions,
        start,
        area,
        spawn,
        millis: started.elapsed().as_secs_f64() * 1000.0,
    })
}

/// Sets the game up for the story [`read_start`] found: the quest log of a
/// new character at the intro's step, the run's record. Answers the area and
/// the spot to load.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_start(
    commands: &mut Commands,
    game: &mut Game,
    index: &mut QuestIndex,
    stories: &mut StoryIndex,
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
    class: &str,
    found: FoundStart,
) -> (String, swtor_world::areas::TaxiPoint) {
    let FoundStart {
        missions,
        start,
        area,
        spawn,
        millis,
    } = found;
    if index.missions.is_none() {
        index.missions = Some(missions);
    }
    let Some(missions) = index.missions.as_ref() else {
        return (area, spawn);
    };
    // Nothing is saved until the intro plays. A character file with an area
    // would never play it again.
    game.forget_scene();
    forget_intro();
    game.scene.intro_waits = true;
    // A new character: this mission alone, at the intro's step.
    game.world.quests = sim::quests::Log::default();
    for (quest, step) in &start.held {
        game.world.quests.take(*quest);
        game.world.quests.set_step(*quest, *step);
    }
    save_quests(game);
    let title = missions
        .get(start.quest)
        .map_or("?".to_string(), |m| m.label().to_string());
    let task = task_line(missions, start.quest, start.step);
    game.log.push(format!(
        "Story test, {}: {title}, step {}: {task}. Its intro plays {} ({}). `tor story {class}` lists the whole story.",
        story::words(class),
        start.step,
        start.conversation.rsplit('.').next().unwrap_or(&start.conversation),
        start.script.rsplit('.').next().unwrap_or(&start.script),
    ));
    info!("story {class}: start read in {millis:.0} ms (on a worker): {start:?}");
    stories.start(install.clone(), catalog.clone());
    stories.starts.insert(class.to_string(), start.clone());
    if let Some(shots) = StoryShots::from_env() {
        commands.insert_resource(shots);
    }
    commands.insert_resource(StoryRun {
        start,
        since: std::time::Instant::now(),
    });
    (area, spawn)
}

/// `OPENHERO_STORY_SHOTS=<folder>`: screenshots of the intro at the seconds
/// `OPENHERO_STORY_SHOT_TIMES` lists (`1,5,10`; every 3 s to 33 s by
/// default), counted from when it opens, then the run ends. How the
/// intro is checked with no one at the window. `OPENHERO_STORY_CLOSE_AT=<s>`
/// closes the conversation at that second, as Escape would, so the HUD's
/// mission tracker after it can be taken too.
#[derive(Resource)]
pub(crate) struct StoryShots {
    dir: std::path::PathBuf,
    times: Vec<f32>,
    opened: Option<std::time::Instant>,
    next: usize,
    close_at: Option<f32>,
}

impl StoryShots {
    pub(crate) fn from_env() -> Option<StoryShots> {
        let dir = std::env::var("OPENHERO_STORY_SHOTS")
            .ok()
            .filter(|d| !d.trim().is_empty())?;
        let mut times: Vec<f32> = std::env::var("OPENHERO_STORY_SHOT_TIMES")
            .ok()
            .map(|t| t.split(',').filter_map(|v| v.trim().parse().ok()).collect())
            .unwrap_or_else(|| (0..12).map(|i| 1.0 + 3.0 * i as f32).collect());
        times.sort_by(f32::total_cmp);
        let dir = std::path::PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&dir);
        let close_at = std::env::var("OPENHERO_STORY_CLOSE_AT")
            .ok()
            .and_then(|v| v.trim().parse().ok());
        Some(StoryShots {
            dir,
            times,
            opened: None,
            next: 0,
            close_at,
        })
    }
}

pub(crate) fn story_shots(
    mut commands: Commands,
    shots: Option<ResMut<StoryShots>>,
    mut game: ResMut<Game>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(mut shots) = shots else { return };
    let opened = match shots.opened {
        Some(at) => at,
        None if game.talk.is_some() => *shots.opened.insert(std::time::Instant::now()),
        None => return,
    };
    let t = opened.elapsed().as_secs_f32();
    if shots.close_at.is_some_and(|at| t >= at) && game.talk.is_some() {
        info!("story shot: closing the conversation at {t:.1} s");
        game.close_talk(true);
        shots.close_at = None;
    }
    while shots.next < shots.times.len() && t >= shots.times[shots.next] {
        let path = shots
            .dir
            .join(format!("intro_{:05.1}s.png", shots.times[shots.next]));
        info!("story shot: {}", path.display());
        commands
            .spawn(bevy::render::view::screenshot::Screenshot::primary_window())
            .observe(bevy::render::view::screenshot::save_to_disk(path));
        shots.next += 1;
    }
    if shots.next == shots.times.len() && t > shots.times.last().copied().unwrap_or(0.0) + 2.0 {
        exit.write(AppExit::Success);
    }
}

/// How long the intro waits for its NPC before giving up.
const INTRO_WAIT_SECONDS: f32 = 90.0;

/// How long the intro waits for its own cast to be dressed after the last
/// one came: a cast still coming (a busy load dresses one every few
/// seconds) is waited for, as the game loads a scene before playing it.
const CAST_WAIT_SECONDS: f32 = 25.0;

/// The longest the intro waits for its cast in all.
const CAST_WAIT_MAX_SECONDS: f32 = 75.0;

/// The cast an intro waits for before it opens. It belongs to one
/// [`StoryRun`].
#[derive(Default)]
pub(crate) struct IntroCast {
    /// When the run it belongs to started.
    run: Option<std::time::Instant>,
    asked: Option<AskedCast>,
    /// How many of the cast were still missing when one last came, and when.
    moved: Option<(usize, std::time::Instant)>,
}

/// The cast an intro has asked for, by the names of their spawners.
struct AskedCast {
    /// The ones the area does not place, such as the dropship.
    extra: Vec<String>,
    /// The area's own people who play in the scene.
    placed: Vec<String>,
    since: std::time::Instant,
}

impl IntroCast {
    /// Forgets the cast of an earlier run. Every new character of a session
    /// starts a run of their own, and their intro has other people in it.
    fn belong_to(&mut self, run: &StoryRun) {
        if self.run != Some(run.since) {
            *self = Self {
                run: Some(run.since),
                ..Self::default()
            };
        }
    }

    /// Whether the intro still waits for some of the cast it asked for.
    /// `dressed` holds the spawner names of all bodies, and `pending` the
    /// area's people who wait to be dressed. `feet` is where the player stands.
    fn waits(
        &mut self,
        dressed: &[String],
        pending: Option<&crate::PendingAreaNpcs>,
        feet: Option<Vec3>,
    ) -> bool {
        let Some(asked) = &self.asked else {
            return false;
        };
        let extra = asked.extra.iter().filter(|name| !dressed.contains(name));
        // Two spawners can place the same person at the same spot, and only
        // one of them gets a body. So a person counts as done once nobody of
        // that name waits any more. The area can have more people of that name
        // far away, who are not dressed until the player goes there.
        let placed = asked.placed.iter().filter(|name| {
            pending.is_some_and(|list| {
                list.pending
                    .iter()
                    .any(|s| s.name == **name && feet.is_none_or(|feet| list.is_in_reach(s, feet)))
            })
        });
        let missing: Vec<&String> = extra.chain(placed).collect();
        // The wait starts again each time another of the cast is dressed.
        let now = std::time::Instant::now();
        let (_, moved) = match self.moved {
            Some(last) if last.0 <= missing.len() => last,
            _ => *self.moved.insert((missing.len(), now)),
        };
        let still_coming = !missing.is_empty() && moved.elapsed().as_secs_f32() < CAST_WAIT_SECONDS;
        // The looks the scene will dress itself are waited for too.
        if (still_coming || viewer_bodies::cast_looks_building())
            && asked.since.elapsed().as_secs_f32() < CAST_WAIT_MAX_SECONDS
        {
            return true;
        }
        if !missing.is_empty() {
            info!("story intro: cast not dressed in time: {missing:?}");
        }
        false
    }
}

/// Plays the intro once its NPC is in the area, as the class's script does,
/// after the cast the area does not place (the dropship, the padawans) is
/// dressed, so the timeline's first actions find them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn play_intro(
    mut commands: Commands,
    mut game: ResMut<Game>,
    run: Option<Res<StoryRun>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    walk: Option<Res<crate::Walk>>,
    pending: Option<ResMut<crate::PendingAreaNpcs>>,
    bodies: Query<&viewer_bodies::SkinnedBody>,
    mut intro_cast: Local<IntroCast>,
) {
    let Some(run) = run else { return };
    let intro_cast = &mut *intro_cast;
    intro_cast.belong_to(&run);
    if game.talk.is_some() || game.menu.open || game.creating {
        return;
    }
    let Some(spawner) = run.start.spawner.clone() else {
        game.scene.intro_waits = false;
        commands.remove_resource::<StoryRun>();
        return;
    };
    let Some(npc) = game.npcs.iter().find(|n| n.record == spawner).cloned() else {
        if run.since.elapsed().as_secs_f32() > INTRO_WAIT_SECONDS {
            game.log
                .push(format!("story intro: {spawner} never came into the area"));
            game.scene.intro_waits = false;
            commands.remove_resource::<StoryRun>();
        }
        return;
    };
    // Its own cast first, out of sight until the scene stands each on a mark.
    let dressed = crate::cast::dressed(&bodies);
    match &intro_cast.asked {
        None => {
            let (Some(install), Some(catalog), Some(mut pending)) = (
                shared_install.as_deref(),
                shared_catalog.as_deref(),
                pending,
            ) else {
                // Saving waits for the intro, so it must not wait forever.
                if run.since.elapsed().as_secs_f32() > INTRO_WAIT_SECONDS {
                    game.log
                        .push("story intro: the game's files never came".into());
                    game.scene.intro_waits = false;
                    commands.remove_resource::<StoryRun>();
                }
                return;
            };
            let (extra, placed) = match catalog
                .0
                .find_conversation(&install.0, &run.start.conversation)
            {
                Ok((_, c)) => {
                    let cast = crate::cast::missing_cast(&game, &c, &dressed);
                    // The cast the scene dresses itself when it opens (one
                    // whose own body stands far across the area, such as the
                    // Knight's holocall with `benor_unaw`): their looks are
                    // made on a worker while the rest of the cast comes.
                    let me = game.world.unit(viewer::PLAYER).map(|u| u.position);
                    let near = |p: [i32; 3]| {
                        me.is_none_or(|m| {
                            let d = |i: usize| f64::from(p[i] - m[i]);
                            (d(0) * d(0) + d(1) * d(1) + d(2) * d(2)).sqrt() < 6_500.0
                        })
                    };
                    let mut skip: Vec<String> = game
                        .npcs
                        .iter()
                        .filter(|n| near(n.position))
                        .map(|n| crate::cast::norm(&n.name))
                        .collect();
                    skip.extend(dressed.iter().map(|d| crate::cast::norm(d)));
                    skip.extend(cast.iter().map(|(name, _)| crate::cast::norm(name)));
                    let mut speakers: Vec<u64> = c.nodes.iter().filter_map(|n| n.speaker).collect();
                    speakers.sort_unstable();
                    speakers.dedup();
                    viewer_bodies::prefetch_cast_looks(
                        install.0.clone(),
                        catalog.0.clone(),
                        c.cast.iter().map(|(_, fqn)| fqn.clone()).collect(),
                        speakers,
                        skip,
                    );
                    // The area's own people who play in it come first as well.
                    // A scene that opened without its main character was led
                    // by someone else.
                    let placed = crate::cast::placed_cast_first(&mut pending, walk.as_deref(), &c);
                    let extra = crate::cast::queue(&mut pending, walk.as_deref(), &cast);
                    (extra, placed)
                }
                Err(_) => (vec![], vec![]),
            };
            info!(
                "story intro: dressing its cast first: {extra:?}, and of the area's own people: {placed:?}"
            );
            intro_cast.asked = Some(AskedCast {
                extra,
                placed,
                since: std::time::Instant::now(),
            });
            return;
        }
        Some(_) => {
            let feet = walk
                .as_deref()
                .map(|walk| viewer::area_to_bevy(walk.motion.feet));
            if intro_cast.waits(&dressed, pending.as_deref(), feet) {
                return;
            }
        }
    }
    let from = game.log.len();
    let intro = Intro::new(&run.start, &npc.name);
    let opening = std::time::Instant::now();
    open_intro(
        &mut game,
        &intro,
        shared_install.as_deref().map(|s| &*s.0),
        shared_catalog.as_deref().map(|c| &*c.0),
    );
    info!(
        "perf: story intro opened in {:.0} ms",
        opening.elapsed().as_secs_f64() * 1000.0
    );
    if game.talk.is_some()
        && let Ok(mut held) = INTRO.lock()
    {
        *held = Some(intro);
    }
    for line in &game.log[from..] {
        info!("story intro: {line}");
    }
    match &game.talk {
        Some(talk) => info!(
            "story intro: {} with {} from node {:?}",
            talk.name, npc.name, talk.walk.at
        ),
        None => info!("story intro: {} did not open", run.start.conversation),
    }
    game.scene.intro_waits = false;
    commands.remove_resource::<StoryRun>();
}

/// A class story's intro: its NPC, its conversation and the node it starts
/// from. Kept from when it opens until it is played to its end, so leaving
/// it part way (Escape) and talking to the NPC again starts it over. It also
/// waits for a character who gave up the story's first mission
/// ([`crate::first_mission`]).
#[derive(Clone)]
pub(crate) struct Intro {
    /// The character whose story it opens.
    toon: Option<u32>,
    npc: String,
    conversation: String,
    node: i64,
    /// The missions its start asks for, each at its step. No conversation gives
    /// them, so the intro puts them in the quest log as it opens.
    held: Vec<(u64, i64)>,
    /// The missions it clears from the log before that.
    clears: Vec<u64>,
}

impl Intro {
    /// The intro of the played character's story, which `npc` plays.
    pub(crate) fn new(start: &ClassStart, npc: &str) -> Intro {
        Intro {
            toon: current_toon(),
            npc: npc.to_string(),
            conversation: start.conversation.clone(),
            node: start.node,
            held: start.held.clone(),
            clears: vec![],
        }
    }

    /// The same intro for a story that starts over. It clears `missions` from
    /// the log, as their variables would tell the conversations that the story
    /// has begun.
    pub(crate) fn starting_over(self, missions: Vec<u64>) -> Intro {
        Intro {
            clears: missions,
            ..self
        }
    }

    /// Puts the log where the intro starts.
    fn set_log(&self, log: &mut sim::quests::Log) {
        for quest in &self.clears {
            log.forget(*quest);
        }
        for (quest, step) in &self.held {
            if log.progress(*quest).is_none() {
                log.take(*quest);
                log.set_step(*quest, *step);
            }
        }
    }

    /// Those of its missions that `log` does not have.
    fn missing(&self, log: &sim::quests::Log) -> Vec<u64> {
        let quests = self.held.iter().map(|(quest, _)| *quest);
        quests.filter(|q| log.progress(*q).is_none()).collect()
    }
}

static INTRO: Mutex<Option<Intro>> = Mutex::new(None);

/// Held by the tests that let an intro wait.
#[cfg(test)]
pub(crate) static INTRO_TESTS: Mutex<()> = Mutex::new(());

/// Forgets an intro that was left part way, because the story is read again
/// from a file or starts over.
pub(crate) fn forget_intro() {
    if let Ok(mut intro) = INTRO.lock() {
        *intro = None;
    }
}

/// The intro that waits for the played character, if any.
fn with_waiting_intro<T>(look: impl FnOnce(&Intro) -> T) -> Option<T> {
    let intro = INTRO.lock().ok()?;
    let intro = intro.as_ref().filter(|i| i.toon == current_toon())?;
    Some(look(intro))
}

/// Lets `intro` wait for the player to talk to its NPC.
pub(crate) fn offer_intro(intro: Intro) {
    if let Ok(mut waiting) = INTRO.lock() {
        *waiting = Some(intro);
    }
}

/// Whether an intro waits that would start the played character's story over:
/// one whose missions are not in `log`.
pub(crate) fn intro_starts_over(log: &sim::quests::Log) -> bool {
    with_waiting_intro(|i| !i.missing(log).is_empty()).unwrap_or(false)
}

/// The missions that talking to `npc` gives the played character by starting
/// their story over. An intro that was only left part way gives none, as the
/// log still has its missions.
pub(crate) fn missions_of_intro(npc: &str, log: &sim::quests::Log) -> Vec<u64> {
    with_waiting_intro(|i| (i.npc == npc).then(|| i.missing(log)))
        .flatten()
        .unwrap_or_default()
}

/// Opens `intro`'s conversation with its NPC from the intro's own start
/// node, with its missions in the quest log. The player can have given them up
/// since the character was made. It opens there even if what an earlier try
/// left in the log rules the start out.
fn open_intro(
    game: &mut Game,
    intro: &Intro,
    install: Option<&tor_vfs::Install>,
    catalog: Option<&viewer::talk::PrototypeCatalog>,
) {
    intro.set_log(&mut game.world.quests);
    viewer_talk::open_npc_conversation_at(
        game,
        &intro.npc,
        &intro.conversation,
        intro.node,
        install,
        catalog,
    );
    if let Some(talk) = game.talk.as_mut()
        && talk.walk.at != Some(intro.node)
        && talk.walk.conversation.resolve(intro.node).is_some()
    {
        let (class, female) = (talk.class.clone(), talk.female);
        talk.walk.restart_at(intro.node, &game.world.quests);
        talk.walk.skip_silent_routing(&class, female);
    }
}

/// Starts the story intro over when the player talks to its NPC after
/// leaving it part way. Whether it did.
pub(crate) fn reopen_intro(
    game: &mut Game,
    npc: &str,
    install: Option<&tor_vfs::Install>,
    catalog: Option<&viewer::talk::PrototypeCatalog>,
) -> bool {
    let Some(intro) = with_waiting_intro(Intro::clone).filter(|i| i.npc == npc) else {
        return false;
    };
    open_intro(game, &intro, install, catalog);
    info!("story intro: {} again, from the start", intro.conversation);
    game.talk.is_some()
}

/// Returns true when the given NPC currently holds a pending story intro
/// conversation waiting to reopen when spoken to.
pub(crate) fn has_pending_intro(npc_name: &str) -> bool {
    with_waiting_intro(|i| i.npc == npc_name).unwrap_or(false)
}

/// Deferred Hydra hooks and actions queued during a conversation to flush
/// when the conversation closes cleanly.
#[derive(Default)]
pub(crate) struct PendingConversationEnd {
    hooks: Vec<(String, String)>,
    actions: Vec<swtor_world::hydra::Action>,
}

#[derive(Debug, Default, PartialEq)]
struct NodeHydraDispatches {
    immediate_hooks: Vec<(String, String)>,
    immediate_actions: Vec<swtor_world::hydra::Action>,
    deferred_hooks: Vec<(String, String)>,
    deferred_actions: Vec<swtor_world::hydra::Action>,
}

fn is_travel_action(kind: &str) -> bool {
    let lower = kind.trim().to_ascii_lowercase();
    lower == "travel to" || lower == "travel to via path"
}

fn resolve_script_fqn(
    install: Option<&Arc<tor_vfs::Install>>,
    catalog: Option<&Arc<swtor_world::catalog::PrototypeCatalog>>,
    id: u64,
) -> Option<String> {
    let (install, catalog) = (install?, catalog?);
    catalog.name_by_id(install, id).or_else(|| {
        catalog
            .fields_and_name_by_id(install, id)
            .ok()
            .map(|(n, _)| n)
    })
}

fn script_event_travels(
    install: Option<&Arc<tor_vfs::Install>>,
    catalog: Option<&Arc<swtor_world::catalog::PrototypeCatalog>>,
    script_fqn: &str,
    event_name: &str,
) -> bool {
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return false;
    };
    let Some(script) = crate::hydra_runner::script_named(install, catalog, script_fqn) else {
        return false;
    };
    let custom = format!("On Custom:{}", event_name.trim());
    let Some(event) = script
        .event_named(&custom)
        .or_else(|| script.event_named(event_name.trim()))
    else {
        return false;
    };
    event
        .groups
        .iter()
        .flat_map(|g| g.actions.iter())
        .any(|a| is_travel_action(&a.name))
}

fn collect_node_hydra_dispatches(
    node: &fmt_swtor::cnv::Node,
    class: &str,
    female: bool,
    resolve_script: &dyn Fn(u64) -> Option<String>,
    resolve_cast: &dyn Fn(i64) -> Option<String>,
    is_travel_hook: &dyn Fn(&str, &str) -> bool,
    is_travel_script_call: &dyn Fn(&str) -> bool,
) -> NodeHydraDispatches {
    let mut out = NodeHydraDispatches::default();
    for h in &node.hydra_hooks {
        let Some(script_fqn) = resolve_script(h.hydra) else {
            continue;
        };
        let travel = is_travel_hook(&script_fqn, &h.hook);
        if h.fire_immediately && !travel {
            out.immediate_hooks.push((script_fqn, h.hook.clone()));
        } else {
            out.deferred_hooks.push((script_fqn, h.hook.clone()));
        }
    }
    if let Some(tl) = node.timeline_for(class, female) {
        for kf in &tl.keyframes {
            for act in &kf.actions {
                if act.ignored() {
                    continue;
                }
                let lower = act.kind.trim().to_ascii_lowercase();
                let is_hydra_kind = matches!(
                    lower.as_str(),
                    "execute hydra script"
                        | "travel to"
                        | "travel to via path"
                        | "broadcast string"
                        | "set active"
                        | "activate"
                        | "deactivate"
                        | "spawn"
                        | "despawn"
                        | "transition to state"
                        | "set dynamic placeable state"
                );
                if !is_hydra_kind {
                    continue;
                }
                let subject = if act.actor != 0 {
                    resolve_cast(act.actor).map(|name| swtor_world::hydra::Term {
                        name,
                        id: None,
                        ..Default::default()
                    })
                } else {
                    None
                };
                let hydra_act = swtor_world::hydra::Action {
                    name: act.kind.trim().to_string(),
                    arg: act.arg.trim().to_string(),
                    subject,
                    ..Default::default()
                };
                let defer = is_travel_action(&act.kind)
                    || (lower == "execute hydra script" && is_travel_script_call(&act.arg));
                if defer {
                    out.deferred_actions.push(hydra_act);
                } else {
                    out.immediate_actions.push(hydra_act);
                }
            }
        }
    }
    if let Some((cmd, arg)) = &node.slash_command {
        let mapped = match cmd.trim().to_ascii_lowercase().as_str() {
            "travel_instance" | "travel_any" => Some("Travel To"),
            "travel_path" => Some("Travel to via Path"),
            _ => None,
        };
        if let Some(name) = mapped
            && !arg.trim().is_empty()
        {
            out.deferred_actions.push(swtor_world::hydra::Action {
                name: name.to_string(),
                arg: arg.trim().to_string(),
                subject: None,
                ..Default::default()
            });
        }
    }
    out
}

fn dispatch_node_hydra_actions(
    nodes: &[fmt_swtor::cnv::Node],
    cast: &[(i64, String)],
    class: &str,
    female: bool,
    area_id: &str,
    install: Option<&Arc<tor_vfs::Install>>,
    catalog: Option<&Arc<swtor_world::catalog::PrototypeCatalog>>,
    pending_end: &mut PendingConversationEnd,
) {
    let resolve_script = |id: u64| resolve_script_fqn(install, catalog, id);
    let resolve_cast = |actor: i64| {
        cast.iter()
            .find(|(id, _)| *id == actor)
            .map(|(_, fqn)| fqn.clone())
    };
    let is_travel_hook = |script_fqn: &str, hook: &str| {
        hook.trim().to_ascii_lowercase().starts_with("chose_dest_")
            || script_event_travels(install, catalog, script_fqn, hook)
    };
    let is_travel_script_call = |arg: &str| {
        swtor_world::elevators::script_call(arg)
            .is_some_and(|(s, e)| script_event_travels(install, catalog, &s, &e))
    };
    for node in nodes {
        let d = collect_node_hydra_dispatches(
            node,
            class,
            female,
            &resolve_script,
            &resolve_cast,
            &is_travel_hook,
            &is_travel_script_call,
        );
        let ctx = crate::hydra_runner::ActorContext {
            instigator: Some("player".to_string()),
            phase_owner: Some("player".to_string()),
            ..Default::default()
        };
        for (script, hook) in d.immediate_hooks {
            crate::hydra_runner::enqueue_event(&script, &hook, area_id, false, ctx.clone());
        }
        if !d.immediate_actions.is_empty() {
            crate::hydra_runner::enqueue_actions_with_ctx(
                "conversation node",
                d.immediate_actions,
                area_id,
                false,
                None,
                ctx,
            );
        }
        pending_end.hooks.extend(d.deferred_hooks);
        pending_end.actions.extend(d.deferred_actions);
    }
}

fn collect_quest_lifecycle_hooks(
    missions: &swtor_world::quests::Missions,
    event: &Event,
    completed_step: Option<i64>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    match *event {
        Event::Granted { quest, step } => {
            if let Some(s) = missions.get(quest).and_then(|m| m.step(step)) {
                if let Some(h) = &s.hydra_on_start {
                    out.push(h.clone());
                }
                for t in &s.tasks {
                    if let Some(h) = &t.hydra_on_start {
                        out.push(h.clone());
                    }
                }
            }
        }
        Event::TaskDone { quest, step, key } => {
            if let Some(t) = missions
                .get(quest)
                .and_then(|m| m.tasks_at(step).iter().find(|t| t.key == key))
            {
                if let Some(h) = &t.hydra_on_increment {
                    out.push(h.clone());
                }
                if let Some(h) = &t.hydra_on_success {
                    out.push(h.clone());
                }
            }
        }
        Event::Advanced { quest, from, to } => {
            if let Some(m) = missions.get(quest) {
                if let Some(h) = m.step(from).and_then(|s| s.hydra_on_success.as_ref()) {
                    out.push(h.clone());
                }
                if let Some(s) = m.step(to) {
                    if let Some(h) = &s.hydra_on_start {
                        out.push(h.clone());
                    }
                    for t in &s.tasks {
                        if let Some(h) = &t.hydra_on_start {
                            out.push(h.clone());
                        }
                    }
                }
            }
        }
        Event::Completed { quest } => {
            if let Some(step) = completed_step
                && let Some(h) = missions
                    .get(quest)
                    .and_then(|m| m.step(step))
                    .and_then(|s| s.hydra_on_success.as_ref())
            {
                out.push(h.clone());
            }
        }
        Event::Set { .. } => {}
    }
    out
}

/// Applies what each conversation node does to the quest log as it plays,
/// and ticks the "speak to" task of the NPC when the conversation closes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn follow_conversations(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    mut stories: ResMut<StoryIndex>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    area_play: Option<Res<viewer::AreaPlay>>,
    mut talking_to: Local<Option<Option<String>>>,
    mut tested: Local<Vec<(u64, Vec<i64>)>>,
    mut hooked: Local<Vec<u64>>,
    mut pending_end: Local<PendingConversationEnd>,
    mut last_talk_profile: Local<Option<(String, bool, Vec<(i64, String)>)>>,
    mut watch: Local<MissionWatch>,
    // The watcher as it was before the scene with this number.
    mut before_scene: Local<Option<(u64, MissionWatch)>>,
    time: Res<Time>,
) {
    let install = shared_install.as_deref().map(|s| s.0.clone());
    let catalog = shared_catalog.as_deref().map(|c| c.0.clone());
    let area_id = area_play.as_deref().map_or("", |a| a.id.as_str());
    crate::combat_input::set_current_area_id(area_id);
    // Left part way: not spoken to, and a story intro starts over the next
    // time. A holocom call left part way rings again. The quest log is back as
    // it was already (`Game::close_talk`), so what follows it goes back too,
    // and nothing the scene asked for happens any more.
    if std::mem::take(&mut game.talk_left) {
        *talking_to = None;
        tested.clear();
        hooked.clear();
        *pending_end = PendingConversationEnd::default();
        *last_talk_profile = None;
        if game.talk.is_none() {
            game.holocall = None;
            game.holocall_caller = None;
            game.talk_object = None;
        }
        if let Some(left) = game.scene.cancelled() {
            crate::hydra_runner::drop_scene_requests(left);
            drop_scene_rewards(left);
            if let Some((_, before)) = before_scene.take_if(|(scene, _)| *scene == left.from) {
                *watch = before;
            }
        }
    }
    if let Some(scene) = game.scene.open()
        && before_scene.as_ref().is_none_or(|(of, _)| *of != scene)
    {
        *before_scene = Some((scene, watch.clone()));
    }
    // Whatever changed the log since the last frame starts and ends bonus
    // missions, runs step timers and calls for scripts. A mission a reset or a
    // test command took out was neither failed nor given up.
    if index.loaded().is_some() {
        let started_over = std::mem::take(&mut index.started_over);
        // Timers wait while no area is loaded and during conversations, in
        // which the player can do nothing about them. Whole milliseconds are taken
        // from the running total, so that no frame's fraction is lost.
        let before = time.elapsed().saturating_sub(time.delta());
        let dt_ms = area_play
            .as_ref()
            .filter(|_| game.talk.is_none())
            .map_or(0, |_| {
                (time.elapsed().as_millis() - before.as_millis()) as i64
            });
        if let Some(missions) = index.loaded() {
            follow_mission_log(
                &mut game,
                missions,
                &mut watch,
                &started_over,
                dt_ms,
                area_id,
            );
        }
    }
    // The nodes a conversation passed through in the frame it closed (a
    // fight's silent last nodes) still do what they do, first.
    let tail = std::mem::take(&mut game.talk_tail);
    let mut played = talking_to.is_some() || !tail.is_empty();
    if !tail.is_empty() {
        let (class, female, cast) = last_talk_profile
            .as_ref()
            .map(|(c, f, cast)| (c.as_str(), *f, cast.as_slice()))
            .unwrap_or(("jedi_knight", false, &[]));
        dispatch_node_hydra_actions(
            &tail,
            cast,
            class,
            female,
            area_id,
            install.as_ref(),
            catalog.as_ref(),
            &mut pending_end,
        );
        for n in &tail {
            info!("story: node {} as the conversation closed", n.id);
            if let Some((q, ..)) = n.hook
                && !hooked.contains(&q)
            {
                hooked.push(q);
            }
        }
        apply_node_influence_changes(&mut game.world, &tail);
        let nodes: Vec<fmt_swtor::cnv::Node> =
            tail.into_iter().filter(story::node_matters).collect();
        apply_nodes(
            &mut game,
            &nodes,
            None,
            &mut index,
            &mut stories,
            install.as_ref(),
            catalog.as_ref(),
            area_id,
            Some(&mut pending_end),
        );
    }
    let Some(talk) = game.talk.as_mut() else {
        // A holocom call played to its end does its mission's call task.
        if let Some(mission) = game.holocall.take() {
            game.holocall_caller = None;
            if index.missions.is_none()
                && let (Some(install), Some(catalog)) = (install.as_ref(), catalog.as_ref())
            {
                index.start(install.clone(), catalog.clone());
            }
            if let Some(missions) = index.missions() {
                let changes = missions.record_holocall(&mut game.world.quests, mission);
                let title = missions
                    .by_index(mission)
                    .map_or_else(String::new, |m| m.label().to_string());
                info!("story: answered the holocom for {title}: {changes:?}");
                if !changes.is_empty() {
                    game.log.push(format!("holocom call done: {title}"));
                    crate::combat_input::report_mission_changes_in_area(
                        &mut game, missions, changes, area_id,
                    );
                }
                save_quests(&mut game);
            }
        }
        // Played to its end: the NPC's "speak to" task, and the intro is
        // over.
        if let Some(Some(record)) = talking_to.as_ref()
            && let Ok(mut intro) = INTRO.lock()
            && intro.as_ref().is_some_and(|i| {
                game.npcs
                    .iter()
                    .any(|n| n.name == i.npc && &n.record == record)
            })
        {
            *intro = None;
        }
        // A "speak to" task the conversation's own lines were gated on is
        // done, before the NPC's record is (which may move the mission on).
        // Not for a quest whose task the conversation credited itself by
        // a node's hook: its opening's gate lists every task it can credit
        // (each hologram talk opens on all four statues' hooks).
        let hooked = std::mem::take(&mut *hooked);
        let tested: Vec<(u64, Vec<i64>)> = std::mem::take(&mut *tested)
            .into_iter()
            .filter(|(q, _)| !hooked.contains(q))
            .collect();
        if talking_to.is_some()
            && !tested.is_empty()
            && let Some(missions) = index.loaded()
        {
            let changes = missions.record_conversation(&mut game.world.quests, &tested);
            if !changes.is_empty() {
                info!("story: the conversation was its mission's speak-to");
                crate::combat_input::report_mission_changes_in_area(
                    &mut game, missions, changes, area_id,
                );
                save_quests(&mut game);
            }
        }
        if let Some(Some(npc)) = talking_to.take() {
            info!("story: spoke to {npc} to the end");
            crate::tick_missions(
                &mut game,
                &npc,
                true,
                &mut index,
                install.as_ref(),
                catalog.as_ref(),
            );
            save_quests(&mut game);
        }
        // The object whose use opened it: the use counts now.
        if let Some(record) = game.talk_object.take() {
            info!("story: used {record}, its scene played to the end");
            // What the use and the scene have done already counts once.
            let before = game
                .object_use
                .take()
                .filter(|(used, _)| *used == record)
                .map(|(_, log)| log);
            crate::combat_input::tick_missions_since(
                &mut game,
                &record,
                true,
                before.as_ref(),
                &mut index,
                install.as_ref(),
                catalog.as_ref(),
            );
            save_quests(&mut game);
        }
        let end = std::mem::take(&mut *pending_end);
        *last_talk_profile = None;
        let end_ctx = crate::hydra_runner::ActorContext {
            instigator: Some("player".to_string()),
            phase_owner: Some("player".to_string()),
            ..Default::default()
        };
        for (script, hook) in end.hooks {
            crate::hydra_runner::enqueue_event(&script, &hook, area_id, false, end_ctx.clone());
        }
        if !end.actions.is_empty() {
            crate::hydra_runner::enqueue_actions_with_ctx(
                "conversation end",
                end.actions,
                area_id,
                false,
                None,
                end_ctx,
            );
        }
        // All the scene leads to is done, so it can be saved. A script that
        // has begun a scene and has yet to open its conversation, because the
        // screen fades first, is waited for.
        played |= game
            .scene
            .open()
            .is_none_or(|scene| !crate::hydra_runner::scene_is_coming(scene));
        if played && game.finish_scene() {
            save_quests(&mut game);
        }
        if !flash_hud_active()
            && !game.saves_held()
            && let Some(missions) = index.loaded()
        {
            pay_queued_rewards(&mut game, missions);
        }
        return;
    };
    *last_talk_profile = Some((
        talk.class.clone(),
        talk.female,
        talk.walk.conversation.cast.clone(),
    ));
    // The spawner record, which "speak to" tasks name.
    let npc = talk.npc.clone();
    *talking_to = Some(npc.and_then(|name| {
        game.npcs
            .iter()
            .find(|n| n.name == name)
            .map(|n| n.record.clone())
    }));
    let Some(talk) = game.talk.as_mut() else {
        return;
    };
    let entered = std::mem::take(&mut talk.walk.entered);
    let mut spoke: Vec<String> = Vec::new();
    for id in &entered {
        let n = talk.walk.conversation.node(*id);
        if let Some((q, ..)) = n.and_then(|n| n.hook)
            && !hooked.contains(&q)
        {
            hooked.push(q);
        }
        if let Some(who) = n
            .and_then(|n| n.speaker)
            .and_then(|id| talk.speaker_fqns.get(&id))
            && !spoke.contains(who)
        {
            spoke.push(who.clone());
        }
        // The missions (and task states) its lines were gated on.
        for q in n.map_or(&[][..], |n| n.quests.as_slice()) {
            if q.flag != Some(false) && !q.steps.is_empty() {
                match tested.iter_mut().find(|(quest, _)| *quest == q.quest) {
                    Some((_, states)) => states.extend(q.steps.iter().copied()),
                    None => tested.push((q.quest, q.steps.clone())),
                }
            }
        }
        info!(
            "story: {} node {id}: line {:?}, next {:?}, beat {:?}",
            talk.name,
            n.and_then(|n| n.line.as_ref()).map(|(_, s)| s),
            n.map(|n| &n.next),
            n.and_then(|n| n.duration(&talk.class, talk.female)),
        );
    }
    let all_entered: Vec<fmt_swtor::cnv::Node> = entered
        .iter()
        .filter_map(|id| talk.walk.conversation.node(*id).cloned())
        .collect();
    let (class, female, cast) = (
        talk.class.clone(),
        talk.female,
        talk.walk.conversation.cast.clone(),
    );
    dispatch_node_hydra_actions(
        &all_entered,
        &cast,
        &class,
        female,
        area_id,
        install.as_ref(),
        catalog.as_ref(),
        &mut pending_end,
    );
    apply_node_influence_changes(&mut game.world, &all_entered);
    let nodes: Vec<fmt_swtor::cnv::Node> = all_entered
        .into_iter()
        .filter(story::node_matters)
        .collect();
    let conversation = game.talk.as_ref().map(|t| t.walk.conversation.clone());
    apply_nodes(
        &mut game,
        &nodes,
        conversation.as_deref(),
        &mut index,
        &mut stories,
        install.as_ref(),
        catalog.as_ref(),
        area_id,
        Some(&mut pending_end),
    );
    // Whoever speaks in a scene an object opened is spoken with there and
    // then: a later line of the scene can finish the step that leads to.
    if game.talk_object.is_some()
        && !spoke.is_empty()
        && let Some(missions) = index.loaded()
    {
        let changes = missions.record_spoken(&mut game.world.quests, &spoke);
        if !changes.is_empty() {
            info!("story: spoke with {spoke:?} in the object's scene");
            crate::combat_input::report_mission_changes_in_area(
                &mut game, missions, changes, area_id,
            );
            save_quests(&mut game);
        }
    }
}

/// Acts on what the mission watcher finds in the quest log: queues the scripts
/// for failing, giving up and finishing a mission, reports what a timer did,
/// and tells the player about bonus missions, time limits and failures.
fn follow_mission_log(
    game: &mut Game,
    missions: &swtor_world::quests::Missions,
    watch: &mut MissionWatch,
    started_over: &[u64],
    dt_ms: i64,
    area_id: &str,
) {
    let now = swtor_world::mail::now_secs() as i64;
    let found = watch.update(missions, &mut game.world.quests, started_over, now, dt_ms);
    let queue = |quest: u64, script: &str, event: &str| {
        let ctx = crate::hydra_runner::ActorContext {
            self_actor: missions.get(quest).map(|m| m.name.clone()),
            instigator: Some("player".to_string()),
            phase_owner: Some("player".to_string()),
            ..Default::default()
        };
        crate::hydra_runner::enqueue_event(script, event, area_id, false, ctx);
    };
    for (quest, script, event) in &found.scripts {
        queue(*quest, script, event);
    }
    if !found.changes.is_empty() {
        crate::combat_input::report_mission_changes_in_area(game, missions, found.changes, area_id);
    }
    for note in found.notes {
        let begun = match note {
            Note::Started { quest, step } => Some((quest, step)),
            Note::Failed { quest, again } => again.map(|step| (quest, step)),
            _ => None,
        };
        if let Some((quest, step)) = begun {
            let granted = Event::Granted { quest, step };
            for (script, event) in collect_quest_lifecycle_hooks(missions, &granted, None) {
                queue(quest, &script, &event);
            }
        }
        if let Some((line, sound)) = note_line(missions, note) {
            if let Some(sound) = sound {
                crate::ui_sound::request(sound);
            }
            info!("story: {line}");
            game.log.push(line);
        }
    }
    if found.save {
        save_quests(game);
    }
}

/// What the player reads and hears of a mission watcher's note. `None` for a
/// hidden mission, which never shows in the mission log or the tracker.
fn note_line(
    missions: &swtor_world::quests::Missions,
    note: Note,
) -> Option<(String, Option<&'static str>)> {
    let (Note::Started { quest, .. }
    | Note::Ended { quest }
    | Note::Failed { quest, .. }
    | Note::TimeLimit { quest, .. }) = note;
    let title = missions.get(quest).filter(|m| !m.hidden)?.label();
    Some(match note {
        Note::Started { step, .. } => (
            format!(
                "New bonus mission: {title}: {}",
                task_line(missions, quest, step)
            ),
            Some("play_gui_interface_questgranted"),
        ),
        Note::Ended { .. } => (format!("The bonus mission {title} is over."), None),
        Note::Failed { again, .. } => (
            if again.is_some() {
                format!("You failed the mission {title}. It starts over.")
            } else {
                format!("You failed the mission {title}.")
            },
            Some("play_gui_interface_questabandoned"),
        ),
        Note::TimeLimit { seconds, .. } => {
            let unit = if seconds == 1 { "second" } else { "seconds" };
            (
                format!("You have {seconds} {unit} for this part of the mission {title}."),
                None,
            )
        }
    })
}

/// Fires the `achRelatedHydraScript` attached to an `ach.*` achievement record
/// when the player earns that achievement.
#[allow(dead_code)]
pub(crate) fn fire_achievement_hydra_script(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    ach_fqn: &str,
    area_id: &str,
) {
    let Ok(fields) = catalog.fields_by_name(install, ach_fqn) else {
        return;
    };
    for field in &fields.fields {
        let script_id = match field.value {
            fmt_swtor::gom::fields::Value::Ref(id) | fmt_swtor::gom::fields::Value::Ref2(id)
                if id != 0 =>
            {
                id
            }
            _ => continue,
        };
        let Some(name) = catalog.name_by_id(install, script_id).or_else(|| {
            catalog
                .fields_and_name_by_id(install, script_id)
                .ok()
                .map(|(n, _)| n)
        }) else {
            continue;
        };
        if name.starts_with("hyd.") {
            let ctx = crate::hydra_runner::ActorContext {
                self_actor: Some(ach_fqn.to_string()),
                instigator: Some("player".to_string()),
                phase_owner: Some("player".to_string()),
                ..Default::default()
            };
            crate::hydra_runner::enqueue_event(&name, "On Custom", area_id, false, ctx);
        }
    }
}

/// Returns true when a quest lifecycle hook triggers travel (such as
/// `chose_dest_*`) and should wait until the active conversation ends.
fn is_travel_quest_hook_name(hook: &str) -> bool {
    hook.trim().to_ascii_lowercase().starts_with("chose_dest_")
}

/// Routes quest lifecycle hooks either immediately or (for travel hooks during
/// an open conversation) onto `PendingConversationEnd`.
fn route_quest_lifecycle_hooks(
    hooks: Vec<(String, String)>,
    pending_end: Option<&mut PendingConversationEnd>,
    is_travel: &dyn Fn(&str, &str) -> bool,
    enqueue_now: &mut dyn FnMut(String, String),
) {
    let mut deferred = pending_end;
    for (script, hook) in hooks {
        if is_travel(&script, &hook)
            && let Some(end) = deferred.as_deref_mut()
        {
            end.hooks.push((script, hook));
        } else {
            enqueue_now(script, hook);
        }
    }
}

/// Applies `cnvTransactionInfluenceChanges` from conversation nodes to the
/// world's companion roster. Returns `(companion_id, delta, new_influence)`.
pub(crate) fn apply_node_influence_changes(
    world: &mut sim::World,
    nodes: &[fmt_swtor::cnv::Node],
) -> Vec<(u64, i64, i64)> {
    let mut changes = Vec::new();
    for node in nodes {
        if let Some(tx) = &node.transaction_reward {
            for &(companion_id, delta) in &tx.influence {
                if delta != 0 {
                    let new_val = world.companions_mut().add_influence(companion_id, delta);
                    changes.push((companion_id, delta, new_val));
                }
            }
        }
        if let Some(tx) = &node.transaction_cost {
            for &(companion_id, cost) in &tx.influence {
                if cost != 0 {
                    let new_val = world.companions_mut().add_influence(companion_id, -cost);
                    changes.push((companion_id, -cost, new_val));
                }
            }
        }
    }
    changes
}

/// Applies what conversation nodes do to the quest log, and says so in
/// the log.
#[allow(clippy::too_many_arguments)]
fn apply_nodes(
    game: &mut Game,
    nodes: &[fmt_swtor::cnv::Node],
    conversation: Option<&fmt_swtor::cnv::Conversation>,
    index: &mut QuestIndex,
    stories: &mut StoryIndex,
    install: Option<&Arc<tor_vfs::Install>>,
    catalog: Option<&Arc<swtor_world::catalog::PrototypeCatalog>>,
    area_id: &str,
    mut pending_end: Option<&mut PendingConversationEnd>,
) {
    if nodes.is_empty() {
        return;
    }
    if index.missions.is_none()
        && let (Some(install), Some(catalog)) = (install, catalog)
    {
        index.start(install.clone(), catalog.clone());
    }
    let Some(missions) = index.missions() else {
        return;
    };
    let mut lines = vec![];
    let mut done = vec![];
    let alignment_before = game.world.quests.alignment();
    for node in nodes {
        // Every held mission's step: finishing one the node names can finish
        // another that waits for it.
        let mut active_steps: std::collections::HashMap<u64, i64> = game
            .world
            .quests
            .iter()
            .filter_map(|(q, _)| Some((q, game.world.quests.step(q)?)))
            .collect();
        for event in story::apply_node_in(missions, &mut game.world.quests, node, conversation) {
            match event {
                Event::Granted { quest, step } => {
                    active_steps.insert(quest, step);
                }
                Event::Advanced { quest, to, .. } => {
                    active_steps.insert(quest, to);
                }
                _ => {}
            }
            let completed_step = match event {
                Event::Completed { quest } => active_steps.get(&quest).copied(),
                _ => None,
            };
            let hooks = collect_quest_lifecycle_hooks(missions, &event, completed_step);
            let pending_for_travel = if game.talk.is_some() {
                pending_end.as_deref_mut()
            } else {
                None
            };
            route_quest_lifecycle_hooks(
                hooks,
                pending_for_travel,
                &|script, hook| {
                    is_travel_quest_hook_name(hook)
                        || script_event_travels(install, catalog, script, hook)
                },
                &mut |script, hook| {
                    let ctx = crate::hydra_runner::ActorContext {
                        instigator: Some("player".to_string()),
                        phase_owner: Some("player".to_string()),
                        ..Default::default()
                    };
                    crate::hydra_runner::enqueue_event(&script, &hook, area_id, false, ctx);
                },
            );
            // A hidden mission (a class's global variables) is never
            // announced, as it never shows in the log or the tracker.
            if let Event::Granted { quest, .. } = &event
                && missions.get(*quest).is_some_and(|m| m.hidden)
            {
                continue;
            }
            let title = |q: u64| {
                missions
                    .get(q)
                    .map_or_else(|| format!("{q:016x}"), |m| m.label().to_string())
            };
            lines.push(match event {
                Event::Granted { quest, step } => {
                    crate::ui_sound::request("play_gui_interface_questgranted");
                    format!(
                        "New mission: {}: {}",
                        title(quest),
                        task_line(missions, quest, step)
                    )
                }
                Event::TaskDone { quest, step, key } => {
                    if missions.get(quest).is_none_or(|m| !m.hidden) {
                        crate::ui_sound::request("play_gui_interface_questupdated");
                    }
                    format!(
                        "mission {}: {} done",
                        title(quest),
                        missions
                            .get(quest)
                            .and_then(|m| m.tasks_at(step).iter().find(|t| t.key == key))
                            .and_then(|t| t.text.clone())
                            .unwrap_or_else(|| "a task".into())
                    )
                }
                Event::Advanced { quest, to, .. } => {
                    if missions.get(quest).is_none_or(|m| !m.hidden) {
                        crate::ui_sound::request("play_gui_interface_questupdated");
                    }
                    format!(
                        "mission {}: now {}",
                        title(quest),
                        task_line(missions, quest, to)
                    )
                }
                Event::Completed { quest } => {
                    done.push(quest);
                    if missions.get(quest).is_none_or(|m| !m.hidden) {
                        crate::ui_sound::request("play_gui_interface_questcomplete");
                    }
                    format!("mission {}: complete", title(quest))
                }
                Event::Set { quest, variable } => {
                    format!("mission {}: story flag {variable} set", title(quest))
                }
            });
        }
    }
    // A light or dark side choice: the points it gave, the total and its tier.
    let (light, dark) = game.world.quests.alignment();
    for (side, before, now) in [
        ("Light", alignment_before.0, light),
        ("Dark", alignment_before.1, dark),
    ] {
        if now > before {
            game.alignment_flash.push(side == "Light");
            lines.push(format!(
                "{side} side +{} ({now} points, tier {})",
                now - before,
                sim::quests::alignment_tier(now)
            ));
        }
    }
    // A mission turned in gives its experience and credits (the game's table,
    // by its level and difficulty); a hidden bookkeeping one gives none.
    let mut alignment_delta = (
        (light - alignment_before.0).max(0),
        (dark - alignment_before.1).max(0),
    );
    for &quest in &done {
        if let Some(m) = missions.get(quest).filter(|m| !m.hidden) {
            let delta = std::mem::take(&mut alignment_delta);
            complete_mission_reward(game, m, missions, delta);
        }
    }
    if !done.is_empty() {
        if let (Some(install), Some(catalog)) = (install, catalog) {
            stories.start(install.clone(), catalog.clone());
        }
        if let Some(story) = stories.ready() {
            for quest in done {
                let next: Vec<String> = story
                    .next_after(quest)
                    .iter()
                    .filter(|q| !story.is_instant(**q))
                    .filter_map(|q| missions.get(*q))
                    .map(|m| m.label().to_string())
                    .collect();
                if !next.is_empty() {
                    lines.push(format!("Next in the story: {}", next.join(", ")));
                }
            }
        }
    }
    for line in &lines {
        info!("story: {line}");
    }
    game.log.extend(lines);
    save_quests(game);
}

/// The first line of a mission's step, or "(no line)".
pub(crate) fn task_line(missions: &swtor_world::quests::Missions, quest: u64, step: i64) -> String {
    missions
        .get(quest)
        .and_then(|m| m.tasks_at(step).iter().find_map(|t| t.text.clone()))
        .unwrap_or_else(|| "(no line)".into())
}

/// The saved character this run plays (`OPENHERO_TOON=<id>`, or the one
/// the creator just made), whose quest log and place are kept apart from
/// the others' in `characters/`.
static TOON: std::sync::Mutex<Option<u32>> = std::sync::Mutex::new(None);

pub(crate) fn current_toon() -> Option<u32> {
    TOON.lock().ok().and_then(|t| *t).or_else(|| {
        viewer::run_env::var("OPENHERO_TOON")
            .ok()
            .and_then(|v| v.trim().parse().ok())
    })
}

pub(crate) fn set_toon(id: u32) {
    if let Ok(mut t) = TOON.lock() {
        *t = Some(id);
    }
}

/// No saved character plays any more (back at character select).
pub(crate) fn clear_toon() {
    if let Ok(mut t) = TOON.lock() {
        *t = None;
    }
    set_toon_name(None);
}

/// The name of the saved character being played, as the HUD shows it.
static TOON_NAME: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn set_toon_name(name: Option<String>) {
    if let Ok(mut n) = TOON_NAME.lock() {
        *n = name;
    }
}

/// The played character's name, when a saved character plays.
pub(crate) fn toon_name() -> Option<String> {
    TOON_NAME.lock().ok().and_then(|n| n.clone())
}

/// The played character's name as the HUD shows it (unit frame, character
/// sheet): the character picked at character select, else the one the run
/// plays without a pick ([`crate::charselect::unpicked_name`]).
pub(crate) fn player_name() -> String {
    #[cfg(feature = "flash_hud")]
    {
        toon_name().unwrap_or_else(crate::charselect::unpicked_name)
    }
    #[cfg(not(feature = "flash_hud"))]
    {
        toon_name().unwrap_or_else(|| "Hero".to_string())
    }
}

/// Where the quest log is kept: `saves/<char_id>/quests.txt` when a saved
/// character is played, else `saves/default/quests.txt`.
pub(crate) fn quests_path() -> Option<std::path::PathBuf> {
    let dir = input::settings_dir()?;
    let char_id = current_toon()
        .map(|id| id.to_string())
        .unwrap_or_else(|| swtor_world::save::DEFAULT_CHAR_ID.to_string());
    Some(swtor_world::save::quests_path(&dir, &char_id))
}

/// Atomically writes the quest log to `saves/<char_id>/quests.txt`. While a
/// scene holds saving back it only notes that the log has to be written, and
/// `follow_conversations` writes it once the scene is over.
pub(crate) fn save_quests(game: &mut Game) {
    if game.saves_held() {
        game.scene.quests_unsaved = true;
        return;
    }
    let Some(dir) = input::settings_dir() else {
        return;
    };
    let char_id = current_toon()
        .map(|id| id.to_string())
        .unwrap_or_else(|| swtor_world::save::DEFAULT_CHAR_ID.to_string());
    if let Err(e) =
        swtor_world::save::save_quests_text(&dir, &char_id, &game.world.quests.to_text())
    {
        game.log.push(format!(
            "{} not saved: {e}",
            swtor_world::save::quests_path(&dir, &char_id).display()
        ));
    }
}

/// Starts the class's story in this run, with `player`'s look when given:
/// the current area goes, and the story's start is read and loaded behind
/// the loading screen, as a run started with `OPENHERO_STORY` does.
pub(crate) fn start_in_process(
    commands: &mut Commands,
    game: &mut Game,
    class: &'static str,
    player: Option<&str>,
) {
    if game.talk.is_some() {
        game.close_talk(true);
    }
    viewer::run_env::set(STORY_ENV, class);
    viewer::run_env::set("OPENHERO_CLASS", class);
    if let Some(record) = player {
        viewer::run_env::set("OPENHERO_PLAYER", record);
    }
    // The story picks its own area and spot, and starts clean.
    for key in [
        "OPENHERO_AREA",
        "OPENHERO_TAXI",
        "OPENHERO_SPAWN_AT",
        "OPENHERO_SPAWN_TURN",
        "OPENHERO_CNV",
        "OPENHERO_TALK_TO",
        "OPENHERO_QUEST_STEP",
        "OPENHERO_DEMO",
        "OPENHERO_DEMO_SHIP",
        "OPENHERO_SHOT",
        "OPENHERO_SHOT_FRAME",
        "OPENHERO_APPEARANCE",
        "OPENHERO_CREATE",
    ] {
        viewer::run_env::remove(key);
    }
    game.menu.note = format!("Starting the {} story...", story::words(class));
    commands.queue(move |world: &mut World| {
        crate::area_switch::switch_to_story(world, class.to_string());
    });
}

/// Credits rewarded for turning in `mission`, or `0` for hidden bookkeeping quests.
pub(crate) fn mission_credits_reward(
    mission: &swtor_world::quests::Mission,
    rewards: &swtor_world::quest_rewards::RewardTables,
    player_level: u8,
) -> i64 {
    if mission.hidden {
        return 0;
    }
    let level = mission.level.unwrap_or(i64::from(player_level)).max(1);
    i64::from(rewards.credits(mission.credits_row, level, mission.difficulty))
}

static FLASH_HUD_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Marks whether the Flash HUD is active so mission completions queue rewards
/// for the `MissionRewardWindow` instead of awarding them immediately.
pub(crate) fn set_flash_hud_active(active: bool) {
    FLASH_HUD_ACTIVE.store(active, std::sync::atomic::Ordering::Release);
}

/// Returns whether the Flash HUD is currently active.
pub(crate) fn flash_hud_active() -> bool {
    FLASH_HUD_ACTIVE.load(std::sync::atomic::Ordering::Acquire)
}

/// A completed mission waiting for player confirmation in `MissionRewardWindow`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QueuedMissionReward {
    pub quest_id: u64,
    pub title: String,
    pub description: String,
    pub level: u32,
    pub credits: i64,
    pub experience: u32,
    pub image: String,
    pub light_points: i64,
    pub dark_points: i64,
}

/// The rewards nobody has taken yet, each with the number of what asked for it
/// ([`viewer::cause`]).
static PENDING_MISSION_REWARDS: Mutex<Vec<(u64, QueuedMissionReward)>> = Mutex::new(Vec::new());

/// Drains all mission completions waiting for the `MissionRewardWindow`.
pub(crate) fn take_queued_mission_rewards() -> Vec<QueuedMissionReward> {
    PENDING_MISSION_REWARDS
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
        .into_iter()
        .map(|(_, reward)| reward)
        .collect()
}

/// Drops the rewards of missions a scene finished that the player has left.
fn drop_scene_rewards(scene: viewer::CancelledScene) {
    if let Ok(mut queue) = PENDING_MISSION_REWARDS.lock() {
        queue.retain(|(cause, _)| !scene.asked_for(*cause));
    }
}

/// Gives the rewards that waited for a scene to end, without the Flash HUD,
/// whose reward window would hand them out.
fn pay_queued_rewards(game: &mut Game, missions: &swtor_world::quests::Missions) {
    for reward in take_queued_mission_rewards() {
        pay_reward(
            game,
            missions,
            reward.experience,
            reward.credits,
            &reward.title,
        );
    }
}

fn pay_reward(
    game: &mut Game,
    missions: &swtor_world::quests::Missions,
    experience: u32,
    credits: i64,
    title: &str,
) {
    crate::experience::grant(game, &missions.rewards, experience, title);
    if credits > 0 {
        let credit_line = format!("credits: +{credits} ({title})");
        info!("{credit_line}");
        game.log.push(credit_line);
        #[cfg(feature = "flash_hud")]
        crate::taxi::queue_credits(credits);
    }
}

/// Completes a mission's reward step: grants experience and credits directly
/// when the Flash HUD is inactive, or enqueues a [`QueuedMissionReward`] when
/// the Flash HUD is active and the mission has rewards to claim. A reward from
/// a scene always waits, because leaving the scene takes the mission back.
pub(crate) fn complete_mission_reward(
    game: &mut Game,
    mission: &swtor_world::quests::Mission,
    missions: &swtor_world::quests::Missions,
    alignment_delta: (i64, i64),
) {
    if mission.hidden {
        return;
    }
    let level = mission.level.unwrap_or(i64::from(game.player_level)).max(1);
    let experience = missions.rewards.experience(level, mission.difficulty);
    let credits = mission_credits_reward(mission, &missions.rewards, game.player_level);
    if !flash_hud_active() && !game.saves_held() {
        pay_reward(game, missions, experience, credits, mission.label());
        return;
    }
    if experience > 0 || credits > 0 || !missions.rewards.items(mission.id).is_empty() {
        let description = mission
            .steps
            .iter()
            .rev()
            .find_map(|s| s.journal_text.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("")
            .to_string();
        let reward = QueuedMissionReward {
            quest_id: mission.id,
            title: mission.label().to_string(),
            description,
            level: u32::try_from(level).unwrap_or(1),
            credits,
            experience,
            image: mission.image.clone().unwrap_or_default(),
            light_points: alignment_delta.0,
            dark_points: alignment_delta.1,
        };
        if let Ok(mut queue) = PENDING_MISSION_REWARDS.lock() {
            queue.push((viewer::cause(), reward));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::cnv::{HydraHook, Keyframe, Node, Timeline, TimelineAction};
    use swtor_world::quests::{Mission, MissionStep, MissionTask, Missions};

    /// Held by the tests that fill or empty the queue of rewards.
    static REWARDS: Mutex<()> = Mutex::new(());

    /// Opens a conversation of two nodes by hand. The first gives mission 7,
    /// alignment and influence. The second ends the mission.
    #[cfg(feature = "flash_hud")]
    fn open_test_talk(game: &mut Game) {
        use fmt_swtor::cnv::{Conversation, ForceReward, Transaction};
        let first = Node {
            id: 1,
            next: vec![2],
            grants: vec![7],
            force_reward: ForceReward::LightSide,
            transaction_reward: Some(Transaction {
                influence: vec![(70, 300)],
                ..Default::default()
            }),
            ..Default::default()
        };
        let second = Node {
            id: 2,
            ends: vec![7],
            ..Default::default()
        };
        let conversation = Conversation {
            nodes: vec![first, second],
            root: vec![1],
            ..Default::default()
        };
        game.begin_scene();
        game.talk = Some(viewer::Talk {
            walk: viewer::talk::Walk::new(conversation, 1),
            selected: 0,
            lit_at: None,
            name: "cnv.test.scene".into(),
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
            class: "sith_sorcerer".into(),
            female: false,
            director: None,
            film: None,
            shot: None,
            framed: None,
            npc: None,
            npc_position: None,
            faced: None,
            held: false,
        });
    }

    /// A scene that is left changes neither the character nor their file, and
    /// one that is played to its end changes both, once it is over.
    #[cfg(feature = "flash_hud")]
    #[test]
    fn a_scene_is_saved_at_its_end_and_undone_when_it_is_left() {
        let _live = crate::flash::LIVE_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _rewards = REWARDS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("openhero_scene_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = std::env::var_os("OPENHERO_SETTINGS");
        // SAFETY: The tests that change the environment hold `LIVE_STATE_LOCK`.
        unsafe { std::env::set_var("OPENHERO_SETTINGS", &dir) };
        let hud = flash_hud_active();
        set_flash_hud_active(true);
        let _ = take_queued_mission_rewards();

        let mut rewards = swtor_world::quest_rewards::RewardTables::default();
        rewards.insert_test_credit_row(12, 10, 400.0, 4, 1.0);
        let mut missions = Missions::from_list(vec![Mission {
            id: 7,
            name: "qst.test.scene".into(),
            title: Some("The Scene".into()),
            difficulty: Some(4),
            level: Some(10),
            credits_row: Some(12),
            steps: vec![MissionStep {
                number: 1,
                tasks: vec![MissionTask {
                    number: 1,
                    key: 1,
                    count: 1,
                    text: Some("Wait".into()),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }]);
        missions.rewards = rewards;

        let mut world = World::new();
        let mut game = crate::new_game(false);
        // A log that is empty would be read from the file.
        game.world.quests.take(99);
        world.insert_resource(game);
        world.insert_resource(QuestIndex {
            missions: Some(missions),
            ..Default::default()
        });
        world.insert_resource(StoryIndex::default());
        world.insert_resource(Time::<()>::default());
        let mut frame = Schedule::default();
        frame.add_systems(follow_conversations);
        frame.run(&mut world);

        let state = |world: &World| {
            let game = world.resource::<Game>();
            let log = &game.world.quests;
            (
                log.progress(7),
                log.alignment(),
                log.influence(70),
                game.player_xp,
                game.player_level,
            )
        };
        let saved = || {
            quests_path()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .map(|text| sim::quests::Log::from_text(&text).0)
        };
        let play = |world: &mut World, frame: &mut Schedule| {
            open_test_talk(&mut world.resource_mut::<Game>());
            frame.run(world);
            let mut game = world.resource_mut::<Game>();
            game.talk.as_mut().unwrap().walk.entered.push(2);
            frame.run(world);
            assert!(world.resource::<Game>().saves_held());
        };

        let before = state(&world);
        play(&mut world, &mut frame);
        assert_ne!(state(&world), before, "the scene has changed them");
        assert!(
            saved().is_none_or(|log| log.progress(7).is_none()),
            "nothing is written while it plays"
        );
        world.resource_mut::<Game>().close_talk(true);
        assert_eq!(state(&world), before);
        frame.run(&mut world);
        assert_eq!(state(&world), before, "nothing comes after it");
        assert!(saved().is_none_or(|log| log.progress(7).is_none()));
        assert!(take_queued_mission_rewards().is_empty());
        assert!(!world.resource::<Game>().saves_held());

        // Opened again, it does all it would have done the first time.
        play(&mut world, &mut frame);
        assert!(saved().is_none_or(|log| log.progress(7).is_none()));
        world.resource_mut::<Game>().close_talk(false);
        frame.run(&mut world);
        let after = state(&world);
        assert_eq!(after.0, Some(sim::quests::Progress::Done));
        assert!(after.1.0 > before.1.0 && after.2 > before.2);
        let file = saved().expect("saved at its end");
        assert_eq!(file.progress(7), after.0);
        assert_eq!(file.alignment(), after.1);
        assert_eq!(take_queued_mission_rewards().len(), 1);

        set_flash_hud_active(hud);
        match settings {
            // SAFETY: As above.
            Some(v) => unsafe { std::env::set_var("OPENHERO_SETTINGS", v) },
            None => unsafe { std::env::remove_var("OPENHERO_SETTINGS") },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_intro_waits_for_the_areas_own_people() {
        let dir = std::env::temp_dir().join(format!("openhero_intro_own_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = Arc::new(tor_vfs::Install::open(&dir).unwrap());
        let mut pending = crate::PendingAreaNpcs::new(install, Default::default(), 65.0);
        let feet = Some(Vec3::ZERO);
        // Another Harkun stands out of reach and is never dressed from here.
        for (name, x) in [
            ("overseer_harkun_intro", 0.0),
            ("jaxun", 0.0),
            ("overseer_harkun_intro", 500.0),
        ] {
            pending.pending.push(viewer::model::Spawner {
                name: name.into(),
                path: name.into(),
                fqn: String::new(),
                kind: viewer::model::SpawnerKind::Creature,
                encounter: None,
                encounter_instance: None,
                idle: None,
                position: [x, 0.0, 0.0],
                rotation: fmt_swtor::math::Quat::IDENTITY,
            });
        }
        let now = std::time::Instant::now();
        let mut cast = IntroCast {
            asked: Some(AskedCast {
                extra: vec!["khem_val".into()],
                placed: vec!["overseer_harkun_intro".into()],
                since: now,
            }),
            ..Default::default()
        };
        let khem = ["khem_val".to_string()];
        assert!(cast.waits(&[], Some(&pending), feet), "both are missing");
        assert!(cast.waits(&khem, Some(&pending), feet), "Harkun is missing");
        // The scene has nothing to do with Jaxun.
        pending.pending.remove(0);
        assert!(cast.waits(&[], Some(&pending), feet), "Khem Val is missing");
        assert!(!cast.waits(&khem, Some(&pending), feet), "both are there");
        // Nobody else came for longer than the wait lasts.
        let long_ago = now
            .checked_sub(std::time::Duration::from_secs_f32(CAST_WAIT_SECONDS + 1.0))
            .unwrap();
        cast.moved = Some((1, long_ago));
        assert!(
            !cast.waits(&[], Some(&pending), feet),
            "it goes ahead without"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two new characters can start one after the other in one session. The
    /// intro of the second one waited for the first one's cast and never asked
    /// for its own.
    #[test]
    fn each_new_character_waits_for_a_cast_of_their_own() {
        let dir = std::env::temp_dir().join(format!("openhero_intro_cast_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        let install = Arc::new(tor_vfs::Install::open(&dir).unwrap());
        let catalog = Arc::new(viewer::talk::PrototypeCatalog::default());
        let mut world = World::new();
        let mut game = crate::new_game(false);
        game.npcs.push(viewer::Npc {
            name: "someone".into(),
            record: "spn.test.someone".into(),
            position: [0; 3],
            conversation: None,
            screen_name: None,
            phased_out: false,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter: None,
            stands: None,
        });
        world.insert_resource(game);
        world.insert_resource(viewer::SharedInstall(install.clone()));
        world.insert_resource(viewer::SharedCatalog(catalog.clone()));
        world.insert_resource(crate::PendingAreaNpcs::new(install, catalog, 65.0));
        let mut frame = Schedule::default();
        frame.add_systems(play_intro);
        for class in ["jedi_knight", "sith_sorcerer"] {
            world.insert_resource(StoryRun {
                start: story::ClassStart {
                    class: class.into(),
                    script: String::new(),
                    conversation: format!("cnv.test.{class}"),
                    npc: "npc.test.someone".into(),
                    quest: 1,
                    step: 1,
                    held: vec![],
                    node: 1,
                    spawner: Some("spn.test.someone".into()),
                    area: None,
                },
                since: std::time::Instant::now(),
            });
            frame.run(&mut world);
            assert!(
                world.contains_resource::<StoryRun>(),
                "the intro of {class} asks for its cast before it opens"
            );
            frame.run(&mut world);
            assert!(
                !world.contains_resource::<StoryRun>(),
                "the intro of {class} opens once its cast is there"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mission_notes_are_told_unless_the_mission_is_hidden() {
        let missions = Missions::from_list(vec![
            Mission {
                id: 7,
                title: Some("Dead Pulse".into()),
                ..Default::default()
            },
            Mission {
                id: 8,
                name: "qst.hidden".into(),
                hidden: true,
                ..Default::default()
            },
        ]);
        let line = |note| note_line(&missions, note).map(|(line, _)| line);
        assert_eq!(
            line(Note::TimeLimit {
                quest: 7,
                seconds: 35
            })
            .as_deref(),
            Some("You have 35 seconds for this part of the mission Dead Pulse.")
        );
        assert_eq!(
            line(Note::Failed {
                quest: 7,
                again: None
            })
            .as_deref(),
            Some("You failed the mission Dead Pulse.")
        );
        assert_eq!(line(Note::Ended { quest: 8 }), None);
    }

    #[test]
    fn an_intro_left_part_way_gives_back_a_mission_given_up_since() {
        let _intro = INTRO_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let intro = Intro {
            toon: None,
            npc: "overseer".into(),
            conversation: "cnv.test.overseer".into(),
            node: 1,
            held: vec![(1, 2), (2, 1)],
            clears: vec![],
        };
        let mut log = sim::quests::Log::default();
        for quest in [1, 2, 3] {
            log.take(quest);
        }
        log.set_step(1, 4);
        offer_intro(intro.clone());
        assert!(has_pending_intro("overseer"));
        assert!(!has_pending_intro("someone else"));
        // The log still has both, as the intro was only left.
        assert!(!intro_starts_over(&log));
        assert!(missions_of_intro("overseer", &log).is_empty());
        let before = log.clone();
        intro.set_log(&mut log);
        assert_eq!(log, before);

        log.abandon(1);
        assert!(intro_starts_over(&log));
        assert_eq!(missions_of_intro("overseer", &log), [1]);
        intro.set_log(&mut log);
        assert_eq!(log.step(1), Some(2), "back at the step it starts from");
        assert_eq!((log.step(2), log.step(3)), (Some(1), Some(1)));
        forget_intro();
        assert!(!has_pending_intro("overseer"));
    }

    #[test]
    fn conversation_node_hydra_dispatches_separate_immediate_and_deferred_hooks() {
        let mut node = Node {
            id: 42,
            hydra_hooks: vec![
                HydraHook {
                    hydra: 1,
                    hook: "go_defeat_vokk".into(),
                    is_quest_action: true,
                    fire_immediately: true,
                },
                HydraHook {
                    hydra: 1,
                    hook: "chose_dest_Cor".into(),
                    is_quest_action: false,
                    fire_immediately: true,
                },
                HydraHook {
                    hydra: 2,
                    hook: "deferred_hook".into(),
                    is_quest_action: false,
                    fire_immediately: false,
                },
            ],
            timelines: vec![Timeline {
                keyframes: vec![Keyframe {
                    time: 0.0,
                    actions: vec![
                        TimelineAction {
                            kind: "Broadcast String".into(),
                            arg: "Airlock breached".into(),
                            actor: 0,
                            params: String::new(),
                            flag: None,
                        },
                        TimelineAction {
                            kind: "Travel To".into(),
                            arg: "4611686019047870293".into(),
                            actor: 0,
                            params: String::new(),
                            flag: None,
                        },
                        TimelineAction {
                            kind: "Set Active".into(),
                            arg: "false".into(),
                            actor: 7,
                            params: String::new(),
                            flag: Some(true),
                        },
                    ],
                }],
                ..Default::default()
            }],
            slash_command: Some((
                "Travel_Path".into(),
                "republic_fleet;poi_esseles_exit".into(),
            )),
            ..Default::default()
        };
        let resolve = |id: u64| match id {
            1 => Some("hyd.esseles.qst_events".into()),
            2 => Some("hyd.esseles.other".into()),
            _ => None,
        };
        let cast = |actor: i64| (actor == 7).then(|| "spn.esseles.ignored_actor".into());
        let travel_hook = |_: &str, hook: &str| hook.starts_with("chose_dest_");
        let dispatches = collect_node_hydra_dispatches(
            &node,
            "jedi_knight",
            false,
            &resolve,
            &cast,
            &travel_hook,
            &|_| false,
        );
        assert_eq!(
            dispatches.immediate_hooks,
            vec![("hyd.esseles.qst_events".into(), "go_defeat_vokk".into())]
        );
        assert_eq!(
            dispatches.deferred_hooks,
            vec![
                ("hyd.esseles.qst_events".into(), "chose_dest_Cor".into()),
                ("hyd.esseles.other".into(), "deferred_hook".into()),
            ]
        );
        assert_eq!(dispatches.immediate_actions.len(), 1);
        assert_eq!(dispatches.immediate_actions[0].name, "Broadcast String");
        assert_eq!(dispatches.deferred_actions.len(), 2);
        assert_eq!(dispatches.deferred_actions[0].name, "Travel To");
        assert_eq!(dispatches.deferred_actions[1].name, "Travel to via Path");

        node.timelines[0].keyframes[0].actions[2].flag = None;
        let with_actor = collect_node_hydra_dispatches(
            &node,
            "jedi_knight",
            false,
            &resolve,
            &cast,
            &travel_hook,
            &|_| false,
        );
        assert_eq!(
            with_actor.immediate_actions[1]
                .subject
                .as_ref()
                .map(|t| t.name.as_str()),
            Some("spn.esseles.ignored_actor")
        );
    }

    #[test]
    fn quest_lifecycle_hooks_collect_for_grant_task_advance_and_complete() {
        let hook = |s: &str, h: &str| Some((s.to_string(), h.to_string()));
        let m = Mission {
            id: 0xe000_0001,
            name: "qst.esseles".into(),
            steps: vec![
                MissionStep {
                    branch: 1,
                    number: 2,
                    hydra_on_start: hook("hyd.q", "step2_start"),
                    hydra_on_success: hook("hyd.q", "step2_success"),
                    tasks: vec![MissionTask {
                        number: 1,
                        key: fmt_swtor::qst::task_key(1, 2, 1),
                        count: 1,
                        hydra_on_start: hook("hyd.q", "t1_start"),
                        hydra_on_increment: hook("hyd.q", "t1_inc"),
                        hydra_on_success: hook("hyd.q", "t1_done"),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                MissionStep {
                    branch: 1,
                    number: 3,
                    hydra_on_start: hook("hyd.q", "step3_start"),
                    hydra_on_success: hook("hyd.q", "step3_success"),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let missions = Missions::from_list(vec![m]);
        assert_eq!(
            collect_quest_lifecycle_hooks(
                &missions,
                &Event::Granted {
                    quest: 0xe000_0001,
                    step: 2
                },
                None
            ),
            vec![
                ("hyd.q".into(), "step2_start".into()),
                ("hyd.q".into(), "t1_start".into()),
            ]
        );
        assert_eq!(
            collect_quest_lifecycle_hooks(
                &missions,
                &Event::TaskDone {
                    quest: 0xe000_0001,
                    step: 2,
                    key: fmt_swtor::qst::task_key(1, 2, 1),
                },
                None
            ),
            vec![
                ("hyd.q".into(), "t1_inc".into()),
                ("hyd.q".into(), "t1_done".into()),
            ]
        );
        assert_eq!(
            collect_quest_lifecycle_hooks(
                &missions,
                &Event::Advanced {
                    quest: 0xe000_0001,
                    from: 2,
                    to: 3
                },
                None
            ),
            vec![
                ("hyd.q".into(), "step2_success".into()),
                ("hyd.q".into(), "step3_start".into()),
            ]
        );
        assert_eq!(
            collect_quest_lifecycle_hooks(
                &missions,
                &Event::Completed { quest: 0xe000_0001 },
                Some(3)
            ),
            vec![("hyd.q".into(), "step3_success".into())]
        );
    }

    #[test]
    fn mission_credits_reward_skips_hidden_and_uses_level_fallback() {
        use swtor_world::quest_rewards::RewardTables;
        use swtor_world::quests::Mission;

        let mut rewards = RewardTables::default();
        rewards.insert_test_credit_row(12, 10, 400.0, 4, 1.0);
        rewards.insert_test_credit_row(12, 14, 700.0, 3, 0.5);

        let mut mission = Mission {
            id: 1,
            name: "qst.esseles".into(),
            title: Some("The Esseles".into()),
            hidden: false,
            difficulty: Some(4),
            level: Some(10),
            credits_row: Some(12),
            ..Mission::default()
        };
        assert_eq!(mission_credits_reward(&mission, &rewards, 14), 400);

        mission.level = None;
        mission.difficulty = Some(3);
        assert_eq!(mission_credits_reward(&mission, &rewards, 14), 350);

        mission.hidden = true;
        assert_eq!(mission_credits_reward(&mission, &rewards, 14), 0);
    }

    #[test]
    fn travel_quest_lifecycle_hooks_defer_during_open_conversation() {
        let mut pending = PendingConversationEnd::default();
        let mut immediate = Vec::new();
        route_quest_lifecycle_hooks(
            vec![
                ("hyd.esseles".into(), "step_started".into()),
                ("hyd.esseles".into(), "chose_dest_Coruscant".into()),
            ],
            Some(&mut pending),
            &|_, hook| is_travel_quest_hook_name(hook),
            &mut |s, h| immediate.push((s, h)),
        );
        assert_eq!(
            immediate,
            vec![("hyd.esseles".into(), "step_started".into())]
        );
        assert_eq!(
            pending.hooks,
            vec![("hyd.esseles".into(), "chose_dest_Coruscant".into())]
        );
    }

    #[test]
    fn complete_mission_reward_grants_immediately_or_queues_when_flash_hud_active() {
        use swtor_world::quest_rewards::RewardTables;
        use swtor_world::quests::{Mission, MissionStep, Missions};

        let _guard = REWARDS.lock().unwrap_or_else(|e| e.into_inner());
        let _drain = take_queued_mission_rewards();
        set_flash_hud_active(false);

        let mut rewards = RewardTables::default();
        rewards.insert_test_credit_row(12, 10, 400.0, 4, 1.0);
        let mission = Mission {
            id: 0xe000_0099,
            name: "qst.tython.trial".into(),
            title: Some("The Trial".into()),
            hidden: false,
            difficulty: Some(4),
            level: Some(10),
            credits_row: Some(12),
            image: Some("cdx.location.tython.trial".into()),
            steps: vec![MissionStep {
                journal_text: Some("Return to the Jedi Temple.".into()),
                ..MissionStep::default()
            }],
            ..Mission::default()
        };
        let mut missions = Missions::from_list(vec![mission.clone()]);
        missions.rewards = rewards;

        let mut game = crate::new_game(false);
        complete_mission_reward(&mut game, &mission, &missions, (50, 0));
        assert!(take_queued_mission_rewards().is_empty());
        assert!(game.log.iter().any(|l| l.contains("credits: +400")));

        set_flash_hud_active(true);
        complete_mission_reward(&mut game, &mission, &missions, (50, 0));
        let queued = take_queued_mission_rewards();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].quest_id, 0xe000_0099);
        assert_eq!(queued[0].title, "The Trial");
        assert_eq!(queued[0].description, "Return to the Jedi Temple.");
        assert_eq!(queued[0].level, 10);
        assert_eq!(queued[0].credits, 400);
        assert_eq!(queued[0].image, "cdx.location.tython.trial");
        assert_eq!(queued[0].light_points, 50);
        assert_eq!(queued[0].dark_points, 0);

        let hidden = Mission {
            hidden: true,
            ..mission.clone()
        };
        complete_mission_reward(&mut game, &hidden, &missions, (0, 0));
        assert!(take_queued_mission_rewards().is_empty());

        let zero_reward = Mission {
            credits_row: None,
            ..mission
        };
        complete_mission_reward(&mut game, &zero_reward, &missions, (0, 0));
        assert!(take_queued_mission_rewards().is_empty());

        set_flash_hud_active(false);
    }

    #[test]
    fn cnv_transaction_influence_changes_updates_companion_influence() {
        let mut world = sim::World::default();
        let kira = 0xe000_0000_0000_0020u64;
        world.companions_mut().grant(kira);

        let mut node = fmt_swtor::cnv::Node::default();
        node.transaction_reward = Some(fmt_swtor::cnv::Transaction {
            credits: 0,
            items: Vec::new(),
            influence: vec![(kira, 3500)],
        });
        node.transaction_cost = Some(fmt_swtor::cnv::Transaction {
            credits: 0,
            items: Vec::new(),
            influence: vec![(kira, 500)],
        });

        let changes = apply_node_influence_changes(&mut world, &[node]);
        assert_eq!(changes.len(), 2);
        assert_eq!(world.companions().get(kira).unwrap().influence, 3000);
    }

    #[test]
    fn mission_credits_reward_grants_for_visible_and_zero_for_hidden() {
        let mut rewards = swtor_world::quest_rewards::RewardTables::default();
        rewards.insert_test_credit_row(1, 10, 500.0, 2, 1.0);
        let visible_mission = swtor_world::quests::Mission {
            hidden: false,
            credits_row: Some(1),
            level: Some(10),
            difficulty: Some(2),
            ..Default::default()
        };
        assert_eq!(mission_credits_reward(&visible_mission, &rewards, 10), 500);
        let hidden_mission = swtor_world::quests::Mission {
            hidden: true,
            ..visible_mission
        };
        assert_eq!(mission_credits_reward(&hidden_mission, &rewards, 10), 0);
    }
}
