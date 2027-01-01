//! What the galaxy map shows and what it is allowed to do.
//!
//! The window itself is in [`super::galaxy_map`]. This module reads SWTOR's
//! table of places and the character's state, builds the window's
//! [`MapData`], and carries out what the window asks for. It also tells the
//! rest of the HUD that the map is open.
//!
//! `OPENHERO_FLASH_GALAXY_MAP=1` shows SWTOR's own movie in place of the
//! window, for comparison. Everything that only the movie needs is in
//! [`flash_map`].
//!
//! See `docs/GALAXY-MAP-SPEC.md` for the rules.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use flash_hud::Value;
use swtor_world::galaxy_map::{Distance, GalaxyMap, LandingZone, Planet, line};
use swtor_world::quests::{Mission, Missions};

use super::Overlay;
use super::galaxy_map::types::{MapAction, MapData, MissionInfo, PlaceInfo, RegionInfo, ZoneInfo};
use super::galaxy_map::{self, Kit};
use crate::area_exits::{self, GalaxyTrip};

/// The bits of a mission's category field that OpenHero can tell, by the
/// numbers that SWTOR gives the categories. Bit 1 is the lowest.
const KIND_CLASS: u32 = 1;
const KIND_STANDARD: u32 = 1 << 3;
const KIND_STORY: u32 = 1 << 4;
const KIND_REPEATABLE: u32 = 1 << 5;
const KIND_EXPLORATION: u32 = 1 << 6;
const KIND_PVP: u32 = 1 << 7;
const KIND_ONBOARDING: u32 = 1 << 18;
const KIND_WORLD_ARC: u32 = 1 << 23;

/// A second Escape this soon after the first closes the map from any view.
const DOUBLE_ESCAPE: Duration = Duration::from_millis(250);

const SOUND_OPEN: &str = "play_gui_galaxymap_mapopen";
const SOUND_CLOSE: &str = "play_gui_galaxymap_mapclose";
const SOUND_AMBIENCE: &str = "play_gui_galaxy_map_general_ambience";
const SOUND_AMBIENCE_END: &str = "stop_gui_galaxy_map_general_ambience";
/// The sound of a trip that starts aboard the player's ship.
const SOUND_TRAVEL_ABOARD: &str = "play_gui_interface_buttonclick";
const SOUND_TRAVEL: &str = "play_gui_galaxymap_travel_activate";

/// What the HUD, the window or the menu bar asked of the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    Toggle,
    Open,
    OpenAt(u64),
    Close,
    /// Escape, or B on a gamepad.
    Cancel,
    /// Close the map and open the world map window.
    WorldMap,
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

/// Goes back one view, or closes the map from its first view.
pub(super) fn cancel() {
    ask(Request::Cancel);
}

/// Closes the map and opens the world map window.
pub(super) fn show_world_map() {
    ask(Request::WorldMap);
}

