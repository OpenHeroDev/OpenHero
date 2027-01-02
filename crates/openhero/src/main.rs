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
//! `--demo-ship` (or `OPENHERO_DEMO_SHIP=1`) fills the run's settings from
//! `data/demo/ship.txt`: the Republic ship's area, the droid's conversation,
//! the Jedi Knight class, the quest step that conversation starts at and the
//! two clips, found by name through a hash dictionary, so the first two
//! milestones are one command. A variable the environment already sets wins
//! over the file, and `--preset <path>` reads another one.
//!
//! `--launcher` opens a small window with SWTOR's window frame instead of the
//! game. It starts the game, downloads the newest build from GitHub and turns
//! addons on and off (`launcher`).
//!
//! `OPENHERO_SHOT=out.png` runs a short scripted fight (action camera if
//! `OPENHERO_SHOT_ACTION=1`, the options screen open at the end if
//! `OPENHERO_SHOT_MENU=1`), saves a screenshot and exits: for checking the
//! viewer on a machine with no one at it. `OPENHERO_SHOT_FRAME=n` takes the
//! screenshot at frame n instead of the end of the fight, which is how a
//! still of the opening view is taken.
//!
//! `OPENHERO_MODEL=<path or hash>` shows a `.gr2` model from the install
//! (`OPENHERO_GAME_DIR`) on a stand, checker-textured.
//!
//! `OPENHERO_CNV=<name or id>` reports where a conversation from the
//! install starts for the saved quest log (`OPENHERO_QUEST_STEP=<n>` sets
//! its quests to step n first).
//!
//! `OPENHERO_CLIP=<path or hash>` plays a `.jba` clip from the install on
//! an original mannequin and on the player: a block at each joint of the
//! game's humanoid skeleton (`OPENHERO_SKELETON` names another).
//! `OPENHERO_IDLE_CLIP` and `OPENHERO_WALK_CLIP` supply separate idle and
//! movement clips; without them, `OPENHERO_CLIP` is used for both. A value
//! that starts with `find:` names an animation rather than a path: it is
//! searched for among the install's file names from a hash dictionary
//! (`OPENHERO_NAMES`, or the demo preset's `names`), with the first name it
//! answers winning.
//!
//! `OPENHERO_APPEARANCE=<npc.…|npp.…>` dresses a stand-in beside the
//! mannequin in that record's whole look — body, head, hair and armour,
//! each slot resolved through its own `art/dynamic` index. The parts are in
//! their rest pose; nothing is skinned yet (`tor outfit` prints the same
//! look headlessly).
//!
//! `OPENHERO_PLAYER=<npc.…|npp.…>` does the same for the player: the body
//! replaces the placeholder in an area, skinned to its own body type, and
//! plays that body type's idle, walk, run and backward clips. The moving
//! clip follows the movement's direction and the sprint toggle, and resets
//! when the gait changes. Side-to-side strafing turns the lower body toward
//! the movement bearing (with distributed spine counter-twist when keeping
//! the upper body facing forward).
//!
//! `--create` (or `OPENHERO_CREATE=1`) opens the character creator as soon
//! as an area has loaded; the options screen opens it too. The creator saves
//! the player's own character as `character.look` in OpenHero's settings
//! folder, and from then on the player wears it whenever `OPENHERO_PLAYER`
//! is not set. `OPENHERO_PLAYER=character` asks for it by name, and
//! `OPENHERO_PLAYER=look:<file>` wears any saved look.
//!
//! Objects behind the occluder walls that the game's level designers placed
//! are not drawn. `OPENHERO_OCCLUSION=0` draws them. `OPENHERO_OCCLUSION=boxes`
//! hides props behind the boxes of large props instead, and decodes a prop's
//! textures once the frame comes to see it. In that mode the log counts what the pass hides and times it — the pass's
//! own cost each frame, and each look that decoded a prop's maps — so a prop
//! that vanished, or a hitch when a room came into view, can be laid at the
//! pass's door.

// Bevy's queries spell out their filters; that is how it is meant to read.
#![allow(clippy::type_complexity)]

use bevy::anti_alias::smaa::Smaa;
use bevy::camera::{PerspectiveProjection, Projection};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::input::gamepad::{Gamepad, GamepadAxis, GamepadButton};
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::light::cluster::{ClusterConfig, ClusterFarZMode, ClusterZConfig, GlobalClusterSettings};
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use input::{Action, Device, Frame, Profile};
use play::camera::Mode;
use play::{AbilityId, EntityId, Intent};
use sim::{Defence, Event, Refusal, World};

pub(crate) use viewer_area::{
    area_exits, area_stream, area_switch, area_triggers, grass, hydra_runner, loading_screen, pop,
    uploads,
};

mod elevators {
    pub(crate) use viewer_area::elevators::*;

    #[cfg(feature = "flash_hud")]
    pub(crate) fn shut_window(overlay: &crate::flash::Overlay) {
        overlay.thread.invoke(
            "onChangedGuiElevatorBoardEnabled",
            vec![flash_hud::Value::Bool(false)],
        );
        viewer_area::elevators::close();
    }

    #[cfg(feature = "flash_hud")]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open(
        mut commands: bevy::prelude::Commands,
        mut game: bevy::prelude::ResMut<crate::Game>,
        mut index: bevy::prelude::ResMut<crate::QuestIndex>,
        area: Option<bevy::prelude::Res<viewer::AreaPlay>>,
        install: Option<bevy::prelude::Res<viewer::SharedInstall>>,
        catalog: Option<bevy::prelude::Res<viewer::SharedCatalog>>,
        overlay: Option<bevy::prelude::Res<crate::flash::Overlay>>,
        window: Option<bevy::prelude::Res<ElevatorWindow>>,
        run: Option<bevy::prelude::Res<crate::hydra_runner::HydraRun>>,
    ) {
        if let Some(opened) = viewer_area::elevators::try_open(
            &mut commands,
            &mut game,
            &mut index,
            area.as_deref(),
            install.as_deref(),
            catalog.as_deref(),
            overlay.is_some(),
            window.is_some(),
            run.is_some_and(|run| run.busy()),
        ) && let Some(overlay) = overlay
        {
            use flash_hud::Value;
            let mut args = vec![
                Value::String(opened.title),
                Value::Number(opened.current as f64),
            ];
            for r in &opened.rows {
                args.extend([
                    Value::Number(r.number as f64),
                    Value::String(r.name.clone()),
                    Value::String(String::new()),
                    Value::String(r.mission.clone()),
                    Value::Bool(r.available),
                ]);
            }
            overlay.thread.invoke("onChangedElevatorBoardData", args);
            overlay
                .thread
                .invoke("onChangedGuiElevatorBoardEnabled", vec![Value::Bool(true)]);
            commands.insert_resource(opened.window);
        }
    }

    #[cfg(not(feature = "flash_hud"))]
    pub(crate) use viewer_area::elevators::open_fallback as open;
}
pub(crate) use viewer_combat::{cast, loot_tables, target_ring};

