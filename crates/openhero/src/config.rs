//! Startup defaults, preset loading, foe placement, and persisted settings.

use super::*;

/// `--demo-ship` (or `OPENHERO_DEMO_SHIP=1`): fills the run's settings from
/// `data/demo/ship.txt`, so milestones 1 and 2 are one command. `--preset
/// <path>` reads another file on its own, which is how a map is loaded by one
/// command (`data/demo/carrick.txt`). Anything the environment already sets is
/// left alone, so a one-off change is a prefix away. A preset that cannot be
/// read stops the run rather than leaving the practice arena in its place,
/// which would look like the demo and not be it.
pub(crate) fn ship_demo() {
    let asked = std::env::args().any(|arg| arg == "--demo-ship" || arg == "--preset")
        || viewer::run_env::var("OPENHERO_DEMO_SHIP").is_ok_and(|value| value == "1");
    if !asked {
        return;
    }
    let path = preset_path();
    let preset = match swtor_world::preset::Preset::read(&path) {
        Ok(preset) => preset,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };
    let count = preset.fillable(|_| false).len();
    eprintln!(
        "preset: {} ({count} setting{}, a variable already set wins)",
        path.display(),
        if count == 1 { "" } else { "s" }
    );
    for (var, value) in preset.fill_environment() {
        eprintln!("  {var}={value}");
    }
    let clips = preset.get("idle_clip").is_some()
        || std::env::var_os("OPENHERO_CLIP").is_some()
        || std::env::var_os("OPENHERO_IDLE_CLIP").is_some();
    if !clips {
        eprintln!(
            "preset: no idle/walk clip in {}; add `idle_clip`/`walk_clip` (a `find:` animation name, a path or a 16-hex hash) to animate the player, the ship's NPCs and the droid's stand-in",
            path.display()
        );
    }
}

/// Fills every setting that neither the environment nor a preset gave from
/// `data/defaults.txt` beside the program. A missing file is not an error:
/// the program then runs with its built-in choices.
pub(crate) fn apply_defaults() {
    let path = swtor_world::preset::beside_program(std::path::PathBuf::from("data/defaults.txt"));
    if !path.exists() {
        eprintln!(
            "defaults: {} is missing; using the built-in choices",
            path.display()
        );
        return;
    }
    match swtor_world::preset::Preset::read(&path) {
        Ok(defaults) => {
            let filled = defaults.fill_environment();
            // A quest step from the defaults only starts missions the log
            // lacks; conversations tell it from one asked for by hand.
            if filled.iter().any(|(var, _)| *var == "OPENHERO_QUEST_STEP") {
                viewer::run_env::set(viewer::run_env::QUEST_STEP_FROM_DEFAULTS, "1");
            }
            eprintln!(
                "defaults: {} ({} setting(s) filled)",
                path.display(),
                filled.len()
            );
        }
        Err(error) => eprintln!("defaults: {error}"),
    }
}

/// The preset to read: `--preset <path>`, else `OPENHERO_PRESET`, else the
/// ship demo's own file beside the repository's `data/demo/`.
pub(crate) fn preset_path() -> std::path::PathBuf {
    let args: Vec<String> = std::env::args().collect();
    let env = std::env::var("OPENHERO_PRESET").ok();
    // A release started from a shortcut finds its preset beside the program.
    swtor_world::preset::beside_program(swtor_world::preset::chosen(
        &args,
        env.as_deref(),
        swtor_world::preset::SHIP,
    ))
}

pub(crate) use openhero_state::{
    FOE_GROUP_GAP, FOE_GROUP_SIZE, FOE_LOOKS_MELEE, FOE_LOOKS_RANGED, foe_label, group_spots,
    place_foes, probe_walk, walkable_spots,
};

/// The record or weapon preset key the player carries for each loadout.
/// Prefixed keys (`dual:...`, `staff:red`, `staff:blue`, `cannon`, `sniper`)
/// are resolved in `viewer_bodies` so every class and subclass equips its
/// matching single, dual, double-bladed, cannon, or sniper weapon setup.
pub(crate) fn weapon_record(class: swtor_world::arsenal::ClassKit) -> &'static str {
    use swtor_world::arsenal::Weapon;
    match class.weapon {
        Weapon::Lightsaber if class.imperial() => FOE_LOOKS_MELEE[0],
        Weapon::Lightsaber => FOE_LOOKS_MELEE[1],
        Weapon::DualLightsabers if class.imperial() => {
            "dual:npc.location.flashpoint.republic.revan.enemy.prison_sith_warrior"
        }
        Weapon::DualLightsabers => {
            "dual:npc.location.flashpoint.imperial.revan.enemy.foundry_jedi_knight"
        }
        Weapon::DoubleBladedLightsaber if class.imperial() => "staff:red",
        Weapon::DoubleBladedLightsaber => "staff:blue",
        Weapon::BlasterRifle => FOE_LOOKS_RANGED[0],
        Weapon::AssaultCannon => "cannon",
        Weapon::SniperRifle => "sniper",
        Weapon::BlasterPistol => PISTOL_LOOK,
        Weapon::DualBlasterPistols => {
            "dual:npc.location.flashpoint.raid.hutt_palace.enemy.difficulty_1.boss_bounty_hunter_1"
        }
    }
}