/// Takes over what the player did in the window.
pub(super) fn take_action(action: MapAction) {
    match action {
        MapAction::Close => ask(Request::Close),
        MapAction::WorldMap => ask(Request::WorldMap),
        MapAction::Travel(area) => ask(Request::Travel(area)),
        MapAction::Ship => ask(Request::Ship),
        MapAction::Sound(event) => crate::ui_sound::request(event),
    }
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

/// Whether SWTOR's own movie shows the map, for comparison.
pub(crate) fn uses_movie() -> bool {
    static MOVIE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *MOVIE.get_or_init(|| std::env::var("OPENHERO_FLASH_GALAXY_MAP").is_ok_and(|v| v.trim() == "1"))
}

/// The player, as far as the map's rules go.
#[derive(Debug, Clone, Default, PartialEq)]
struct Traveller {
    /// Whether there is a player at all.
    exists: bool,
    /// The area the player is in, if it is on the map. Aboard the player's own
    /// ship this is where the ship is docked.
    here: Option<u64>,
    name: String,
    credits: i64,
    in_combat: bool,
    dead: bool,
    has_ship: bool,
    /// The legacy perks the character has.
    perks: Vec<u64>,
    /// The frame of the ship button's icon ([`ship_icon`]).
    ship: &'static str,
}

impl Traveller {
    /// Makes SWTOR's four checks before the map opens, which it makes again
    /// before a trip. All of them run, and the last one that fails gives the
    /// reason. A reason from before stays if none fails, and then the answer
    /// is still no.
    fn may_open(&self, why: &mut Option<u32>) -> bool {
        for (fails, reason) in [
            (!self.exists, line::NO_DATA),
            (!self.has_ship, line::NO_SHIP),
            (self.in_combat, line::IN_COMBAT),
            (self.dead, line::WHILE_DEAD),
        ] {
            if fails {
                *why = Some(reason);
            }
        }
        why.is_none()
    }

    /// What a trip to the landing zone `area` costs.
    fn cost(&self, map: &GalaxyMap, area: u64) -> i64 {
        map.cost(self.here, area, |perk| self.perks.contains(&perk))
    }
}

/// The legacy perks the character has. OpenHero has no perks yet. Once it
/// does, their record ids belong here, and the trips they pay for are free.
fn owned_perks(_world: &World) -> Vec<u64> {
    Vec::new()
}

/// The map for one character.
#[derive(Debug, Default)]
struct Chart {
    /// Everything in SWTOR's table. Distances and prices use it, because a
    /// place counts there even while the character does not see it.
    full: Arc<GalaxyMap>,
    /// What the character sees.
    seen: GalaxyMap,
    /// The landing zones that a trip may ask for
    /// ([`GalaxyMap::reachable`]).
    reachable: HashSet<u64>,
}

impl Chart {
    fn new(
        full: Arc<GalaxyMap>,
        holds: impl Fn(u64) -> bool,
        exists: impl Fn(u64) -> bool,
    ) -> Self {
        // Many landing zones share a condition.
        let mut known: HashMap<u64, bool> = HashMap::new();
        let mut test = |id: u64| *known.entry(id).or_insert_with(|| holds(id));
        let seen = full.for_character(&mut test, exists);
        let reachable = full.reachable(&mut test);
        Self {
            full,
            seen,
            reachable,
        }
    }

    /// SWTOR's checks before a trip, in its order. `why` gets the number of
    /// the line that says why not. It can hold a reason from before, which
    /// then counts too ([`Traveller::may_open`]).
    fn may_travel(&self, who: &Traveller, area: u64, why: &mut Option<u32>) -> bool {
        if area == 0 {
            *why = Some(line::NO_DATA);
            return false;
        }
        if who.here == Some(area) {
            *why = Some(line::BAD_DESTINATION);
            return false;
        }
        if !who.may_open(why) {
            return false;
        }
        if who.credits < who.cost(&self.full, area) {
            *why = Some(line::NOT_ENOUGH_CREDITS);
            return false;
        }
        if !self.reachable.contains(&area) {
            *why = Some(line::BAD_DESTINATION);
            return false;
        }
        true
    }

    /// The travel scripts and the name of the landing zone `area`, or the
    /// number of the line that says why the player cannot go there.
    fn trip(&self, who: &Traveller, area: u64) -> Result<(Vec<(u64, u64)>, String), u32> {
        let mut why = None;
        if !self.may_travel(who, area, &mut why) {
            return Err(why.unwrap_or(line::BAD_DESTINATION));
        }
        // The window never asks for a closed landing zone. SWTOR's server would
        // refuse one that got this far, and OpenHero has no other check.
        match self.seen.zone(area) {
            Some((place, zone)) if zone.open => Ok((place.scripts.clone(), zone.name.clone())),
            _ => Err(line::PROHIBITED),
        }
    }

    /// The line under a landing zone's name that says how far it is.
    fn distance(&self, who: &Traveller, area: u64) -> String {
        let (number, far) = match self.full.distance(who.here, area) {
            Some(Distance::Parsecs(far)) => (line::DISTANCE, far),
            Some(Distance::Kilometres(far)) => (line::KILOMETRES, far),
            None => return String::new(),
        };
        self.full
            .line(number)
            .replace("<<1>>", &crate::taxi::credits_text(far))
    }

    /// The places that the missions send the player to. SWTOR shows a marker
    /// only where the player could travel now, except that a lack of credits
    /// and a fight do not count. So there is none in the player's own area.
    fn markers(&self, who: &Traveller, missions: &[MissionNow]) -> Vec<(u64, MissionInfo)> {
        let mut out: Vec<(u64, MissionInfo)> = Vec::new();
        for mission in missions {
            // SWTOR clears this for each mission and not for each task.
            let mut why = None;
            for &area in &mission.areas {
                if self.full.place_of(area).is_none() {
                    continue;
                }
                let may = self.may_travel(who, area, &mut why);
                let shown = may || matches!(why, Some(line::NOT_ENOUGH_CREDITS | line::IN_COMBAT));
                let known = out
                    .iter()
                    .any(|(at, m)| *at == area && m.id == mission.info.id);
                if shown && !known {
                    out.push((area, mission.info.clone()));
                }
            }
        }
        out
    }

    /// Everything the window shows.
    fn data(&self, who: &Traveller, missions: &[MissionNow]) -> MapData {
        let markers = self.markers(who, missions);
        let regions = self.seen.regions.iter().map(|r| RegionInfo {
            id: r.record.id,
            name: r.name.clone(),
            clip: r.record.clip.clone(),
            zoom_to: place_at(r.record.zoom_to),
            zoom_percent: r.record.zoom_percent as f32,
        });
        let places = self
            .seen
            .planets
            .iter()
            .map(|p| self.place(p, who, &markers));
        MapData {
            regions: regions.collect(),
            places: places.collect(),
            here: who.here,
            player: who.name.clone(),
            credits: who.credits,
            in_combat: who.in_combat,
            // The ship button works for everyone in OpenHero, so it never
            // offers to buy the perk.
            ship_upsell: false,
            ship: who.ship,
        }
    }

    fn place(&self, p: &Planet, who: &Traveller, markers: &[(u64, MissionInfo)]) -> PlaceInfo {
        let region = self.seen.regions.iter().find(|r| r.record.id == p.region);
        PlaceInfo {
            area: p.area,
            name: p.name.clone(),
            region: p.region,
            region_name: region.map(|r| r.name.clone()).unwrap_or_default(),
            at: place_at(p.at),
            callout: p.callout.and_then(small),
            image: p.image.clone(),
            movie: p.movie.clone(),
            zones: p.zones.iter().map(|z| self.zone(z, who, markers)).collect(),
        }
    }

    fn zone(&self, z: &LandingZone, who: &Traveller, markers: &[(u64, MissionInfo)]) -> ZoneInfo {
        let here = who.here == Some(z.area);
        let missions = markers.iter().filter(|(area, _)| *area == z.area);
        ZoneInfo {
            area: z.area,
            name: z.name.clone(),
            at: place_at(z.at),
            callout: z.callout.and_then(small),
            icon: small(z.icon).unwrap_or(1),
            faction: small(z.faction).unwrap_or(1),
            faction_name: self.full.faction_name(z.faction).to_string(),
            description: z.description.clone(),
            min_level: u32::try_from(z.min_level).unwrap_or(0),
            max_level: u32::try_from(z.max_level).unwrap_or(0),
            open: z.open,
            distance: self.distance(who, z.area),
            cost: who.cost(&self.full, z.area),
            // OpenHero has no groups, so nobody but the player is anywhere.
            group: here.then(|| who.name.clone()).into_iter().collect(),
            missions: missions.map(|(_, mission)| mission.clone()).collect(),
            // OpenHero runs no events that the map would show.
            events: Vec::new(),
        }
    }
}

fn place_at([x, y]: [i64; 2]) -> Vec2 {
    Vec2::new(x as f32, y as f32)
}

fn small(n: i64) -> Option<u8> {
    u8::try_from(n).ok()
}

/// A tracked mission at its current step.
#[derive(Debug, Clone, Default, PartialEq)]
struct MissionNow {
    info: MissionInfo,
    /// The areas of its unfinished tasks, in the tasks' order.
    areas: Vec<u64>,
}

/// The category bits of a mission. OpenHero keeps the one category that a
/// mission's icon goes by, and not the whole field, so a mission with several
/// categories has fewer bits than in SWTOR.
fn kinds_of(mission: &Mission) -> u32 {
    use fmt_swtor::qst::MarkerKind;
    let mut kinds = match mission.marker {
        MarkerKind::Standard => KIND_STANDARD,
        MarkerKind::Story => KIND_STORY,
        MarkerKind::Repeatable => KIND_REPEATABLE,
        MarkerKind::Exploration => KIND_EXPLORATION,
        MarkerKind::Pvp => KIND_PVP,
        MarkerKind::Onboarding => KIND_ONBOARDING,
        MarkerKind::WorldArc => KIND_WORLD_ARC,
    };
    if mission.class_quest {
        kinds |= KIND_CLASS;
    }
    if mission.repeatable {
        kinds |= KIND_REPEATABLE;
    }
    kinds
}

/// The tracked missions that have a current step.
fn missions_now(
    missions: &Missions,
    log: &sim::quests::Log,
    untracked: &HashSet<u32>,
) -> Vec<MissionNow> {
    let mut out = Vec::new();
    for (id, progress) in log.iter() {
        let sim::quests::Progress::At(number) = progress else {
            continue;
        };
        let short = (id as u32).max(1);
        let Some(mission) = missions.get(id) else {
            continue;
        };
        let Some(step) = mission.step(number) else {
            continue;
        };
        if mission.hidden || untracked.contains(&short) {
            continue;
        }
        let done =
            |t: &swtor_world::quests::MissionTask| log.task_count(id, t.key) >= t.count.max(1);
        let open = step.tasks.iter().filter(|t| !done(t));
        out.push(MissionNow {
            info: MissionInfo {
                id: short,
                title: mission.label().to_string(),
                kinds: kinds_of(mission),
                // One finished task is enough for SWTOR.
                complete: step.tasks.iter().any(done),
            },
            areas: open.filter_map(|t| t.area).collect(),
        });
    }
    out
}

/// What the map's contents depend on. While the map is open, other contents
/// are made only after one of these has changed.
#[derive(Debug, Clone, PartialEq)]
struct Basis {
    who: Traveller,
    missions: Vec<MissionNow>,
    log: sim::quests::Log,
    level: u8,
}

/// The contents that were made last.
struct Made {
    basis: Basis,
    chart: Chart,
    data: Arc<MapData>,
}

/// The map the player asked for and does not see yet.
#[derive(Debug, Clone, Copy)]
struct Opening {
    target: Option<u64>,
}

/// What has to be looked up in files about the player. It is kept until the
/// map closes.
#[derive(Debug, Clone, Copy)]
struct Found {
    /// The area where the map shows them.
    here: Option<u64>,
    /// The record of their class.
    class: Option<u64>,
}

/// SWTOR's table, and the contents of the map for the character.
#[derive(Resource, Default)]
pub(super) struct GalaxyMapState {
    map: Option<Arc<GalaxyMap>>,
    /// The table being read, or the contents being made, on a worker.
    reading: Option<Task<Option<GalaxyMap>>>,
    making: Option<(Basis, Task<(Chart, MapData)>)>,
    made: Option<Made>,
    opening: Option<Opening>,
    /// The area the map was opened in.
    area: String,
    /// The area the player is in, and the one before it.
    area_now: Option<String>,
    area_before: Option<String>,
    found: Option<Found>,
    /// The cue that plays while the map is open.
    cue: Option<&'static str>,
    last_cancel: Option<Instant>,
}

fn here(world: &World) -> Option<String> {
    world
        .get_resource::<viewer::AreaPlay>()
        .map(|a| a.id.clone())
}

fn install(world: &World) -> Option<Arc<tor_vfs::Install>> {
    Some(world.get_resource::<viewer::SharedInstall>()?.0.clone())
}

/// The first of these areas that is on the map: the one the player is in, and
/// the one before it. The player's own ship counts as the place where it is
/// docked.
fn location(world: &World, map: &GalaxyMap) -> Option<u64> {
    let install = install(world)?;
    let state = world.resource::<GalaxyMapState>();
    [here(world), state.area_before.clone()]
        .into_iter()
        .flatten()
        .filter_map(|area| {
            area_exits::galaxy_location(&install, &area)
                .parse::<u64>()
                .ok()
        })
        .find(|area| map.place_of(*area).is_some())
}

/// The record of the player's class.
fn class_record(world: &World) -> Option<u64> {
    let install = install(world)?;
    let catalog = &world.get_resource::<viewer::SharedCatalog>()?.0;
    let class = viewer::run_env::var("OPENHERO_CLASS").ok()?;
    catalog.id_by_name(&install, &swtor_world::conditions::class_record(&class))
}

/// Whether the character's story has given them their ship. A character who
/// stands aboard it has it, whatever their missions say.
fn has_ship(world: &World, map: &GalaxyMap, class: Option<u64>) -> bool {
    if here(world).is_some_and(|area| area_exits::aboard_own_ship(&area)) {
        return true;
    }
    let (Some(class), Some(game)) = (class, world.get_resource::<crate::Game>()) else {
        return false;
    };
    // A table that cannot be read must not keep everyone from the map.
    if map.ship_unlocks.is_empty() {
        return true;
    }
    map.ship_unlocks
        .get(&class)
        .is_some_and(|variable| is_unlocked(&game.world.quests, *variable))
}

/// Whether a quest variable is set, or the quest it belongs to is finished.
fn is_unlocked(log: &sim::quests::Log, variable: u64) -> bool {
    let quest = swtor_world::talk::quest_of_variable(variable);
    log.variable(quest, variable)
        .is_some_and(|value| value != 0)
        || log.has_finished(quest)
}

/// The player as they are now.
fn traveller(world: &mut World, map: &GalaxyMap) -> Traveller {
    let before = world.resource::<GalaxyMapState>().found;
    let found = before.unwrap_or_else(|| Found {
        here: location(world, map),
        class: class_record(world),
    });
    world.resource_mut::<GalaxyMapState>().found = Some(found);
    let player = world
        .get_resource::<crate::Game>()
        .and_then(|g| Some((g.world.unit(viewer::PLAYER)?.alive(), g)))
        .map(|(alive, g)| (!alive, g.world.in_combat(viewer::PLAYER)));
    let (dead, in_combat) = player.unwrap_or_default();
    Traveller {
        exists: player.is_some(),
        here: found.here,
        name: crate::story::player_name(),
        credits: world
            .get_resource::<crate::taxi::Taxis>()
            .map_or(0, |t| t.credits()),
        in_combat,
        dead,
        has_ship: has_ship(world, map, found.class),
        perks: owned_perks(world),
        ship: viewer::run_env::var("OPENHERO_CLASS").map_or("", |class| ship_icon(&class)),
    }
}

fn basis(world: &mut World, map: &GalaxyMap) -> Basis {
    let who = traveller(world, map);
    let untracked = &world.resource::<Overlay>().untracked_quests;
    let game = world.get_resource::<crate::Game>();
    let missions = world
        .get_resource::<crate::QuestIndex>()
        .and_then(|q| q.missions.as_ref())
        .zip(game)
        .map(|(m, game)| missions_now(m, &game.world.quests, untracked))
        .unwrap_or_default();
    Basis {
        who,
        missions,
        log: game.map(|g| g.world.quests.clone()).unwrap_or_default(),
        level: game
            .and_then(|g| g.world.unit(viewer::PLAYER))
            .map_or(1, |u| u.level),
    }
}

/// SWTOR's table, once a worker has read it. The first call starts that.
/// `Err` means that it cannot be read.
fn table(world: &mut World) -> Result<Option<Arc<GalaxyMap>>, ()> {
    if let Some(map) = &world.resource::<GalaxyMapState>().map {
        return Ok(Some(map.clone()));
    }
    let (Some(install), Some(catalog)) = (
        install(world),
        world
            .get_resource::<viewer::SharedCatalog>()
            .map(|c| c.0.clone()),
    ) else {
        // The catalog of the game's records is still being built.
        return Ok(None);
    };
    let mut state = world.resource_mut::<GalaxyMapState>();
    let task = state.reading.get_or_insert_with(|| {
        AsyncComputeTaskPool::get().spawn(async move { GalaxyMap::load(&install, &catalog) })
    });
    let Some(read) = block_on(poll_once(task)) else {
        return Ok(None);
    };
    state.reading = None;
    state.map = read.map(Arc::new);
    state.map.clone().map(Some).ok_or(())
}

/// Starts to read the table ahead of time, so the first opening does not wait
/// for it. Returns whether that has begun.
pub(super) fn warm_up(world: &mut World) -> bool {
    let has_begun = |state: &GalaxyMapState| state.map.is_some() || state.reading.is_some();
    if world.get_resource::<GalaxyMapState>().is_none_or(has_begun) {
        return true;
    }
    table(world).is_err() || has_begun(world.resource::<GalaxyMapState>())
}

/// Makes the map's contents on a worker when what they depend on has changed.
/// Returns whether the contents at hand are up to date.
fn refresh(world: &mut World, map: &Arc<GalaxyMap>) -> bool {
    let now = basis(world, map);
    let mut state = world.resource_mut::<GalaxyMapState>();
    let state = &mut *state;
    if let Some((_, task)) = state.making.as_mut()
        && let Some((chart, data)) = block_on(poll_once(task))
        && let Some((basis, _)) = state.making.take()
    {
        state.made = Some(Made {
            basis,
            chart,
            data: Arc::new(data),
        });
    }
    if state.made.as_ref().is_some_and(|m| m.basis == now) {
        state.making = None;
        return true;
    }
    if state.making.as_ref().is_some_and(|(b, _)| *b == now) {
        return false;
    }
    let Some(install) = install(world) else {
        return false;
    };
    let ctx = crate::hydra_runner::EvalContext::from_world(world, Default::default());
    let (full, from) = (map.clone(), now.clone());
    let task = AsyncComputeTaskPool::get().spawn(async move {
        let chart = chart_for(full, &install, &ctx);
        let data = chart.data(&from.who, &from.missions);
        (chart, data)
    });
    world.resource_mut::<GalaxyMapState>().making = Some((now, task));
    false
}

/// The map as the character of `ctx` sees it.
fn chart_for(
    full: Arc<GalaxyMap>,
    install: &tor_vfs::Install,
    ctx: &crate::hydra_runner::EvalContext,
) -> Chart {
    Chart::new(
        full,
        |cnd| {
            crate::hydra_runner::conditions::conditional_holds(cnd, ctx).unwrap_or_else(|| {
                warn!("galaxy map: condition {cnd} cannot be read, so it does not hold");
                false
            })
        },
        |area| area_exits::area_exists(install, &area.to_string()),
    )
}

/// Tells the player something in the map's own words.
fn say(world: &mut World, line: &str) {
    if let Some(mut game) = world.get_resource_mut::<crate::Game>() {
        game.log.push(line.to_string());
    }
}

fn is_open(world: &World) -> bool {
    world
        .get_resource::<Overlay>()
        .is_some_and(|o| o.galaxy_map_open)
}

/// Goes on with opening the map. Nothing on the screen changes before the
/// window and its contents are both there, so the game never waits.
fn step_opening(world: &mut World) {
    let Some(opening) = world.resource::<GalaxyMapState>().opening else {
        return;
    };
    let give_up = |world: &mut World| world.resource_mut::<GalaxyMapState>().opening = None;
    if here(world).is_none() {
        give_up(world);
        return;
    }
    let map = match table(world) {
        Ok(Some(map)) => map,
        Ok(None) => return,
        Err(()) => {
            warn!("galaxy map: the game's map could not be read");
            give_up(world);
            return;
        }
    };
    let mut why = None;
    if !traveller(world, &map).may_open(&mut why) {
        say(world, map.line(why.unwrap_or(line::NO_DATA)));
        give_up(world);
        return;
    }
    if !uses_movie() {
        match galaxy_map::kit(world) {
            Kit::Ready => {}
            Kit::Reading => {
                // The contents are made meanwhile.
                refresh(world, &map);
                return;
            }
            Kit::Missing => {
                say(world, map.line(line::NO_DATA));
                give_up(world);
                return;
            }
        }
    }
    if refresh(world, &map) {
        give_up(world);
        open(world, opening.target);
    }
}

/// Opens the map with the contents that were made for it.
fn open(world: &mut World, target: Option<u64>) {
    let area = here(world).unwrap_or_default();
    let mut state = world.resource_mut::<GalaxyMapState>();
    state.area = area;
    state.last_cancel = None;
    let Some(made) = &state.made else { return };
    let data = made.data.clone();
    let target = target.filter(|t| is_shown(&data, *t));
    start_music(world);
    crate::ui_sound::request(SOUND_OPEN);
    crate::ui_sound::request(SOUND_AMBIENCE);
    let mut overlay = world.resource_mut::<Overlay>();
    overlay.close_panels_for_galaxy_map();
    overlay.galaxy_map_open = true;
    if uses_movie() {
        flash_map::open(&overlay.thread, &data, target);
    } else {
        hide_hud(&overlay.thread);
        galaxy_map::open(world, data, target);
    }
}

fn is_shown(data: &MapData, area: u64) -> bool {
    data.places
        .iter()
        .any(|p| p.area == area || p.zones.iter().any(|z| z.area == area))
}

/// Puts the HUD in the state it has while the galaxy map is open, without the
/// movie's own map window.
///
/// The movie hides every part whose filter lacks the map's bit and shows them
/// again afterwards. The map window is one of the parts that has the bit. It
/// exists from the time the HUD has loaded, and its clips load when it opens.
/// With an empty filter the movie refuses to open it, so its clips never load,
/// it asks for no data, and it is not in the movie's order for Escape. Closing
/// a window that never opened does nothing, which already happens with it at
/// every other change of the HUD's state.
fn hide_hud(thread: &flash_hud::HudThread) {
    thread.set_variable(
        "_global.as.UI.Window.GalaxyMapWindow.GalaxyMapWindow.m_instance",
        "m_filterTypes",
        Value::Number(0.0),
    );
    thread.invoke("setGalaxyMapModeEnabled", vec![Value::Bool(true)]);
}

fn close(world: &mut World) {
    let mut overlay = world.resource_mut::<Overlay>();
    if !std::mem::take(&mut overlay.galaxy_map_open) {
        return;
    }
    end_music(world);
    crate::ui_sound::request(SOUND_CLOSE);
    crate::ui_sound::request(SOUND_AMBIENCE_END);
    galaxy_map::close(world);
    world
        .resource::<Overlay>()
        .thread
        .invoke("setGalaxyMapModeEnabled", vec![Value::Bool(false)]);
    let mut state = world.resource_mut::<GalaxyMapState>();
    // What the contents depend on can change unseen while the map is closed.
    (state.made, state.making, state.found) = (None, None, None);
}

/// The frame of the ship button's icon for a class. Two classes of one side
/// share a ship. It is empty for an unknown class.
fn ship_icon(class: &str) -> &'static str {
    match class {
        "jedi_knight" | "jedi_wizard" => "jedi",
        "sith_warrior" | "sith_sorcerer" => "sith",
        "trooper" => "trooper",
        "smuggler" => "smuggler",
        "spy" => "agent",
        "bounty_hunter" => "bountyhunter",
        _ => "",
    }
}