mod armory {
    #[cfg(feature = "flash_hud")]
    pub(crate) use crate::combat_flash::sync_equipped_gear_auras;
    pub(crate) use viewer_combat::armory::*;
}

mod combat_input {
    pub(crate) use viewer_combat::combat_input::*;
}

mod loot {
    #[cfg(feature = "flash_hud")]
    pub(crate) use crate::combat_flash::put_in_bag;
    pub(crate) use viewer_combat::loot::*;
}

mod audio_log;
#[cfg(test)]
mod blaster_render_tests;
#[cfg(test)]
mod character_shader_tests;
#[cfg(test)]
mod cloud_render_tests;
mod combat_flash;
#[cfg(unix)]
mod control;
mod creator;
mod cursor_art;
#[allow(dead_code)]
mod experience;
#[cfg(feature = "flash_hud")]
mod flashpoint_test;
#[cfg(test)]
mod lamp_shadow_render_tests;
#[cfg(unix)]
mod lamp_snapshot;
mod mission_markers;
mod perf_overlay;
mod portrait;
#[cfg(test)]
mod sky_render_tests;
mod spawner;
mod story;
use swtor_prep::combat::Refused;
use viewer::options::{KEYBOARD, Nav, PAD, SubtitleStyle, bound};
use viewer::tune::Tunable;
use viewer::*;
use viewer_bodies::*;
use viewer_hud as hud;
use viewer_hud::{HudPlugin, HudSet, TalkScene};
use viewer_lighting::*;
use viewer_music::*;
use viewer_talk::*;

mod action_hud;
mod addon_runtime;
mod alloc_probe;
#[cfg(feature = "flash_hud")]
mod ccs;
#[cfg(feature = "flash_hud")]
mod ccs_ui;
#[cfg(feature = "flash_hud")]
mod charselect;
mod companions;
mod config;
mod dynamic_resolution;
#[cfg(feature = "flash_hud")]
mod first_mission;
#[cfg(feature = "flash_hud")]
mod flash;
mod freed_memory;
mod graphics;
mod harness;
mod hover_glow;
mod hud_bridge;
mod hud_toggle;
#[cfg(feature = "flash_hud")]
mod launcher;
#[cfg(feature = "flash_hud")]
mod look_choice;
mod map_givers;
mod menu_focus;
mod object_glow;
mod object_scripts;
mod perf;
#[cfg(feature = "flash_hud")]
mod picker_dock;
mod piece_loading;
mod save_menu;
mod scene_ahead;
mod scene_setup;
mod sit;
mod stall_probe;
#[cfg(feature = "flash_hud")]
mod taxi;
mod travel;
mod ui_sound;
mod window_brand;

#[global_allocator]
static ALLOCATOR: alloc_probe::Allocator = alloc_probe::Allocator;

pub(crate) use area_stream::*;
pub(crate) use armory::*;
pub(crate) use combat_input::*;
pub(crate) use config::*;
pub(crate) use harness::*;
pub(crate) use hud_bridge::*;
pub(crate) use openhero_state::*;
pub(crate) use perf::*;
pub(crate) use scene_setup::*;

/// Keeps Windows from replacing the window with its greyed "Not
/// Responding" ghost while an area builds. The build runs on the main
/// thread for several seconds, and Windows ghosts a window that has not
/// taken its messages for five; with ghosting off, the loading screen
/// stays up until the area is ready. (`DisableProcessWindowsGhosting`,
/// user32, process-wide.)
#[cfg(windows)]
fn keep_window_during_builds() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn DisableProcessWindowsGhosting();
    }
    // SAFETY: takes no arguments, returns nothing, and only changes how
    // the window manager treats this process's windows.
    unsafe { DisableProcessWindowsGhosting() };
}

