//! `openhero`: a window onto the sim, on placeholder shapes.
//!
//! Everything a player does goes through the same layers as the real game
//! will: devices to `input` actions, actions to `play` intents, intents to
//! the deterministic `sim` at 40 ticks a second. Classic and action cameras,
//! keyboard and mouse or gamepad (or both), tab and reticle targeting,
//! hold-to-attack and the one-button rotation all work here.
//!
//! `--demo` (or `OPENHERO_DEMO=1`) plays a captioned tour of every
//! feature on its own, looping.
//!
//! `OPENHERO_SHOT=out.png` runs a short scripted fight (action camera if
//! `OPENHERO_SHOT_ACTION=1`, the options screen open at the end if
//! `OPENHERO_SHOT_MENU=1`), saves a screenshot and exits: for checking the
//! viewer on a machine with no one at it.
//!
//! `OPENHERO_MODEL=<path or hash>` shows a `.gr2` model from the install
//! (`OPENHERO_GAME_DIR`) on a stand, checker-textured.
//!
//! `OPENHERO_CNV=<name or id>` reports where a conversation from the
//! install starts for the saved quest log (`OPENHERO_QUEST_STEP=<n>` sets
//! its quests to step n first).
//!
//! `OPENHERO_CLIP=<path or hash>` plays a `.jba` clip from the install on
//! an original mannequin: a block at each joint of the game's humanoid
//! skeleton (`OPENHERO_SKELETON` names another).

// Bevy's queries spell out their filters; that is how it is meant to read.
#![allow(clippy::type_complexity)]

use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::input::gamepad::{Gamepad, GamepadAxis, GamepadButton};
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use bevy::ui::{RelativeCursorPosition, UiScale};
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use input::{Action, Device, Frame, Mapper, Modifiers, PadAxis, Profile, Source};
use play::camera::{Mode, Rig};
use play::queue::{Press, Queue};
use play::repeat::Repeater;
use play::rotation::{Priority, ability};
use play::targeting::{self, Candidate, Soft};
use play::{AbilityId, Aim, EntityId, Intent};
use sim::{Defence, Event, Refusal, World};
use swtor_prep::combat::Refused;
use viewer::options::{KEYBOARD, Menu, Nav, Outcome, PAD, SubtitleStyle, bound};
use viewer::*;

mod hud;

fn main() {
    let shot = std::env::var("OPENHERO_SHOT").ok();
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "OpenHero viewer".into(),
            resolution: (1280, 720).into(),
            ..default()
        }),
        ..default()
    }))
    .insert_resource(Time::<Fixed>::from_hz(1000.0 / sim::TICK as f64))
    .insert_resource(ClearColor(Color::srgb(0.52, 0.62, 0.72)))
    .insert_resource(new_game(shot.is_some()))
    .add_systems(Startup, load_area_play.before(setup))
    .add_systems(Startup, setup)
    .add_systems(
        Startup,
        (show_model, show_area, show_clip, show_conversation).after(setup),
    )
    .add_systems(
        Update,
        (
            fit_ui,
            read_input,
            interact,
            aim,
            sync,
            talk_pointer,
            hud,
            cursor,
            spin,
            play_clip,
            speak,
        )
            .chain(),
    )
    .add_systems(FixedUpdate, step);
    if let Some(path) = shot {
        app.insert_resource(Shot { path, frame: 0 })
            .add_systems(Update, scripted);
    }
    if std::env::args().any(|a| a == "--demo")
        || std::env::var("OPENHERO_DEMO").is_ok_and(|v| v == "1")
    {
        app.init_resource::<Demo>()
            .add_systems(Update, demo.before(read_input));
    }
    app.run();
}

#[derive(Resource)]
struct Game {
    world: World,
    rotation: Priority,
    mapper: Mapper,
    rig: Rig,
    soft: Soft,
    repeat: Repeater,
    /// A press held for the end of the GCD (`play::queue`).
    queue: Queue,
    queued: Vec<Intent>,
    /// Sim-space movement this frame, x right / y forward, length ≤ 1.
    movement: (f32, f32),
    frame: Frame,
    facing: f32,
    log: Vec<String>,
    /// The demo tour's caption for the part playing, shown under the title.
    caption: String,
    /// A conversation being played (`OPENHERO_CNV`), with what the panel
    /// needs: speakers' names, and each node's line.
    talk: Option<Talk>,
    /// Practice targets to bring back: (who, when).
    respawn: Vec<(EntityId, u64)>,
    orbit: bool,
    /// NPC anchors read from the area's spawners.
    npcs: Vec<Npc>,
    /// The Interact action was pressed this frame.
    interact: bool,
    /// The options screen (`viewer::options`).
    menu: Menu,
}

/// Where a combat style's control schemes are saved: keyboard first, pad
/// second. Each style keeps its own.
fn profile_paths(action: bool) -> Option<[std::path::PathBuf; 2]> {
    let dir = input::settings_dir()?;
    Some(if action {
        [
            dir.join("keyboard_action.txt"),
            dir.join("gamepad_action.txt"),
        ]
    } else {
        [dir.join("keyboard_mouse.txt"), dir.join("gamepad.txt")]
    })
}

/// The saved combat style: SWTOR's own unless the player chose otherwise.
fn load_style() -> bool {
    input::settings_dir()
        .and_then(|d| std::fs::read_to_string(d.join("style.txt")).ok())
        .is_some_and(|s| s.trim() == "action")
}

/// The saved control schemes, or the defaults. A broken file is noted and
/// replaced by the default for this run (the file itself is left alone).
fn load_profiles(action: bool, log: &mut Vec<String>) -> Vec<Profile> {
    let (keys, pad) = viewer::options::defaults(action);
    let defaults = [keys, pad];
    let Some(paths) = profile_paths(action) else {
        return defaults.to_vec();
    };
    paths
        .iter()
        .zip(defaults)
        .map(|(path, d)| {
            let (p, warning) = Profile::load_or(path, d);
            if let Some(w) = warning {
                log.push(format!("controls: {w}"));
            }
            p
        })
        .collect()
}

fn subtitle_path() -> Option<std::path::PathBuf> {
    Some(input::settings_dir()?.join("subtitles.txt"))
}

/// The saved subtitle placement and look, or the defaults.
fn load_subtitles() -> SubtitleStyle {
    subtitle_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map_or_else(SubtitleStyle::default, |s| SubtitleStyle::from_text(&s))
}

fn save_subtitles(g: &mut Game) {
    let Some(path) = subtitle_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&path, g.menu.subtitle.to_text()) {
        g.log
            .push(format!("subtitles not saved: {}: {e}", path.display()));
        return;
    }
    g.log.push(format!("subtitles saved to {}", path.display()));
}

fn save_profiles(g: &mut Game) {
    let Some(paths) = profile_paths(g.world.rules.action) else {
        return;
    };
    for (p, path) in g.mapper.profiles.iter().zip(&paths) {
        if let Err(e) = p.save(path) {
            g.log
                .push(format!("controls not saved: {}: {e}", path.display()));
            return;
        }
    }
    g.log.push(format!(
        "controls saved to {}",
        paths[0].parent().unwrap().display()
    ));
    save_subtitles(g);
}

/// Switches between SWTOR's own combat and the opt-in action style: the
/// sim's rules, the camera and the controls together.
fn set_style(g: &mut Game, action: bool, persist: bool) {
    if std::mem::take(&mut g.menu.dirty) {
        save_profiles(g);
    }
    g.world.rules.action = action;
    g.menu.action_style = action;
    let mut log = vec![];
    g.mapper.release_all();
    g.mapper.profiles = load_profiles(action, &mut log);
    g.log.extend(log);
    g.queued.push(Intent::Block(false));
    g.repeat.release();
    if (g.rig.mode == Mode::Action) != action {
        g.rig.toggle();
    }
    if let Some(dir) = input::settings_dir().filter(|_| persist) {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(
            dir.join("style.txt"),
            if action { "action\n" } else { "classic\n" },
        );
    }
}

fn new_game(scripted: bool) -> Game {
    let mut log = vec![];
    let action =
        load_style() || (scripted && std::env::var("OPENHERO_SHOT_ACTION").is_ok_and(|v| v == "1"));
    let (mut world, rotation) = demo_world();
    world.rules.action = action;
    if scripted {
        // Start beside a target so the scripted fight has something to hit.
        world.units[0].position = [0, 550, 0];
    }
    Game {
        world,
        rotation,
        mapper: Mapper::new(load_profiles(action, &mut log)),
        rig: {
            let mut r = Rig::default();
            if action {
                r.toggle();
            }
            r
        },
        // The sim measures in centimetres: a 30 m reach.
        soft: Soft {
            range: 3_000.0,
            ..Soft::default()
        },
        repeat: Repeater::default(),
        queue: Queue::default(),
        queued: vec![],
        movement: (0.0, 0.0),
        frame: Frame::default(),
        facing: 0.0,
        log,
        caption: String::new(),
        talk: None,
        respawn: vec![],
        orbit: false,
        npcs: vec![],
        interact: false,
        menu: Menu {
            action_style: action,
            subtitle: load_subtitles(),
            ..Menu::default()
        },
    }
}

fn name_of(a: AbilityId) -> String {
    DEMO_SLOTS
        .iter()
        .chain(&[BASIC_ATTACK, FOE_SLASH, FOE_HEAVY, FOE_BOLT, FOE_ZAP])
        .find(|n| ability(n) == a)
        .map_or_else(|| format!("{:x}", a.0), |n| n.to_string())
}

/// The area chosen at start-up, after its `area.dat` and arrival path have
/// both been read. Without it the viewer keeps the practice arena.
#[derive(Resource)]
struct AreaPlay {
    id: String,
    area: fmt_swtor::area::Area,
}

/// An NPC anchor from the area data. Its place is in sim centimetres.
#[derive(Clone)]
struct Npc {
    name: String,
    position: [i32; 3],
}