/// The music of a class while the map is open. Both Jedi classes share one
/// cue, and so do both Sith classes.
fn class_cue(class: &str) -> Option<&'static str> {
    Some(match class {
        "jedi_knight" | "jedi_wizard" => "playmusic_eventtheme_class_jedi_tension_galaxymap",
        "sith_warrior" | "sith_sorcerer" => "playmusic_eventtheme_class_sith_tension_galaxymap",
        "trooper" => "playmusic_eventtheme_class_trooper_tension_galaxymap",
        "smuggler" => "playmusic_eventtheme_class_smuggler_tension_galaxymap",
        "spy" => "playmusic_eventtheme_class_agent_tension_galaxymap",
        "bounty_hunter" => "playmusic_eventtheme_class_bountyhunter_tension_galaxymap",
        _ => return None,
    })
}

/// Starts the class's music, if the loaded music has it.
fn start_music(world: &mut World) {
    let cue = viewer::run_env::var("OPENHERO_CLASS")
        .ok()
        .and_then(|class| class_cue(&class));
    let (Some(cue), Some(mut music)) = (cue, world.get_resource_mut::<viewer_music::MusicPlayer>())
    else {
        return;
    };
    // A scene's own music goes on.
    if music.in_cutscene_cue || music.pending_cue.is_some() {
        return;
    }
    let known = music.bank.as_ref().is_some_and(|bank| {
        let event = music.event_table.as_ref().and_then(|t| t.get(cue));
        event.is_some_and(|e| !bank.resolve_cue(&e.event).is_empty())
            || !bank.resolve_cue(cue).is_empty()
    });
    if !known {
        debug!("galaxy map: the area's music has no {cue}");
        return;
    }
    music.pending_cue = Some(cue.to_string());
    world.resource_mut::<GalaxyMapState>().cue = Some(cue);
}