fn register_openhero_hooks() {
    openhero_state::register_hooks(openhero_state::OpenHeroHooks {
        save_quests: story::save_quests,
        current_toon: story::current_toon,
        task_line: story::task_line,
        report_mission_changes: combat_input::report_mission_changes,
        settings_camera_components: graphics::settings_camera_components,
        armory_wait_state: |world| {
            let waiting_catalog = world.contains_resource::<CatalogBuild>();
            let waiting_clips = world.contains_resource::<ClipsBuild>();
            let waiting_arm = world.contains_resource::<ArmBuild>();
            let waiting_arm_ready = world.contains_resource::<viewer::SharedInstall>()
                && !world.contains_resource::<ArmReady>()
                && !world.contains_resource::<armory::Armory>();
            (
                waiting_catalog,
                waiting_clips,
                waiting_arm,
                waiting_arm_ready,
            )
        },
        inventory_items: |world| {
            let mut equipped = Vec::new();
            let mut inventory = Vec::new();
            #[cfg(feature = "flash_hud")]
            if let Some(inv) = world.get_resource::<flash::inventory_ui::PlayerInventory>() {
                for slot in inv.equipped.iter().flatten() {
                    if let Some(rec) = inv.item_records.get(&slot.id) {
                        equipped.push(rec.clone());
                        inventory.push(rec.clone());
                    }
                    if !slot.name.is_empty() {
                        equipped.push(slot.name.clone());
                        inventory.push(slot.name.clone());
                    }
                }
                for slot in inv.bag.iter().flatten() {
                    if let Some(rec) = inv.item_records.get(&slot.id) {
                        inventory.push(rec.clone());
                    }
                    if !slot.name.is_empty() {
                        inventory.push(slot.name.clone());
                    }
                }
            }
            let _ = world;
            (equipped, inventory)
        },
        begin_story: story::begin_story,
        run_on_interact: object_scripts::run_on_interact,
        run_on_use: object_scripts::run_on_use,
        use_taxi_pad: |_pos| {
            #[cfg(feature = "flash_hud")]
            taxi::use_pad(_pos);
        },
        complete_mission_reward: story::complete_mission_reward,
        grant_for_kill: experience::grant_for_kill,
        charselect_lens: || {
            #[cfg(feature = "flash_hud")]
            {
                charselect::lens()
            }
            #[cfg(not(feature = "flash_hud"))]
            {
                0.75
            }
        },
        aura_slot_id: hud_bridge::aura_slot_id,
        refusal_message: hud_bridge::refusal_message,
        set_proc_abilities_from_kit: |kit| {
            if let Ok(mut p) = hud_bridge::PROC_ABILITIES.lock() {
                *p = swtor_world::auras::proc_abilities(kit);
            }
        },
        set_player_interrupt: |interrupt| {
            if let Ok(mut i) = hud_bridge::PLAYER_INTERRUPT.lock() {
                *i = interrupt;
            }
        },
        set_style: config::set_style,
        save_gameplay: config::save_gameplay,
        save_profiles: config::save_profiles,
        has_pending_intro: story::has_pending_intro,
        quests_path: story::quests_path,
        reopen_intro: story::reopen_intro,
        scripted_press: |_key| {
            #[cfg(feature = "flash_hud")]
            {
                flash::input::SCRIPTED_KEYS
                    .lock()
                    .is_ok_and(|mut k| k.remove(&_key))
            }
            #[cfg(not(feature = "flash_hud"))]
            {
                false
            }
        },
        grant_bag_items: |_commands, _fqns| {
            #[cfg(feature = "flash_hud")]
            _commands.queue(move |world: &mut bevy::ecs::world::World| {
                let install = world
                    .get_resource::<viewer::SharedInstall>()
                    .map(|s| s.0.clone());
                let catalog = world
                    .get_resource::<viewer::SharedCatalog>()
                    .map(|c| c.0.clone());
                let (Some(install), Some(catalog)) = (install, catalog) else {
                    return;
                };
                if let Some(mut inv) =
                    world.get_resource_mut::<flash::inventory_ui::PlayerInventory>()
                {
                    for fqn in _fqns {
                        let _ = combat_flash::put_in_bag(&mut inv, &install, &catalog, &fqn);
                    }
                }
            });
        },
        open_mailbox_hud: |_commands, _inbox| {
            #[cfg(feature = "flash_hud")]
            _commands.queue(move |world: &mut bevy::ecs::world::World| {
                if let Some(ov) = world.get_resource::<flash::Overlay>() {
                    combat_flash::push_mail_hud_sync(&ov.thread, &_inbox, Some(true));
                }
            });
        },
        request_hud_layout: |_commands, _profile| {
            #[cfg(feature = "flash_hud")]
            _commands.insert_resource(flash::LayoutRequest(_profile));
        },
        request_hud_scale: |_commands, _scale| {
            #[cfg(feature = "flash_hud")]
            _commands.insert_resource(flash::ScaleRequest(_scale));
        },
        flash_hud_compiled: cfg!(feature = "flash_hud"),
    });
}