#[derive(Component)]
struct AreaNpc;

/// How close the player must be to an NPC to interact, in centimetres.
const INTERACT_REACH: i64 = 300;

#[derive(Component)]
struct Body(EntityId);
/// A body's own material and resting colour, recoloured to show what it is
/// doing: winding up, casting, staggered, blocking.
#[derive(Component)]
struct Tint(Handle<StandardMaterial>, Color);
#[derive(Component)]
struct MainCamera;
/// A game model on show, turning slowly.
#[derive(Component)]
struct Spin;
#[derive(Component)]
struct Reticle;
#[derive(Component)]
struct TargetMarker;

struct Talk {
    walk: viewer::talk::Walk,
    /// The reply the wheel has focused.
    selected: usize,
    /// The conversation's name, and its own voice bank if the install has it.
    name: String,
    bank: Option<Vec<u8>>,
    /// The node last voiced, so each is spoken once.
    voiced: Option<i64>,
    speakers: std::collections::HashMap<u64, String>,
    /// Per node: its line's text, shown only with `OPENHERO_CNV_TEXT=1`;
    /// otherwise a stand-in with the line's number and length.
    lines: std::collections::HashMap<i64, String>,
}

impl Talk {
    /// What the HUD's conversation panel needs, in the same shape.
    fn scene(&self) -> hud::Talk {
        let line = |n: &fmt_swtor::cnv::Node| {
            self.lines
                .get(&n.id)
                .cloned()
                .unwrap_or_else(|| "(no line)".into())
        };
        let Some(n) = self.walk.node() else {
            return hud::Talk {
                speaker: String::new(),
                line: "(the conversation has ended: Esc to close)".into(),
                choices: Vec::new(),
                selected: 0,
                hint: "Esc close".into(),
            };
        };
        let speaker = match n.speaker {
            None => "you".to_string(),
            Some(id) => self
                .speakers
                .get(&id)
                .cloned()
                .unwrap_or_else(|| format!("{id:016x}")),
        };
        let options = self.walk.options();
        let choices: Vec<String> = if self.walk.is_choice() {
            options
                .iter()
                .map(|o| viewer::talk::wheel_text(&line(o)))
                .collect()
        } else {
            Vec::new()
        };
        let hint = if !choices.is_empty() {
            if choices.len() <= 9 {
                format!(
                    "1-{} / arrows / click choose   Enter pick   Esc close",
                    choices.len()
                )
            } else {
                "1-9 / arrows / click choose   Enter pick   Esc close".into()
            }
        } else if options.is_empty() {
            "Space end   Esc close".into()
        } else {
            "Space continue   Esc close".into()
        };
        hud::Talk {
            speaker,
            line: line(n),
            selected: self.selected.min(choices.len().saturating_sub(1)),
            choices,
            hint,
        }
    }
}

/// One string from the install's string tables (English), by reference.
fn resolve_string(install: &tor_vfs::Install, table: &str, id: u64) -> Option<String> {
    let t = table.strip_prefix("str.").unwrap_or(table);
    let bytes = install.read(&fmt_swtor::stb::path("en-us", t))?.ok()?;
    let entries = fmt_swtor::stb::read(&bytes).ok()?;
    fmt_swtor::stb::lookup(&entries, id)
        .first()
        .map(|e| e.text.to_string())
}

/// Each node's line for the panel: the text itself if `show_text`, else
/// the line's number and length. Tables come from the install.
fn node_lines(
    install: &tor_vfs::Install,
    c: &fmt_swtor::cnv::Conversation,
    show_text: bool,
) -> std::collections::HashMap<i64, String> {
    let mut tables: std::collections::HashMap<String, Option<Vec<u8>>> = Default::default();
    let mut out = std::collections::HashMap::new();
    for n in &c.nodes {
        let Some((table, id)) = &n.line else { continue };
        let t = table.strip_prefix("str.").unwrap_or(table).to_string();
        let bytes = tables.entry(t.clone()).or_insert_with(|| {
            install
                .read(&fmt_swtor::stb::path("en-us", &t))
                .and_then(|b| b.ok())
                .map(|b| b.to_vec())
        });
        let shown = match bytes.as_deref().map(fmt_swtor::stb::read) {
            Some(Ok(entries)) => match fmt_swtor::stb::lookup(&entries, *id).first() {
                Some(e) if show_text => e.text.to_string(),
                Some(e) => format!("(line {id}, {} characters)", e.text.chars().count()),
                None => format!("(line {id}: not in its table)"),
            },
            _ => format!("(line {id}: table not in the install)"),
        };
        out.insert(n.id, shown);
    }
    out
}

/// `OPENHERO_MODEL`: a model's path or 16-hex-digit hash, read from the
/// install (`OPENHERO_GAME_DIR`) and shown on a stand, drawn with a checker
/// texture so bad texture coordinates show. Nothing is stored.
fn show_model(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Ok(spec) = std::env::var("OPENHERO_MODEL") else {
        return;
    };
    match load_model(&spec) {
        Err(e) => game.log.push(format!("model {spec}: {e}")),
        Ok(model) => {
            use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
            let parts = viewer::model::meshes(&model);
            let verts: usize = model.meshes.iter().map(|m| m.vertices.len()).sum();
            let tris: usize = model.meshes.iter().map(|m| m.indices.len() / 3).sum();
            game.log.push(format!(
                "model {spec}: {} meshes, {verts} vertices, {tris} triangles, materials {:?}",
                parts.len(),
                model.materials
            ));
            let size = 256;
            let checker = images.add(Image::new(
                Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                viewer::model::checker(size, 16),
                TextureFormat::Rgba8UnormSrgb,
                bevy::asset::RenderAssetUsages::default(),
            ));
            let material = materials.add(StandardMaterial {
                base_color_texture: Some(checker),
                perceptual_roughness: 0.6,
                ..default()
            });
            // A stand beside the start, the model at chest height above it.
            let at = to_bevy([250, 250, 0]);
            commands.spawn((
                Mesh3d(meshes.add(Cylinder::new(0.4, 1.0))),
                MeshMaterial3d(materials.add(Color::srgb(0.3, 0.3, 0.32))),
                Transform::from_translation(at + Vec3::Y * 0.5),
            ));
            commands
                .spawn((
                    Transform::from_translation(at + Vec3::Y * 1.4),
                    Visibility::Inherited,
                    Spin,
                ))
                .with_children(|c| {
                    for (_, mesh) in parts {
                        c.spawn((Mesh3d(meshes.add(mesh)), MeshMaterial3d(material.clone())));
                    }
                });
        }
    }
}

/// `OPENHERO_AREA`: an area's id, its rooms' models read from the install
/// Read the area and its arrival path before `setup`. Only a valid area
/// becomes area play; otherwise `setup` builds the practice arena.
fn load_area_play(mut commands: Commands, mut game: ResMut<Game>) {
    let Ok(id) = std::env::var("OPENHERO_AREA") else {
        return;
    };
    if id.trim().is_empty() {
        return;
    }
    let Some(root) = tor_vfs::Install::find() else {
        game.log.push(format!(
            "area {id}: no game install found; using the practice arena"
        ));
        return;
    };
    let install = match tor_vfs::Install::open(&root) {
        Ok(i) => i,
        Err(e) => {
            game.log
                .push(format!("area {id}: {e}; using the practice arena"));
            return;
        }
    };
    let path = format!("/resources/world/areas/{id}/area.dat");
    let bytes = match install.read(&path) {
        Some(Ok(b)) => b,
        Some(Err(e)) => {
            game.log
                .push(format!("area {id}: {e}; using the practice arena"));
            return;
        }
        None => {
            game.log.push(format!(
                "area {id}: area.dat is not in the install; using the practice arena"
            ));
            return;
        }
    };
    let area = match fmt_swtor::area::read_area(&bytes) {
        Ok(a) => a,
        Err(e) => {
            game.log
                .push(format!("area {id}: {e}; using the practice arena"));
            return;
        }
    };
    if !viewer::area_in_play(Some(&area)) {
        game.log.push(format!(
            "area {} ({id}): no arrival path; using the practice arena",
            area.name
        ));
        return;
    }
    game.log.push(viewer::area_play_report(&area));
    commands.insert_resource(AreaPlay { id, area });
}

/// and placed as the game places them (rotation not yet applied).
fn show_area(
    mut commands: Commands,
    mut game: ResMut<Game>,
    area_play: Option<Res<AreaPlay>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Some(area_play) = area_play else {
        return;
    };
    let id = area_play.id.clone();
    let Some(root) = tor_vfs::Install::find() else {
        game.log
            .push("area: no game install found; set OPENHERO_GAME_DIR".into());
        return;
    };
    let install = match tor_vfs::Install::open(&root) {
        Ok(i) => i,
        Err(e) => {
            game.log.push(format!("area: {e}"));
            return;
        }
    };
    match viewer::model::area_models(&install, &id) {
        Err(e) => game.log.push(format!("area {id}: {e}")),
        Ok((area, placed, problems)) => {
            if let Some(point) = area_play.area.arrival().and_then(|p| p.points.first()) {
                let at = Vec3::from(point.position) * viewer::model::GR2_TO_METRES;
                let sim = viewer::from_bevy(at).map(|x| x.round() as i32);
                if let Some(player) = game.world.units.iter_mut().find(|u| u.id == PLAYER) {
                    player.position = sim;
                }
            }
            let grey = materials.add(StandardMaterial {
                base_color: Color::srgb(0.7, 0.7, 0.72),
                perceptual_roughness: 0.8,
                ..default()
            });
            let mut handles: std::collections::HashMap<
                *const fmt_swtor::gr2::Model,
                Vec<Handle<Mesh>>,
            > = Default::default();
            let mut parts = 0;
            for p in &placed {
                let key = std::rc::Rc::as_ptr(&p.model);
                let hs = handles.entry(key).or_insert_with(|| {
                    viewer::model::meshes(&p.model)
                        .into_iter()
                        .map(|(_, m)| meshes.add(m))
                        .collect()
                });
                for h in hs.iter() {
                    parts += 1;
                    commands.spawn((
                        Mesh3d(h.clone()),
                        MeshMaterial3d(grey.clone()),
                        Transform::from_translation(Vec3::from(p.position))
                            .with_rotation(viewer::model::placement_rotation(p.rotation))
                            .with_scale(Vec3::from(p.scale)),
                    ));
                }
            }
            match viewer::model::area_spawners(&install, &id) {
                Ok(spawners) => {
                    game.npcs = spawners
                        .iter()
                        .map(|s| Npc {
                            name: s.name.clone(),
                            position: viewer::from_bevy(Vec3::from(s.position))
                                .map(|x| x.round() as i32),
                        })
                        .collect();
                    for spawner in &spawners {
                        spawn_area_npc(&mut commands, &mut meshes, &mut materials, spawner);
                    }
                    game.log.push(format!(
                        "area {}: {} spawners placed",
                        area.name,
                        spawners.len()
                    ));
                }
                Err(e) => game.log.push(format!("area {id}: spawners: {e}")),
            }
            game.log.push(format!(
                "area {}: {} rooms, {} models placed ({parts} meshes); {} not drawn",
                area.name,
                area.rooms.len(),
                placed.len(),
                problems.len()
            ));
        }
    }
}

