//! Startup defaults, preset loading, foe placement, and persisted settings.

use super::*;
use viewer::options::CombatStyle;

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

/// Where a combat style's control schemes are saved: keyboard first, pad
/// second. Each style keeps its own.
pub(crate) fn profile_paths(style: CombatStyle) -> Option<[std::path::PathBuf; 2]> {
    let dir = input::settings_dir()?;
    Some(style.profile_files().map(|f| dir.join(f)))
}

/// The saved control schemes, or the defaults. A broken file is noted and
/// replaced by the default for this run (the file itself is left alone).
pub(crate) fn load_profiles(style: CombatStyle, log: &mut Vec<String>) -> Vec<Profile> {
    let (keys, pad) = viewer::options::defaults(style);
    let defaults = [keys, pad];
    let Some(paths) = profile_paths(style) else {
        return defaults.to_vec();
    };
    paths
        .iter()
        .zip(defaults)
        .map(|(path, d)| {
            let (mut p, warning) = Profile::load_or(path, d);
            if let Some(w) = warning {
                log.push(format!("controls: {w}"));
            }
            if style == CombatStyle::Action
                && p.migrate_action()
                && let Err(e) = p.save(path)
            {
                log.push(format!("controls not saved: {}: {e}", path.display()));
            }
            p
        })
        .collect()
}

pub(crate) fn subtitle_path() -> Option<std::path::PathBuf> {
    Some(input::settings_dir()?.join("subtitles.txt"))
}