fn main() {
    freed_memory::start();
    register_openhero_hooks();
    alloc_probe::init();
    #[cfg(windows)]
    keep_window_during_builds();
    viewer::setup::apply_saved_game_dir();
    viewer::display::use_game_mode_scale();
    if let Some(dir) = input::settings_dir()
        && let Err(error) = swtor_world::save::migrate_legacy_saves(&dir)
    {
        eprintln!("save migration failed: {error}");
    }
    // The setup screen asks for the game's folder. It opens when asked for,
    // and on a run that needs the game's files but cannot find them.
    let no_install = tor_vfs::Install::find().is_none();
    if no_install {
        eprintln!("No SWTOR install was found, so the setup screen opens.");
    }
    if no_install || std::env::args().any(|arg| arg == "--setup") {
        let mut app = App::new();
        insert_dlss_project_id(&mut app);
        app.add_plugins(DefaultPlugins.set(render_plugin()).set(WindowPlugin {
            primary_window: Some(Window {
                title: "OpenHero setup".into(),
                resolution: (760, 420).into(),
                resize_constraints: viewer::display::window_limits(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins(viewer::setup::SetupPlugin)
        .run();
        if viewer::setup::finished() {
            let error = viewer::setup::restart();
            eprintln!("could not restart OpenHero: {error}");
        }
        return;
    }

    // The launcher starts the game as a program of its own.
    #[cfg(feature = "flash_hud")]
    if std::env::args().any(|arg| arg == launcher::FLAG) {
        launcher::run();
        return;
    }

    // The picture the first loading screen shows is decoded meanwhile.
    loading_screen::read_boot();
    // Before anything reads the environment: a plain run opens on
    // character select, standing the last played character on their ship.
    #[cfg(feature = "flash_hud")]
    charselect::prepare();
    ship_demo();
    apply_defaults();
    let shot = viewer::run_env::var("OPENHERO_SHOT").ok();
    let cmds = console_commands();
    let player_run = viewer::crash::PlayerRun::of(shot.is_some() || cmds.is_some());
    viewer::crash::dialog_on_lost_device(player_run);
    let run_folder = viewer::crash::make_run_folder();
    if let Some(folder) = &run_folder {
        viewer::crash::start_run_log(folder);
        viewer::crash::install_hook(folder.clone(), viewer::crash::facts());
        viewer::crash::install_signal_handlers(folder);
        if player_run.0 {
            viewer::crash::mark(folder, viewer::crash::PLAYER);
            viewer::crash::start_watchdog(folder.clone());
            if let Some(runs) = viewer::crash::runs_dir() {
                if let Some(previous) = viewer::crash::unexpected_end(&runs, folder) {
                    viewer::crash::mark(&previous, viewer::crash::SEEN);
                    if viewer::crash::lost_device_in(&previous) {
                        eprintln!(
                            "note: previous run ended after a graphics driver reset ({})",
                            previous.display()
                        );
                    } else {
                        eprintln!(
                            "note: previous run ended unexpectedly ({})",
                            previous.display()
                        );
                    }
                    let crash_file = previous.join(viewer::crash::CRASH);
                    if crash_file.exists() {
                        eprintln!("  crash report: {}", crash_file.display());
                    }
                    let hang_file = previous.join(viewer::crash::HANG);
                    if hang_file.exists() {
                        eprintln!("  freeze report: {}", hang_file.display());
                    }
                    let log_file = previous.join(viewer::crash::LOG);
                    if log_file.exists() {
                        eprintln!("  run log: {}", log_file.display());
                    }
                }
                viewer::crash::prune(&runs, 10);
            }
        }
    }

    let reset_display = std::env::args().any(|arg| arg == "--reset-display");
    let (mut display_cfg, display_reset) = viewer::display::Display::load(reset_display);
    if std::env::var("OPENHERO_NO_VSYNC").is_ok_and(|v| v == "1") {
        display_cfg.vsync = false;
    }
    if let Some(reset) = &display_reset {
        eprintln!("note: {}", reset.notice());
    }
    let window_resolution = display_cfg.size.map_or(
        (play::camera::WINDOW_WIDTH, play::camera::WINDOW_HEIGHT),
        |s| (s.x, s.y),
    );

    let mut app = App::new();
    insert_dlss_project_id(&mut app);
    // The loading screen's workers run on the async compute pool below the
    // frame's own threads: at the same priority they took the cores from the
    // render and frame systems, and loading-screen frames ran 100-400 ms.
    let task_pools = {
        let mut options = bevy::app::TaskPoolOptions::default();
        options.async_compute.on_thread_spawn =
            Some(std::sync::Arc::new(tor_vfs::priority::background));
        bevy::app::TaskPoolPlugin {
            task_pool_options: options,
        }
    };
    app.add_plugins(
        DefaultPlugins
            .set(render_plugin())
            .set(bevy::log::LogPlugin {
                custom_layer: audio_log::layers,
                ..default()
            })
            .set(task_pools)
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: window_brand::title().into(),
                    // The shape the occlusion pass judges from as well: `ASPECT`
                    // says how wide over tall, so the window and the report agree.
                    resolution: window_resolution.into(),
                    mode: display_cfg.window_mode(),
                    present_mode: display_cfg.present_mode(),
                    desired_maximum_frame_latency: display_cfg.desired_maximum_frame_latency(),
                    resize_constraints: viewer::display::window_limits(),
                    ..default()
                }),
                ..default()
            }),
    )
    .insert_resource(player_run)
    .insert_resource(display_cfg)
    .add_plugins(window_brand::WindowBrandPlugin)
    .add_plugins(menu_focus::MenuFocusPlugin)
    .add_plugins(viewer::crash::DeviceLostPlugin)
    .add_plugins(stall_probe::StallProbePlugin)
    .add_plugins(viewer::blit_warmup::BlitWarmupPlugin)
    .add_plugins(viewer::shader_threads::ShaderThreadsPlugin)
    .add_plugins(viewer::piece_ready::PieceReadyPlugin)
    .add_plugins(viewer::piece_watch::PieceWatchPlugin)
    .add_plugins(viewer::look_swap::LookSwapPlugin)
    .add_plugins(piece_loading::PieceLoadingPlugin)
    .add_plugins(viewer::display::DisplayPlugin)
    .add_plugins(viewer::touch::TouchClickPlugin)
    .add_plugins(viewer::swtor_bloom::SwtorBloomPlugin)
    .add_plugins(viewer::fsr::Fsr1Plugin)
    .add_plugins(viewer::gpu_time::GpuTimePlugin)
    .add_plugins(dynamic_resolution::DynamicResolutionPlugin)
    .add_plugins(viewer::swtor_ssao::SwtorSsaoPlugin)
    .add_plugins(viewer::swtor_dof::SwtorDofPlugin)
    .add_plugins(viewer::colorcube::ColorCubePlugin)
    .add_plugins(viewer::uber::UberPlugin)
    .add_plugins(viewer::eye::EyePlugin)
    .add_plugins(viewer::skin::SkinPlugin)
    .add_plugins(viewer::hair::HairPlugin)
    .add_plugins(viewer::garment::GarmentPlugin)
    .add_plugins(viewer::garment_scrolling::GarmentScrollingPlugin)
    .add_plugins(viewer::creature::CreaturePlugin)
    .add_plugins(viewer::uber_hueable::UberHueablePlugin)
    .add_plugins(viewer::atlas_char::AtlasCharPlugin)
    .add_plugins(viewer::glass::GlassPlugin)
    .add_plugins(viewer::ice::IcePlugin)
    .add_plugins(viewer::skydome::SkydomePlugin)
    .add_plugins(viewer::opacity_fade::OpacityFadePlugin)
    .add_plugins(viewer::water::WaterPlugin)
    .add_plugins(viewer::hologram::HologramPlugin)
    .add_plugins(viewer::animated_uv::AnimatedUvPlugin)
    .add_plugins(viewer::animated_vfx::AnimatedVfxPlugin)
    .add_plugins(viewer::force_ghost::ForceGhostPlugin)
    .add_plugins(viewer::terrain_hms::HmsTerrainPlugin)
    .add_plugins(viewer::terrain_splat::TerrainSplatPlugin)
    .add_plugins(viewer::vegetation::VegetationPlugin)
    .add_plugins(viewer::grass::GrassPlugin)
    .add_plugins(viewer::tune::TuningPlugin)
    .add_plugins(StagesPlugin)
    .add_plugins(viewer::drawn::DrawnFramesPlugin)
    .add_plugins(viewer::image_uploads::ImageUploadsPlugin)
    .add_plugins(LightingPlugin)
    .add_plugins(MusicPlugin)
    .add_plugins(BodiesPlugin)
    .add_plugins(viewer_fx::FxPlugin)
    .add_plugins(TalkPlugin)
    .add_plugins(HudPlugin)
    .add_plugins(portrait::PortraitPlugin)
    .add_systems(
        Update,
        light_focus.in_set(Stage::Lighting).before(LightingSet),
    )
    .add_systems(
        Update,
        area_stream::sky_light::tint_sky_ramps
            .in_set(Stage::Lighting)
            .after(LightingSet),
    )
    .add_systems(Startup, viewer::crash::refuse_software_adapter)
    .init_resource::<openhero_state::MenuPadGate>()
    .init_resource::<ui_sound::UiSounds>()
    .add_systems(Startup, ui_sound::start_ui_banks)
    .add_systems(Update, ui_sound::finish_ui_banks)
    .add_systems(
        Update,
        (
            ui_sound::play_ui_sounds,
            ui_sound::drive_ui_layers,
            ui_sound::step_ui_fades,
        )
            .chain()
            .in_set(Stage::Audio)
            .after(MusicSet),
    )
    .add_systems(
        Update,
        (
            note_metal_bodies,
            play_fx_sounds,
            drive_fx_layers,
            play_combat_sounds,
            step_fx_sound_fades,
        )
            .chain()
            .in_set(Stage::Audio)
            .after(MusicSet),
    )
    .add_systems(
        Update,
        update_crash_breadcrumbs
            .in_set(Stage::Audio)
            .after(MusicSet)
            .after(lip_sync),
    )
    .add_systems(Update, sync_character_texture_options);
    let game = new_game(shot.is_some());
    // Areas can load before `graphics::sync_graphics` first runs, so the
    // settings textures and prop culling read are set now.
    viewer::set_draw_distance_setting(game.menu.gameplay.graphics.view_distance_metres());
    viewer::set_anisotropy_cap(game.menu.gameplay.graphics.max_anisotropy());
    let shadow_tier = game.menu.gameplay.shadow_quality.min(2) as u32;
    let point_shadow_size = scene_setup::point_shadow_size(shadow_tier);
    // The active Shadow Quality preset controls the resolution of the sun's shadow maps
    // and of the lamps' own ones, and whether the lamps cast shadows (`LampShadowLimit`).
    app.insert_resource(bevy::light::DirectionalLightShadowMap {
        size: game.menu.gameplay.graphics.shadow_map_size(),
    })
    .insert_resource(bevy::pbr::SpotLightShadowMap {
        size: viewer_lighting::spot_shadow_size(
            game.menu.gameplay.graphics.shadow_map_size(),
            game.menu.gameplay.graphics.shadow_cascades(),
        ),
    })
    .insert_resource(bevy::light::PointLightShadowMap {
        size: point_shadow_size,
    })
    .insert_resource(viewer_lighting::LampShadowLimit(Some(
        game.menu.gameplay.lamp_shadows(),
    )))
    .insert_resource(viewer_lighting::LitLampLimit(
        game.menu.gameplay.graphics.lit_lamps(),
    ))
    .insert_resource(viewer_lighting::ShadowQualityTier(shadow_tier))
    .insert_resource(viewer_lighting::SmoothShadowEdges(
        game.menu.gameplay.graphics.smooth_shadows,
    ))
    .insert_resource(Time::<Fixed>::from_hz(1000.0 / sim::TICK as f64))
    .insert_resource(ClearColor(Color::srgba(0.03, 0.05, 0.09, 0.0)))
    .insert_resource(game)
    .add_systems(Startup, creator::ask_at_start)
    .init_resource::<openhero_state::FlashInputState>()
    .init_resource::<Walk>()
    .init_resource::<area_switch::AreaGeneration>()
    .init_resource::<companions::ActiveCompanion>()
    .init_resource::<QuestIndex>()
    .insert_resource({
        let mut ps = openhero_state::phases::PhaseState::default();
        if let Ok(csv) = viewer::run_env::var("OPENHERO_EVENTS") {
            ps.0.seed_world_events(&csv);
        }
        ps
    })
    .init_resource::<openhero_state::phases::PhasedPlaceables>()
    .init_resource::<story::StoryIndex>()
    .init_resource::<mission_markers::MissionMarkers>()
    .init_resource::<map_givers::MissionGivers>()
    .init_resource::<StartupClock>()
    // Start-up builds only the camera and the HUD, then opens the area
    // picker or starts loading what the run asked for. The area's own
    // start-up work runs in `AreaStartup` once the loading screen is up.
    .add_systems(Startup, (setup_base, story::choose_start).chain())
    .add_systems(PreStartup, note_dlss_support)
    .add_systems(
        Update,
        (
            story::story_start_progress,
            scene_setup::sync_shadow_settings,
            graphics::sync_graphics,
            graphics::sync_upscaler,
        ),
    )
    // After every lighting system has chosen its shadow casters.
    .add_systems(
        PostUpdate,
        graphics::force_shadows_off
            .before(bevy::light::SimulationLightSystems::CheckLightVisibility),
    )
    .add_systems(Update, area_switch::cycle_for_testing)
    .add_systems(Update, area_exits::travel_when_asked)
    .add_systems(
        Update,
        (
            elevators::open,
            elevators::choose,
            elevators::run,
            viewer_combat::script_requests::consume_hydra_commands,
            area_stream::consume_hydra_movement_and_visibility,
            area_stream::move_points::return_hidden_to_places,
            area_stream::move_points::note_where_npcs_stand,
        )
            .chain(),
    )
    .add_systems(
        AreaStartup,
        (
            perf_mark::<0>,
            load_animations,
            perf_mark::<1>,
            load_area_play,
            arm,
            perf_mark::<2>,
            story::prepare_missions,
            perf_mark::<3>,
            setup,
            perf_mark::<4>,
            show_model,
            perf_mark::<5>,
            start_spawner_walk,
        )
            .chain(),
    )
    // The area's start-up work runs first in the loading stage, then the
    // area build, then the system that takes the loading screen away. The
    // start-up work has the whole world to itself while it runs, so its
    // order against Bevy's own systems does not matter.
    .add_systems(
        Update,
        run_area_startup
            .in_set(Stage::Loading)
            .before(show_area)
            .ambiguous_with_all(),
    )
    .add_systems(
        Update,
        reveal_area
            .in_set(Stage::Loading)
            .after(tick_loading_screen),
    )
    .init_resource::<uploads::StagedUploads>()
    .init_resource::<area_stream::PendingPropMaterials>()
    .init_resource::<area_stream::view_ahead::ViewsAhead>()
    .init_resource::<pop::SimPopCatalogCache>()
    .init_resource::<pop::SimPopArea>()
    .add_systems(
        Update,
        uploads::drain_staged
            .in_set(Stage::Loading)
            .after(tick_loading_screen)
            .before(reveal_area),
    )
    .add_systems(Update, (loading_screen::dress, loading_screen::dress_boot, loading_screen::animate, loading_screen::animate_boot).in_set(Stage::Loading).before(run_area_startup))
    .add_systems(Update, (finish_catalog_build, finish_clips_build, start_arm_build.run_if(arm_build_is_due), finish_arm_build).chain().in_set(Stage::Loading).before(run_area_startup))
    .add_systems(Update, area_stream::start_lighting_prefetch.in_set(Stage::Loading).before(run_area_startup))
    .add_systems(Update, (start_pending_sounds, finish_sounds_build))
    .add_systems(Update, (finish_spawner_walk, finish_look_prefetch, finish_area_geometry).in_set(Stage::Loading).before(show_area))
    .add_systems(
        Update,
        (
            show_area_people.run_if(resource_exists::<AreaPeople>),
            (show_area, show_conversation)
                .chain()
                .run_if(area_build_ready),
            tick_loading_screen,
        )
            .chain()
            .in_set(Stage::Loading),
    )
    .add_systems(
        Update,
        (
            picker,
            spawner::keys,
            combat_flash::sync_flash_input_state,
            read_input,
            click_target,
            creator::update,
            creator::sync_camera_snapshot,
            interact,
            aim,
            ground_aim,
            viewer_combat::tactical::run_clock,
        )
            .chain()
            .in_set(Stage::Input),
    )
    .add_systems(Update, read_talk_ahead.after(interact).in_set(Stage::Input))
    .add_systems(
        Update,
        (
            cast::spawn_conversation_cast,
            cast::debug_cast,
            cast::debug_heights,
            story::follow_conversations,
            story::play_intro,
            story::story_shots,
        )
            .chain()
            .after(interact)
            .in_set(Stage::Input),
    )
    .add_systems(
        Update,
        mission_markers::sync_mission_markers
            .after(story::story_shots)
            .in_set(Stage::Input),
    )
    .add_systems(
        Update,
        map_givers::update_mission_givers
            .after(story::story_shots)
            .in_set(Stage::Input),
    )
    .add_systems(Update, mission_markers::sync_phase_visibility.after(sync))
    .init_resource::<object_glow::ObjectGlow>()
    .add_systems(
        Update,
        (object_glow::choose, object_glow::pulse)
            .chain()
            .after(mission_markers::sync_phase_visibility),
    )
    .init_resource::<area_stream::room_effects::RoomEffects>()
    .add_systems(
        Update,
        (|| charselect::active() || ccs::active())
            .pipe(area_stream::room_effects::run_room_effects)
            .after(mission_markers::sync_phase_visibility),
    )
    .add_systems(
        Update,
        combat_input::tick_placeable_timers.before(mission_markers::sync_phase_visibility),
    )
    .add_systems(
        Update,
        (
            viewer_area::area_stream::object_use::tick_used_objects
                .after(sync)
                .after(combat_input::tick_placeable_timers)
                .before(mission_markers::sync_phase_visibility),
            viewer_area::area_stream::object_use::sync_solid_pieces
                .after(mission_markers::sync_phase_visibility),
            viewer_area::area_stream::hide_phased_out_doors
                .after(sync)
                .after(mission_markers::sync_phase_visibility),
        ),
    )
    .add_systems(Update, area_triggers::walk_into_triggers.after(sync))
    .add_systems(
        PostUpdate,
        hud_toggle::hide_hud
            .after(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
    )
    .add_systems(
        PostUpdate,
        mission_markers::face_mission_markers
            .after(bevy::transform::TransformSystems::Propagate),
    )
    .add_systems(
        PostUpdate,
        grass::hide_faded.before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
    )
    .add_systems(
        PostUpdate,
        viewer_area::occluder_walls::hide_behind_walls
            .after(bevy::camera::visibility::VisibilitySystems::CheckVisibility)
            .before(bevy::light::SimulationLightSystems::CheckLightVisibility),
    )
    .add_systems(Update, sync.in_set(Stage::World))
    // The scenes that characters stage, before the bodies and the effects.
    .init_resource::<viewer_combat::staged_show::StagedShows>()
    .add_systems(
        Update,
        viewer_combat::staged_show::play_shows
            .before(sync)
            .in_set(Stage::World)
            .run_if(not(resource_exists::<AreaLoad>))
            .run_if(not(resource_exists::<Picking>)),
    )
    .add_systems(
        Update,
        combat_input::update_interact_target
            .after(Stage::World)
            .before(Stage::Hud),
    )
    .add_systems(Update, graphics::sync_depth_of_field.after(sync))
    .add_systems(
        Update,
        (
            stream_prop_chunks,
            occlude,
            view_ahead::look_ahead,
            drain_pending_prop_materials.run_if(has_pending_prop_materials),
        )
            .chain()
            .after(sync)
            .in_set(Stage::World),
    )
    .add_systems(
        Update,
        (
            update_terrain_lod,
            grass::stream,
            (move_on_paths, move_platforms),
            step_npc_patrols,
            (hold_back_loading_in_play, stream_area_npcs).chain(),
            pop::update_sim_pop,
            pop::step_crowd_ambient.after(step_npc_patrols),
            pop::step_pop_combat.after(step_npc_patrols),
            assign_npc_room_lighting,
            track_npc_rooms.after(assign_npc_room_lighting),
            armory::wake_mission_targets,
            armory::arm_area_enemies,
            companions::sync_summoned_companion,
            combat_input::mission_objects_usable,
            combat_input::hide_destroyed,
        )
            .after(sync)
            .in_set(Stage::World),
    )
    .add_systems(
        Update,
        combat_input::show_block_contacts.after(viewer_bodies::animate_skinned_bodies),
    )
    // The characters and the camera stand where this frame draws them by then.
    .add_systems(
        Update,
        grass::bend.after(Stage::World).before(Stage::Lighting),
    )
    .init_resource::<grass::cuts::GrassCuts>()
    // The lightsabers are where this frame draws them by then.
    .add_systems(
        PostUpdate,
        grass::cuts::cut
            .after(bevy::transform::TransformSystems::Propagate)
            .before(bevy::asset::AssetEventSystems),
    )
    .add_systems(Last, log_hitches.run_if(viewer_bodies::hitch_log))
    .add_systems(Last, perf::record_frame_times.run_if(perf::frame_log_path_set));

    if fps_log_enabled() {
        app.add_systems(Last, perf::log_shadow_casters)
            .add_systems(First, stage_mark_start)
            .add_systems(Update, stage_mark_pre.before(Stage::Window))
            .add_systems(
                Update,
                stage_mark_world.after(Stage::World).before(Stage::Lighting),
            )
            .add_systems(
                Update,
                stage_mark_light.after(Stage::Lighting).before(Stage::Hud),
            )
            .add_systems(
                Update,
                stage_mark_hud.after(Stage::Hud).before(Stage::Animation),
            )
            .add_systems(
                Update,
                stage_mark_anim.after(Stage::Animation).before(Stage::Audio),
            )
            .add_systems(Update, stage_mark_audio.after(Stage::Audio))
            .add_systems(
                PostUpdate,
                stage_mark_post_xform
                    .after(bevy::transform::TransformSystems::Propagate)
                    .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
            )
            .add_systems(
                PostUpdate,
                stage_mark_post_vis
                    .after(bevy::camera::visibility::VisibilitySystems::CheckVisibility)
                    .before(bevy::light::SimulationLightSystems::CheckLightVisibility),
            )
            .add_systems(
                PostUpdate,
                stage_mark_post_light
                    .after(bevy::light::SimulationLightSystems::CheckLightVisibility),
            )
            .add_systems(Last, log_fps);
    }

    app.add_systems(
        Update,
        (
            perf_overlay::toggle_perf_overlay,
            perf_overlay::update_perf_overlay,
        )
            .chain()
            .in_set(Stage::Hud),
    )
    .add_systems(
        Update,
        (spawn_enemy, spawner::remove_enemies)
            .in_set(Stage::World)
            .before(sync),
    )
    .add_systems(
        Update,
        swap_loadout
            .run_if(loadout_can_change)
            // A class story is read before its area starts to load.
            .run_if(not(resource_exists::<story::StoryStart>))
            .in_set(Stage::World)
            .before(sync),
    )
    .add_systems(
        Update,
        (experience::load_toon_progress, follow_player_level)
            .chain()
            .in_set(Stage::World)
            .before(sync),
    )
    .add_systems(
        Update,
        swap_player_model
            .run_if(resource_exists::<PlayerModelRequest>)
            .in_set(Stage::World)
            .before(sync),
    )
    .add_systems(
        Update,
        restart_test_area
            .run_if(resource_exists::<TestAreaRequest>)
            .in_set(Stage::World)
            .before(sync),
    )
    .add_systems(
        Update,
        story::restart_into_story
            .run_if(resource_exists::<story::StoryTestRequest>)
            .in_set(Stage::World)
            .before(sync),
    )
    .add_systems(Startup, cursor_art::setup)
    .add_plugins(hover_glow::HoverGlowPlugin)
    .add_plugins(target_ring::TargetRingPlugin)
    .add_plugins(action_hud::ActionHudPlugin)
    .add_plugins(addon_runtime::AddonRuntimePlugin)
    .add_plugins(loot::LootPlugin)
    .add_systems(
        Update,
        combat_flash::take_without_hud
            .in_set(Stage::World)
            .after(sync),
    )
    .add_systems(Update, sit::sit.after(read_input).before(sync))
    .add_systems(
        Update,
        handle_open_picker
            .run_if(resource_exists::<area_stream::OpenPickerRequest>)
            .in_set(Stage::Input),
    )
    .add_systems(
        Update,
        (hud, cursor).chain().in_set(Stage::Hud).after(HudSet),
    )
    .add_systems(
        Update,
        animate_materials
            .in_set(Stage::Animation)
            .after(viewer_fx::fly_bolts),
    )
    .add_systems(
        FixedUpdate,
        step.run_if(not(resource_exists::<AreaLoad>))
            .run_if(not(resource_exists::<Picking>)),
    )
    .add_systems(FixedUpdate, elevators::hold_still.before(step))
    .add_plugins(viewer::state::draw_between_steps)
    .add_systems(
        FixedUpdate,
        (
            viewer_fx::body_marks::note_strikes,
            viewer_fx::bolt_hits::note_results,
            viewer_bodies::dismember::note_kills,
            action_hud::note_events,
        )
            .after(step),
    );
    #[cfg(feature = "flash_hud")]
    app.add_systems(
        FixedUpdate,
        flash::unit_frames::data::note_cast_ends
            .after(step)
            .run_if(resource_exists::<flash::unit_frames::data::UnitFrameData>),
    );
    #[cfg(feature = "flash_hud")]
    app.add_plugins(flash::FlashHudPlugin)
        .add_plugins(look_choice::LookChoicePlugin)
        .configure_sets(Update, flash::FlashSet.in_set(Stage::Hud).after(hud))
        .init_resource::<charselect::CharSelect>()
        .add_systems(
            Update,
            (
                charselect::feed,
                charselect::act,
                charselect::shot,
                charselect::script,
            )
                .chain()
                .in_set(Stage::Hud),
        )
        .add_systems(
            Update,
            charselect::tell_armory_who_plays
                .run_if(arm_build_is_due)
                .in_set(Stage::Loading)
                .after(finish_catalog_build)
                .before(start_arm_build),
        )
        .init_resource::<ccs_ui::CcsUiState>()
        .init_resource::<ccs_ui::CcsIconCache>()
        .add_systems(
            Update,
            (
                ccs::open,
                ccs::act,
                ccs_ui::handle_input,
                ccs_ui::sync_ui,
                ccs_ui::update_customize,
                ccs_ui::update_sliders,
                ccs::script,
            )
                .chain()
                .in_set(Stage::Hud),
        )
        .add_systems(Update, ccs::read_ahead.in_set(Stage::Loading))
        .add_systems(Update, ccs::film.before(sync))
        .add_systems(Update, ccs::preview.before(sync))
        // The creator's keys come first. The Escape that ends the crawl then
        // finds the crawl still running there, and does not leave the creator.
        .add_systems(Update, ccs::crawl.after(ccs_ui::sync_ui))
        .init_resource::<taxi::Taxis>()
        .init_resource::<travel::QuickTravel>()
        .init_resource::<save_menu::SaveMenuState>()
        .init_resource::<picker_dock::PickerDockState>()
        .add_systems(Startup, save_menu::setup_ui)
        .add_systems(
            Update,
            (travel::track, travel::run_channel)
                .chain()
                .after(flash::FlashSet),
        )
        .add_systems(Update, save_menu::update_ui.after(flash::FlashSet))
        .add_systems(Update, picker_dock::update_docks.after(flash::FlashSet))
        .add_systems(
            Update,
            (taxi::track, taxi::open, taxi::choose)
                .chain()
                .after(flash::FlashSet),
        )
        .add_systems(FixedUpdate, taxi::fly.after(step))
        .init_resource::<viewer_bodies::own_body::OwnSeat>()
        .add_systems(Update, (taxi::speeder, taxi::seat).chain().before(sync))
        .add_systems(Update, taxi::lean.after(sync))
        .add_systems(Update, taxi::notice)
        .add_systems(Update, taxi::leave)
        .add_systems(Update, charselect::hold_still.before(sync))
        .add_systems(Update, charselect::theme.before(MusicSet))
        .add_systems(Update, charselect::autosave)
        .add_systems(Update, charselect::room_effects)
        .add_systems(Update, charselect::logout_after)
        .add_systems(
            Update,
            charselect::back_to_select.run_if(resource_exists::<charselect::BackToSelect>),
        )
        .init_resource::<charselect::ahead::Ahead>()
        .add_systems(
            Update,
            (charselect::ahead::make_ready, charselect::ahead::change)
                .chain()
                .in_set(Stage::World)
                .before(swap_player_model)
                .before(sync),
        )
        // The props are chosen for where the camera is now.
        .add_systems(
            Update,
            charselect::frame
                .after(sync)
                .before(stream_prop_chunks)
                .in_set(Stage::World),
        )
        .init_resource::<scene_ahead::SceneAhead>()
        .add_systems(
            Update,
            scene_ahead::name_next_shots
                .after(sync)
                .before(stream_prop_chunks)
                .in_set(Stage::World),
        )
        .add_systems(Update, mission_markers::arrive_on_pages.after(sync))
        .add_systems(
            Update,
            first_mission::offer_first_mission
                .after(story::story_shots)
                .before(map_givers::update_mission_givers)
                .in_set(Stage::Input),
        )
        .add_systems(
            Update,
            (experience::find_rest_area, experience::rest)
                .chain()
                .after(experience::load_toon_progress)
                .in_set(Stage::World)
                .before(sync),
        );
    #[cfg(target_os = "linux")]
    app.add_systems(
        Update,
        graphics::finish_dlss_shutdown.before(graphics::sync_upscaler),
    );
    #[cfg(unix)]
    if let Some(socket_path) = control::socket_path_from_env() {
        app.add_plugins(control::ControlPlugin { socket_path });
    }
    if fps_log_enabled() {
        app.add_plugins(perf::RenderWorkPlugin);
    }
    // `OPENHERO_RENDER_STATS=1`: Bevy's per-pass render timings (CPU and
    // GPU) and a count of what the frame draws, every five seconds, to see
    // where frame time goes and how well props batch.
    if std::env::var("OPENHERO_RENDER_STATS").is_ok_and(|v| v == "1") {
        app.add_plugins((
            bevy::render::diagnostic::RenderDiagnosticsPlugin,
            bevy::diagnostic::FrameTimeDiagnosticsPlugin::default(),
            bevy::diagnostic::LogDiagnosticsPlugin {
                wait_duration: std::time::Duration::from_secs(5),
                ..default()
            },
        ))
        .add_plugins((BatchSetLogPlugin, perf::MaterialChangeLogPlugin))
        .add_systems(Last, log_draw_stats);
    }
    #[cfg(not(feature = "flash_hud"))]
    app.add_systems(Update, area_exits::note_no_galaxy_map);
    // `OPENHERO_TALK_PICKS` answers conversations in any run with no one at
    // the window (a story run's intro too), not only a screenshot run's.
    if shot.is_none() && std::env::var_os("OPENHERO_TALK_PICKS").is_some() {
        app.add_systems(Update, shot_talk.in_set(Stage::Audio).before(speak));
    }
    if let Some(path) = shot {
        let at = viewer::run_env::var("OPENHERO_SHOT_FRAME")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(420);
        app.insert_resource(Shot {
            path,
            frame: 0,
            at,
            started: None,
        })
        .add_systems(
            Update,
            scripted
                .in_set(Stage::Input)
                .after(creator::update)
                .before(interact),
        )
        .add_systems(Update, shot_camera.in_set(Stage::World).after(occlude))
        .add_systems(Update, shot_talk.in_set(Stage::Audio).before(speak));
    }
    if std::env::args().any(|a| a == "--demo")
        || viewer::run_env::var("OPENHERO_DEMO").is_ok_and(|v| v == "1")
    {
        app.init_resource::<Demo>().add_systems(
            Update,
            demo.in_set(Stage::Input).after(picker).before(read_input),
        );
    }
    if let Some(commands) = cmds {
        app.insert_resource(console::RunFolder(console_run_folder()))
            .insert_resource(console::CaptureTarget::PrimaryWindow)
            .init_resource::<ConsoleCamera>()
            .add_plugins(console::ConsolePlugin { commands })
            .add_systems(Update, sync_console_state.before(console::ConsoleQueue))
            .add_systems(
                Update,
                apply_console_requests
                    .after(film)
                    .after(sync)
                    .after(console::ConsoleQueue),
            );
    }
    if let Some(reset) = display_reset {
        app.insert_resource(reset);
    }
    viewer::crash::end_even_if_stuck(&mut app, run_folder.clone());
    app.run();
    viewer::crash::stop_watchdog();
    if let Some(folder) = &run_folder {
        viewer::crash::mark(folder, viewer::crash::ENDED);
    }
}

/// The graphics APIs to look for a card on. Windows prefers Vulkan and uses
/// DirectX 12 where no card supports it: wgpu lists Vulkan's cards first and
/// takes the first of the best kind. `WGPU_BACKEND` overrides it.
fn preferred_backends(
    env_override: Option<bevy::render::settings::Backends>,
    is_windows: bool,
) -> bevy::render::settings::Backends {
    env_override.unwrap_or(if is_windows {
        bevy::render::settings::Backends::VULKAN | bevy::render::settings::Backends::DX12
    } else {
        bevy::render::settings::Backends::all()
    })
}

/// OpenHero's DLSS project id, which NVIDIA's DLSS library asks every
/// program for. Bevy's DLSS start-up reads it, so it must be in the app
/// before `DefaultPlugins`. The id is a random one made for OpenHero.
#[cfg(target_os = "linux")]
fn insert_dlss_project_id(app: &mut App) {
    app.insert_resource(bevy::anti_alias::dlss::DlssProjectId(
        bevy::asset::uuid::Uuid::from_u128(0x53e3f623_2e85_4df8_80b1_c9c80af1c78d),
    ));
}

#[cfg(not(target_os = "linux"))]
fn insert_dlss_project_id(_: &mut App) {}

#[cfg(target_os = "linux")]
use graphics::note_dlss_support;

/// Without DLSS in the build, the DLSS choice always uses FSR 1.0.
#[cfg(not(target_os = "linux"))]
fn note_dlss_support() {
    viewer::fsr::set_dlss_available(false);
}

fn render_plugin() -> bevy::render::RenderPlugin {
    let mut wgpu_settings = bevy::render::settings::WgpuSettings::default();
    wgpu_settings.backends = Some(preferred_backends(
        bevy::render::settings::Backends::from_env(),
        cfg!(target_os = "windows"),
    ));
    // wgpu cuts the memory of textures and models from blocks. Its own sizes of
    // 128 to 256 MB leave more of it unused, and on a computer like the Steam
    // Deck the graphics chip shares the memory with everything else.
    const MB: u64 = 1024 * 1024;
    wgpu_settings.memory_hints = bevy::render::settings::MemoryHints::Manual {
        suballocated_device_memory_block_size: 32 * MB..64 * MB,
    };
    bevy::render::RenderPlugin {
        render_creation: bevy::render::settings::RenderCreation::Automatic(Box::new(wgpu_settings)),
        ..default()
    }
}

#[cfg(test)]
mod backend_tests {
    use super::preferred_backends;
    use bevy::render::settings::Backends;

    #[test]
    fn windows_uses_vulkan_or_dx12_unless_overridden() {
        assert_eq!(
            preferred_backends(None, true),
            Backends::VULKAN | Backends::DX12
        );
        assert_eq!(preferred_backends(None, false), Backends::all());
        assert_eq!(
            preferred_backends(Some(Backends::VULKAN), true),
            Backends::VULKAN
        );
        assert_eq!(
            preferred_backends(Some(Backends::DX12), true),
            Backends::DX12
        );
        assert_eq!(
            preferred_backends(Some(Backends::DX12), false),
            Backends::DX12
        );
    }
}