/// A placeholder body for a spawner the area data places. The client-side
/// area files carry no NPC model reference, so the anchor and its name are
/// what matter here.
fn spawn_area_npc(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    spawner: &viewer::model::Spawner,
) {
    let gold = materials.add(StandardMaterial {
        base_color: Color::srgb(0.72, 0.58, 0.3),
        metallic: 0.35,
        perceptual_roughness: 0.55,
        ..default()
    });
    let dark = materials.add(StandardMaterial {
        base_color: Color::srgb(0.12, 0.1, 0.08),
        perceptual_roughness: 0.8,
        ..default()
    });
    let torso = meshes.add(Cuboid::new(0.42, 0.6, 0.28));
    let head = meshes.add(Cuboid::new(0.24, 0.22, 0.22));
    let leg = meshes.add(Cuboid::new(0.12, 0.68, 0.16));
    let arm = meshes.add(Cuboid::new(0.1, 0.55, 0.1));
    commands
        .spawn((
            Transform::from_translation(Vec3::from(spawner.position))
                .with_rotation(Quat::from_rotation_y(spawner.heading)),
            Visibility::Inherited,
            AreaNpc,
        ))
        .with_children(|p| {
            p.spawn((
                Mesh3d(torso),
                MeshMaterial3d(gold.clone()),
                Transform::from_xyz(0.0, 1.0, 0.0),
            ));
            p.spawn((
                Mesh3d(head),
                MeshMaterial3d(gold.clone()),
                Transform::from_xyz(0.0, 1.45, 0.0),
            ));
            p.spawn((
                Mesh3d(meshes.add(Cuboid::new(0.18, 0.05, 0.02))),
                MeshMaterial3d(dark.clone()),
                Transform::from_xyz(0.0, 1.46, -0.12),
            ));
            for x in [-0.13, 0.13] {
                p.spawn((
                    Mesh3d(leg.clone()),
                    MeshMaterial3d(gold.clone()),
                    Transform::from_xyz(x, 0.4, 0.0),
                ));
                p.spawn((
                    Mesh3d(arm.clone()),
                    MeshMaterial3d(gold.clone()),
                    Transform::from_xyz(x * 2.1, 1.0, 0.0),
                ));
            }
        });
}

/// `OPENHERO_CNV=<name or 16-hex id>`: finds a conversation in the
/// install and reports where it starts for the player's quest log (read
/// from `quests.txt` in the settings folder; `OPENHERO_QUEST_STEP=<n>` puts
/// every quest it checks at step n first). Node numbers and speakers only.
fn show_conversation(mut game: ResMut<Game>) {
    let from = game.log.len();
    report_conversation(&mut game);
    // Also to the terminal: the HUD log scrolls.
    for line in &game.log[from..] {
        println!("{line}");
    }
}

fn report_conversation(game: &mut Game) {
    let Ok(spec) = std::env::var("OPENHERO_CNV") else {
        return;
    };
    open_conversation(game, &spec);
}

/// Open the conversation named by a spawner into the same Talk panel the
/// environment path uses.
fn open_npc_conversation(game: &mut Game, npc: &str) {
    let Some(root) = tor_vfs::Install::find() else {
        game.log
            .push("interact: no game install found; set OPENHERO_GAME_DIR".into());
        return;
    };
    let install = match tor_vfs::Install::open(&root) {
        Ok(i) => i,
        Err(e) => return game.log.push(format!("interact: {e}")),
    };
    let spec = match viewer::talk::find_conversation_for_npc(&install, npc) {
        Ok((spec, _)) => spec,
        Err(e) => return game.log.push(format!("interact {npc}: {e}")),
    };
    open_conversation(game, &spec);
}

fn open_conversation(game: &mut Game, spec: &str) {
    let root = match tor_vfs::Install::find() {
        Some(r) => r,
        None => return game.log.push("conversation: no game install found".into()),
    };
    let install = match tor_vfs::Install::open(&root) {
        Ok(i) => i,
        Err(e) => return game.log.push(format!("conversation: {e}")),
    };
    let (name, c) = match viewer::talk::find_conversation(&install, spec) {
        Ok(x) => x,
        Err(e) => return game.log.push(format!("conversation {spec}: {e}")),
    };
    if let Some(text) =
        input::settings_dir().and_then(|d| std::fs::read_to_string(d.join("quests.txt")).ok())
    {
        let (log, bad) = sim::quests::Log::from_text(&text);
        game.world.quests = log;
        for line in bad {
            game.log.push(format!("quests.txt: can't read {line:?}"));
        }
    }
    let checked = viewer::talk::quests_checked(&c);
    if let Some(step) = std::env::var("OPENHERO_QUEST_STEP")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        for q in &checked {
            game.world.quests.take(*q);
            game.world.quests.set_step(*q, step);
        }
    }
    let mut wanted = checked.clone();
    wanted.extend(c.nodes.iter().filter_map(|n| n.speaker));
    let objects = viewer::talk::read_objects(&install, &wanted);
    let (quests, names) = (&objects.quests, &objects.names);
    let short = |id: u64| {
        names.get(&id).map_or_else(
            || format!("{id:016x}"),
            |n| n.rsplit('.').next().unwrap_or(n).to_string(),
        )
    };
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
    match viewer::talk::start(&c, quests, &game.world.quests) {
        Some(id) => {
            let speaker = c
                .node(id)
                .and_then(|n| n.speaker)
                .map_or("the player".into(), short);
            game.log
                .push(format!("  starts at node {id}, spoken by {speaker}"));
            let show_text = std::env::var("OPENHERO_CNV_TEXT").is_ok_and(|v| v == "1");
            let lines = node_lines(&install, &c, show_text);
            // On-screen names from the install's string tables when text is
            // shown; the internal name's last part otherwise.
            let mut found = 0;
            let mut speakers: std::collections::HashMap<u64, String> = names
                .iter()
                .map(|(k, v)| (*k, v.rsplit('.').next().unwrap_or(v).to_string()))
                .collect();
            let speaker_ids: std::collections::HashSet<u64> =
                c.nodes.iter().filter_map(|n| n.speaker).collect();
            for (id, (table, sid)) in objects
                .display
                .iter()
                .filter(|(id, _)| speaker_ids.contains(id))
            {
                if let Some(text) = resolve_string(&install, table, *sid) {
                    found += 1;
                    if show_text {
                        speakers.insert(*id, text);
                    }
                }
            }
            let asked = c
                .nodes
                .iter()
                .filter_map(|n| n.speaker)
                .collect::<std::collections::HashSet<_>>()
                .len();
            game.log.push(format!(
                "  speakers' on-screen names: {found} of {asked} found{}",
                if show_text {
                    ""
                } else {
                    " (shown with OPENHERO_CNV_TEXT=1)"
                }
            ));
            let bank = install
                .read(&fmt_swtor::cnv::voice_bank_path("en-us", &name))
                .and_then(|b| b.ok())
                .map(|b| b.to_vec());
            game.log.push(format!(
                "  voice bank: {}",
                if bank.is_some() {
                    "found"
                } else {
                    "not in the install"
                }
            ));
            game.talk = Some(Talk {
                walk: viewer::talk::Walk::new(c.clone(), id),
                selected: 0,
                name: name.clone(),
                bank,
                voiced: None,
                speakers,
                lines,
            });
        }
        None => game.log.push("  no start node applies".into()),
    }
}

/// A file from the install by path or 16-hex-digit hash.
fn read_install(spec: &str) -> Result<Vec<u8>, String> {
    let root = tor_vfs::Install::find().ok_or("no game install found; set OPENHERO_GAME_DIR")?;
    let install = tor_vfs::Install::open(&root).map_err(|e| e.to_string())?;
    let hash = (spec.len() == 16)
        .then(|| u64::from_str_radix(spec, 16).ok())
        .flatten()
        .unwrap_or_else(|| tor_vfs::hash::file_hash(spec));
    let bytes = install
        .read_hash(hash)
        .ok_or("not in the install")?
        .map_err(|e| e.to_string())?;
    Ok(bytes.to_vec())
}

fn load_model(spec: &str) -> Result<fmt_swtor::gr2::Model, String> {
    fmt_swtor::gr2::read(&read_install(spec)?).map_err(|e| e.to_string())
}

/// The skeleton the mannequin stands on unless `OPENHERO_SKELETON` names
/// another.
const MANNEQUIN_SKELETON: &str = "/resources/art/dynamic/spec/bmanew_skeleton.gr2";