/// Ends the map's music, and the area's own comes back.
fn end_music(world: &mut World) {
    let Some(cue) = world.resource_mut::<GalaxyMapState>().cue.take() else {
        return;
    };
    let Some(mut music) = world.get_resource_mut::<viewer_music::MusicPlayer>() else {
        return;
    };
    let plays = music.in_cutscene_cue;
    // Another cue may have taken over since.
    let ours = |name: &Option<String>| name.as_deref().is_none_or(|name| name == cue);
    if !ours(&music.pending_cue) || (plays && !ours(&music.cue_name)) {
        return;
    }
    music.drop_waiting_cue();
    if plays {
        music.in_cutscene_cue = false;
        music.pending_cue = None;
        music.cue_name = None;
        music.cue_restart = false;
        music.resume_zone = true;
    }
}

/// Travels to the landing zone `area` for its price.
fn travel(world: &mut World, area: u64) {
    let Some(map) = world.resource::<GalaxyMapState>().map.clone() else {
        return;
    };
    let who = traveller(world, &map);
    let Some(made) = &world.resource::<GalaxyMapState>().made else {
        return;
    };
    let (scripts, name) = match made.chart.trip(&who, area) {
        Ok(trip) => trip,
        Err(why) => {
            say(world, map.line(why));
            return;
        }
    };
    let cost = who.cost(&map, area);
    if cost > 0
        && let Some(mut taxis) = world.get_resource_mut::<crate::taxi::Taxis>()
    {
        taxis.set_credits(who.credits - cost);
    }
    let aboard = here(world).is_some_and(|area| area_exits::aboard_own_ship(&area));
    crate::ui_sound::request(if aboard {
        SOUND_TRAVEL_ABOARD
    } else {
        SOUND_TRAVEL
    });
    say(world, &map.line(line::TRAVELING).replace("<<1>>", &name));
    let script = travel_script(world, &scripts);
    close(world);
    area_exits::ask_galaxy_trip(GalaxyTrip::To {
        area: area.to_string(),
        script,
    });
}

/// The travel script a planet has for the player's class.
fn travel_script(world: &World, scripts: &[(u64, u64)]) -> Option<String> {
    let class = class_record(world)?;
    let (_, script) = scripts.iter().find(|(c, _)| *c == class)?;
    let catalog = &world.get_resource::<viewer::SharedCatalog>()?.0;
    let install = install(world)?;
    catalog.name_by_id(&install, *script)
}

/// Takes the player to their ship, from anywhere but the ship. In SWTOR this
/// takes a legacy perk. In OpenHero it is free for everyone with a ship.
fn board(world: &mut World) {
    let Some(map) = world.resource::<GalaxyMapState>().map.clone() else {
        return;
    };
    let mut why = None;
    if !traveller(world, &map).may_open(&mut why) {
        say(world, map.line(why.unwrap_or(line::NO_DATA)));
        return;
    }
    close(world);
    area_exits::ask_galaxy_trip(GalaxyTrip::Ship);
}

/// Goes back one view. The first view closes the map, and so does a second
/// press within a moment from any view.
fn step_back(world: &mut World) {
    let now = Instant::now();
    let mut state = world.resource_mut::<GalaxyMapState>();
    let before = state.last_cancel.replace(now);
    if before.is_some_and(|at| now.duration_since(at) < DOUBLE_ESCAPE) {
        close(world);
    } else if uses_movie() {
        flash_map::cancel(&world.resource::<Overlay>().thread);
    } else {
        galaxy_map::cancel(world);
    }
}

/// Opens the world map window in place of the galaxy map, with the command
/// that the menu bar uses.
fn to_world_map(world: &mut World) {
    close(world);
    world.resource_mut::<Overlay>().local_commands.push((
        "cmdOpenHeroMenubarSelect".to_string(),
        vec![Value::String("world_map".to_string())],
    ));
}

/// Whether something the map must not cover has come up: another area, a
/// conversation, or the choice of a character.
fn must_close(world: &World) -> bool {
    here(world).as_deref() != Some(&world.resource::<GalaxyMapState>().area)
        || (!uses_movie()
            && world
                .get_resource::<crate::Game>()
                .is_some_and(|g| g.talk.is_some()))
        || crate::charselect::active()
}

/// Answers what was asked of the map since the last frame, and keeps its
/// contents up to date.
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
    let now = here(world);
    let mut state = world.resource_mut::<GalaxyMapState>();
    // There is no area while the next one loads.
    if now.is_some() && state.area_now != now {
        state.area_before = std::mem::replace(&mut state.area_now, now);
        state.opening = None;
    }
    if is_open(world) && must_close(world) {
        close(world);
    }
    for request in asked {
        answer(world, request);
    }
    step_opening(world);
    if is_open(world) {
        keep_current(world);
    }
}

fn answer(world: &mut World, request: Request) {
    let target = match request {
        Request::OpenAt(area) => Some(area),
        _ => None,
    };
    match request {
        Request::Toggle if is_open(world) => close(world),
        // A second press before the map is there takes the first one back.
        Request::Toggle if world.resource::<GalaxyMapState>().opening.is_some() => {
            world.resource_mut::<GalaxyMapState>().opening = None;
        }
        Request::Open | Request::OpenAt(_) if is_open(world) => {
            if let Some(area) = target {
                show_place(world, area);
            }
        }
        Request::Toggle | Request::Open | Request::OpenAt(_) => {
            let mut state = world.resource_mut::<GalaxyMapState>();
            state.opening = Some(Opening { target });
            (state.found, state.made, state.making) = (None, None, None);
        }
        Request::Close => close(world),
        // A second press in the same moment finds the map closed, so a trip is
        // paid for once.
        Request::Cancel if is_open(world) => step_back(world),
        Request::WorldMap if is_open(world) => to_world_map(world),
        Request::Travel(area) if is_open(world) => travel(world, area),
        Request::Ship if is_open(world) => board(world),
        Request::Cancel | Request::WorldMap | Request::Travel(_) | Request::Ship => {}
    }
}