/// A record that carries a blaster pistol, for the Bounty Hunter.
pub(crate) const PISTOL_LOOK: &str =
    "npc.location.flashpoint.raid.hutt_palace.enemy.difficulty_1.boss_bounty_hunter_1";



/// Where a combat style's control schemes are saved: keyboard first, pad
/// second. Each style keeps its own.
pub(crate) fn profile_paths(action: bool) -> Option<[std::path::PathBuf; 2]> {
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
pub(crate) fn load_style() -> bool {
    input::settings_dir()
        .and_then(|d| std::fs::read_to_string(d.join("style.txt")).ok())
        .is_some_and(|s| s.trim() == "action")
}

/// The saved control schemes, or the defaults. A broken file is noted and
/// replaced by the default for this run (the file itself is left alone).
pub(crate) fn load_profiles(action: bool, log: &mut Vec<String>) -> Vec<Profile> {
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

pub(crate) fn subtitle_path() -> Option<std::path::PathBuf> {
    Some(input::settings_dir()?.join("subtitles.txt"))
}

/// The saved subtitle placement and look, or the defaults.
pub(crate) fn load_subtitles() -> SubtitleStyle {
    subtitle_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map_or_else(SubtitleStyle::default, |s| SubtitleStyle::from_text(&s))
}

pub(crate) fn save_subtitles(g: &mut Game) {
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

pub(crate) fn save_profiles(g: &mut Game) {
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
    save_gameplay(g);
    save_hud_scale(g.menu.hud_scale);
}

pub(crate) fn hud_scale_path() -> Option<std::path::PathBuf> {
    Some(input::settings_dir()?.join("hud_scale.txt"))
}

pub(crate) fn load_hud_scale() -> f32 {
    if let Ok(v) = std::env::var("OPENHERO_HUD_SCALE")
        && let Ok(s) = v.trim().parse::<f32>()
    {
        return s.clamp(0.5, 1.5);
    }
    hud_scale_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| s.trim().parse::<f32>().ok())
        .map(|s| s.clamp(0.5, 1.5))
        .unwrap_or(0.0)
}

pub(crate) fn save_hud_scale(scale: f32) {
    let Some(path) = hud_scale_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let val = if scale <= 0.0 {
        1.0
    } else {
        scale.clamp(0.5, 1.5)
    };
    let _ = std::fs::write(path, format!("{val:.4}\n"));
}

pub(crate) fn gameplay_path() -> Option<std::path::PathBuf> {
    Some(input::settings_dir()?.join("gameplay.txt"))
}

/// The saved class loadout and cloth physics setting, or the defaults.
/// `OPENHERO_CLOTH_PHYSICS=0` turns cloth physics off for one run, and
/// `OPENHERO_LOADOUT=trooper` picks the loadout for one run.
pub(crate) fn load_gameplay() -> input::options::Gameplay {
    let mut gameplay = gameplay_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map_or_else(input::options::Gameplay::default, |s| {
            input::options::Gameplay::from_text(&s)
        });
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
    // A discipline key picks the advanced class too, such as `watchman`
    // for the Sentinel.
    if let Ok(v) = std::env::var("OPENHERO_DISCIPLINE")
        && let Some(i) = input::options::DISCIPLINES[gameplay.loadout]
            .iter()
            .position(|d| d.key == v)
    {
        gameplay.discipline = i;
    }
    gameplay
}

pub(crate) fn save_gameplay(g: &mut Game) {
    let Some(path) = gameplay_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&path, g.menu.gameplay.to_text()) {
        g.log
            .push(format!("play settings not saved: {}: {e}", path.display()));
    }
}

/// Returns whether the opt-in Require Class Trainer option is enabled.
/// Defaults to `false` (auto-grant abilities on level-up).
pub(crate) fn require_class_trainer() -> bool {
    if let Ok(v) = std::env::var("OPENHERO_REQUIRE_TRAINER") {
        return v == "1" || v.eq_ignore_ascii_case("true");
    }
    input::settings_dir()
        .and_then(|d| std::fs::read_to_string(d.join("require_trainer.txt")).ok())
        .is_some_and(|s| matches!(s.trim(), "1" | "true"))
}

/// Persists the opt-in Require Class Trainer option toggle.
pub(crate) fn set_require_class_trainer(enabled: bool) {
    let Some(dir) = input::settings_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(
        dir.join("require_trainer.txt"),
        if enabled { "1\n" } else { "0\n" },
    );
}

/// Returns the active XP rate multiplier (`1x`, `2x`, or `12x Class Story`).
pub(crate) fn xp_rate_multiplier() -> sim::progression::XpRateMultiplier {
    if let Ok(v) = std::env::var("OPENHERO_XP_RATE") {
        return sim::progression::XpRateMultiplier::parse(&v);
    }
    input::settings_dir()
        .and_then(|d| std::fs::read_to_string(d.join("xp_rate.txt")).ok())
        .map(|s| sim::progression::XpRateMultiplier::parse(&s))
        .unwrap_or_default()
}

/// Persists the active XP rate multiplier option.
pub(crate) fn set_xp_rate_multiplier(rate: sim::progression::XpRateMultiplier) {
    let Some(dir) = input::settings_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("xp_rate.txt"), format!("{}\n", rate.as_str()));
}

