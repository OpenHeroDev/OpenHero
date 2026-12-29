//! The galaxy map (`bwaui_galaxymap`): SWTOR's own window, filled from the
//! game's own table.
//!
//! The map is a state of the whole HUD, not a panel. The host turns it on
//! and off with `setGalaxyMapModeEnabled`, and the window asks for its data
//! as it loads, so the answers are set first. The window never closes
//! itself: its Exit button and its Escape only ask the host to.
//!
//! See `docs/GALAXY-MAP-SPEC.md` for the layouts of the answers.

use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use flash_hud::Value;
use swtor_world::galaxy_map::{self as galaxy, GalaxyMap, line};
use swtor_world::quests::Missions;

use super::Overlay;
use crate::area_exits::{self, GalaxyTrip};

/// The most landing zones one planet is given. The movie's planet view has
/// places for this many.
const MAX_ZONES: usize = 11;

/// The movie's mission kinds, as bits.
const MISSION_CLASS: u32 = 1 << 4;
const MISSION_REPEATABLE: u32 = 1 << 5;
const MISSION_EXPLORATION: u32 = 1 << 6;

/// What the HUD or the menu bar asked of the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    Toggle,
    Open,
    OpenAt(u64),
    Close,
    Travel(u64),
    Ship,
}

static REQUESTS: Mutex<Vec<Request>> = Mutex::new(Vec::new());

fn ask(request: Request) {
    if let Ok(mut all) = REQUESTS.lock() {
        all.push(request);
    }
}

/// Opens the map, or closes it when it is open.
pub(super) fn toggle() {
    ask(Request::Toggle);
}

/// An area id as the movie sends it back: the text it was given.
fn area_arg(args: &[Value]) -> Option<u64> {
    match args.first()? {
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Takes one of the map's own commands. Returns whether it was one.
pub(super) fn take_command(name: &str, args: &[Value]) -> bool {
    match name {
        "cmdToggleGalaxyMapWindow" => ask(Request::Toggle),
        "cmdGalaxyMapWindowClose" => ask(Request::Close),
        "cmdRequestTravelToPlayerShip" => ask(Request::Ship),
        "cmdRequestGalaxyMapTravel" => match area_arg(args) {
            Some(area) => ask(Request::Travel(area)),
            None => warn!("galaxy map: travel to an unreadable area {args:?}"),
        },
        "cmdOpenGalaxyMapToLocation" => match area_arg(args) {
            Some(area) => ask(Request::OpenAt(area)),
            None => ask(Request::Open),
        },
        _ => return false,
    }
    true
}

/// The game's map, read the first time it is opened, and the area it was
/// opened in.
#[derive(Resource, Default)]
pub(super) struct GalaxyMapState {
    map: Option<Arc<GalaxyMap>>,
    area: String,
}

/// One tracked mission's current place, for its marker on the map.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MissionAt {
    area: u64,
    id: u32,
    title: String,
    kinds: u32,
}

/// The places the tracked missions send the player to now.
fn mission_places(
    missions: &Missions,
    log: &sim::quests::Log,
    untracked: &std::collections::HashSet<u32>,
) -> Vec<MissionAt> {
    let mut out: Vec<MissionAt> = Vec::new();
    for (id, progress) in log.iter() {
        let sim::quests::Progress::At(step) = progress else {
            continue;
        };
        let short = (id as u32).max(1);
        let Some(mission) = missions
            .get(id)
            .filter(|m| !m.hidden && !untracked.contains(&short))
        else {
            continue;
        };
        let kinds = if mission.class_quest {
            MISSION_CLASS
        } else if mission.repeatable {
            MISSION_REPEATABLE
        } else {
            MISSION_EXPLORATION
        };
        for task in mission.tasks_at(step) {
            let Some(area) = task.area else { continue };
            if log.task_count(id, task.key) >= task.count
                || out.iter().any(|m| m.id == short && m.area == area)
            {
                continue;
            }
            out.push(MissionAt {
                area,
                id: short,
                title: mission.label().to_string(),
                kinds,
            });
        }
    }
    out
}

fn text(s: impl Into<String>) -> Value {
    Value::String(s.into())
}

fn number(n: i64) -> Value {
    Value::Number(n as f64)
}

/// Area and region ids do not fit a Flash number, so they go as text.
fn id(n: impl ToString) -> Value {
    Value::String(n.to_string())
}

/// Where a label sits round its place, or null for the movie's own choice.
fn callout(c: Option<i64>) -> Value {
    c.map_or(Value::Null, number)
}

fn faction_name(faction: i64) -> &'static str {
    match faction {
        galaxy::FACTION_REPUBLIC => "Republic",
        galaxy::FACTION_EMPIRE => "Empire",
        galaxy::FACTION_ZAKUUL => "Eternal Empire",
        galaxy::FACTION_CONTESTED => "Contested",
        _ => "Neutral",
    }
}