/// Moves the open map to a place.
fn show_place(world: &mut World, area: u64) {
    let made = &world.resource::<GalaxyMapState>().made;
    if !made.as_ref().is_some_and(|m| is_shown(&m.data, area)) {
        return;
    }
    if uses_movie() {
        flash_map::show_place(&world.resource::<Overlay>().thread, area);
    } else {
        galaxy_map::open_at(world, area);
    }
}

/// Gives the open map new contents once they are made.
fn keep_current(world: &mut World) {
    // The movie gets its contents once, as it opens.
    if uses_movie() {
        return;
    }
    let Some(map) = world.resource::<GalaxyMapState>().map.clone() else {
        return;
    };
    if !refresh(world, &map) {
        return;
    }
    let made = world.resource::<GalaxyMapState>().made.as_ref();
    if let Some(data) = made.map(|m| m.data.clone()) {
        galaxy_map::set_data(world, data);
    }
}

/// The comparison path: SWTOR's own movie draws the map. It is used only with
/// `OPENHERO_FLASH_GALAXY_MAP=1`, and can go once the window is approved.
mod flash_map {
    use super::{MapData, Value};

    /// The most landing zones one planet is given. The movie's planet view
    /// has places for this many.
    const MAX_ZONES: usize = 11;

    pub(super) fn open(thread: &flash_hud::HudThread, data: &MapData, target: Option<u64>) {
        flash_hud::set_answers_batch(answers(data));
        thread.invoke("setGalaxyMapModeEnabled", vec![Value::Bool(true)]);
        if let Some(target) = target {
            show_place(thread, target);
        }
    }

    pub(super) fn show_place(thread: &flash_hud::HudThread, area: u64) {
        thread.invoke("openGalaxyMapToLocation", vec![id(area)]);
    }

    /// A planet's view goes back to the galaxy, and the galaxy's asks the
    /// host to close the map.
    pub(super) fn cancel(thread: &flash_hud::HudThread) {
        thread.invoke_function("onHandleGUICancel", vec![]);
    }

    fn text(s: impl Into<String>) -> Value {
        Value::String(s.into())
    }

    fn number(n: impl Into<f64>) -> Value {
        Value::Number(n.into())
    }

    /// Area and region ids do not fit a Flash number, so they go as text.
    pub(super) fn id(n: impl ToString) -> Value {
        Value::String(n.to_string())
    }

    /// Where a label sits round its place, or null for the movie's own choice.
    fn callout(c: Option<u8>) -> Value {
        c.map_or(Value::Null, number)
    }

    /// Every answer the movie asks for as its window loads.
    pub(super) fn answers(data: &MapData) -> Vec<(String, Value)> {
        let mut regions = Vec::new();
        for r in &data.regions {
            regions.extend([
                id(r.id),
                text(&r.name),
                text(&r.clip),
                number(r.zoom_to.x),
                number(r.zoom_to.y),
                number(r.zoom_percent),
            ]);
        }
        let (mut planets, mut quests, mut out) = (Vec::new(), Vec::new(), Vec::new());
        for p in &data.places {
            let zones = &p.zones[..p.zones.len().min(MAX_ZONES)];
            // The movie has one price for each place.
            let cost = zones.iter().map(|z| z.cost).max().unwrap_or(0);
            planets.extend([
                id(p.area),
                number(p.at.x),
                number(p.at.y),
                text(&p.image),
                text(&p.movie),
                text(&p.name),
                callout(p.callout),
                Value::Number(cost as f64),
                id(p.region),
                text(&p.region_name),
                number(zones.len() as u32),
            ]);
            for z in zones {
                planets.extend([
                    id(z.area),
                    Value::Bool(z.open),
                    text(&z.name),
                    number(z.at.x),
                    number(z.at.y),
                    number(z.icon),
                    callout(z.callout),
                    text(&z.faction_name),
                    number(z.faction),
                    text(&z.description),
                    number(z.min_level),
                    number(z.max_level),
                ]);
                out.push((
                    format!("getsForGUIGalaxyMapTravelDistance:{}", z.area),
                    text(&z.distance),
                ));
                for m in &z.missions {
                    quests.extend([
                        id(z.area),
                        number(m.id),
                        text(&m.title),
                        number(m.kinds),
                        Value::Bool(m.complete),
                    ]);
                }
            }
        }
        let place = data
            .here
            .map_or_else(Vec::new, |h| vec![id(h), text(&data.player)]);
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
}

#[cfg(test)]
mod tests {
    use super::super::galaxy_map::types::MapInput;
    use super::super::galaxy_map::{
        GalaxyWindow, MapTargetId, MapView, draw_to_pixels, run_for_tests,
        window_and_movies_for_tests, window_for_tests,
    };
    use super::flash_map::{answers, id};
    use super::*;

    fn landing(area: u64) -> LandingZone {
        LandingZone {
            area,
            name: format!("Zone {area}"),
            open: true,
            ..Default::default()
        }
    }

    fn planet(area: u64, zones: u64) -> Planet {
        Planet {
            area,
            cost: 500,
            at: [area as i64, 0],
            zones: (0..zones).map(|i| landing(area + i)).collect(),
            ..Default::default()
        }
    }

    /// Places 100 to 102, 200 and 300, each open to everyone.
    fn galaxy() -> Arc<GalaxyMap> {
        let lines = [
            (line::DISTANCE, "Distance: <<1>> Parsecs"),
            (line::KILOMETRES, "<<1>> KILOMETERS"),
        ];
        Arc::new(GalaxyMap {
            planets: vec![planet(100, 3), planet(200, 1), planet(300, 1)],
            lines: lines.map(|(n, t)| (n, t.to_string())).into(),
            factions: [(2, "Republic".to_string())].into(),
            ..Default::default()
        })
    }

    fn chart() -> Chart {
        Chart::new(galaxy(), |_| true, |_| true)
    }

    /// A player at 100 who may do everything.
    fn ona() -> Traveller {
        Traveller {
            exists: true,
            here: Some(100),
            name: "Ona".into(),
            credits: 10_000,
            has_ship: true,
            ..Default::default()
        }
    }

    fn mission(id: u32, areas: &[u64]) -> MissionNow {
        MissionNow {
            info: MissionInfo {
                id,
                title: "The Death Mark".into(),
                kinds: KIND_STORY,
                complete: false,
            },
            areas: areas.to_vec(),
        }
    }

    /// Why a trip is refused, or `None` if it is not.
    fn refused(chart: &Chart, who: &Traveller, area: u64) -> Option<u32> {
        chart.trip(who, area).err()
    }

    #[test]
    fn the_last_check_that_fails_says_why_the_map_stays_shut() {
        let why = |who: &Traveller| {
            let mut why = None;
            assert_eq!(who.may_open(&mut why), why.is_none());
            why
        };
        let mut who = ona();
        assert_eq!(why(&who), None);
        who.exists = false;
        assert_eq!(why(&who), Some(line::NO_DATA));
        who.has_ship = false;
        assert_eq!(why(&who), Some(line::NO_SHIP));
        who.in_combat = true;
        assert_eq!(why(&who), Some(line::IN_COMBAT));
        who.dead = true;
        assert_eq!(why(&who), Some(line::WHILE_DEAD));
    }

    #[test]
    fn an_older_reason_keeps_the_answer_at_no() {
        let mut why = Some(line::BAD_DESTINATION);
        assert!(!ona().may_open(&mut why));
        assert_eq!(why, Some(line::BAD_DESTINATION));
    }

    #[test]
    fn a_trip_is_checked_in_order() {
        let chart = chart();
        let mut who = ona();
        assert_eq!(refused(&chart, &who, 200), None);
        assert_eq!(refused(&chart, &who, 0), Some(line::NO_DATA));
        assert_eq!(refused(&chart, &who, 100), Some(line::BAD_DESTINATION));
        // It is not on the map.
        assert_eq!(refused(&chart, &who, 999), Some(line::BAD_DESTINATION));
        who.credits = 499;
        assert_eq!(refused(&chart, &who, 200), Some(line::NOT_ENOUGH_CREDITS));
        // The trip within one place costs nothing.
        assert_eq!(refused(&chart, &who, 101), None);
        who.in_combat = true;
        assert_eq!(refused(&chart, &who, 200), Some(line::IN_COMBAT));
        // The current place is checked before the fight.
        assert_eq!(refused(&chart, &who, 100), Some(line::BAD_DESTINATION));
    }