/// The mannequin: a skeleton, a clip, and a block per bone.
#[derive(Resource)]
struct Mannequin {
    skeleton: fmt_swtor::gr2::Model,
    clip: fmt_swtor::jba::Jba,
    /// For each skeleton bone, its clip bone, if the clip has one.
    clip_bone: Vec<Option<usize>>,
    blocks: Vec<Entity>,
}

/// `OPENHERO_CLIP`: plays a `.jba` clip from the install on an original
/// mannequin (a block at each of the game skeleton's joints) beside the
/// start. Nothing is stored.
fn show_clip(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Ok(spec) = std::env::var("OPENHERO_CLIP") else {
        return;
    };
    let skel_spec =
        std::env::var("OPENHERO_SKELETON").unwrap_or_else(|_| MANNEQUIN_SKELETON.to_string());
    let loaded = load_model(&skel_spec).and_then(|skeleton| {
        let clip = fmt_swtor::jba::read(&read_install(&spec)?).map_err(|e| e.to_string())?;
        Ok((skeleton, clip))
    });
    let (skeleton, mut clip) = match loaded {
        Ok(x) => x,
        Err(e) => {
            game.log.push(format!("clip {spec}: {e}"));
            return;
        }
    };
    let names: Vec<&str> = skeleton.skeleton.iter().map(|b| b.name.as_str()).collect();
    clip.name_bones(&names);
    let clip_bone = viewer::model::match_bones(&skeleton, &clip);
    game.log.push(format!(
        "clip {spec}: {:.1} s at {} fps, {} of {} bones keyed",
        clip.length,
        clip.fps,
        clip_bone.iter().flatten().count(),
        skeleton.skeleton.len()
    ));
    let at = to_bevy([-250, 250, 0]);
    let root = commands
        .spawn((Transform::from_translation(at), Visibility::Inherited))
        .id();
    let block = meshes.add(Cuboid::new(0.05, 0.05, 0.05));
    let paint = materials.add(Color::srgb(0.85, 0.55, 0.2));
    let blocks = skeleton
        .skeleton
        .iter()
        .map(|_| {
            let b = commands
                .spawn((Mesh3d(block.clone()), MeshMaterial3d(paint.clone())))
                .id();
            commands.entity(root).add_child(b);
            b
        })
        .collect();
    commands.insert_resource(Mannequin {
        skeleton,
        clip,
        clip_bone,
        blocks,
    });
}

fn play_clip(
    time: Res<Time>,
    mannequin: Option<Res<Mannequin>>,
    mut blocks: Query<&mut Transform>,
) {
    let Some(m) = mannequin else { return };
    let t = time.elapsed_secs() % m.clip.length.max(0.001);
    let joints = viewer::model::mannequin_joints(&m.skeleton, &m.clip, &m.clip_bone, t);
    for (entity, at) in m.blocks.iter().zip(joints) {
        if let Ok(mut tr) = blocks.get_mut(*entity) {
            tr.translation = at;
        }
    }
}

fn spin(time: Res<Time>, mut shown: Query<&mut Transform, With<Spin>>) {
    for mut t in &mut shown {
        t.rotate_y(time.delta_secs() * 0.6);
    }
}

fn setup(
    mut commands: Commands,
    game: Res<Game>,
    area_play: Option<Res<AreaPlay>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let area_mode = area_play.is_some();
    commands.spawn((
        Camera3d::default(),
        Tonemapping::Reinhard,
        Transform::from_xyz(0.0, 3.0, 6.0).looking_at(Vec3::ZERO, Vec3::Y),
        MainCamera,
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 9_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(4.0, 10.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    if !area_mode {
        commands.spawn((
            Mesh3d(meshes.add(Plane3d::default().mesh().size(80.0, 80.0))),
            MeshMaterial3d(materials.add(Color::srgb(0.36, 0.42, 0.33))),
        ));
        // A few pillars, so movement and the camera have something to read
        // against. An area brings its own room shapes instead.
        let pillar = meshes.add(Cuboid::new(0.8, 4.0, 0.8));
        let stone = materials.add(Color::srgb(0.6, 0.58, 0.55));
        for (x, z) in [
            (-12.0, -12.0),
            (12.0, -12.0),
            (-12.0, 12.0),
            (12.0, 12.0),
            (0.0, -20.0),
        ] {
            commands.spawn((
                Mesh3d(pillar.clone()),
                MeshMaterial3d(stone.clone()),
                Transform::from_xyz(x, 2.0, z),
            ));
        }
    }
    let capsule = meshes.add(Capsule3d::new(0.35, 1.1));
    let nose = meshes.add(Cuboid::new(0.2, 0.2, 0.4));
    for u in &game.world.units {
        if area_mode && u.id != PLAYER {
            continue;
        }
        let colour = if !u.hostile {
            Color::srgb(0.25, 0.45, 0.85)
        } else if u.brain.as_ref().is_some_and(|b| b.reach > 1_000) {
            Color::srgb(0.75, 0.35, 0.25) // ranged
        } else {
            Color::srgb(0.8, 0.22, 0.22) // melee
        };
        let material = materials.add(colour);
        commands
            .spawn((
                Mesh3d(capsule.clone()),
                MeshMaterial3d(material.clone()),
                Transform::default(),
                Body(u.id),
                Tint(material.clone(), colour),
            ))
            .with_children(|c| {
                // Shows which way the body faces.
                c.spawn((
                    Mesh3d(nose.clone()),
                    MeshMaterial3d(material),
                    Transform::from_xyz(0.0, 0.35, -0.4),
                ));
            });
    }
    if !area_mode {
        commands.spawn((
            Mesh3d(meshes.add(Torus::new(0.5, 0.62))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: Color::srgb(1.0, 0.85, 0.2),
                unlit: true,
                ..default()
            })),
            Transform::default(),
            Visibility::Hidden,
            TargetMarker,
        ));
    }
    hud::spawn(&mut commands, &mut images);
    commands.spawn((
        Text::new("+"),
        TextFont {
            font_size: FontSize::Px(28.0),
            ..default()
        },
        TextColor(Color::WHITE),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(50.0),
            top: Val::Percent(50.0),
            margin: UiRect {
                left: Val::Px(-8.0),
                top: Val::Px(-17.0),
                ..default()
            },
            ..default()
        },
        Visibility::Hidden,
        Reticle,
    ));
}

/// Voices each conversation node once, as it is reached: its sound from the
/// conversation's bank, turned into Ogg Vorbis and played. The player's
/// class (`OPENHERO_CLASS`, else `jedi_knight`) and gender pick among a
/// line's versions (male until characters exist).
fn speak(mut commands: Commands, mut game: ResMut<Game>, mut sources: ResMut<Assets<AudioSource>>) {
    let g = &mut *game;
    let Some(t) = &mut g.talk else { return };
    if t.voiced == t.walk.at {
        return;
    }
    t.voiced = t.walk.at;
    let Some(node) = t.walk.at else { return };
    let Some(bank) = &t.bank else { return };
    let Ok(sounds) = fmt_swtor::acb::read(bank) else {
        println!("voice bank unreadable");
        return g.log.push("voice bank unreadable".into());
    };
    let class = std::env::var("OPENHERO_CLASS").unwrap_or_else(|_| "jedi_knight".into());
    let wanted = fmt_swtor::cnv::voice_entries(&t.name, node, &class, false);
    let Some(sound) = wanted
        .iter()
        .find_map(|w| sounds.iter().find(|s| s.name == w))
    else {
        let names: Vec<&str> = sounds.iter().take(2).map(|s| s.name).collect();
        let msg = format!(
            "voice: node {node} has none (wanted {}, bank has e.g. {names:?})",
            wanted[0]
        );
        println!("{msg}");
        return g.log.push(msg);
    };
    match fmt_swtor::wwise::to_ogg(sound.bytes) {
        Ok(ogg) => {
            let msg = format!("voice: node {node}, {} KB", ogg.len() / 1024);
            println!("{msg}");
            g.log.push(msg);
            let source = sources.add(AudioSource { bytes: ogg.into() });
            commands.spawn((AudioPlayer(source), PlaybackSettings::DESPAWN));
        }
        Err(e) => {
            let msg = format!("voice: node {node}: {e}");
            println!("{msg}");
            g.log.push(msg);
        }
    }
}

/// Keys and pad buttons while a conversation is open: 1-9 pick directly,
/// arrows or the D-pad move the focus, Enter/Space/A pick it, and B/Menu
/// closes. Space also continues a line with no choices.
fn talk_input(t: &mut Talk, keys: &ButtonInput<KeyCode>, pads: &Query<&Gamepad>) -> bool {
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
    let mut closed = false;
    if t.walk.is_choice() {
        let count = t.walk.options().len();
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
        for pad in pads {
            for b in pad.digital().get_just_pressed() {
                match b {
                    GamepadButton::DPadUp | GamepadButton::DPadLeft => step -= 1,
                    GamepadButton::DPadDown | GamepadButton::DPadRight => step += 1,
                    GamepadButton::South => pick = pick.or(Some(t.selected)),
                    GamepadButton::East | GamepadButton::Start => closed = true,
                    _ => {}
                }
            }
        }
        if count > 0 {
            t.selected = (t.selected as isize + step).rem_euclid(count as isize) as usize;
        }
        if let Some(i) = pick
            && t.walk.pick(i)
        {
            t.selected = 0;
        }
    } else {
        let mut next = keys.just_pressed(KeyCode::Space);
        for pad in pads {
            for b in pad.digital().get_just_pressed() {
                match b {
                    GamepadButton::South => next = true,
                    GamepadButton::East | GamepadButton::Start => closed = true,
                    _ => {}
                }
            }
        }
        if next && !t.walk.ended() {
            t.walk.pick(0);
            t.selected = 0;
        }
    }
    closed
}

