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

/// The looks the area's practice foes wear: melee foes first, then ranged
/// ones, used in turn. Each record names a humanoid with a weapon, so the
/// animation driver has a stance to fight in.
pub(crate) const FOE_LOOKS_MELEE: [&str; 2] = [
    "npc.location.flashpoint.republic.revan.enemy.prison_sith_warrior",
    "npc.location.flashpoint.imperial.revan.enemy.foundry_jedi_knight",
];
pub(crate) const FOE_LOOKS_RANGED: [&str; 1] =
    ["npc.location.flashpoint.imperial.revan.enemy.foundry_trooper_ranged_v01"];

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

/// A record's last name part in words: `prison_sith_warrior` becomes
/// "Prison Sith Warrior", and a version suffix such as `_v01` is dropped.
pub(crate) fn foe_label(record: &str) -> String {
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
pub(crate) fn probe_walk(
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
pub(crate) fn walkable_spots(walk: &Walk, arrival: Vec3) -> Vec<(Vec3, usize)> {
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
pub(crate) const FOE_GROUP_SIZE: usize = 2;
/// How far apart the practice foes' groups stand, in metres, when the floor
/// has room. A gap this wide lets the player pull one group at a time.
pub(crate) const FOE_GROUP_GAP: f32 = 15.0;

/// Picks a spot for each of `count` foes from `spots`, in groups of
/// [`FOE_GROUP_SIZE`]. A group's first foe stands at least `gap` metres
/// from every other group's first foe, and the rest of the group stand
/// within 6 metres of it. Every foe stands at least 2.5 metres from the
/// centre and from every other foe. When the floor has no room for the gap,
/// the gap shrinks, down to 2.5 metres, which is one tight cluster.
pub(crate) fn group_spots(spots: &[Vec3], centre: Vec3, count: usize, gap: f32) -> Vec<Vec3> {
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
/// capsule, and makes that spot the place they return to. The foes stand
/// in groups of [`FOE_GROUP_SIZE`] (see [`group_spots`]), and each group is
/// an encounter group, so its members pull together. Returns the ids placed.
/// A unit with no free spot leaves the fight.
pub(crate) fn place_foes(game: &mut Game, walk: &mut Walk, centre: Vec3) -> Vec<EntityId> {
    // Melee and ranged foes take turns at the nearest spots, so a short
    // corridor still gets both kinds.
    let ranged = |u: &sim::Unit| u.brain.as_ref().is_some_and(|b| b.reach > 1_000);
    let melee: Vec<EntityId> = game
        .world
        .units
        .iter()
        .filter(|u| u.hostile && !ranged(u))
        .map(|u| u.id)
        .collect();
    let shooters: Vec<EntityId> = game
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
    // A foe with no spot would fight from inside a wall, out of sight, so
    // it leaves the fight instead.
    let unplaced: Vec<EntityId> = hostile.iter().skip(spots.len()).copied().collect();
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