    #[test]
    fn a_closed_landing_zone_is_refused() {
        let mut map = (*galaxy()).clone();
        // Everyone sees 200, and nobody may travel there.
        map.planets[1].zones[0].travel_if = Some(7);
        // Nobody sees 300, and nobody may travel there.
        let hidden = &mut map.planets[2].zones[0];
        (hidden.visible_if, hidden.travel_if) = (Some(7), Some(7));
        let chart = Chart::new(Arc::new(map), |_| false, |_| true);
        assert_eq!(refused(&chart, &ona(), 200), Some(line::PROHIBITED));
        assert_eq!(refused(&chart, &ona(), 300), Some(line::BAD_DESTINATION));
        let data = chart.data(&ona(), &[]);
        assert_eq!(data.places.len(), 2);
        assert!(!data.places[1].zones[0].open);
    }

    #[test]
    fn the_window_gets_prices_and_distances_from_where_the_player_is() {
        let chart = chart();
        let zone = |data: &MapData, area: u64| {
            let mut all = data.places.iter().flat_map(|p| &p.zones);
            let found = all.find(|z| z.area == area);
            found.expect("a landing zone").clone()
        };
        let data = chart.data(&ona(), &[]);
        assert_eq!(zone(&data, 200).cost, 500);
        assert_eq!(zone(&data, 200).distance, "Distance: 3,000 Parsecs");
        assert_eq!(zone(&data, 101).cost, 0);
        assert_eq!(zone(&data, 101).distance, "0 KILOMETERS");
        assert_eq!(zone(&data, 100).group, ["Ona"]);
        assert!(zone(&data, 200).group.is_empty());
        // From nowhere on the map the way starts at the map's corner.
        let lost = Traveller {
            here: None,
            ..ona()
        };
        let data = chart.data(&lost, &[]);
        assert_eq!(data.here, None);
        assert_eq!(zone(&data, 200).cost, 0);
        assert_eq!(zone(&data, 200).distance, "Distance: 6,000 Parsecs");
    }

    #[test]
    fn a_perk_pays_for_the_trip() {
        let mut map = (*galaxy()).clone();
        map.planets[1].free_perks = vec![70, 71];
        let chart = Chart::new(Arc::new(map), |_| true, |_| true);
        let who = Traveller {
            perks: vec![71],
            credits: 0,
            ..ona()
        };
        assert_eq!(refused(&chart, &who, 200), None);
        assert_eq!(refused(&chart, &who, 300), Some(line::NOT_ENOUGH_CREDITS));
    }

    #[test]
    fn a_neutral_landing_zone_names_no_faction() {
        let mut map = (*galaxy()).clone();
        map.planets[0].zones[0].faction = 2;
        map.planets[1].zones[0].faction = 1;
        let chart = Chart::new(Arc::new(map), |_| true, |_| true);
        let data = chart.data(&ona(), &[]);
        assert_eq!(data.places[0].zones[0].faction_name, "Republic");
        assert_eq!(data.places[1].zones[0].faction_name, "");
    }

    #[test]
    fn a_marker_is_only_where_the_player_could_go() {
        let chart = chart();
        let areas = |who: &Traveller, areas: &[u64]| -> Vec<u64> {
            let all = chart.markers(who, &[mission(7, areas)]);
            all.into_iter().map(|(area, _)| area).collect()
        };
        // 999 is not on the map, and 200 counts once.
        assert_eq!(areas(&ona(), &[200, 999, 200, 300]), [200, 300]);
        assert!(areas(&ona(), &[100]).is_empty());
        // A reason counts for the rest of the mission.
        assert!(areas(&ona(), &[100, 200]).is_empty());
        assert_eq!(areas(&ona(), &[200, 100]), [200]);
        let poor = Traveller {
            credits: 0,
            ..ona()
        };
        assert_eq!(areas(&poor, &[200]), [200]);
        let fighting = Traveller {
            in_combat: true,
            ..ona()
        };
        assert_eq!(areas(&fighting, &[200]), [200]);
        let dead = Traveller {
            dead: true,
            ..ona()
        };
        assert!(areas(&dead, &[200]).is_empty());
    }

    #[test]
    fn a_marker_shows_the_step_the_mission_is_at() {
        use swtor_world::quests::{MissionStep, MissionTask};
        let task = |key: u32, area: u64| MissionTask {
            key,
            count: 1,
            area: Some(area),
            ..Default::default()
        };
        let step = MissionStep {
            number: 1,
            tasks: vec![task(1, 200), task(2, 300)],
            ..Default::default()
        };
        let one = |id: u64| Mission {
            id,
            name: format!("qst.{id}"),
            steps: vec![step.clone()],
            ..Default::default()
        };
        let hidden = Mission {
            hidden: true,
            ..one(8)
        };
        let missions = Missions::from_list(vec![one(7), hidden, one(9), one(10)]);
        let mut log = sim::quests::Log::default();
        for id in [7, 8, 9, 10] {
            log.take(id);
            log.set_step(id, 1);
        }
        log.finish(10);
        // The player does not track mission 9.
        let untracked = HashSet::from([9]);
        let now = missions_now(&missions, &log, &untracked);
        assert_eq!(now.len(), 1);
        assert_eq!((now[0].info.id, now[0].info.complete), (7, false));
        assert_eq!(now[0].areas, [200, 300]);
        log.add_task(7, 1, 1);
        let now = missions_now(&missions, &log, &untracked);
        assert!(now[0].info.complete);
        assert_eq!(now[0].areas, [300]);
        // A step that the mission does not have is no current step.
        log.set_step(7, 5);
        assert!(missions_now(&missions, &log, &untracked).is_empty());
    }

    #[test]
    fn a_mission_has_every_category_that_is_known() {
        use fmt_swtor::qst::MarkerKind;
        let mission = |marker, class_quest, repeatable| {
            kinds_of(&Mission {
                marker,
                class_quest,
                repeatable,
                ..Default::default()
            })
        };
        assert_eq!(mission(MarkerKind::Standard, false, false), 8);
        assert_eq!(mission(MarkerKind::Story, true, false), 1 | 16);
        assert_eq!(mission(MarkerKind::Exploration, false, true), 32 | 64);
        assert_eq!(mission(MarkerKind::WorldArc, false, false), 1 << 23);
    }

    #[test]
    fn the_ship_comes_with_its_mission() {
        let variable = 0x1234_0000_0001;
        let quest = swtor_world::talk::quest_of_variable(variable);
        let mut log = sim::quests::Log::default();
        assert!(!is_unlocked(&log, variable));
        log.set_variable(quest, variable, 0);
        assert!(!is_unlocked(&log, variable));
        log.set_variable(quest, variable, 1);
        assert!(is_unlocked(&log, variable));
        let mut log = sim::quests::Log::default();
        log.take(quest);
        log.finish(quest);
        assert!(is_unlocked(&log, variable));
    }

    #[test]
    fn every_class_has_a_cue_and_a_ship_icon() {
        for class in ["jedi_knight", "jedi_wizard", "trooper", "smuggler"]
            .into_iter()
            .chain(["sith_warrior", "sith_sorcerer", "spy", "bounty_hunter"])
        {
            assert!(class_cue(class).is_some(), "{class}");
            assert!(!ship_icon(class).is_empty(), "{class}");
        }
        assert_eq!(class_cue("nobody"), None);
        assert_eq!(ship_icon("spy"), "agent");
        assert_eq!(ship_icon("jedi_wizard"), "jedi");
        let who = Traveller {
            ship: "sith",
            ..ona()
        };
        assert_eq!(chart().data(&who, &[]).ship, "sith");
    }

    fn list(all: &[(String, Value)], call: &str) -> Vec<Value> {
        match &all.iter().find(|(k, _)| k == call).unwrap().1 {
            Value::List(l) => l.clone(),
            other => panic!("{call}: {other:?}"),
        }
    }

    #[test]
    fn the_movie_takes_11_values_for_a_planet_and_12_for_a_landing_zone() {
        let big = 4_611_686_019_869_492_753;
        let map = GalaxyMap {
            planets: vec![planet(big, 1), planet(100, 3), planet(300, 14)],
            ..Default::default()
        };
        let chart = Chart::new(Arc::new(map), |_| true, |_| true);
        let all = answers(&chart.data(&ona(), &[mission(7, &[big])]));
        let pois = list(&all, "getsForGUIGalaxyMapPOIData");
        // The movie's planet view has places for 11 landing zones.
        assert_eq!(pois.len(), 3 * 11 + (1 + 3 + 11) * 12);
        assert_eq!(pois[0], id(big), "ids keep every digit");
        assert_eq!(list(&all, "getsForGUIGalaxyMapQuestData").len(), 5);
        assert_eq!(
            list(&all, "getsForGUIGroupCurrentLocationAreaIDs"),
            vec![id(100), Value::String("Ona".into())]
        );
    }