/// The wheel labels are real buttons: hovering moves the focus and a click
/// picks the reply.
fn talk_pointer(
    mut game: ResMut<Game>,
    choices: Query<(&Interaction, &hud::TalkChoice), Changed<Interaction>>,
    labels: Query<(&Interaction, &hud::TalkChoice)>,
    wheel: Query<&RelativeCursorPosition, With<hud::WheelArea>>,
    mouse: Res<ButtonInput<MouseButton>>,
) {
    let Some(t) = &mut game.talk else { return };
    if !t.walk.is_choice() {
        return;
    }
    let count = t.walk.options().len();
    let over_label = labels.iter().any(|(i, choice)| {
        choice.0 < count && matches!(i, Interaction::Hovered | Interaction::Pressed)
    });
    for (interaction, choice) in &choices {
        if !matches!(interaction, Interaction::Hovered | Interaction::Pressed) {
            continue;
        }
        if choice.0 >= count {
            continue;
        }
        t.selected = choice.0;
        if *interaction == Interaction::Pressed && t.walk.pick(choice.0) {
            t.selected = 0;
            break;
        }
    }
    if over_label {
        return;
    }
    // Clicking a wedge away from its label works too.
    let Some(pointer) = wheel.single().ok().filter(|r| r.cursor_over()) else {
        return;
    };
    let Some(normalized) = pointer.normalized else {
        return;
    };
    let offset = [
        normalized.x * hud::WHEEL_BOX[0] - hud::WHEEL_HUB[0],
        normalized.y * hud::WHEEL_BOX[1] - hud::WHEEL_HUB[1],
    ];
    if let Some(i) = hud::wheel_reply(offset, count) {
        t.selected = i;
        if mouse.just_pressed(MouseButton::Left) && t.walk.pick(i) {
            t.selected = 0;
        }
    }
}

/// Keep the HUD's proportions on any window shape. The layout is drawn for
/// 1280×720; `UiScale` scales its pixels without touching its anchors.
fn fit_ui(window: Query<&Window, With<PrimaryWindow>>, mut scale: ResMut<UiScale>) {
    let Ok(window) = window.single() else { return };
    let target = hud::hud_scale(window.width(), window.height());
    if (scale.0 - target).abs() > 0.001 {
        scale.0 = target;
    }
}

fn read_input(
    mut game: ResMut<Game>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    pads: Query<&Gamepad>,
    time: Res<Time>,
) {
    let g = &mut *game;
    if g.menu.open {
        menu_input(g, &keys, &mouse, &pads);
        return;
    }
    if let Some(t) = &mut g.talk {
        let closed = talk_input(t, &keys, &pads);
        if closed || keys.just_pressed(KeyCode::Escape) {
            g.talk = None;
        }
        return;
    }
    for k in keys.get_just_pressed() {
        g.mapper.press(Source::Key(key_name(*k)));
    }
    for k in keys.get_just_released() {
        g.mapper.release(Source::Key(key_name(*k)));
    }
    for (b, i) in [
        (MouseButton::Left, 0),
        (MouseButton::Right, 1),
        (MouseButton::Middle, 2),
    ] {
        if mouse.just_pressed(b) {
            g.mapper.press(Source::Mouse(i));
        }
        if mouse.just_released(b) {
            g.mapper.release(Source::Mouse(i));
        }
    }
    let axis =
        |a: KeyCode, b: KeyCode| keys.pressed(b) as i32 as f32 - keys.pressed(a) as i32 as f32;
    g.mapper.key_movement(
        axis(KeyCode::KeyA, KeyCode::KeyD),
        axis(KeyCode::KeyS, KeyCode::KeyW),
    );
    if motion.delta != Vec2::ZERO {
        g.mapper.mouse_motion(motion.delta.x, motion.delta.y);
    }
    for pad in &pads {
        for b in pad.digital().get_just_pressed() {
            if let Some(p) = pad_button(*b) {
                g.mapper.press(Source::Pad(p));
            }
        }
        for b in pad.digital().get_just_released() {
            if let Some(p) = pad_button(*b) {
                g.mapper.release(Source::Pad(p));
            }
        }
        let get = |a: GamepadAxis| pad.get(a).unwrap_or(0.0);
        g.mapper.axis(PadAxis::LeftX, get(GamepadAxis::LeftStickX));
        g.mapper.axis(PadAxis::LeftY, get(GamepadAxis::LeftStickY));
        g.mapper
            .axis(PadAxis::RightX, get(GamepadAxis::RightStickX));
        // Stick up looks up; the rig's pitch takes "down" as positive, as the mouse gives it.
        g.mapper
            .axis(PadAxis::RightY, -get(GamepadAxis::RightStickY));
        g.mapper.axis(
            PadAxis::LeftTrigger,
            pad.get(GamepadButton::LeftTrigger2).unwrap_or(0.0),
        );
        g.mapper.axis(
            PadAxis::RightTrigger,
            pad.get(GamepadButton::RightTrigger2).unwrap_or(0.0),
        );
    }
    g.orbit = mouse.pressed(MouseButton::Right);
    let frame = g.mapper.finish(time.delta_secs());
    act(g, &frame);
    g.frame = frame;
    if g.menu.open {
        // The menu takes over: let go of everything held (running,
        // blocking, a held attack) as if each button were released.
        g.mapper.release_all();
        let released = g.mapper.finish(0.0);
        act(
            g,
            &Frame {
                released: released.released,
                ..default()
            },
        );
        g.movement = (0.0, 0.0);
    }
}

/// Keys and buttons while the options screen is open: they move through
/// it, or (rebinding) become the new binding. None reach the game.
fn menu_input(
    g: &mut Game,
    keys: &ButtonInput<KeyCode>,
    mouse: &ButtonInput<MouseButton>,
    pads: &Query<&Gamepad>,
) {
    // Only presses after the rebind began count, not the one that began it.
    let awaiting = g.menu.awaiting.is_some();
    let mut navs = vec![];
    let mut captured = None;
    for k in keys.get_just_pressed() {
        let nav = match k {
            KeyCode::ArrowUp => Some(Nav::Up),
            KeyCode::ArrowDown => Some(Nav::Down),
            KeyCode::ArrowLeft => Some(Nav::Left),
            KeyCode::ArrowRight => Some(Nav::Right),
            KeyCode::Enter | KeyCode::NumpadEnter => Some(Nav::Select),
            KeyCode::Escape => Some(Nav::Back),
            _ => None,
        };
        match (awaiting, nav) {
            (true, Some(Nav::Back)) | (false, Some(_)) => navs.extend(nav),
            (true, _) => {
                captured = captured.or(Some((Source::Key(key_name(*k)), Modifiers::default())))
            }
            _ => {}
        }
    }
    if awaiting {
        for (b, i) in [
            (MouseButton::Left, 0),
            (MouseButton::Right, 1),
            (MouseButton::Middle, 2),
        ] {
            if mouse.just_pressed(b) {
                captured = captured.or(Some((Source::Mouse(i), Modifiers::default())));
            }
        }
    }
    for pad in pads {
        let lt = pad.get(GamepadButton::LeftTrigger2).unwrap_or(0.0) > 0.5;
        let rt = pad.get(GamepadButton::RightTrigger2).unwrap_or(0.0) > 0.5;
        for b in pad.digital().get_just_pressed() {
            let nav = match b {
                GamepadButton::DPadUp => Some(Nav::Up),
                GamepadButton::DPadDown => Some(Nav::Down),
                GamepadButton::DPadLeft => Some(Nav::Left),
                GamepadButton::DPadRight => Some(Nav::Right),
                GamepadButton::South => Some(Nav::Select),
                GamepadButton::East => Some(Nav::Back),
                GamepadButton::Start => Some(Nav::Back),
                _ => None,
            };
            if awaiting {
                // Start cancels a rebind; every other button can be bound.
                if *b == GamepadButton::Start {
                    navs.push(Nav::Back);
                } else if let Some(p) = pad_button(*b) {
                    captured = captured.or(Some((Source::Pad(p), Modifiers { lt, rt })));
                } else if *b == GamepadButton::RightTrigger2 {
                    captured = captured.or(Some((
                        Source::Pad(input::PadButton::RightTrigger),
                        Modifiers::default(),
                    )));
                }
            } else {
                navs.extend(nav);
            }
        }
    }
    if let Some((source, held)) = captured {
        g.menu.capture(source, held, &mut g.mapper.profiles);
    }
    for n in navs {
        match g.menu.nav(n, &mut g.mapper.profiles) {
            Outcome::Closed => {
                close_menu(g);
                return;
            }
            Outcome::StyleChanged => {
                let action = g.menu.action_style;
                set_style(g, action, true);
            }
            Outcome::Stay => {}
        }
    }
}

fn close_menu(g: &mut Game) {
    g.menu.open = false;
    if std::mem::take(&mut g.menu.dirty) {
        save_profiles(g);
    }
}