/// Switches between SWTOR's own combat and the opt-in action style: the
/// sim's rules, the camera and the controls together.
pub(crate) fn set_style(g: &mut Game, action: bool, persist: bool) {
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
    g.queued.push(Intent::Sprint(false));
    g.queued.push(Intent::HeavyChargeCancel);
    g.repeat.release();
    g.attack_charge.cancel();
    g.action_ground_held = None;
    g.action_camera_shake = 0.0;
    g.action_fov_kick.offset_deg = 0.0;
    g.action_soft_aim_yaw = None;
    g.action_reticle_pulse = 0.0;
    if !action {
        g.soft.focus = None;
        g.soft.locked = false;
        g.action_telegraphs.clear();
    }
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

pub(crate) fn alt_companions_enabled() -> bool {
    std::env::var("OPENHERO_ALT_COMPANIONS").is_ok_and(|v| v == "1")
}

pub(crate) fn open_combat_log_if_enabled() -> Option<std::fs::File> {
    if !std::env::var("OPENHERO_COMBAT_LOG").is_ok_and(|v| v == "1") {
        return None;
    }
    let dir = std::path::PathBuf::from("CombatLogs");
    let _ = std::fs::create_dir_all(&dir);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    std::fs::File::create(dir.join(format!("combat_{ts}.txt"))).ok()
}

pub(crate) fn new_game(scripted: bool) -> Game {
    let mut log = vec![];
    let action =
        load_style() || (scripted && std::env::var("OPENHERO_SHOT_ACTION").is_ok_and(|v| v == "1"));
    let (mut world, rotation) = demo_world();
    world.rules.action = action;
    if scripted {
        // Start beside a target so the scripted fight has something to hit.
        world.units[0].position = [0, 550, 0];
    }
    // Where the way back puts the player after a defeat, until an area
    // names its own entrance.
    let return_to = world
        .units
        .iter()
        .find(|u| u.id == PLAYER)
        .map_or([0, 0, 0], |u| u.position);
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
        // The sim measures in centimetres: a 30 m reach, 0.8 m width (40 cm radius), 1.9 m height.
        soft: {
            let mut s = Soft::default();
            s.range = 3_000.0;
            s.capsule_radius = 40.0;
            s.capsule_height = 190.0;
            s
        },
        repeat: Repeater::default(),
        queue: Queue::default(),
        queued: vec![],
        movement: (0.0, 0.0),
        frame: Frame::default(),
        facing: 0.0,
        sprinting: false,
        walking: false,
        holster: false,
        sit: false,
        talk_left: false,
        talk_tail: Vec::new(),
        escape: false,
        autorun: false,
        focus_target: None,
        camera_height: play::camera::HeightSmoother::default(),
        camera_boom: play::camera::BoomState::default(),
        hover: None,
        interactables: vec![],
        interact_channel: None,
        combat_log_file: open_combat_log_if_enabled(),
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
        zoom_target: Rig::default().distance,
        body_yaw: 0.0,
        loco_bearing: 0.0,
        npcs: vec![],
        foe_names: std::collections::HashMap::new(),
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
        player_level: 1,
        player_xp: 0,
        player_xp_needed: 0,
        player_rested_xp: 0,
        player_is_resting: false,
        progress_toon: None,
        used_object: None,
        destroyed_objects: Default::default(),
        destroyed_spots: vec![],
        stats_level: 0,
        foe_levels: std::collections::HashMap::new(),
        foe_toughness: std::collections::HashMap::new(),
        player_weapons: None,
        bar: DEMO_SLOTS.iter().map(|n| ability(n)).collect(),
        bar_keys: Vec::new(),
        hud_pointer: false,
        hud_clicks: Vec::new(),
        hud_cancel_effects: Vec::new(),
        basic: ability(BASIC_ATTACK),
        ground_aim: None,
        ground_point: None,
        ground_last_press: None,
        interact: false,
        creating: false,
        flash_hud: false,
        flash_prefs_open: false,
        flash_window_open: false,
        menu: Menu {
            action_style: action,
            subtitle: load_subtitles(),
            gameplay: load_gameplay(),
            hud_scale: load_hud_scale(),
            ..Menu::default()
        },
        attack_charge: play::attack::AttackCharge::default(),
        action_bars: play::bar::ActionBars::default(),
        action_bar_pool: Vec::new(),
        action_fov_kick: play::camera::FovKick::default(),
        action_camera_shake: 0.0,
        action_camera_shake_phase: 0.0,
        action_hitstop_secs: 0.0,
        action_reticle_pulse: 0.0,
        action_soft_aim_yaw: None,
        action_weapon_drawn: false,
        action_double_tap: viewer::DoubleTapDodge::default(),
        action_ground_held: None,
        action_telegraphs: Vec::new(),
        action_suspicious_until: 0,
    }
}