    /// The places that the movie was given before the window was rebuilt. The
    /// two values whose rules have changed since are left empty: the price of
    /// a place and the name of a faction.
    fn places_before(map: &GalaxyMap) -> Vec<Value> {
        let text = |s: &str| Value::String(s.to_string());
        let number = |n: i64| Value::Number(n as f64);
        let callout = |c: Option<i64>| c.map_or(Value::Null, number);
        let mut out = Vec::new();
        for p in &map.planets {
            let region = map.regions.iter().find(|r| r.record.id == p.region);
            let zones = &p.zones[..p.zones.len().min(11)];
            out.extend([
                id(p.area),
                number(p.at[0]),
                number(p.at[1]),
                text(&p.image),
                text(&p.movie),
                text(&p.name),
                callout(p.callout),
                Value::Undefined,
                id(p.region),
                text(region.map_or("", |r| &r.name)),
                number(zones.len() as i64),
            ]);
            for z in zones {
                out.extend([
                    id(z.area),
                    Value::Bool(z.open),
                    text(&z.name),
                    number(z.at[0]),
                    number(z.at[1]),
                    number(z.icon),
                    callout(z.callout),
                    Value::Undefined,
                    number(z.faction),
                    text(&z.description),
                    number(z.min_level),
                    number(z.max_level),
                ]);
            }
        }
        out
    }

    /// Checks that the window gets what the movie got, where the rules are the
    /// same.
    fn agrees_with_before(chart: &Chart, who: &Traveller) {
        let all = answers(&chart.data(who, &[]));
        let now = list(&all, "getsForGUIGalaxyMapPOIData");
        let before = places_before(&chart.seen);
        assert_eq!(now.len(), before.len());
        for (i, (now, before)) in now.iter().zip(&before).enumerate() {
            assert!(now == before || *before == Value::Undefined, "value {i}");
        }
        let mut regions = Vec::new();
        for r in &chart.seen.regions {
            regions.extend([
                id(r.record.id),
                Value::String(r.name.clone()),
                Value::String(r.record.clip.clone()),
                Value::Number(r.record.zoom_to[0] as f64),
                Value::Number(r.record.zoom_to[1] as f64),
                Value::Number(r.record.zoom_percent as f64),
            ]);
        }
        assert_eq!(list(&all, "getsForGUIGalaxyMapRegionData"), regions);
    }

    #[test]
    fn the_contents_are_those_the_movie_had() {
        let mut map = (*galaxy()).clone();
        let place = &mut map.planets[0];
        (place.callout, place.zones[0].icon) = (Some(3), 2);
        for z in map.planets.iter_mut().flat_map(|p| &mut p.zones) {
            (z.icon, z.faction) = (z.icon.max(1), 1);
        }
        let chart = Chart::new(Arc::new(map), |_| true, |_| true);
        agrees_with_before(&chart, &ona());
    }

    /// The size of the window in the tests.
    const SCREEN: UVec2 = UVec2::new(1280, 720);

    /// What the window asked the host for, besides sounds.
    fn asked(window: &mut GalaxyWindow) -> Vec<MapAction> {
        let mut all = window.take_actions();
        all.retain(|action| !matches!(action, MapAction::Sound(_)));
        all
    }

    /// Presses a part of the window with the mouse, and returns what the
    /// window asked for.
    fn press(window: &mut GalaxyWindow, id: MapTargetId) -> Vec<MapAction> {
        let all = window.targets();
        let Some(part) = all.iter().find(|part| part.id == id) else {
            panic!("no part {id:?} among {all:?}");
        };
        let at = part.rect.center();
        window.input(MapInput::Move(at));
        run_for_tests(window, 0.3);
        window.input(MapInput::Press(at));
        run_for_tests(window, 0.1);
        window.input(MapInput::Release(at));
        run_for_tests(window, 2.0);
        asked(window)
    }

    fn place_shown(window: &GalaxyWindow) -> Option<u64> {
        match window.view() {
            MapView::Place { area, .. } => Some(area),
            MapView::Galaxy { .. } => None,
        }
    }