/// The saved subtitle placement and look, or the defaults.
#[allow(dead_code)]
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
    let Some(paths) = profile_paths(g.style) else {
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

#[allow(dead_code)]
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

/// Keeps the sizes that single windows have.
pub(crate) fn save_window_sizes(g: &mut Game) {
    if let Err(e) = g.menu.window_sizes.save() {
        g.log.push(format!("window sizes not saved: {e}"));
    }
}

pub(crate) fn gameplay_path() -> Option<std::path::PathBuf> {
    Some(input::settings_dir()?.join("gameplay.txt"))
}

/// The saved class loadout and cloth physics setting, or the defaults.
/// `OPENHERO_CLOTH_PHYSICS=0` turns cloth physics off for one run, and
/// `OPENHERO_LOADOUT=trooper` picks the loadout for one run.
pub(crate) fn load_gameplay() -> input::options::Gameplay {
    let saved = gameplay_path().and_then(|p| std::fs::read_to_string(p).ok());
    let mut gameplay = input::options::Gameplay::load(
        saved.as_deref(),
        CombatStyle::saved() == CombatStyle::Action,
    );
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
    if let Ok(v) = std::env::var("OPENHERO_PERF_OVERLAY") {
        gameplay.graphics.show_perf_overlay = v != "0" && !v.eq_ignore_ascii_case("false");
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
    let mut shared = g.menu.gameplay;
    // A character's difficulty is kept in their own file. Here it would become
    // that of every character who has none yet. On character select it is still
    // the one of whoever was played last.
    if crate::story::current_toon().is_some() || crate::charselect::active() {
        shared.set_rules(load_gameplay().rules());
    }
    if let Err(e) = std::fs::write(&path, shared.to_text()) {
        g.log
            .push(format!("play settings not saved: {}: {e}", path.display()));
    }
}

pub(crate) fn require_class_trainer_in(dir: &std::path::Path) -> bool {
    std::fs::read_to_string(dir.join("require_trainer.txt"))
        .ok()
        .is_some_and(|s| matches!(s.trim(), "1" | "true"))
}

pub(crate) fn set_require_class_trainer_in(dir: &std::path::Path, enabled: bool) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(
        dir.join("require_trainer.txt"),
        if enabled { "1\n" } else { "0\n" },
    );
}

/// The saved Require Class Trainer choice, once it has been read or set.
static REQUIRE_TRAINER: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

/// Returns whether the opt-in Require Class Trainer option is enabled.
/// Defaults to `false` (auto-grant abilities on level-up).
pub(crate) fn require_class_trainer() -> bool {
    if let Ok(v) = std::env::var("OPENHERO_REQUIRE_TRAINER") {
        return v == "1" || v.eq_ignore_ascii_case("true");
    }
    // The interface asks every frame, so the file is read once.
    let Ok(mut saved) = REQUIRE_TRAINER.lock() else {
        return false;
    };
    *saved
        .get_or_insert_with(|| input::settings_dir().is_some_and(|d| require_class_trainer_in(&d)))
}

/// Persists the opt-in Require Class Trainer option toggle.
#[allow(dead_code)]
pub(crate) fn set_require_class_trainer(enabled: bool) {
    if let Ok(mut saved) = REQUIRE_TRAINER.lock() {
        *saved = Some(enabled);
    }
    if let Some(dir) = input::settings_dir() {
        set_require_class_trainer_in(&dir, enabled);
    }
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

/// Whether the character earns SWTOR's subscriber experience bonus: off
/// unless `OPENHERO_SUBSCRIBER_XP` or `subscriber_xp.txt` says `1`.
pub(crate) fn subscriber_xp() -> bool {
    std::env::var("OPENHERO_SUBSCRIBER_XP")
        .ok()
        .or_else(|| {
            let dir = input::settings_dir()?;
            std::fs::read_to_string(dir.join("subscriber_xp.txt")).ok()
        })
        .is_some_and(|v| v.trim() == "1")
}

/// Persists the active XP rate multiplier option.
#[allow(dead_code)]
pub(crate) fn set_xp_rate_multiplier(rate: sim::progression::XpRateMultiplier) {
    let Some(dir) = input::settings_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("xp_rate.txt"), format!("{}\n", rate.as_str()));
}

/// Gives the live controls the ability wheel's default key when the wheel is
/// on and they never had it, and saves them if that changed anything. It runs
/// when the wheel goes on and when another style's controls are loaded.
pub(crate) fn add_wheel_keys(g: &mut Game) {
    if !g.menu.gameplay.ability_wheel {
        return;
    }
    let mut added = false;
    for profile in &mut g.mapper.profiles {
        added |= profile.add_wheel_key();
    }
    if added {
        save_profiles(g);
    }
}

/// Gives the sim the extra combat rules that the combat style and the play
/// settings ask for. It has to run after either of them changes.
pub(crate) fn apply_action_rules(g: &mut Game) {
    let rules = openhero_state::action_rules(g.style, &g.menu.gameplay);
    g.world.set_rules(rules);
}

/// Switches between SWTOR's own combat and the opt-in styles: the sim's
/// rules, the camera and the controls together. The tactical style plays by
/// SWTOR's own rules. Blocking, aiming, sprinting and a heavy attack's charge
/// all end with the switch.
pub(crate) fn set_style(g: &mut Game, style: CombatStyle, persist: bool) {
    let action = style == CombatStyle::Action;
    if std::mem::take(&mut g.menu.dirty) {
        save_profiles(g);
    }
    // The play settings are saved before the style is. A saved action style
    // whose play settings name no extra rule belongs to a player from before
    // the rules had switches, and that player gets every extra.
    if persist {
        save_gameplay(g);
    }
    g.style = style;
    g.menu.style = style;
    apply_action_rules(g);
    g.tactical.reset();
    g.queue.clear();
    let mut log = vec![];
    g.mapper.release_all();
    g.mapper.profiles = load_profiles(style, &mut log);
    g.log.extend(log);
    add_wheel_keys(g);
    g.queued.push(Intent::Block(false));
    g.queued.push(Intent::Aim(false));
    g.queued.push(Intent::Sprint(false));
    g.queued.push(Intent::HeavyChargeCancel);
    g.repeat.release();
    g.attack_charge.cancel();
    viewer_combat::combat_input::reset_action_camera(g);
    // Its key is no longer held for the new controls.
    g.ability_wheel.cancel();
    if !action {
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
            format!("{}\n", style.name().to_ascii_lowercase()),
        );
    }
}

#[allow(dead_code)]
pub(crate) fn alt_companions_enabled() -> bool {
    std::env::var("OPENHERO_ALT_COMPANIONS").is_ok_and(|v| v == "1")
}

#[allow(dead_code)]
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

pub(crate) use openhero_state::new_game;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_class_trainer_persists_across_reads() {
        let dir = std::env::temp_dir().join(format!(
            "openhero_trainer_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        assert!(!require_class_trainer_in(&dir));
        set_require_class_trainer_in(&dir, true);
        assert!(require_class_trainer_in(&dir));
        set_require_class_trainer_in(&dir, false);
        assert!(!require_class_trainer_in(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