/// Thousands separated by commas, as the game writes a distance.
fn grouped(n: i64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Every answer the window asks for as it loads, for a player called
/// `name` at landing zone `here`.
fn answers(
    map: &GalaxyMap,
    here: Option<u64>,
    name: &str,
    missions: &[MissionAt],
) -> Vec<(String, Value)> {
    let mut regions = Vec::new();
    for r in &map.regions {
        regions.extend([
            id(r.record.id),
            text(&r.name),
            text(&r.record.clip),
            number(r.record.zoom_to[0]),
            number(r.record.zoom_to[1]),
            number(r.record.zoom_percent),
        ]);
    }
    let here = here.filter(|a| map.zone(*a).is_some());
    let mut planets = Vec::new();
    let mut out = Vec::new();
    for p in &map.planets {
        let region = map.regions.iter().find(|r| r.record.id == p.region);
        let zones = &p.zones[..p.zones.len().min(MAX_ZONES)];
        planets.extend([
            id(p.area),
            number(p.at[0]),
            number(p.at[1]),
            text(&p.image),
            text(&p.movie),
            text(&p.name),
            callout(p.callout),
            number(p.cost),
            id(p.region),
            text(region.map_or("", |r| r.name.as_str())),
            number(zones.len() as i64),
        ]);
        for z in zones {
            planets.extend([
                id(z.area),
                Value::Bool(z.open),
                text(&z.name),
                number(z.at[0]),
                number(z.at[1]),
                number(z.icon),
                callout(z.callout),
                text(faction_name(z.faction)),
                number(z.faction),
                text(&z.description),
                number(z.min_level),
                number(z.max_level),
            ]);
            let distance = here
                .and_then(|h| map.parsecs(h, z.area))
                .map(|n| map.line(line::DISTANCE).replace("<<1>>", &grouped(n)))
                .unwrap_or_default();
            out.push((
                format!("getsForGUIGalaxyMapTravelDistance:{}", z.area),
                text(distance),
            ));
        }
    }
    let mut quests = Vec::new();
    // The movie does not check that a mission's landing zone is shown.
    for m in missions.iter().filter(|m| map.zone(m.area).is_some()) {
        quests.extend([
            id(m.area),
            Value::Number(f64::from(m.id)),
            text(&m.title),
            Value::Number(f64::from(m.kinds)),
            Value::Bool(false),
        ]);
    }
    let place = here.map_or_else(Vec::new, |h| vec![id(h), text(name)]);
    for (call, list) in [
        ("getsForGUIGalaxyMapRegionData", regions),
        ("getsForGUIGalaxyMapPOIData", planets),
        ("getsForGUIGalaxyMapQuestData", quests),
        ("getsForGUIGroupCurrentLocationAreaIDs", place),
        // OpenHero has neither space combat missions nor world events here.
        ("getsForGUISpaceCombatData", Vec::new()),
        ("getsGalaxyMapEventData", Vec::new()),
        // One value that the movie skips: the ship button works, and the
        // offer to buy its perk stays away.
        ("requestSetGUIShipTravelAbility", vec![Value::Number(0.0)]),
    ] {
        out.push((call.to_string(), Value::List(list)));
    }
    out
}

/// The map as the player's character sees it now.
fn seen_map(world: &mut World) -> Option<GalaxyMap> {
    let install = world.get_resource::<viewer::SharedInstall>()?.0.clone();
    let catalog = world.get_resource::<viewer::SharedCatalog>()?.0.clone();
    if world.resource::<GalaxyMapState>().map.is_none() {
        let read = GalaxyMap::load(&install, &catalog)?;
        world.resource_mut::<GalaxyMapState>().map = Some(Arc::new(read));
    }
    let map = world.resource::<GalaxyMapState>().map.clone()?;
    let ctx = crate::hydra_runner::EvalContext::from_world(world, Default::default());
    Some(map.for_character(
        |cnd| {
            crate::hydra_runner::conditions::conditional_holds(cnd, &ctx).unwrap_or_else(|| {
                warn!("galaxy map: condition {cnd} cannot be read, so it does not hold");
                false
            })
        },
        |area| area_exits::area_exists(&install, &area.to_string()),
    ))
}

fn here(world: &World) -> Option<String> {
    world
        .get_resource::<viewer::AreaPlay>()
        .map(|a| a.id.clone())
}

/// Tells the player why nothing happened, in the map's own words.
fn say(world: &mut World, line: &str) {
    if let Some(mut game) = world.get_resource_mut::<crate::Game>() {
        game.log.push(line.to_string());
    }
}

/// Sends the window its data and turns the map on, at `target` if named.
fn open(world: &mut World, target: Option<u64>) {
    let Some(area) = here(world) else { return };
    let Some(map) = seen_map(world) else {
        warn!("galaxy map: the game's map could not be read");
        return;
    };
    let shown_at = world
        .get_resource::<viewer::SharedInstall>()
        .map(|i| area_exits::galaxy_location(&i.0, &area))
        .and_then(|a| a.parse::<u64>().ok());
    let untracked = world.resource::<Overlay>().untracked_quests.clone();
    let missions = world
        .get_resource::<crate::QuestIndex>()
        .and_then(|q| q.missions.as_ref())
        .zip(world.get_resource::<crate::Game>())
        .map(|(m, game)| mission_places(m, &game.world.quests, &untracked))
        .unwrap_or_default();
    flash_hud::set_answers_batch(answers(
        &map,
        shown_at,
        &crate::story::player_name(),
        &missions,
    ));
    world.resource_mut::<GalaxyMapState>().area = area;
    let mut overlay = world.resource_mut::<Overlay>();
    overlay.close_panels_for_galaxy_map();
    overlay.galaxy_map_open = true;
    let thread = &overlay.thread;
    thread.invoke("setGalaxyMapModeEnabled", vec![Value::Bool(true)]);
    if let Some(target) =
        target.filter(|t| map.zone(*t).is_some() || map.planets.iter().any(|p| p.area == *t))
    {
        thread.invoke("openGalaxyMapToLocation", vec![id(target)]);
    }
}

fn close(world: &mut World) {
    let mut overlay = world.resource_mut::<Overlay>();
    if std::mem::take(&mut overlay.galaxy_map_open) {
        overlay
            .thread
            .invoke("setGalaxyMapModeEnabled", vec![Value::Bool(false)]);
    }
}

/// Which of the map's lines says why the player cannot travel, if they
/// cannot. A `cost` of nothing needs no credits.
fn refusal(open: bool, dead: bool, in_combat: bool, credits: i64, cost: i64) -> Option<u32> {
    if dead {
        Some(line::WHILE_DEAD)
    } else if in_combat {
        Some(line::IN_COMBAT)
    } else if !open {
        Some(line::PROHIBITED)
    } else if credits < cost {
        Some(line::CANNOT_AFFORD)
    } else {
        None
    }
}

/// Whether the player is dead, and whether they are in combat.
fn player_state(world: &World) -> (bool, bool) {
    world
        .get_resource::<crate::Game>()
        .map_or((false, false), |g| {
            let dead = g.world.unit(viewer::PLAYER).is_some_and(|u| !u.alive());
            (dead, g.world.in_combat(viewer::PLAYER))
        })
}

/// Travels to landing zone `area` for its planet's price. Everything the
/// movie's button checked is checked again.
fn travel(world: &mut World, area: u64) {
    let Some(map) = seen_map(world) else { return };
    let Some((planet, zone)) = map.zone(area) else {
        warn!("galaxy map: {area} is not on this character's map");
        return;
    };
    let current = here(world).and_then(|h| {
        let install = world.get_resource::<viewer::SharedInstall>()?;
        Some(area_exits::galaxy_location(&install.0, &h))
    });
    if current.is_some_and(|c| c == area.to_string()) {
        return;
    }
    let (dead, fighting) = player_state(world);
    let credits = world
        .get_resource::<crate::taxi::Taxis>()
        .map_or(0, |t| t.credits());
    if let Some(why) = refusal(zone.open, dead, fighting, credits, planet.cost) {
        say(world, map.line(why));
        return;
    }
    if planet.cost > 0
        && let Some(mut taxis) = world.get_resource_mut::<crate::taxi::Taxis>()
    {
        taxis.set_credits(credits - planet.cost);
    }
    let script = travel_script(world, &planet.scripts);
    close(world);
    area_exits::ask_galaxy_trip(GalaxyTrip::To {
        area: area.to_string(),
        script,
    });
}

/// The travel script a planet has for the player's class.
fn travel_script(world: &World, scripts: &[(u64, u64)]) -> Option<String> {
    let install = &world.get_resource::<viewer::SharedInstall>()?.0;
    let catalog = &world.get_resource::<viewer::SharedCatalog>()?.0;
    let class = viewer::run_env::var("OPENHERO_CLASS").ok()?;
    let class = catalog.id_by_name(install, &swtor_world::conditions::class_record(&class))?;
    let (_, script) = scripts.iter().find(|(c, _)| *c == class)?;
    catalog.name_by_id(install, *script)
}

/// Takes the player to their ship, from anywhere but the ship.
fn board(world: &mut World) {
    let Some(map) = seen_map(world) else { return };
    let (dead, fighting) = player_state(world);
    if let Some(why) = refusal(true, dead, fighting, 0, 0) {
        say(world, map.line(why));
        return;
    }
    if viewer::run_env::var("OPENHERO_CLASS").is_err() {
        say(world, map.line(line::NO_SHIP));
        return;
    }
    close(world);
    area_exits::ask_galaxy_trip(GalaxyTrip::Ship);
}

/// Answers what was asked of the map since the last frame, and closes it
/// when the player has left the area it was opened in.
pub(super) fn drive(world: &mut World) {
    let mut asked = REQUESTS
        .lock()
        .map(|mut r| std::mem::take(&mut *r))
        .unwrap_or_default();
    if area_exits::take_galaxy_map_request() {
        asked.push(Request::Open);
    }
    if !world.contains_resource::<Overlay>() {
        return;
    }
    let is_open = |world: &World| world.resource::<Overlay>().galaxy_map_open;
    if is_open(world) && here(world).as_deref() != Some(&world.resource::<GalaxyMapState>().area) {
        close(world);
    }
    for request in asked {
        match request {
            Request::Toggle if is_open(world) => close(world),
            Request::Toggle | Request::Open => open(world, None),
            Request::OpenAt(area) => open(world, Some(area)),
            Request::Close => close(world),
            // A second press in the same moment finds the map closed, so a
            // trip is paid for once.
            Request::Travel(area) if is_open(world) => travel(world, area),
            Request::Ship if is_open(world) => board(world),
            Request::Travel(_) | Request::Ship => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::galaxy_map::{LandingZone, Planet};

    fn planet(area: u64, zones: usize) -> Planet {
        Planet {
            area,
            cost: 500,
            zones: (0..zones as u64)
                .map(|i| LandingZone {
                    area: area + i,
                    open: true,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn list(all: &[(String, Value)], call: &str) -> Vec<Value> {
        match &all.iter().find(|(k, _)| k == call).unwrap().1 {
            Value::List(l) => l.clone(),
            other => panic!("{call}: {other:?}"),
        }
    }

    #[test]
    fn a_planet_takes_11_values_and_each_landing_zone_12() {
        let map = GalaxyMap {
            planets: vec![planet(4_611_686_019_869_492_753, 1), planet(100, 3)],
            ..Default::default()
        };
        let all = answers(&map, Some(100), "Ona", &[]);
        let pois = list(&all, "getsForGUIGalaxyMapPOIData");
        assert_eq!(pois.len(), 11 + 12 + 11 + 3 * 12);
        assert_eq!(
            pois[0],
            id(4_611_686_019_869_492_753_u64),
            "ids keep every digit"
        );
        assert_eq!(
            list(&all, "getsForGUIGroupCurrentLocationAreaIDs"),
            vec![id(100), text("Ona")]
        );
    }

    #[test]
    fn places_off_the_map_are_left_out() {
        let map = GalaxyMap {
            planets: vec![planet(100, 1)],
            ..Default::default()
        };
        let at = |area| MissionAt {
            area,
            id: 7,
            title: "The Death Mark".into(),
            kinds: MISSION_CLASS,
        };
        let all = answers(&map, Some(5), "Ona", &[at(100), at(5)]);
        assert_eq!(list(&all, "getsForGUIGalaxyMapQuestData").len(), 5);
        assert!(list(&all, "getsForGUIGroupCurrentLocationAreaIDs").is_empty());
    }

    #[test]
    fn travel_is_refused_for_each_reason() {
        assert_eq!(refusal(true, false, false, 500, 500), None);
        assert_eq!(
            refusal(true, false, false, 499, 500),
            Some(line::CANNOT_AFFORD)
        );
        assert_eq!(refusal(false, false, false, 500, 0), Some(line::PROHIBITED));
        assert_eq!(refusal(true, false, true, 500, 0), Some(line::IN_COMBAT));
        assert_eq!(refusal(true, true, true, 500, 0), Some(line::WHILE_DEAD));
    }

    #[test]
    fn distances_are_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(1652), "1,652");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    /// Follows real planets from the game's table to the movie's answers,
    /// for characters of both sides, new and with every mission done, then
    /// runs the real window on them. Does nothing without an install.
    #[test]
    fn traces_real_planets_to_the_real_window() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let started = std::time::Instant::now();
        let install = Arc::new(tor_vfs::Install::open(&root).expect("open the install"));
        let catalog = Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install));
        eprintln!("catalog read in {:.1?}", started.elapsed());
        let started = std::time::Instant::now();
        let map = GalaxyMap::load(&install, &catalog).expect("the galaxy map");
        eprintln!("map read in {:.1?}", started.elapsed());
        assert_eq!((map.regions.len(), map.planets.len()), (6, 80));
        assert!(map.regions.iter().all(|r| !r.name.is_empty()));
        assert_eq!(map.line(line::DISTANCE), "Distance: <<1>> Parsecs");
        for n in [
            line::CANNOT_AFFORD,
            line::IN_COMBAT,
            line::WHILE_DEAD,
            line::NO_SHIP,
            line::PROHIBITED,
        ] {
            assert!(!map.line(n).is_empty(), "line {n}");
            eprintln!("line {n}: {}", map.line(n));
        }
        for p in &map.planets {
            for name in std::iter::once(&p.name).chain(p.zones.iter().map(|z| &z.name)) {
                if name.contains('_') {
                    eprintln!("developer name: {name} at {}", p.name);
                }
            }
        }
        // Every picture, movie and travel script the table names is there.
        let mut missing = Vec::new();
        for p in &map.planets {
            let picture = format!("/resources/gfx/galaxymap/{}.dds", p.image.to_lowercase());
            if install.locate(&picture).is_none() {
                missing.push(format!("{} picture {picture}", p.name));
            }
            for (_, script) in &p.scripts {
                if catalog.name_by_id(&install, *script).is_none() {
                    missing.push(format!("{} script {script}", p.name));
                }
            }
            for z in &p.zones {
                if !area_exits::area_exists(&install, &z.area.to_string()) {
                    missing.push(format!("{} area {} {}", p.name, z.area, z.name));
                }
                if z.description.is_empty() {
                    missing.push(format!("{} description of {}", p.name, z.name));
                }
            }
        }
        for m in &missing {
            eprintln!("missing: {m}");
        }

        let missions = Missions::load(&install, &catalog, "en-us");
        let mut views = Vec::new();
        for (class, republic) in [("jedi_knight", true), ("sith_warrior", false)] {
            for finished in [false, true] {
                let mut ctx = crate::hydra_runner::EvalContext {
                    republic: Some(republic),
                    class: Some(class.into()),
                    level: if finished { 80 } else { 1 },
                    install: Some(install.clone()),
                    catalog: Some(catalog.clone()),
                    ..Default::default()
                };
                if finished {
                    for m in missions.iter() {
                        ctx.log.finish(m.id);
                        for (variable, _) in &m.variables {
                            let quest = swtor_world::talk::quest_of_variable(*variable);
                            ctx.log.set_variable(quest, *variable, 1);
                        }
                    }
                }
                let started = std::time::Instant::now();
                let seen = map.for_character(
                    |cnd| {
                        crate::hydra_runner::conditions::conditional_holds(cnd, &ctx)
                            .expect("every condition is read")
                    },
                    |area| area_exits::area_exists(&install, &area.to_string()),
                );
                eprintln!(
                    "== {class}, missions done: {finished}, {} planets, {:.1?}",
                    seen.planets.len(),
                    started.elapsed()
                );
                for p in &seen.planets {
                    let zones: Vec<String> = p
                        .zones
                        .iter()
                        .map(|z| format!("{}{}", z.name, if z.open { "" } else { " (closed)" }))
                        .collect();
                    eprintln!("  {} cost {}: {}", p.name, p.cost, zones.join(", "));
                }
                views.push(seen);
            }
        }
        let fleet = views[1]
            .planets
            .iter()
            .find(|p| p.name.contains("Republic Fleet") || p.name.contains("Carrick"))
            .expect("the Republic Fleet");
        let tython = views[1]
            .planets
            .iter()
            .find(|p| p.name == "Tython")
            .expect("Tython");
        assert_eq!(
            views[1].parsecs(fleet.zones[0].area, tython.zones[0].area),
            Some(1652)
        );
        for (i, name) in [
            (1, "Tython"),
            (3, "Dromund Kaas"),
            (3, "Voss"),
            (3, "Odessen"),
            (1, "Republic Fleet"),
        ] {
            for z in views[i]
                .planets
                .iter()
                .filter(|p| p.name.contains(name))
                .flat_map(|p| &p.zones)
            {
                let class = if i == 1 {
                    "jedi_knight"
                } else {
                    "sith_warrior"
                };
                eprintln!(
                    "arrival at {} ({}): {:?}",
                    z.name,
                    z.area,
                    area_exits::class_arrival_point(&install, &z.area.to_string(), Some(class))
                        .map(|p| (p.name, p.position))
                );
            }
        }

        // A new character has no ship yet, so the core planets show closed.
        let open_at = |view: usize, name: &str| {
            let map: &GalaxyMap = &views[view];
            let p = map.planets.iter().find(|p| p.name == name);
            p.is_some_and(|p| p.zones.iter().any(|z| z.open))
        };
        assert!(!open_at(0, "Tython") && open_at(1, "Tython"));
        assert!(!open_at(2, "Dromund Kaas") && open_at(3, "Dromund Kaas"));
        assert!(!views[0].planets.iter().any(|p| p.name == "Korriban"));
        assert!(!views[2].planets.iter().any(|p| p.name == "Tython"));

        // The real window, opened twice, then at Tython, then Escape twice.
        let _live = super::super::live_trace_tests::LIVE_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let calls = |when: &str| {
            let mut all = std::mem::take(&mut *CALLS.lock().unwrap());
            all.sort();
            all.dedup();
            eprintln!("calls {when}: {}", all.join(" "));
            all
        };
        flash_hud::set_answerer(|name, _| {
            CALLS.lock().unwrap().push(name.to_string());
            None
        });
        flash_hud::set_answers_batch(answers(&views[1], Some(fleet.zones[0].area), "Ona", &[]));
        let mut hud = flash_hud::FlashHud::new(
            tor_vfs::Install::open(&root).expect("open the install"),
            1280,
            720,
        )
        .expect("the HUD");
        let step = std::time::Duration::from_secs_f32(1.0 / 30.0);
        let run = |hud: &mut flash_hud::FlashHud, seconds: f32| {
            for _ in 0..(seconds * 30.0) as u32 {
                hud.tick(step);
            }
            hud.take_commands()
        };
        run(&mut hud, 8.0);
        assert_eq!(hud.stage(), flash_hud::Stage::Ready);
        let mode = |hud: &mut flash_hud::FlashHud, on| {
            hud.invoke("setGalaxyMapModeEnabled", vec![Value::Bool(on)]);
        };
        let reads_planets = |all: &[String]| all.iter().any(|c| c == "getsForGUIGalaxyMapPOIData");
        let shot = |hud: &mut flash_hud::FlashHud, name: &str| {
            if let Ok(dir) = std::env::var("GALAXY_MAP_SHOTS") {
                save(hud, &format!("{dir}/{name}.png"));
            }
        };
        // Presses the button whose path ends with `path` with the mouse.
        let press = |hud: &mut flash_hud::FlashHud, path: &str| {
            let e = hud
                .inspect_ui(Some("galaxy"))
                .into_iter()
                .find(|e| e.clickable && e.path.ends_with(path))
                .unwrap_or_else(|| panic!("no button {path}"));
            let x = e.x + e.width / 2.0;
            let y = e.y + e.height / 2.0;
            hud.mouse(flash_hud::Mouse::Move { x, y });
            run(hud, 0.3);
            hud.mouse(flash_hud::Mouse::Down { x, y, right: false });
            run(hud, 0.1);
            hud.mouse(flash_hud::Mouse::Up { x, y, right: false });
            run(hud, 2.0)
        };
        calls("while loading");
        mode(&mut hud, true);
        run(&mut hud, 5.0);
        let opened = calls("opening");
        for e in hud.inspect_ui(Some("galaxy")).iter().take(12) {
            eprintln!("  {e:?}");
        }
        shot(&mut hud, "galaxy");
        assert!(
            reads_planets(&opened),
            "the window opens and reads its planets"
        );
        hud.invoke("openGalaxyMapToLocation", vec![id(tython.area)]);
        eprintln!("at Tython: {:?}", run(&mut hud, 4.0));
        calls("at Tython");
        for (field, want) in [
            ("tfPOI", "TYTHON"),
            ("tfTravelDistance", "Distance: 1,652 Parsecs"),
            ("tfLZLevels", "Levels: 1-10"),
        ] {
            let shown = hud
                .inspect_ui(Some("galaxy"))
                .into_iter()
                .find(|e| e.path.ends_with(field))
                .and_then(|e| e.text);
            assert_eq!(shown.as_deref(), Some(want), "{field}");
        }
        shot(&mut hud, "tython");
        let went = press(&mut hud, "mc_btnTravel.m_hotspot");
        eprintln!("Travel Now: {went:?}");
        let asked = |all: &[(String, Vec<Value>)], name: &str| {
            all.iter()
                .find(|(n, _)| n == name)
                .map(|(_, args)| area_arg(args))
        };
        assert_eq!(
            asked(&went, "cmdRequestGalaxyMapTravel"),
            Some(Some(tython.area)),
            "Travel Now asks for Tython"
        );
        let boards = press(&mut hud, "mc_btnPlayerShip.m_hotspot");
        eprintln!("ship button: {boards:?}");
        assert!(asked(&boards, "cmdRequestTravelToPlayerShip").is_some());
        hud.invoke_function("onHandleGUICancel", vec![]);
        let first = run(&mut hud, 2.0);
        eprintln!("first Escape: {first:?}");
        let asks_to_close =
            |all: &[(String, Vec<Value>)]| all.iter().any(|(n, _)| n == "cmdGalaxyMapWindowClose");
        assert!(!asks_to_close(&first), "the first Escape leaves the planet");
        hud.invoke_function("onHandleGUICancel", vec![]);
        let second = run(&mut hud, 1.0);
        eprintln!("second Escape: {second:?}");
        assert!(asks_to_close(&second), "the second Escape closes the map");
        mode(&mut hud, false);
        run(&mut hud, 1.0);
        calls("closing");
        mode(&mut hud, true);
        run(&mut hud, 4.0);
        let again = calls("opening again");
        flash_hud::clear_answerer();
        assert!(
            reads_planets(&again),
            "the window reads its planets on every opening"
        );

        // A planet's own icon opens its view, and Exit asks to close.
        let icon = hud
            .inspect_ui(Some("galaxy"))
            .into_iter()
            .find(|e| e.text.as_deref() == Some("Coruscant"))
            .and_then(|e| Some(e.path.split_once(".mc_calloutMC")?.0.to_string()))
            .expect("Coruscant's icon");
        press(&mut hud, &format!("{icon}.m_hotspot"));
        let title = hud
            .inspect_ui(Some("galaxy"))
            .into_iter()
            .find(|e| e.path.ends_with("tfPOI"))
            .and_then(|e| e.text);
        assert_eq!(title.as_deref(), Some("CORUSCANT"));
        let left = press(&mut hud, "btnExit");
        eprintln!("Exit: {left:?}");
        assert!(asks_to_close(&left), "Exit closes the map");

        // A character without a ship cannot leave for Tython.
        mode(&mut hud, false);
        run(&mut hud, 1.0);
        flash_hud::set_answers_batch(answers(&views[0], None, "Ona", &[]));
        mode(&mut hud, true);
        run(&mut hud, 3.0);
        hud.invoke("openGalaxyMapToLocation", vec![id(tython.area)]);
        run(&mut hud, 3.0);
        shot(&mut hud, "tython_closed");
        let refused = press(&mut hud, "mc_btnTravel.m_hotspot");
        eprintln!("closed Travel Now: {refused:?}");
        assert!(asked(&refused, "cmdRequestGalaxyMapTravel").is_none());
    }

    /// Makes real trips: docks the ship at Dromund Kaas from aboard it, then
    /// from there lands on Tatooine, then boards the ship again. It writes
    /// the docked planet, so it runs only with settings of its own.
    #[test]
    fn docks_lands_and_boards_with_real_planets() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        if std::env::var_os("OPENHERO_SETTINGS").is_none() {
            eprintln!("skipping: OPENHERO_SETTINGS names no settings to write to");
            return;
        }
        let _live = super::super::live_trace_tests::LIVE_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _guard = viewer_area::hydra_runner::test_guard();
        let class = "sith_warrior";
        viewer::run_env::set("OPENHERO_CLASS", class);
        let install = Arc::new(tor_vfs::Install::open(&root).expect("open the install"));
        let catalog = Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install));
        let map = GalaxyMap::load(&install, &catalog).expect("the galaxy map");
        let ship = openhero_state::class_info(class).ship;

        let mut world = World::new();
        world.insert_resource(viewer::SharedInstall(install.clone()));
        world.insert_resource(viewer::SharedCatalog(catalog.clone()));
        world.insert_resource(crate::config::new_game(false));
        world.insert_resource(viewer::drawn::DrawnFrames::default());
        world.insert_resource(crate::QuestIndex::default());
        world.insert_resource(Time::<()>::default());
        let stand_in = |world: &mut World, id: &str| {
            let path = format!("/resources/world/areas/{id}/area.dat");
            let bytes = install.read(&path).expect("in the install").expect("read");
            let area = fmt_swtor::area::read_area(&bytes).expect("an area");
            world.insert_resource(viewer::AreaPlay {
                id: id.to_string(),
                area,
            });
            world.remove_resource::<crate::area_stream::AreaChoice>();
        };
        let trip = |world: &World, name: &str| {
            let p = map.planets.iter().find(|p| p.name == name).expect(name);
            let script = travel_script(world, &p.scripts);
            eprintln!("{name}: area {}, script {script:?}", p.zones[0].area);
            GalaxyTrip::To {
                area: p.zones[0].area.to_string(),
                script,
            }
        };
        let area_of = |t: &GalaxyTrip| match t {
            GalaxyTrip::To { area, .. } => area.clone(),
            GalaxyTrip::Ship => unreachable!(),
        };
        let choice = |world: &World| {
            world
                .get_resource::<crate::area_stream::AreaChoice>()
                .map(|c| (c.id.clone(), c.spawn.as_ref().map(|s| s.name.clone())))
        };

        stand_in(&mut world, ship);
        assert!(area_exits::aboard_own_ship(ship));
        let kaas = trip(&world, "Dromund Kaas");
        area_exits::ask_galaxy_trip(kaas.clone());
        area_exits::travel_when_asked(&mut world);
        assert_eq!(choice(&world), None, "the player stays aboard");
        assert_eq!(area_exits::galaxy_location(&install, ship), area_of(&kaas));
        // The planet's script darkens the screen, and the view comes back.
        let mut darkest = 0.0f32;
        let mut dark_for = 0.0f32;
        for _ in 0..300 {
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(100));
            crate::hydra_runner::run(&mut world);
            let dark = crate::hydra_runner::fade_alpha();
            darkest = darkest.max(dark);
            dark_for += if dark > 0.0 { 0.1 } else { 0.0 };
        }
        eprintln!("docking darkens the screen to {darkest} for {dark_for:.1} s");
        assert_eq!(
            crate::hydra_runner::fade_alpha(),
            0.0,
            "the view comes back"
        );

        stand_in(&mut world, &area_of(&kaas));
        let tatooine = trip(&world, "Tatooine");
        area_exits::ask_galaxy_trip(tatooine.clone());
        area_exits::travel_when_asked(&mut world);
        let landed = choice(&world).expect("the planet loads");
        eprintln!("landing: {landed:?}");
        assert_eq!(landed.0, area_of(&tatooine));
        assert!(landed.1.is_some(), "at an arrival point");

        stand_in(&mut world, &area_of(&tatooine));
        area_exits::ask_galaxy_trip(GalaxyTrip::Ship);
        area_exits::travel_when_asked(&mut world);
        let boarded = choice(&world).expect("the ship loads");
        eprintln!("boarding: {boarded:?}");
        assert_eq!(boarded.0, ship);
        assert_eq!(
            area_exits::galaxy_location(&install, ship),
            area_of(&tatooine)
        );

        // What the planets' scripts do, and which tests they make.
        let mut events: std::collections::BTreeMap<String, usize> = Default::default();
        let mut tests: std::collections::BTreeMap<String, usize> = Default::default();
        let mut actions: std::collections::BTreeMap<String, usize> = Default::default();
        let mut scripts: Vec<u64> = map
            .planets
            .iter()
            .flat_map(|p| p.scripts.iter().map(|s| s.1))
            .collect();
        scripts.sort_unstable();
        scripts.dedup();
        for s in &scripts {
            let (name, f) = catalog
                .fields_and_name_by_id(&install, *s)
                .expect("a script");
            for e in swtor_world::hydra::read(&name, &f.fields).events {
                *events.entry(e.name.clone()).or_default() += 1;
                for g in &e.groups {
                    for c in &g.conditions {
                        *tests.entry(c.op.clone()).or_default() += 1;
                    }
                    for a in &g.actions {
                        *actions.entry(a.name.clone()).or_default() += 1;
                    }
                }
            }
        }
        eprintln!(
            "{} scripts\nevents {events:?}\ntests {tests:?}\nactions {actions:?}",
            scripts.len()
        );
        viewer::run_env::remove("OPENHERO_CLASS");
    }

    fn save(hud: &mut flash_hud::FlashHud, path: &str) {
        let (w, h, rgba) = hud.render().expect("a picture");
        image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).expect("saved");
    }
}