    /// Follows real planets from the game's table to the window's contents,
    /// for characters of both sides, new and with every mission done, then
    /// runs the real window on them. Does nothing without an install.
    /// Draws the map at several screen sizes into the folder that
    /// `GALAXY_MAP_SHOTS` names, to compare them with SWTOR by eye. It needs the
    /// game and a graphics driver. `GALAXY_MAP_SIZE`, such as `3840x2160`, draws
    /// only that size.
    #[test]
    #[ignore = "draws pictures to look at"]
    fn draws_the_map_at_every_screen_size() {
        let (Some(root), Ok(dir)) = (tor_vfs::Install::find(), std::env::var("GALAXY_MAP_SHOTS"))
        else {
            eprintln!("skipping: no SWTOR install or no GALAXY_MAP_SHOTS");
            return;
        };
        let only = std::env::var("GALAXY_MAP_SIZE").ok();
        let install = Arc::new(tor_vfs::Install::open(&root).expect("open the install"));
        let catalog = Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install));
        let map = Arc::new(GalaxyMap::load(&install, &catalog).expect("the galaxy map"));
        // Every place shows, as for a character far into the story.
        let chart = Chart::new(map.clone(), |_| true, |_| true);
        let zone = |name: &str| {
            let place = map.planets.iter().find(|p| p.name == name).expect(name);
            (place.area, place.zones[0].area)
        };
        let who = Traveller {
            here: Some(zone("Coruscant").1),
            credits: 1_000_000,
            ship: "jedi",
            ..ona()
        };
        let data = Arc::new(chart.data(&who, &[]));
        for (w, h) in [
            (1280, 720),
            (1280, 800),
            (1600, 1200),
            (1920, 1080),
            (2560, 1440),
            (3440, 1440),
            (3840, 2160),
        ] {
            if only
                .as_ref()
                .is_some_and(|only| *only != format!("{w}x{h}"))
            {
                continue;
            }
            let size = UVec2::new(w, h);
            let (mut window, library) =
                window_and_movies_for_tests(install.clone(), size.as_vec2()).expect("the window");
            window.set_data(data.clone());
            let save = |window: &mut GalaxyWindow, name: &str| {
                let started = Instant::now();
                let list = window.draw();
                eprintln!(
                    "{w}x{h} {name}: {} steps in {:.2?}",
                    list.ops.len(),
                    started.elapsed()
                );
                let started = Instant::now();
                window.tick(1000.0 / 30.0);
                eprintln!("  a tick in {:.2?}", started.elapsed());
                let rgba = draw_to_pixels(library.clone(), list, size);
                image::save_buffer(
                    format!("{dir}/{w}x{h}-{name}.png"),
                    &rgba,
                    w,
                    h,
                    image::ColorType::Rgba8,
                )
                .expect("saved");
            };
            run_for_tests(&mut window, 3.0);
            save(&mut window, "galaxy");
            let middle = size.as_vec2() * 0.5;
            window.input(MapInput::Move(middle));
            window.input(MapInput::Wheel(middle, 2.0));
            run_for_tests(&mut window, 5.0);
            save(&mut window, "zoomed");
            window.open_at(zone("Tython").0);
            run_for_tests(&mut window, 4.0);
            save(&mut window, "planet");
        }
    }

    #[test]
    fn traces_real_planets_to_the_real_window() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let started = Instant::now();
        let install = Arc::new(tor_vfs::Install::open(&root).expect("open the install"));
        let catalog = Arc::new(swtor_world::catalog::PrototypeCatalog::new(&install));
        eprintln!("catalog read in {:.1?}", started.elapsed());
        let started = Instant::now();
        let map = Arc::new(GalaxyMap::load(&install, &catalog).expect("the galaxy map"));
        eprintln!("map read in {:.1?}", started.elapsed());
        assert_eq!((map.regions.len(), map.planets.len()), (6, 80));
        assert!(map.regions.iter().all(|r| !r.name.is_empty()));
        assert_eq!(map.line(line::DISTANCE), "Distance: <<1>> Parsecs");
        for n in [
            line::TRAVELING,
            line::NOT_ENOUGH_CREDITS,
            line::NO_DATA,
            line::BAD_DESTINATION,
            line::IN_COMBAT,
            line::WHILE_DEAD,
            line::NO_SHIP,
            line::PROHIBITED,
            line::KILOMETRES,
        ] {
            assert!(!map.line(n).is_empty(), "line {n}");
            eprintln!("line {n}: {}", map.line(n));
        }
        for number in 2..=5 {
            assert!(!map.faction_name(number).is_empty(), "faction {number}");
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
            // The window loads only this movie for the close view.
            assert_eq!(p.movie, "bwaui_gmpoi_test", "{}", p.name);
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
        // Every class has a mission that gives it its ship.
        for class in ["jedi_knight", "sith_warrior", "trooper", "spy"] {
            let record = swtor_world::conditions::class_record(class);
            let record = catalog.id_by_name(&install, &record).expect("the class");
            let variable = map.ship_unlocks.get(&record);
            eprintln!("{class} has a ship after variable {variable:?}");
            assert!(variable.is_some_and(|v| *v != 0), "{class}");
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
                let started = Instant::now();
                let chart = chart_for(map.clone(), &install, &ctx);
                eprintln!(
                    "== {class}, missions done: {finished}, {} planets, {:.1?}",
                    chart.seen.planets.len(),
                    started.elapsed()
                );
                for p in &chart.seen.planets {
                    let zones: Vec<String> = p
                        .zones
                        .iter()
                        .map(|z| format!("{}{}", z.name, if z.open { "" } else { " (closed)" }))
                        .collect();
                    eprintln!("  {} cost {}: {}", p.name, p.cost, zones.join(", "));
                }
                agrees_with_before(&chart, &ona());
                views.push(chart);
            }
        }
        let find = |view: usize, name: &str| -> Planet {
            let mut all = views[view].seen.planets.iter();
            all.find(|p| p.name == name).cloned().expect(name)
        };
        let fleet = views[1]
            .seen
            .planets
            .iter()
            .find(|p| p.name.contains("Republic Fleet") || p.name.contains("Carrick"))
            .expect("the Republic Fleet");
        let tython = find(1, "Tython");
        let tython_zone = tython.zones[0].area;
        assert_eq!(
            map.distance(Some(fleet.zones[0].area), tython_zone),
            Some(Distance::Parsecs(1652))
        );
        for (i, name) in [
            (1, "Tython"),
            (3, "Dromund Kaas"),
            (3, "Voss"),
            (3, "Odessen"),
            (1, "Republic Fleet"),
        ] {
            for z in views[i]
                .seen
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
            let mut all = views[view].seen.planets.iter();
            let p = all.find(|p| p.name == name);
            p.is_some_and(|p| p.zones.iter().any(|z| z.open))
        };
        assert!(!open_at(0, "Tython") && open_at(1, "Tython"));
        assert!(!open_at(2, "Dromund Kaas") && open_at(3, "Dromund Kaas"));
        let sees = |view: usize, name: &str| {
            let chart: &Chart = &views[view];
            chart.seen.planets.iter().any(|p| p.name == name)
        };
        assert!(!sees(0, "Korriban") && !sees(2, "Tython"));

        // What the window says about Tython.
        let at_fleet = Traveller {
            here: Some(fleet.zones[0].area),
            credits: 1_000_000,
            ..ona()
        };
        let data = Arc::new(views[1].data(&at_fleet, &[]));
        let mut all = data.places.iter().flat_map(|p| &p.zones);
        let shown = all.find(|z| z.area == tython_zone);
        let shown = shown.expect("Tython's landing zone");
        assert_eq!(shown.distance, "Distance: 1,652 Parsecs");
        assert_eq!((shown.min_level, shown.max_level), (1, 10));

        // The real window, opened, then at Tython, then Escape twice.
        let open_window = |data: &Arc<MapData>| {
            let (mut window, library) =
                window_and_movies_for_tests(install.clone(), SCREEN.as_vec2()).expect("the window");
            window.set_data(data.clone());
            run_for_tests(&mut window, 3.0);
            (window, library)
        };
        let (mut window, library) = open_window(&data);
        for left_out in library.left_out() {
            eprintln!("not drawn or played: {left_out}");
        }
        let shot = |window: &mut GalaxyWindow, name: &str| {
            if let Ok(dir) = std::env::var("GALAXY_MAP_SHOTS") {
                let rgba = draw_to_pixels(library.clone(), window.draw(), SCREEN);
                let path = format!("{dir}/{name}.png");
                image::save_buffer(path, &rgba, SCREEN.x, SCREEN.y, image::ColorType::Rgba8)
                    .expect("saved");
            }
        };
        assert_eq!(place_shown(&window), None);
        assert!(!window.draw().ops.is_empty(), "the galaxy is drawn");
        shot(&mut window, "galaxy");
        window.open_at(tython.area);
        run_for_tests(&mut window, 4.0);
        assert_eq!(
            window.view(),
            MapView::Place {
                area: tython.area,
                zone: Some(tython_zone)
            }
        );
        let planet = window.draw().ops.iter().any(|op| {
            matches!(op, galaxy_map::types::DrawOp::Pixels { pixels, .. }
                if (pixels.width, pixels.height) == (1024, 1024))
        });
        assert!(planet, "the close view shows the planet");
        shot(&mut window, "tython");
        assert_eq!(
            press(&mut window, MapTargetId::Travel),
            [MapAction::Travel(tython_zone)],
            "Travel Now asks for Tython"
        );
        assert_eq!(
            press(&mut window, MapTargetId::Ship),
            [MapAction::Ship],
            "the ship button asks for the ship"
        );
        window.cancel();
        run_for_tests(&mut window, 2.0);
        assert!(asked(&mut window).is_empty());
        assert_eq!(
            place_shown(&window),
            None,
            "the first Escape leaves the planet"
        );
        window.cancel();
        assert_eq!(
            asked(&mut window),
            [MapAction::Close],
            "the second Escape closes the map"
        );

        // Every opening starts at the galaxy with the contents of that time. A
        // planet's own icon opens its view, and Exit asks to close.
        let (mut window, _) = open_window(&data);
        assert_eq!(place_shown(&window), None);
        let coruscant = find(1, "Coruscant");
        press(&mut window, MapTargetId::Region(coruscant.region));
        press(&mut window, MapTargetId::Place(coruscant.area));
        assert_eq!(place_shown(&window), Some(coruscant.area));
        assert_eq!(
            press(&mut window, MapTargetId::Exit),
            [MapAction::Close],
            "Exit closes the map"
        );

        // A character without a ship cannot leave for Tython.
        let nowhere = Traveller {
            here: None,
            ..ona()
        };
        let (mut window, _) = open_window(&Arc::new(views[0].data(&nowhere, &[])));
        window.open_at(tython.area);
        run_for_tests(&mut window, 3.0);
        shot(&mut window, "tython_closed");
        let refused = press(&mut window, MapTargetId::Travel);
        assert!(refused.is_empty(), "closed Travel Now: {refused:?}");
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
        let map = Arc::new(GalaxyMap::load(&install, &catalog).expect("the galaxy map"));
        let chart = Chart::new(
            map.clone(),
            |_| true,
            |area| area_exits::area_exists(&install, &area.to_string()),
        );
        let mut window = window_for_tests(install.clone(), SCREEN.as_vec2()).expect("the window");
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
        // Chooses the place in the window and presses Travel Now, and makes the
        // trip that the host would ask for.
        let mut trip = |world: &World, here: &str, name: &str| {
            let who = Traveller {
                here: area_exits::galaxy_location(&install, here).parse().ok(),
                credits: 1_000_000,
                ..ona()
            };
            window.set_data(Arc::new(chart.data(&who, &[])));
            let mut places = chart.seen.planets.iter();
            let p = places.find(|p| p.name == name).expect(name);
            window.open_at(p.area);
            run_for_tests(&mut window, 4.0);
            let asked = press(&mut window, MapTargetId::Travel);
            let [MapAction::Travel(area)] = asked[..] else {
                panic!("{name}: {asked:?}");
            };
            let (scripts, zone) = chart.trip(&who, area).expect("the trip is allowed");
            let script = travel_script(world, &scripts);
            eprintln!("{name}: {zone}, area {area}, script {script:?}");
            window.cancel();
            run_for_tests(&mut window, 1.0);
            GalaxyTrip::To {
                area: area.to_string(),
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
        let kaas = trip(&world, ship, "Dromund Kaas");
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
        let tatooine = trip(&world, &area_of(&kaas), "Tatooine");
        area_exits::ask_galaxy_trip(tatooine.clone());
        area_exits::travel_when_asked(&mut world);
        let landed = choice(&world).expect("the planet loads");
        eprintln!("landing: {landed:?}");
        assert_eq!(landed.0, area_of(&tatooine));
        assert!(landed.1.is_some(), "at an arrival point");

        stand_in(&mut world, &area_of(&tatooine));
        assert_eq!(press(&mut window, MapTargetId::Ship), [MapAction::Ship]);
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
}