/// The nearest spawner anchor within interaction reach.
fn near_npc(g: &Game) -> Option<&Npc> {
    let me = g.world.unit(PLAYER)?;
    g.npcs
        .iter()
        .filter_map(|n| {
            let dx = i64::from(n.position[0]) - i64::from(me.position[0]);
            let dy = i64::from(n.position[1]) - i64::from(me.position[1]);
            let dz = i64::from(n.position[2]) - i64::from(me.position[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            (d2 <= INTERACT_REACH * INTERACT_REACH).then_some((d2, n))
        })
        .min_by_key(|(d2, _)| *d2)
        .map(|(_, n)| n)
}

/// The Interact action opens the nearest spawner's conversation when the
/// player is close enough. No name is assumed: the spawner names the NPC and
/// the conversation lookup follows that name.
fn interact(mut game: ResMut<Game>) {
    if !std::mem::take(&mut game.interact) {
        return;
    }
    if game.menu.open || game.talk.is_some() {
        return;
    }
    let Some(npc) = near_npc(&game).cloned() else {
        return;
    };
    open_npc_conversation(&mut game, &npc.name);
}

/// A frame's actions, as intents and camera changes.
fn act(g: &mut Game, f: &Frame) {
    for a in &f.pressed {
        match *a {
            // The action camera belongs to the action style.
            Action::ToggleActionCamera if g.world.rules.action => g.rig.toggle(),
            Action::Interact => g.interact = true,
            Action::Menu => g.menu.toggle(),
            Action::Rotation => press(g, Press::Rotation),
            Action::Attack => g.repeat.press(),
            Action::Slot { bar, slot } => {
                // Keyboard bar 0 has 12 slots; the pad's bars have 4 each.
                let i = if bar == 0 {
                    slot as usize
                } else {
                    bar as usize * 4 + slot as usize
                };
                if let Some(name) = DEMO_SLOTS.get(i) {
                    press(g, Press::Ability(ability(name)));
                }
            }
            Action::TargetNext | Action::TargetPrevious | Action::TargetNearest => {
                let me = g
                    .world
                    .unit(PLAYER)
                    .map_or([0.0; 3], |u| u.position.map(|v| v as f32));
                let step = if *a == Action::TargetPrevious { -1 } else { 1 };
                let current = if *a == Action::TargetNearest {
                    None
                } else {
                    g.soft.current
                };
                let t = targeting::cycle(me, &candidates(&g.world), current, 4_000.0, step);
                g.soft.current = t;
                g.queued.push(Intent::SetTarget(t));
            }
            Action::LockTarget => g.soft.toggle_lock(),
            Action::ClearTarget => {
                g.soft.current = None;
                g.soft.locked = false;
                g.queued.push(Intent::SetTarget(None));
            }
            Action::Dodge => {
                let (x, y) = if g.movement == (0.0, 0.0) {
                    camera_relative(0.0, -1.0, g.rig.yaw)
                } else {
                    g.movement
                };
                g.queued.push(Intent::Dodge { x, y });
            }
            Action::Jump => g.queued.push(Intent::Jump),
            // In the classic camera the right mouse button orbits; it only
            // blocks in the action camera (Q blocks in both).
            Action::Block if !(g.rig.mode == Mode::Classic && g.orbit) => {
                g.queued.push(Intent::Block(true))
            }
            _ => {}
        }
    }
    for a in &f.released {
        match *a {
            Action::Attack => g.repeat.release(),
            Action::Block => g.queued.push(Intent::Block(false)),
            _ => {}
        }
    }
    if g.rig.mode == Mode::Action {
        g.rig.cursor_free = f.held.contains(&Action::ShowCursor);
    }
    let from_pad = f.last_device == Device::Gamepad;
    g.rig.look(f.look.0, f.look.1, g.orbit, from_pad);
    g.movement = camera_relative(f.movement.0, f.movement.1, g.rig.yaw);
}

/// When the player is next free to use an ability on the GCD: the end of
/// the global cooldown or of a cast, whichever is later.
fn busy_until(w: &World) -> u64 {
    w.unit(PLAYER).map_or(0, |u| {
        u.gcd_until.max(u.caster.activating.map_or(0, |a| a.ends))
    })
}

/// A press, through the ability queue: used now if free, held if the GCD
/// is about to end.
fn press(g: &mut Game, p: Press) {
    let (now, busy) = (g.world.now, busy_until(&g.world));
    if let Some(p) = g.queue.press(p, now, busy) {
        fire(g, p);
    }
}

fn fire(g: &mut Game, p: Press) {
    let ability = match p {
        Press::Ability(a) => Some(a),
        Press::Rotation => g.rotation.next(&g.world.view(PLAYER)),
    };
    if let Some(ability) = ability {
        let aim = aim_for(g, ability);
        g.queued.push(Intent::Use { ability, aim });
    }
}

/// Where an ability goes. The classic camera: the current target. The
/// action camera: a locked target, or the reticle's target if it is in the
/// ability's reach, else straight ahead, where it may strike something on
/// the way or nothing at all.
fn aim_for(g: &Game, ability: AbilityId) -> Aim {
    if g.rig.mode == Mode::Classic {
        return Aim::None;
    }
    let w = &g.world;
    let reach = w.ability(ability).map_or(0, |a| a.range) as i64;
    let in_reach = |t: EntityId| {
        let (Some(me), Some(u)) = (w.unit(PLAYER), w.unit(t)) else {
            return false;
        };
        let d: i64 = (0..3)
            .map(|i| ((me.position[i] - u.position[i]) as i64).pow(2))
            .sum();
        u.alive() && d <= reach * reach
    };
    match g.soft.current {
        Some(t) if g.soft.locked => Aim::Target(t),
        Some(t) if in_reach(t) => Aim::Target(t),
        _ => {
            let (s, c) = g.rig.yaw.sin_cos();
            Aim::Facing([s, c, 0.0])
        }
    }
}

fn candidates(w: &World) -> Vec<Candidate> {
    w.units
        .iter()
        .filter(|u| u.alive())
        .map(|u| Candidate {
            id: u.id,
            // The chest, not the feet: what the reticle is aimed at.
            position: [
                u.position[0] as f32,
                u.position[1] as f32,
                u.position[2] as f32 + 100.0,
            ],
            hostile: u.hostile,
            visible: true,
        })
        .collect()
}

/// The action camera's reticle picks the target, every frame.
fn aim(mut game: ResMut<Game>) {
    let g = &mut *game;
    if g.rig.mode != Mode::Action {
        return;
    }
    let feet = g
        .world
        .unit(PLAYER)
        .map_or(Vec3::ZERO, |u| to_bevy(u.position));
    let (eye, _) = camera_pose(&g.rig, feet);
    let before = g.soft.current;
    let now = g
        .soft
        .update(from_bevy(eye), g.rig.forward(), &candidates(&g.world));
    if now != before {
        g.queued.push(Intent::SetTarget(now));
    }
}

/// One sim tick: queued intents, movement, hold-to-attack, respawns.
fn step(mut game: ResMut<Game>) {
    let g = &mut *game;
    let (now, busy) = (g.world.now, busy_until(&g.world));
    if let Some(p) = g.queue.ready(now, busy) {
        fire(g, p);
    }
    let mut intents: Vec<(EntityId, Intent)> = g.queued.drain(..).map(|i| (PLAYER, i)).collect();
    if g.movement != (0.0, 0.0) {
        intents.push((
            PLAYER,
            Intent::Move {
                x: g.movement.0,
                y: g.movement.1,
            },
        ));
    }
    let attack_aim = aim_for(g, ability(BASIC_ATTACK));
    let ready = g
        .world
        .check_aim(PLAYER, ability(BASIC_ATTACK), attack_aim)
        .is_ok();
    // A button press this tick goes first; the held attack waits for the next GCD.
    let pressed_use = intents.iter().any(|(_, i)| matches!(i, Intent::Use { .. }));
    if g.repeat.tick(ready && !pressed_use) {
        intents.push((
            PLAYER,
            Intent::Use {
                ability: ability(BASIC_ATTACK),
                aim: attack_aim,
            },
        ));
    }
    // Using an ability on a target turns you to face it.
    let aimed_at = intents.iter().find_map(|(_, i)| match i {
        Intent::Use {
            aim: Aim::Target(t),
            ..
        } => Some(*t),
        Intent::Use { aim: Aim::None, .. } => g.world.unit(PLAYER).and_then(|u| u.target),
        _ => None,
    });
    if let (Some(me), Some(t)) = (g.world.unit(PLAYER), aimed_at.and_then(|t| g.world.unit(t))) {
        let to = |p: [i32; 3]| p.map(|v| v as f32);
        g.facing = targeting::face_yaw(to(me.position), to(t.position));
    }
    g.world.step(&intents);
    let now = g.world.now;
    for e in g.world.events.clone() {
        let line = match e {
            Event::Used { ability, .. } => format!("used {}", name_of(ability)),
            Event::Refused { ability, why, .. } => format!("{} refused: {why:?}", name_of(ability)),
            Event::Hit {
                on,
                ability,
                amount,
                critical,
                shielded,
                ..
            } => format!(
                "{} hit #{} for {}{}{}",
                name_of(ability),
                on.0,
                amount / 100,
                if critical { " (critical)" } else { "" },
                if shielded { " (shielded)" } else { "" }
            ),
            Event::Defended { on, ability, .. } => {
                format!("{} defended by #{}", name_of(ability), on.0)
            }
            Event::Resisted { on, ability, .. } => {
                format!("{} resisted by #{}", name_of(ability), on.0)
            }
            Event::CastBroken { by, ability } => {
                format!("#{} {} broken off", by.0, name_of(ability))
            }
            Event::Whiffed { ability, .. } => format!("{} hit nothing", name_of(ability)),
            Event::Blocked {
                on,
                ability,
                amount,
                ..
            } => {
                format!(
                    "#{} BLOCKED {} ({} got through)",
                    on.0,
                    name_of(ability),
                    amount / 100
                )
            }
            Event::Staggered { who, .. } => format!("#{} STAGGERED", who.0),
            Event::Interrupted { who, ability, .. } => {
                format!("#{} INTERRUPTED: {} locked out", who.0, name_of(ability))
            }
            Event::Died { who } => {
                g.respawn.push((who, now + 5_000));
                if g.soft.current == Some(who) {
                    g.soft.current = None;
                    g.soft.locked = false;
                }
                if who == PLAYER {
                    "you were defeated: back in 5 s".to_string()
                } else {
                    format!("#{} defeated", who.0)
                }
            }
        };
        g.log.push(line);
    }
    let keep = g.log.len().saturating_sub(6);
    g.log.drain(..keep);
    let due: Vec<EntityId> = g
        .respawn
        .iter()
        .filter(|(_, at)| *at <= now)
        .map(|(w, _)| *w)
        .collect();
    g.respawn.retain(|(_, at)| *at > now);
    for who in due {
        if let Some(u) = g.world.units.iter_mut().find(|u| u.id == who) {
            u.hp = u.max_hp;
            u.target = None;
            u.blocking = false;
            // Back where it started: its post, or the arena's centre.
            u.position = u.brain.as_ref().map_or([0, 0, 0], |b| b.home);
        }
    }
}

fn sync(
    mut game: ResMut<Game>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut bodies: Query<(&Body, &Tint, &mut Transform, &mut Visibility), Without<MainCamera>>,
    mut camera: Query<&mut Transform, (With<MainCamera>, Without<Body>, Without<TargetMarker>)>,
    mut marker: Query<
        (&mut Transform, &mut Visibility),
        (With<TargetMarker>, Without<Body>, Without<MainCamera>),
    >,
) {
    let g = &mut *game;
    let moving = g.movement != (0.0, 0.0);
    if g.rig.character_follows(moving) && g.rig.mode == Mode::Action {
        g.facing = g.rig.yaw;
    } else if moving {
        g.facing = g.movement.0.atan2(g.movement.1);
    }
    for (body, tint, mut t, mut vis) in &mut bodies {
        let Some(u) = g.world.unit(body.0) else {
            continue;
        };
        t.translation = to_bevy(u.position) + Vec3::Y * 0.9;
        if u.id == PLAYER {
            t.rotation = Quat::from_rotation_y(-g.facing);
        } else if let Some(goal) = u.target.and_then(|t| g.world.unit(t)) {
            let to = |p: [i32; 3]| p.map(|v| v as f32);
            t.rotation =
                Quat::from_rotation_y(-targeting::face_yaw(to(u.position), to(goal.position)));
        }
        let colour = match state(&g.world, u) {
            State::Staggered => Color::srgb(0.55, 0.55, 0.6),
            State::WindingUp => Color::srgb(1.0, 0.55, 0.1),
            State::ForceCast => Color::srgb(0.65, 0.3, 0.95),
            State::Blocking => Color::srgb(0.7, 0.85, 1.0),
            State::Normal => tint.1,
        };
        if let Some(mut m) = materials.get_mut(&tint.0)
            && m.base_color != colour
        {
            m.base_color = colour;
        }
        *vis = if u.alive() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
    let feet = g
        .world
        .unit(PLAYER)
        .map_or(Vec3::ZERO, |u| to_bevy(u.position));
    let (eye, look) = camera_pose(&g.rig, feet);
    if let Ok(mut c) = camera.single_mut() {
        *c = Transform::from_translation(eye).looking_at(look, Vec3::Y);
    }
    let target = g
        .world
        .unit(PLAYER)
        .and_then(|u| u.target)
        .and_then(|t| g.world.unit(t))
        .filter(|t| t.alive());
    if let Ok((mut t, mut vis)) = marker.single_mut() {
        match target {
            Some(u) => {
                t.translation = to_bevy(u.position) + Vec3::Y * 0.03;
                *vis = Visibility::Visible;
            }
            None => *vis = Visibility::Hidden,
        }
    }
}

enum State {
    Normal,
    Staggered,
    /// Winding up a blow that blocking turns into a stagger.
    WindingUp,
    /// Casting something unblockable that an interrupt stops.
    ForceCast,
    Blocking,
}

fn state(w: &World, u: &sim::Unit) -> State {
    if u.staggered(w.now) {
        return State::Staggered;
    }
    if u.blocking {
        return State::Blocking;
    }
    let casting = u
        .caster
        .activating
        .and_then(|a| w.abilities.get(a.ability as usize));
    match casting {
        Some(d) if d.defence == Defence::Staggers => State::WindingUp,
        Some(d) if d.interruptible => State::ForceCast,
        _ => State::Normal,
    }
}

/// Enemies about to land something on the player, and the answer to each.
fn threats(w: &World) -> Vec<String> {
    w.units
        .iter()
        .filter(|u| u.alive() && u.hostile && u.target == Some(PLAYER))
        .filter_map(|u| {
            let a = u.caster.activating?;
            let d = w.abilities.get(a.ability as usize)?;
            let answer = match (w.rules.action, d.defence) {
                (_, _) if d.interruptible => "INTERRUPT (Kick) or get away",
                (true, Defence::Staggers) => "BLOCK to stagger it",
                (true, Defence::Blockable) => "block",
                _ => "get out of reach",
            };
            Some(format!(
                "!! #{} {} {}%  -> {answer}",
                u.id.0,
                name_of(d.id),
                u.caster.bar(w.now).unwrap_or(0) / 10
            ))
        })
        .collect()
}

fn percent(value: i64, max: i64) -> u32 {
    if max <= 0 {
        return 0;
    }
    ((value as f32 / max as f32) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u32
}

fn short_name(name: &str) -> String {
    name.strip_prefix("demo.")
        .or_else(|| name.strip_prefix("foe."))
        .unwrap_or(name)
        .to_string()
}

fn unit_name(u: &sim::Unit) -> String {
    if u.id == PLAYER {
        "You".into()
    } else if u.hostile {
        format!("Practice droid #{}", u.id.0)
    } else {
        format!("Unit #{}", u.id.0)
    }
}

/// Timed buffs or debuffs on one character, as one short line.
fn effects_line(w: &World, who: EntityId) -> String {
    let mut listed: Vec<String> = w
        .buffs
        .running
        .iter()
        .filter(|b| b.target == who.0)
        .filter_map(|b| {
            let a = w.abilities.get(b.ability as usize)?;
            let left = b.ends.saturating_sub(w.now) as f32 / 1000.0;
            let stacks = if b.stacks > 1 {
                format!(" x{}", b.stacks)
            } else {
                String::new()
            };
            Some(format!("{} {left:.1}s{stacks}", short_name(&name_of(a.id))))
        })
        .collect();
    listed.sort();
    listed.join("   ")
}

/// A cast or channel now running, for the player's or a target's bar.
fn cast_of(w: &World, u: &sim::Unit) -> Option<hud::Cast> {
    let a = u.caster.activating?;
    let def = w.abilities.get(a.ability as usize)?;
    let total = a.ends.saturating_sub(a.started).max(1);
    let elapsed = w.now.saturating_sub(a.started).min(total);
    let kind = if u.id == PLAYER {
        hud::CastKind::Player
    } else if a.interruptible {
        hud::CastKind::Interruptible
    } else {
        hud::CastKind::Unavoidable
    };
    Some(hud::Cast {
        name: short_name(&name_of(def.id)),
        percent: ((elapsed * 100) / total).min(100) as u32,
        left: hud::seconds(a.ends.saturating_sub(w.now)),
        kind,
    })
}

fn slot_model(g: &Game, id: AbilityId, action: Action, suggestion: Option<AbilityId>) -> hud::Slot {
    let w = &g.world;
    let me = w.unit(PLAYER);
    let def = w.ability(id);
    let state = match w.check(PLAYER, id, me.and_then(|m| m.target)) {
        Err(Refusal::Cooling | Refusal::Locked) => hud::SlotState::Cooling,
        Err(Refusal::Cost) => hud::SlotState::Unaffordable,
        Err(Refusal::OutOfRange | Refusal::WrongTarget) => hud::SlotState::OutOfRange,
        Err(Refusal::Gcd | Refusal::Busy) => hud::SlotState::Gcd,
        _ => hud::SlotState::Ready,
    };
    let cooldown = me.and_then(|m| {
        let idx = w.abilities.iter().position(|a| a.id == id)? as u32;
        match m.caster.ready_at(idx, w.now)? {
            Refused::Cooling { ready_at } | Refused::Locked { until: ready_at } => {
                let left = ready_at.saturating_sub(w.now);
                Some((left, def.map_or(left, |d| d.cooldown.max(left))))
            }
            Refused::Busy => None,
        }
    });
    let pad = g.frame.last_device == Device::Gamepad;
    let profile = if pad { PAD } else { KEYBOARD };
    let key = bound(&g.mapper.profiles[profile], action)
        .split(',')
        .next()
        .unwrap_or("-")
        .trim()
        .to_string();
    hud::Slot {
        key,
        name: short_name(&name_of(id)),
        cost: def.map_or(0, |d| d.cost / 100),
        cooldown,
        state,
        suggested: suggestion == Some(id),
    }
}

fn controls_text(action: bool, pad: bool) -> &'static str {
    match (action, pad) {
        (true, true) => {
            "Pad: L stick move, R stick look, RT hold attack, A/B/X/Y abilities (LT: blast, kick), \
             LB block, D-pad up rotation, R stick click lock, D-pad L/R targets, RB dodge, View camera"
        }
        (true, false) => {
            "Keys: WASD move, left mouse hold attack, 1-5 abilities, 6 kick, R rotation, Q or right \
             mouse block, Tab target, V action camera, Shift dodge. Esc: options"
        }
        (false, true) => {
            "Pad: L stick move, R stick look, A/B/X/Y abilities (LT, RT, both: more bars), \
             D-pad up rotation, bumpers target. Menu: options (combat style)"
        }
        (false, false) => {
            "Keys: WASD move, right mouse look, 1-6 abilities (6 kick), Tab target, \
             R one-button rotation. Esc: options (combat style)"
        }
    }
}

/// What the HUD draws this frame, from the sim and the viewer's own state.
fn build_hud(g: &Game) -> hud::Model {
    let w = &g.world;
    let pad = g.frame.last_device == Device::Gamepad;
    let mut m = hud::Model::default();
    let Some(me) = w.unit(PLAYER) else {
        return m;
    };
    m.hp_percent = percent(me.hp, me.max_hp);
    m.hp_text = format!("{}%", m.hp_percent);
    m.resource_percent = percent(me.resource.current, me.resource.max);
    m.resource_text = format!(
        "Resource   {:.0} / {:.0}",
        me.resource.current as f32 / 100.0,
        me.resource.max as f32 / 100.0
    );
    m.player_buffs = effects_line(w, PLAYER);
    m.state = match state(w, me) {
        State::Blocking => "BLOCKING".into(),
        State::Staggered => "STAGGERED".into(),
        _ => String::new(),
    };

    let target = me.target.and_then(|t| w.unit(t)).filter(|t| t.alive());
    m.target = target.map(|t| hud::Target {
        name: unit_name(t),
        hp_percent: percent(t.hp, t.max_hp),
        hp_text: format!("{}%", percent(t.hp, t.max_hp)),
        locked: g.soft.locked,
        distance: format!("{:.0} m", hud::distance(me.position, t.position)),
        cast: cast_of(w, t),
        debuffs: effects_line(w, t.id),
    });

    m.cast = cast_of(w, me).or_else(|| {
        let left = me.gcd_until.saturating_sub(w.now);
        (left > 0).then(|| {
            let total = sim::GCD.max(1);
            hud::Cast {
                name: "Global cooldown".into(),
                percent: (((total.saturating_sub(left)) * 100) / total).min(100) as u32,
                left: hud::seconds(left),
                kind: hud::CastKind::Gcd,
            }
        })
    });

    let suggestion = g.rotation.next(&w.view(PLAYER));
    let mut slots = Vec::with_capacity(hud::SLOTS);
    for (i, name) in DEMO_SLOTS.iter().enumerate() {
        slots.push(slot_model(
            g,
            ability(name),
            Action::Slot {
                bar: 0,
                slot: i as u8,
            },
            suggestion,
        ));
    }
    slots.push(slot_model(
        g,
        ability(BASIC_ATTACK),
        Action::Attack,
        suggestion,
    ));
    m.slots = slots;
    m.threats = threats(w);
    m.log = g.log.iter().rev().take(6).rev().cloned().collect();
    m.help = controls_text(w.rules.action, pad).into();
    let interact_key = bound(
        &g.mapper.profiles[if pad { PAD } else { KEYBOARD }],
        Action::Interact,
    )
    .split(',')
    .next()
    .unwrap_or("-")
    .trim()
    .to_string();
    m.interact = near_npc(g).map(|npc| format!("{interact_key}   Talk to {}", npc.name));

    let mode = match g.rig.mode {
        Mode::Classic => "Classic (tab targeting)",
        Mode::Action => "Action (reticle targeting)",
    };
    m.status.push(format!(
        "{}  |  {}",
        mode,
        if pad { "gamepad" } else { "keyboard & mouse" }
    ));
    if !g.caption.is_empty() {
        m.status.push(g.caption.clone());
    }
    m.status.push(format!(
        "Rotation suggests: {}",
        suggestion.map_or_else(|| "(waiting)".to_string(), |a| short_name(&name_of(a)))
    ));
    if !m.state.is_empty() {
        m.status.push(m.state.clone());
    }
    let quests: Vec<String> = w
        .quests
        .iter()
        .take(4)
        .map(|(q, p)| match p {
            sim::quests::Progress::At(s) => format!("{q:016x} step {s}"),
            sim::quests::Progress::Done => format!("{q:016x} done"),
        })
        .collect();
    if !quests.is_empty() {
        m.status.push(format!("Quests: {}", quests.join(", ")));
    }
    m.talk = g.talk.as_ref().map(Talk::scene);
    m.subtitle = g.menu.subtitle;
    m.menu = g.menu.open.then(|| hud::Menu {
        rows: g.menu.lines(&g.mapper.profiles),
    });
    m
}

#[allow(clippy::too_many_arguments)]
fn hud(
    game: Res<Game>,
    mut text: Query<(&hud::Part, &mut Text)>,
    mut node: Query<(&hud::Part, &mut Node)>,
    mut background: Query<(&hud::Part, &mut BackgroundColor)>,
    mut border: Query<(&hud::Part, &mut BorderColor)>,
    mut visibility: Query<(&hud::Part, &mut Visibility)>,
    mut colour: Query<(&hud::Part, &mut TextColor)>,
    mut fonts: Query<(&hud::Part, &mut TextFont)>,
    mut reticle: Query<&mut Visibility, (With<Reticle>, Without<hud::Part>)>,
) {
    let g = &*game;
    hud::apply(
        &build_hud(g),
        &mut text,
        &mut node,
        &mut background,
        &mut border,
        &mut visibility,
        &mut colour,
        &mut fonts,
    );
    if let Ok(mut v) = reticle.single_mut() {
        *v = if g.rig.mode == Mode::Action && !g.menu.open && g.talk.is_none() {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
}

fn cursor(game: Res<Game>, mut windows: Query<&mut CursorOptions, With<PrimaryWindow>>) {
    let Ok(mut c) = windows.single_mut() else {
        return;
    };
    let grab = game.rig.mode == Mode::Action
        && !game.rig.cursor_free
        && !game.menu.open
        && game.talk.is_none();
    let (mode, visible) = if grab {
        (CursorGrabMode::Locked, false)
    } else {
        (CursorGrabMode::None, true)
    };
    if c.grab_mode != mode {
        c.grab_mode = mode;
    }
    if c.visible != visible {
        c.visible = visible;
    }
}

#[derive(Resource)]
struct Shot {
    path: String,
    frame: u32,
}

/// In the action style, raise a block when a heavy blow is coming and
/// lower it once none is. Whether it did either.
fn block_heavy_blows(g: &mut Game) -> bool {
    let blocking = g.world.unit(PLAYER).is_some_and(|u| u.blocking);
    let threats = threats(&g.world);
    if g.world.rules.action && !blocking && threats.iter().any(|t| t.contains("BLOCK")) {
        g.queued.push(Intent::Block(true));
        true
    } else if blocking && threats.is_empty() {
        g.queued.push(Intent::Block(false));
        true
    } else {
        false
    }
}

/// `--demo` (or `OPENHERO_DEMO=1`): a tour that plays itself, looping
/// through what the viewer can do, each part captioned in the log. Style
/// changes it makes are not saved.
#[derive(Resource, Default)]
struct Demo {
    part: Option<usize>,
    since: f32,
    beat: f32,
}

const DEMO_PART_SECONDS: f32 = 20.0;
const DEMO_PARTS: [&str; 4] = [
    "Demo 1/4: SWTOR's own combat. Classic camera, Tab targeting, and the one-button rotation (R) choosing each ability.",
    "Demo 2/4: the opt-in action style. Free aim, hold to attack, and blocking a heavy blow to stagger the attacker.",
    "Demo 3/4: the options screen. Every binding for keyboard, mouse and gamepad, and the combat style switch.",
    "Demo 4/4: an original mannequin on the game's skeleton playing a real animation clip from your install (OPENHERO_CLIP), if one was given.",
];

fn demo(
    time: Res<Time>,
    mut demo: ResMut<Demo>,
    mut game: ResMut<Game>,
    mannequin: Option<Res<Mannequin>>,
) {
    let now = time.elapsed_secs();
    let part = (now / DEMO_PART_SECONDS) as usize % DEMO_PARTS.len();
    let g = &mut *game;
    if demo.part != Some(part) {
        // Leaving the options screen part: close it.
        if demo.part == Some(2) && g.menu.open {
            g.menu.toggle();
        }
        demo.part = Some(part);
        demo.since = now;
        demo.beat = now;
        g.caption = DEMO_PARTS[part].to_string();
        match part {
            0 => {
                set_style(g, false, false);
                act(
                    g,
                    &Frame {
                        pressed: vec![Action::TargetNearest],
                        ..default()
                    },
                );
            }
            1 => {
                set_style(g, true, false);
                g.rig.pitch = -0.12;
                g.repeat.press();
            }
            2 => {
                set_style(g, false, false);
                if !g.menu.open {
                    g.menu.toggle();
                }
            }
            _ => {
                if mannequin.is_none() {
                    g.log.push(
                        "  (no clip given: set OPENHERO_GAME_DIR and OPENHERO_CLIP to see it)"
                            .to_string(),
                    );
                }
            }
        }
    }
    let beat = match part {
        0 => 1.0,
        2 => 0.8,
        _ => 0.25,
    };
    if now - demo.beat < beat {
        return;
    }
    demo.beat = now;
    match part {
        0 => act(
            g,
            &Frame {
                pressed: vec![Action::TargetNearest, Action::Rotation],
                ..default()
            },
        ),
        1 => {
            block_heavy_blows(g);
        }
        2 => {
            g.menu.nav(Nav::Down, &mut g.mapper.profiles);
        }
        _ => {}
    }
}

/// The scripted run for `OPENHERO_SHOT`: target, hold attack, press the
/// rotation each GCD, then a screenshot and exit.
fn scripted(
    mut commands: Commands,
    mut shot: ResMut<Shot>,
    mut game: ResMut<Game>,
    mut exit: MessageWriter<AppExit>,
) {
    shot.frame += 1;
    let g = &mut *game;
    match shot.frame {
        2 => {
            if g.world.rules.action {
                g.rig.pitch = -0.12;
            } else {
                g.rig.yaw = 0.0;
            }
            if g.rig.mode == Mode::Classic {
                act(
                    g,
                    &Frame {
                        pressed: vec![Action::TargetNearest],
                        ..default()
                    },
                );
            }
            if g.world.rules.action {
                g.repeat.press();
            }
        }
        // Block a heavy blow aimed at us, to show the stagger.
        3..=400 if block_heavy_blows(g) => {}
        3..=400 if shot.frame.is_multiple_of(20) => {
            act(
                g,
                &Frame {
                    pressed: vec![Action::Rotation],
                    ..default()
                },
            );
        }
        _ => {}
    }
    // `OPENHERO_SHOT_MENU=1`: show the options screen, cursor on a binding.
    if shot.frame == 410 && std::env::var("OPENHERO_SHOT_MENU").is_ok_and(|v| v == "1") {
        g.menu.toggle();
        for _ in 0..5 {
            g.menu.nav(Nav::Down, &mut g.mapper.profiles);
        }
    }
    if shot.frame == 420 {
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(shot.path.clone()));
    }
    if shot.frame == 460 {
        exit.write(AppExit::Success);
    }
}
