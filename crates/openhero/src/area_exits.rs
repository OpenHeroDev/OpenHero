//! Area exits: the doors, shuttles and ship ramps that take the player
//! from one area into another.
//!
//! SWTOR's server runs every area change, but the client data says where
//! each door leads. Three kinds of placeable lead out of an area:
//!
//! 1. A placeable whose hydra script has a "Travel To" or a "Travel to via
//!    Path" action. The action names the destination area, and the second
//!    form also names the path in that area the player arrives on. The
//!    fleet's shuttles to the capital planets and the planets' shuttles
//!    back to the fleet are of this kind.
//! 2. A spaceport's door to the player's ship, which uses the ability
//!    [`BOARD_SHIP`]. Every class has its own hangar, so only the doors of
//!    the player's own class lead anywhere.
//! 3. The ship's own door, which uses the ability [`LEAVE_SHIP`]. The
//!    server sends the player back to the planet they came from.
//!
//! The player uses an exit with the interact key or a right-click, as any
//! other placeable, and the destination area then loads behind the loading
//! screen.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use bevy::prelude::*;
use swtor_world::hydra::{self, Script};

/// The interact ability of a spaceport's door to the player's ship.
pub(crate) const BOARD_SHIP: &str = "abl.placeables.ship.shipenter";
/// The interact ability of the door inside the player's ship.
pub(crate) const LEAVE_SHIP: &str = "abl.placeables.ship.exitingship";

/// The Republic and Imperial fleets, where a character who has not yet
/// boarded their ship from a planet leaves it to.
const REPUBLIC_FLEET: &str = "4611686198204660000";
const IMPERIAL_FLEET: &str = "4611686142106770000";
/// The Esseles flashpoint and its missing lobby area (`area.dat` absent).
const ESSELES: &str = "4611686033507370314";
const ESSELES_LOBBY: &str = "4611686038902870211";

/// The class folders that ship placeables' records name
/// (`plc.location.ship.jedi_knight.ship_door_exterior`), the same keys
/// character select uses.
const CLASS_FOLDERS: [&str; 8] = [
    "jedi_knight",
    "jedi_wizard",
    "trooper",
    "smuggler",
    "sith_warrior",
    "sith_sorcerer",
    "bounty_hunter",
    "spy",
];

/// What using an exit does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Leads {
    /// Runs the placeable's script, whose travel actions name the
    /// destination.
    Script(Script),
    /// Boards the player's ship.
    Ship,
    /// Leaves the ship for where the player boarded it or where the ship is docked.
    OffShip,
    /// Opens the player ship's Galaxy Map destination selector.
    GalaxyMap,
}

/// One exit in the loaded area.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Exit {
    /// The interactable's id.
    pub id: u64,
    pub record: String,
    pub leads: Leads,
}

/// A place to travel to: an area, and the path in it to arrive on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Trip {
    pub area: String,
    pub path: Option<String>,
}

/// The loaded area's exits.
static EXITS: Mutex<Vec<Exit>> = Mutex::new(Vec::new());
/// The exit the player used, and where they stood, waiting for
/// [`travel_when_asked`].
static ASKED: Mutex<Option<(Exit, [f32; 3])>> = Mutex::new(None);
/// Where the player boarded their ship: the area and where they stood.
static BOARDED_FROM: Mutex<Option<(String, [f32; 3])>> = Mutex::new(None);

/// Each area's internal name and id, for a travel action that names its
/// destination by name (`republic_fleet`). Read once, when first needed.
fn area_ids(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> &'static HashMap<String, String> {
    static IDS: OnceLock<HashMap<String, String>> = OnceLock::new();
    IDS.get_or_init(|| {
        swtor_world::arealist::discover_from_gom(install, catalog)
            .into_iter()
            .map(|a| (a.name.to_ascii_lowercase(), a.id))
            .collect()
    })
}

/// Human-readable area names keyed by area id for shuttle stop menus.
fn area_names(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> &'static HashMap<String, String> {
    static NAMES: OnceLock<HashMap<String, String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut map: HashMap<String, String> = swtor_world::arealist::discover_from_gom(install, catalog)
            .into_iter()
            .map(|a| {
                let label = a.label();
                (a.id, label)
            })
            .collect();
        if let Ok(listed) = swtor_world::arealist::listed(&swtor_world::arealist::path()) {
            for a in listed {
                let label = a.label();
                map.entry(a.id).or_insert(label);
            }
        }
        map
    })
}

/// A travel action's argument as a trip: `<area id>`, `<area id>;<path>`
/// or an area's internal name. `None` when the area can't be told.
fn parse_trip(arg: &str, name_to_id: &dyn Fn(&str) -> Option<String>) -> Option<Trip> {
    let (area, path) = match arg.split_once(';') {
        Some((a, p)) => (a.trim(), Some(p.trim()).filter(|p| !p.is_empty())),
        None => (arg.trim(), None),
    };
    if area.is_empty() {
        return None;
    }
    let area = if area.bytes().all(|b| b.is_ascii_digit()) {
        area.to_string()
    } else {
        let lower = area.to_ascii_lowercase();
        name_to_id(&lower)
            .or_else(|| name_to_id(&lower.replace('_', " ")))
            .or_else(|| match lower.as_str() {
                "republic_fleet" => Some(REPUBLIC_FLEET.to_string()),
                "imperial_fleet" => Some(IMPERIAL_FLEET.to_string()),
                _ => None,
            })?
    };
    Some(Trip {
        area,
        path: path.map(str::to_string),
    })
}

/// Whether an event runs when the player uses the placeable: its "On Use",
/// or a stop of a shuttle's or a lift's menu ("On Custom:Floor_2"). Other
/// events run from a conversation or a mission, not from the door.
fn is_use_event(name: &str) -> bool {
    name == "On Use" || name.starts_with("On Custom:Floor")
}

/// Whether area `id` is in the install.
pub(crate) fn area_exists(install: &tor_vfs::Install, id: &str) -> bool {
    install
        .locate(&format!("{}/area.dat", swtor_world::areas::area_folder(id)))
        .is_some()
}

/// Whether an action moves the player to another area.
pub(crate) fn is_travel(name: &str) -> bool {
    name.eq_ignore_ascii_case("Travel To") || name.eq_ignore_ascii_case("Travel to via Path")
}

/// Every trip the script's use events name ([`is_use_event`]), in order,
/// whatever their conditions.
fn all_trips(script: &Script, name_to_id: &dyn Fn(&str) -> Option<String>) -> Vec<Trip> {
    script
        .events
        .iter()
        .filter(|e| is_use_event(&e.name))
        .flat_map(|e| e.groups.iter())
        .flat_map(|g| g.actions.iter())
        .filter(|a| is_travel(&a.name))
        .filter_map(|a| parse_trip(&a.arg, name_to_id))
        .collect()
}

/// The trip using the placeable makes. Each use event ([`is_use_event`])
/// is tried in order, "On Use" first. An event runs its first group whose
/// conditions hold (`test`), and the first travel action of that group
/// whose trip is `usable` is the trip. A shuttle's script has one event
/// per stop ("On Custom:Floor_1", "On Custom:Floor_2"). The stop in the
/// player's own area, and a stop the install lacks, are not usable.
fn trip_from(
    script: &Script,
    usable: &dyn Fn(&Trip) -> bool,
    test: &mut dyn FnMut(&hydra::Condition) -> Option<bool>,
    name_to_id: &dyn Fn(&str) -> Option<String>,
) -> Option<Trip> {
    let on_use = script.events.iter().filter(|e| e.name == "On Use");
    let others = script
        .events
        .iter()
        .filter(|e| e.name != "On Use" && is_use_event(&e.name));
    for event in on_use.chain(others) {
        let Some(group) = event.first_group(&mut *test) else {
            continue;
        };
        if let Some(trip) = group
            .actions
            .iter()
            .filter(|a| is_travel(&a.name))
            .filter_map(|a| parse_trip(&a.arg, name_to_id))
            .find(|t| usable(t))
        {
            return Some(trip);
        }
    }
    None
}

/// The trip a travel action's argument names (`<area id>;<path>`, or an
/// area's internal name), resolving a name to its area's id.
pub(crate) fn trip_of(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    arg: &str,
) -> Option<Trip> {
    let name_to_id = |name: &str| area_ids(install, catalog).get(name).cloned();
    parse_trip(arg, &name_to_id)
}

fn apply_esseles_fallback(
    trip: Trip,
    lobby_exists: bool,
    esseles_exists: bool,
    path_in_esseles: &dyn Fn(&str) -> bool,
) -> Trip {
    if trip.area == ESSELES_LOBBY && !lobby_exists && esseles_exists {
        let path = trip.path.filter(|p| path_in_esseles(p));
        Trip {
            area: ESSELES.to_string(),
            path,
        }
    } else {
        trip
    }
}

/// Resolves a travel action's argument to a [`Trip`], remapping `ESSELES_LOBBY`
/// to `ESSELES` only when `ESSELES_LOBBY` lacks `area.dat` and `ESSELES` exists.
pub(crate) fn resolve_trip(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    arg: &str,
) -> Option<Trip> {
    let trip = trip_of(install, catalog, arg)?;
    Some(apply_esseles_fallback(
        trip,
        area_exists(install, ESSELES_LOBBY),
        area_exists(install, ESSELES),
        &|p| path_point(install, ESSELES, p).is_some(),
    ))
}

fn is_esseles_hint(record: &str, script_name: &str) -> bool {
    [record, script_name].iter().any(|s| {
        let lower = s.to_ascii_lowercase();
        lower.contains("esseles")
            || lower.contains("flashpoint")
            || lower.contains("rep_transition")
    })
}

/// One valid shuttle or exit stop resolved from a script event.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShuttleStop {
    pub event_name: String,
    pub label: String,
    pub trip: Trip,
    pub actions: Vec<hydra::Action>,
}

/// Whether `actions` contains any pre-trip action (fade, sound, conversation,
/// wait, quest update) beyond the travel action itself.
pub(crate) fn has_pre_trip_actions(actions: &[hydra::Action]) -> bool {
    actions
        .iter()
        .filter(|a| !a.ignored)
        .any(|a| !is_travel(&a.name))
}

fn select_group_for_event<'a>(
    event: &'a hydra::Event,
    test: &mut dyn FnMut(&hydra::Condition) -> Option<bool>,
) -> Option<&'a hydra::Group> {
    let mut fallback: Option<&hydra::Group> = None;
    for group in &event.groups {
        match group.eval_three_valued(&mut *test) {
            Some(true) => return Some(group),
            None if fallback.is_none() => fallback = Some(group),
            Some(false) | None => {}
        }
    }
    fallback
}

/// Collects every valid destination outside `here` offered by `script`'s use
/// events (`On Use` first, then `On Custom:Floor*`), preserving order and
/// deduplicating identical `(area, path)` targets.
fn resolve_script_destinations(
    script: &Script,
    record: &str,
    here: &str,
    exists: &dyn Fn(&str) -> bool,
    path_in_esseles: &dyn Fn(&str) -> bool,
    test: &mut dyn FnMut(&hydra::Condition) -> Option<bool>,
    name_to_id: &dyn Fn(&str) -> Option<String>,
    id_to_name: &dyn Fn(&str) -> Option<String>,
) -> Vec<ShuttleStop> {
    let on_use = script.events.iter().filter(|e| e.name == "On Use");
    let others = script
        .events
        .iter()
        .filter(|e| e.name != "On Use" && is_use_event(&e.name));
    let lobby_exists = exists(ESSELES_LOBBY);
    let esseles_exists = exists(ESSELES);
    let esseles_hint = is_esseles_hint(record, &script.name);
    let mut stops = Vec::new();
    let mut seen: Vec<(String, Option<String>)> = Vec::new();

    for event in on_use.chain(others) {
        let Some(group) = select_group_for_event(event, &mut *test) else {
            continue;
        };
        let mut chosen_trip: Option<Trip> = None;
        for action in group.actions.iter().filter(|a| !a.ignored && is_travel(&a.name)) {
            let Some(raw_trip) = parse_trip(&action.arg, name_to_id) else {
                continue;
            };
            if !esseles_hint && raw_trip.area != here && exists(&raw_trip.area) {
                chosen_trip = Some(raw_trip);
                break;
            }
            let remapped = apply_esseles_fallback(
                raw_trip,
                lobby_exists,
                esseles_exists,
                path_in_esseles,
            );
            if remapped.area != here && exists(&remapped.area) {
                chosen_trip = Some(remapped);
                break;
            }
        }
        let Some(trip) = chosen_trip else {
            continue;
        };
        let key = (trip.area.clone(), trip.path.clone());
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let label = id_to_name(&trip.area).unwrap_or_else(|| trip.area.clone());
        let actions = if !group.action_blocks.is_empty() {
            group
                .action_blocks
                .iter()
                .flat_map(|b| b.actions.iter().cloned())
                .collect()
        } else {
            group.actions.clone()
        };
        stops.push(ShuttleStop {
            event_name: event.name.clone(),
            label,
            trip,
            actions,
        });
    }
    stops
}

fn resolve_script_destination(
    script: &Script,
    record: &str,
    here: &str,
    exists: &dyn Fn(&str) -> bool,
    path_in_esseles: &dyn Fn(&str) -> bool,
    test: &mut dyn FnMut(&hydra::Condition) -> Option<bool>,
    name_to_id: &dyn Fn(&str) -> Option<String>,
) -> Option<Trip> {
    let usable = |t: &Trip| t.area != here && exists(&t.area);
    let primary = if is_esseles_hint(record, &script.name) {
        None
    } else {
        trip_from(script, &usable, test, name_to_id)
    };
    if let Some(trip) = primary {
        return Some(trip);
    }
    let lobby_exists = exists(ESSELES_LOBBY);
    let esseles_exists = exists(ESSELES);
    let usable_with_fallback = |t: &Trip| {
        let remapped =
            apply_esseles_fallback(t.clone(), lobby_exists, esseles_exists, path_in_esseles);
        remapped.area != here && exists(&remapped.area)
    };
    trip_from(script, &usable_with_fallback, test, name_to_id)
        .map(|t| apply_esseles_fallback(t, lobby_exists, esseles_exists, path_in_esseles))
}

/// A trip a script started outside any exit (an elevator's shuttle stop),
/// waiting for [`travel_when_asked`].
static SCRIPTED_TRIP: Mutex<Option<Trip>> = Mutex::new(None);

/// Asks for `trip` to be made at the next frame, as a door's would be.
pub(crate) fn ask_trip(trip: Trip) {
    if let Ok(mut t) = SCRIPTED_TRIP.lock() {
        *t = Some(trip);
    }
}

/// The class folder a ship placeable's record names, if any: a ship's
/// own folder (`plc.location.ship.trooper.…`) or a class mission's
/// (`plc.location.coruscant.class.smuggler.…`).
fn class_of_record(record: &str) -> Option<&'static str> {
    CLASS_FOLDERS
        .iter()
        .find(|c| record.contains(&format!(".ship.{c}.")) || record.contains(&format!(".class.{c}.")))
        .copied()
}

/// What using placeable `info` in area `here` does for a player of
/// `class`, given its script when the script travels out of the area.
/// `None` when it is no exit.
///
/// The ship abilities decide first. Every spaceport's hidden hangar doors
/// run one class's boarding script whatever class they belong to, so the
/// ability, not the script, says what the door does.
fn classify(
    info: &swtor_world::placeables::PlaceableInfo,
    script: Option<Script>,
    class: Option<&str>,
    here: &str,
) -> Option<Leads> {
    match info.use_ability.as_deref() {
        Some(BOARD_SHIP) => {
            // Another class's hangar door leads nowhere for this player,
            // and the ship's own model leads nowhere aboard it.
            let owner = class_of_record(&info.record);
            if owner.zip(class).is_some_and(|(o, c)| o != c) {
                return None;
            }
            #[cfg(feature = "flash_hud")]
            let own_ship = class.map(|c| crate::charselect::class_info(c).ship);
            #[cfg(not(feature = "flash_hud"))]
            let own_ship: Option<&str> = None;
            if own_ship == Some(here) {
                return None;
            }
            Some(Leads::Ship)
        }
        Some(LEAVE_SHIP) => Some(Leads::OffShip),
        _ if info.record.to_ascii_lowercase().contains("galaxy_map") => Some(Leads::GalaxyMap),
        _ => script.map(Leads::Script),
    }
}

/// The exits among area `here`'s placeables (`infos`, in the order the
/// area's interactables are made from them), for a player of `class`.
/// Each exit is paired with its placeable's index in `infos`.
pub(crate) fn read(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    here: &str,
    class: Option<&str>,
    infos: &[swtor_world::placeables::PlaceableInfo],
) -> Vec<(usize, Exit)> {
    let name_to_id = |name: &str| area_ids(install, catalog).get(name).cloned();
    // Whether each script travels out of the area, by script name.
    let mut leaves: HashMap<(String, bool), bool> = HashMap::new();
    let mut out = Vec::new();
    let lobby_exists = area_exists(install, ESSELES_LOBBY);
    let esseles_exists = area_exists(install, ESSELES);
    for (index, info) in infos.iter().enumerate() {
        let script = info.script.as_deref().filter(|script| {
            let key = (
                script.name.clone(),
                is_esseles_hint(&info.record, &script.name),
            );
            *leaves.entry(key).or_insert_with(|| {
                let trips = all_trips(script, &name_to_id);
                if trips
                    .iter()
                    .any(|t| t.area != here && area_exists(install, &t.area))
                {
                    return true;
                }
                trips.into_iter().any(|t| {
                    let remapped =
                        apply_esseles_fallback(t, lobby_exists, esseles_exists, &|_| false);
                    remapped.area != here && area_exists(install, &remapped.area)
                })
            })
        });
        let script = script.cloned();
        let Some(leads) = classify(info, script, class, here) else {
            continue;
        };
        out.push((
            index,
            Exit {
                id: 0,
                record: info.record.clone(),
                leads,
            },
        ));
    }
    out
}

/// Makes the placeables at `exits`' indexes into area exits, and the
/// loaded area's exits these. `first_id` is the interactable id of the
/// placeable at index 0.
pub(crate) fn install_exits(
    interactables: &mut [play::interact::Interactable],
    first_id: u64,
    exits: Vec<(usize, Exit)>,
) {
    let mut kept = Vec::new();
    for (index, mut exit) in exits {
        let Some(item) = interactables
            .iter_mut()
            .find(|i| i.id == first_id + index as u64)
        else {
            continue;
        };
        item.kind = play::interact::InteractableKind::AreaExit;
        item.channel_ms = 0;
        exit.id = item.id;
        kept.push(exit);
    }
    if let Ok(mut all) = EXITS.lock() {
        *all = kept;
    }
}

/// The player used interactable `id`, standing at `from` (metres, Bevy
/// world space). When it is an exit, its trip starts at the next frame's
/// [`travel_when_asked`] and this returns true.
pub(crate) fn ask(id: u64, from: [f32; 3]) -> bool {
    let Some(exit) = EXITS
        .lock()
        .ok()
        .and_then(|all| all.iter().find(|e| e.id == id).cloned())
    else {
        return false;
    };
    if let Ok(mut asked) = ASKED.lock() {
        *asked = Some((exit, from));
    }
    true
}

/// A point to arrive at, `at` in metres (Bevy world space).
fn point_at(at: [f32; 3], name: &str) -> Option<swtor_world::areas::TaxiPoint> {
    let mut p = crate::area_stream::saved_spot(&format!("{},{},{}", at[0], at[1], at[2]))?;
    p.name = name.to_string();
    Some(p)
}

/// The first point of path `path` in area `area`, as an arrival point.
fn path_point(
    install: &tor_vfs::Install,
    area: &str,
    path: &str,
) -> Option<swtor_world::areas::TaxiPoint> {
    let bytes = install
        .read(&format!(
            "{}/area.dat",
            swtor_world::areas::area_folder(area)
        ))?
        .ok()?;
    let data = fmt_swtor::area::read_area(&bytes).ok()?;
    let found = data
        .paths
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(path))?;
    let first = found.points.first()?;
    Some(swtor_world::areas::TaxiPoint {
        name: found.name.clone(),
        position: first.position,
        rotation: first.rotation.map(f32::to_degrees),
    })
}

/// The player's class key, from character select.
fn player_class() -> Option<String> {
    viewer::run_env::var("OPENHERO_CLASS").ok()
}

/// Resolves a class- and faction-aware arrival point from `area.dat` (and
/// `data/travel/arrivals.txt`) when no explicit path was named.
fn class_arrival_point(
    install: &tor_vfs::Install,
    area_id: &str,
    class: Option<&str>,
) -> Option<swtor_world::areas::TaxiPoint> {
    let bytes = install
        .read(&format!(
            "{}/area.dat",
            swtor_world::areas::area_folder(area_id)
        ))?
        .ok()?;
    let area = fmt_swtor::area::read_area(&bytes).ok()?;
    swtor_world::areas::resolve_arrival_point(&area, area_id, class, None)
}

fn current_char_id() -> String {
    #[cfg(feature = "flash_hud")]
    {
        crate::story::current_toon().map_or_else(
            || swtor_world::save::DEFAULT_CHAR_ID.to_string(),
            |id| id.to_string(),
        )
    }
    #[cfg(not(feature = "flash_hud"))]
    {
        swtor_world::save::DEFAULT_CHAR_ID.to_string()
    }
}

fn off_ship_destination(
    install: &tor_vfs::Install,
    here: &str,
    settings_dir: Option<&std::path::Path>,
    char_id: &str,
    class: Option<&str>,
) -> Result<(String, Option<swtor_world::areas::TaxiPoint>), &'static str> {
    if let Some(dir) = settings_dir
        && let Some((area, docked_path)) = swtor_world::travel::docked_destination(dir, char_id)
        && area != here
    {
        let spawn = docked_path
            .as_deref()
            .and_then(|p| path_point(install, &area, p))
            .or_else(|| class_arrival_point(install, &area, class));
        return Ok((area, spawn));
    }
    if let Some((area, at)) = BOARDED_FROM.lock().ok().and_then(|b| b.clone())
        && area != here
    {
        return Ok((area, point_at(at, "where the player boarded")));
    }
    let class = class.ok_or("no character is being played")?;
    let republic = {
        #[cfg(feature = "flash_hud")]
        {
            crate::charselect::class_info(class).republic
        }
        #[cfg(not(feature = "flash_hud"))]
        {
            matches!(
                class,
                "jedi_knight" | "jedi_consular" | "trooper" | "smuggler"
            )
        }
    };
    let fleet = if republic { REPUBLIC_FLEET } else { IMPERIAL_FLEET };
    let spawn = class_arrival_point(install, fleet, Some(class));
    Ok((fleet.to_string(), spawn))
}

enum ResolvedExit {
    Direct {
        dest: String,
        spawn: Option<swtor_world::areas::TaxiPoint>,
    },
    Stops(Vec<ShuttleStop>),
    GalaxyMap,
}

/// Resolves what using `exit` in `here` does for the current player, evaluating
/// full non-quest Hydra conditions (`Is Class`, `Is On Planet`, `Is Phase Owner`,
/// quest variables, and nested conditionals).
fn resolve_exit(world: &World, exit: &Exit, here: &str) -> Result<ResolvedExit, &'static str> {
    let (Some(install), Some(catalog)) = (
        world.get_resource::<viewer::SharedInstall>(),
        world.get_resource::<viewer::SharedCatalog>(),
    ) else {
        return Err("the game data is not loaded");
    };
    let (install, catalog) = (&*install.0, &*catalog.0);
    match &exit.leads {
        Leads::Script(script) => {
            let actor_ctx = crate::hydra_runner::ActorContext {
                self_actor: Some(exit.record.clone()),
                object_self: Some(exit.record.clone()),
                instigator: Some("player".to_string()),
                phase_owner: Some("player".to_string()),
                ..Default::default()
            };
            let eval_ctx = crate::hydra_runner::EvalContext::from_world(world, actor_ctx);
            let mut test =
                |c: &hydra::Condition| crate::hydra_runner::test_condition_with_ctx(script, c, &eval_ctx);
            let name_to_id = |name: &str| area_ids(install, catalog).get(name).cloned();
            let id_to_name = |id: &str| area_names(install, catalog).get(id).cloned();
            let stops = resolve_script_destinations(
                script,
                &exit.record,
                here,
                &|id| area_exists(install, id),
                &|p| path_point(install, ESSELES, p).is_some(),
                &mut test,
                &name_to_id,
                &id_to_name,
            );
            if stops.is_empty() {
                return Err("its script leads nowhere for this character now");
            }
            Ok(ResolvedExit::Stops(stops))
        }
        Leads::Ship => {
            #[cfg(feature = "flash_hud")]
            {
                let class = player_class().ok_or("no character is being played")?;
                let ship = crate::charselect::class_info(&class).ship;
                let spawn = class_arrival_point(install, ship, Some(&class));
                Ok(ResolvedExit::Direct {
                    dest: ship.to_string(),
                    spawn,
                })
            }
            #[cfg(not(feature = "flash_hud"))]
            {
                Err("ship lookup requires the flash_hud feature")
            }
        }
        Leads::OffShip => {
            let dir = ::input::settings_dir();
            let cid = current_char_id();
            let class = player_class();
            let (dest, spawn) =
                off_ship_destination(install, here, dir.as_deref(), &cid, class.as_deref())?;
            Ok(ResolvedExit::Direct { dest, spawn })
        }
        Leads::GalaxyMap => Ok(ResolvedExit::GalaxyMap),
    }
}

#[derive(Resource)]
struct ShuttlePicker {
    area: String,
    exit_record: String,
    stops: Vec<ShuttleStop>,
    root_entity: Entity,
}

#[derive(Component)]
struct ShuttleStopButton(usize);

#[derive(Component)]
struct ShuttleCancelButton;

fn close_shuttle_picker(world: &mut World) {
    if let Some(picker) = world.remove_resource::<ShuttlePicker>()
        && let Ok(entity) = world.get_entity_mut(picker.root_entity)
    {
        entity.despawn();
    }
}

fn open_shuttle_picker(world: &mut World, area: &str, exit_record: &str, stops: Vec<ShuttleStop>) {
    close_shuttle_picker(world);
    let root = world
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(25.0),
                left: Val::Percent(35.0),
                width: Val::Percent(30.0),
                padding: UiRect::all(Val::Px(16.0)),
                row_gap: Val::Px(8.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Stretch,
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.94)),
            BorderColor::all(Color::srgb(0.28, 0.62, 0.85)),
            GlobalZIndex(6),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("Select Shuttle Destination"),
                TextFont {
                    font_size: FontSize::Px(20.0),
                    ..default()
                },
                TextColor(Color::srgb(0.95, 0.84, 0.42)),
            ));
            for (idx, stop) in stops.iter().enumerate() {
                parent
                    .spawn((
                        Button,
                        Node {
                            padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.10, 0.18, 0.28, 0.95)),
                        BorderColor::all(Color::srgb(0.25, 0.50, 0.72)),
                        ShuttleStopButton(idx),
                    ))
                    .with_children(|btn| {
                        btn.spawn((
                            Text::new(format!("{}. {}", idx + 1, stop.label)),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..default()
                            },
                            TextColor(Color::WHITE),
                        ));
                    });
            }
            parent
                .spawn((
                    Button,
                    Node {
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                        margin: UiRect::top(Val::Px(4.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.20, 0.10, 0.10, 0.92)),
                    BorderColor::all(Color::srgb(0.65, 0.30, 0.30)),
                    ShuttleCancelButton,
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("Cancel (Esc)"),
                        TextFont {
                            font_size: FontSize::Px(14.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.92, 0.82, 0.82)),
                    ));
                });
        })
        .id();
    world.insert_resource(ShuttlePicker {
        area: area.to_string(),
        exit_record: exit_record.to_string(),
        stops,
        root_entity: root,
    });
}

fn execute_stop(world: &mut World, exit_record: &str, here: &str, stop: ShuttleStop) {
    if has_pre_trip_actions(&stop.actions) {
        let actor_ctx = crate::hydra_runner::ActorContext {
            self_actor: Some(exit_record.to_string()),
            object_self: Some(exit_record.to_string()),
            instigator: Some("player".to_string()),
            phase_owner: Some("player".to_string()),
            ..Default::default()
        };
        info!(
            "area exit: running {} pre-trip actions for {} -> {}",
            stop.actions.len(),
            exit_record,
            stop.trip.area
        );
        crate::hydra_runner::enqueue_actions_with_ctx(
            &stop.label,
            stop.actions,
            here,
            true,
            Some(exit_record.to_string()),
            actor_ctx,
        );
        return;
    }
    let class = player_class();
    let spawn = world
        .get_resource::<viewer::SharedInstall>()
        .and_then(|install| {
            stop.trip
                .path
                .as_deref()
                .and_then(|p| path_point(&install.0, &stop.trip.area, p))
                .or_else(|| class_arrival_point(&install.0, &stop.trip.area, class.as_deref()))
        });
    info!(
        "area exit: {} from {here} to {}, arriving at {}",
        exit_record,
        stop.trip.area,
        spawn.as_ref().map_or_else(
            || "the area's arrival point".to_string(),
            |p| format!("{} {:?}", p.name, p.position)
        )
    );
    crate::area_switch::switch_area(
        world,
        crate::area_stream::AreaChoice {
            id: stop.trip.area,
            spawn,
        },
        None,
    );
}

fn poll_shuttle_picker(world: &mut World, here: &str) {
    let Some(picker_area) = world
        .get_resource::<ShuttlePicker>()
        .map(|p| p.area.clone())
    else {
        return;
    };
    if picker_area != here {
        close_shuttle_picker(world);
        return;
    }
    let mut picked: Option<usize> = None;
    let mut cancelled = false;
    if let Some(keys) = world.get_resource::<ButtonInput<KeyCode>>() {
        if keys.just_pressed(KeyCode::Escape) {
            cancelled = true;
        } else {
            let digits = [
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
            for (idx, key) in digits.iter().enumerate() {
                if keys.just_pressed(*key) {
                    picked = Some(idx);
                    break;
                }
            }
        }
    }
    if !cancelled && picked.is_none() {
        let mut stop_q = world.query::<(&ShuttleStopButton, &Interaction)>();
        for (btn, interaction) in stop_q.iter(world) {
            if *interaction == Interaction::Pressed {
                picked = Some(btn.0);
                break;
            }
        }
    }
    if !cancelled && picked.is_none() {
        let mut cancel_q = world.query_filtered::<&Interaction, With<ShuttleCancelButton>>();
        for interaction in cancel_q.iter(world) {
            if *interaction == Interaction::Pressed {
                cancelled = true;
                break;
            }
        }
    }
    if cancelled {
        close_shuttle_picker(world);
        return;
    }
    if let Some(idx) = picked {
        let chosen = world
            .get_resource::<ShuttlePicker>()
            .and_then(|p| p.stops.get(idx).cloned().map(|s| (p.exit_record.clone(), s)));
        if let Some((record, stop)) = chosen {
            close_shuttle_picker(world);
            execute_stop(world, &record, here, stop);
        }
    }
}

#[derive(Resource)]
struct GalaxyMapPicker {
    area: String,
    destinations: Vec<swtor_world::travel::GalaxyDestination>,
    root_entity: Entity,
}

#[derive(Component)]
struct GalaxyMapDestButton(usize);

#[derive(Component)]
struct GalaxyMapCancelButton;

fn close_galaxy_map_picker(world: &mut World) {
    if let Some(picker) = world.remove_resource::<GalaxyMapPicker>()
        && let Ok(entity) = world.get_entity_mut(picker.root_entity)
    {
        entity.despawn();
    }
}

fn galaxy_destinations_for_world(
    world: &World,
) -> Vec<swtor_world::travel::GalaxyDestination> {
    let republic = crate::elevators::player_is_republic();
    let mut areas = swtor_world::arealist::listed(&swtor_world::arealist::path()).unwrap_or_default();
    if let (Some(install), Some(catalog)) = (
        world.get_resource::<viewer::SharedInstall>(),
        world.get_resource::<viewer::SharedCatalog>(),
    ) {
        if areas.is_empty() {
            areas = swtor_world::arealist::discover_from_gom(&install.0, &catalog.0);
        }
        areas.retain(|a| area_exists(&install.0, &a.id));
    }
    swtor_world::travel::galaxy_destinations_from_areas(&areas, republic)
}

#[cfg(feature = "flash_hud")]
fn push_galaxy_map_flash_answers(
    destinations: &[swtor_world::travel::GalaxyDestination],
    here: &str,
) {
    use flash_hud::Value;
    let mut poi_flat = Vec::with_capacity(destinations.len() * 22);
    let mut seen_regions = Vec::new();
    let mut region_flat = Vec::new();
    for (idx, dest) in destinations.iter().enumerate() {
        if !seen_regions.contains(&dest.region) {
            seen_regions.push(dest.region.clone());
            region_flat.extend([
                Value::Number(seen_regions.len() as f64),
                Value::String(dest.region.clone()),
                Value::String(dest.region.clone()),
                Value::Number(0.0),
                Value::Number(0.0),
                Value::Number(100.0),
            ]);
        }
        let area_num = dest.area_id.parse::<f64>().unwrap_or((idx + 1) as f64);
        let x = ((idx % 5) as f64 - 2.0) * 160.0;
        let y = ((idx / 5) as f64 - 1.0) * 120.0;
        poi_flat.extend([
            Value::Number(area_num),
            Value::Number(x),
            Value::Number(y),
            Value::String(String::new()),
            Value::String(String::new()),
            Value::String(dest.name.clone()),
            Value::String(dest.region.clone()),
            Value::Number(0.0),
            Value::String(dest.region.clone()),
            Value::String(dest.region.clone()),
            Value::Number(1.0),
            Value::Number(area_num),
            Value::Bool(true),
            Value::String(format!("{} Spaceport", dest.name)),
            Value::Number(0.0),
            Value::Number(0.0),
            Value::Number(1.0),
            Value::String(dest.region.clone()),
            Value::String(dest.faction.clone().unwrap_or_default()),
            Value::Number(0.0),
            Value::String(format!("Level {}-{}", dest.min_level, dest.max_level)),
            Value::Number(f64::from(dest.min_level)),
        ]);
    }
    let here_num = here.parse::<f64>().unwrap_or(0.0);
    flash_hud::set_answers_batch([
        ("getsForGUIGalaxyMapRegionData".to_string(), Value::List(region_flat)),
        ("getsForGUIGalaxyMapPOIData".to_string(), Value::List(poi_flat)),
        (
            "getsForGUIGroupCurrentLocationAreaIDs".to_string(),
            Value::List(vec![Value::Number(here_num)]),
        ),
        ("getsForGUISpaceCombatData".to_string(), Value::List(Vec::new())),
        ("getsForGUIGalaxyMapQuestData".to_string(), Value::List(Vec::new())),
        ("getsGalaxyMapEventData".to_string(), Value::List(Vec::new())),
    ]);
}

fn open_galaxy_map_picker(world: &mut World, here: &str) {
    close_shuttle_picker(world);
    close_galaxy_map_picker(world);
    let destinations = galaxy_destinations_for_world(world);
    if destinations.is_empty() {
        if let Some(mut game) = world.get_resource_mut::<crate::Game>() {
            game.log
                .push("No reachable planetary destinations found on the Galaxy Map.".to_string());
        }
        return;
    }
    #[cfg(feature = "flash_hud")]
    push_galaxy_map_flash_answers(&destinations, here);

    let root = world
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(14.0),
                left: Val::Percent(30.0),
                width: Val::Percent(40.0),
                max_height: Val::Percent(72.0),
                padding: UiRect::all(Val::Px(16.0)),
                row_gap: Val::Px(6.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Stretch,
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.07, 0.13, 0.95)),
            BorderColor::all(Color::srgb(0.32, 0.72, 0.94)),
            GlobalZIndex(6),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("Galaxy Map - Select Destination"),
                TextFont {
                    font_size: FontSize::Px(20.0),
                    ..default()
                },
                TextColor(Color::srgb(0.95, 0.84, 0.42)),
            ));
            for (idx, dest) in destinations.iter().take(12).enumerate() {
                parent
                    .spawn((
                        Button,
                        Node {
                            padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.09, 0.16, 0.26, 0.95)),
                        BorderColor::all(Color::srgb(0.24, 0.48, 0.70)),
                        GalaxyMapDestButton(idx),
                    ))
                    .with_children(|btn| {
                        let prefix = if idx < 9 {
                            format!("{}. ", idx + 1)
                        } else {
                            String::new()
                        };
                        btn.spawn((
                            Text::new(format!("{prefix}{} ({})", dest.name, dest.region)),
                            TextFont {
                                font_size: FontSize::Px(15.0),
                                ..default()
                            },
                            TextColor(Color::WHITE),
                        ));
                    });
            }
            parent
                .spawn((
                    Button,
                    Node {
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                        margin: UiRect::top(Val::Px(4.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.20, 0.10, 0.10, 0.92)),
                    BorderColor::all(Color::srgb(0.65, 0.30, 0.30)),
                    GalaxyMapCancelButton,
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("Close Galaxy Map (Esc)"),
                        TextFont {
                            font_size: FontSize::Px(14.0),
                            ..default()
                        },
                        TextColor(Color::srgb(0.92, 0.82, 0.82)),
                    ));
                });
        })
        .id();
    world.insert_resource(GalaxyMapPicker {
        area: here.to_string(),
        destinations,
        root_entity: root,
    });
}

fn select_galaxy_destination(
    world: &mut World,
    dest: &swtor_world::travel::GalaxyDestination,
) {
    if let Some(dir) = ::input::settings_dir() {
        let cid = current_char_id();
        let _ = swtor_world::travel::set_docked_destination(&dir, &cid, &dest.area_id, None);
    }
    if let Ok(mut boarded) = BOARDED_FROM.lock() {
        *boarded = Some((dest.area_id.clone(), [0.0; 3]));
    }
    if let Some(mut transition) = world.get_resource_mut::<viewer_lighting::RoomTransition>() {
        transition.active_sky = Some(dest.skyscene_room.to_ascii_lowercase());
    }
    info!(
        "galaxy map: docked at {} ({}), skybox {}",
        dest.name, dest.area_id, dest.skyscene_room
    );
    if let Some(mut game) = world.get_resource_mut::<crate::Game>() {
        game.log
            .push(format!("Ship docked at {} ({}).", dest.name, dest.region));
    }
}

fn poll_galaxy_map_picker(world: &mut World, here: &str) {
    let Some(picker_area) = world
        .get_resource::<GalaxyMapPicker>()
        .map(|p| p.area.clone())
    else {
        return;
    };
    if picker_area != here {
        close_galaxy_map_picker(world);
        return;
    }
    let mut picked: Option<usize> = None;
    let mut cancelled = false;
    if let Some(keys) = world.get_resource::<ButtonInput<KeyCode>>() {
        if keys.just_pressed(KeyCode::Escape) {
            cancelled = true;
        } else {
            let digits = [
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
            for (idx, key) in digits.iter().enumerate() {
                if keys.just_pressed(*key) {
                    picked = Some(idx);
                    break;
                }
            }
        }
    }
    if !cancelled && picked.is_none() {
        let mut dest_q = world.query::<(&GalaxyMapDestButton, &Interaction)>();
        for (btn, interaction) in dest_q.iter(world) {
            if *interaction == Interaction::Pressed {
                picked = Some(btn.0);
                break;
            }
        }
    }
    if !cancelled && picked.is_none() {
        let mut cancel_q = world.query_filtered::<&Interaction, With<GalaxyMapCancelButton>>();
        for interaction in cancel_q.iter(world) {
            if *interaction == Interaction::Pressed {
                cancelled = true;
                break;
            }
        }
    }
    if cancelled {
        close_galaxy_map_picker(world);
        return;
    }
    if let Some(idx) = picked {
        let chosen = world
            .get_resource::<GalaxyMapPicker>()
            .and_then(|p| p.destinations.get(idx).cloned());
        if let Some(dest) = chosen {
            close_galaxy_map_picker(world);
            select_galaxy_destination(world, &dest);
        }
    }
}

/// Starts the trip the player asked for, if any: works out where it
/// leads, remembers where they boarded their ship, runs pre-trip script
/// actions or opens the shuttle stop picker when multiple destinations are
/// available, then loads the destination area through the loading screen.
pub(crate) fn travel_when_asked(world: &mut World) {
    if let Some(trip) = SCRIPTED_TRIP.lock().ok().and_then(|mut t| t.take()) {
        close_shuttle_picker(world);
        let class = player_class();
        let spawn = world
            .get_resource::<viewer::SharedInstall>()
            .and_then(|install| {
                trip.path
                    .as_deref()
                    .and_then(|p| path_point(&install.0, &trip.area, p))
                    .or_else(|| class_arrival_point(&install.0, &trip.area, class.as_deref()))
            });
        info!(
            "area exit: a script travels to {}, arriving at {}",
            trip.area,
            spawn
                .as_ref()
                .map_or_else(|| "the area's arrival point".to_string(), |p| p.name.clone())
        );
        crate::area_switch::switch_area(
            world,
            crate::area_stream::AreaChoice {
                id: trip.area,
                spawn,
            },
            None,
        );
        return;
    }
    if let Some(here) = world.get_resource::<viewer::AreaPlay>().map(|a| a.id.clone()) {
        poll_shuttle_picker(world, &here);
        poll_galaxy_map_picker(world, &here);
    } else {
        close_shuttle_picker(world);
        close_galaxy_map_picker(world);
    }
    let Some((exit, from)) = ASKED.lock().ok().and_then(|mut a| a.take()) else {
        return;
    };
    let Some(here) = world.get_resource::<viewer::AreaPlay>().map(|a| a.id.clone()) else {
        return;
    };
    let resolved = match resolve_exit(world, &exit, &here) {
        Ok(found) => found,
        Err(why) => {
            info!("area exit: {} leads nowhere: {why}", exit.record);
            if let Some(mut game) = world.get_resource_mut::<crate::Game>() {
                game.log.push(format!("This door leads nowhere: {why}."));
            }
            return;
        }
    };
    match resolved {
        ResolvedExit::Stops(mut stops) => {
            if stops.len() > 1 {
                open_shuttle_picker(world, &here, &exit.record, stops);
            } else if let Some(stop) = stops.pop() {
                execute_stop(world, &exit.record, &here, stop);
            }
        }
        ResolvedExit::Direct { dest, spawn } => {
            if exit.leads == Leads::Ship {
                if let Ok(mut boarded) = BOARDED_FROM.lock() {
                    *boarded = Some((here.clone(), from));
                }
                if let Some(dir) = ::input::settings_dir() {
                    let cid = current_char_id();
                    let _ = swtor_world::travel::set_docked_destination(&dir, &cid, &here, None);
                }
            }
            info!(
                "area exit: {} from {here} to {dest}, arriving at {}",
                exit.record,
                spawn.as_ref().map_or_else(
                    || "the area's arrival point".to_string(),
                    |p| format!("{} {:?}", p.name, p.position)
                )
            );
            crate::area_switch::switch_area(
                world,
                crate::area_stream::AreaChoice { id: dest, spawn },
                None,
            );
        }
        ResolvedExit::GalaxyMap => {
            open_galaxy_map_picker(world, &here);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::hydra::{Action, Condition, Event, Group, Term};

    fn travel(name: &str, arg: &str) -> Action {
        Action {
            name: name.into(),
            arg: arg.into(),
            subject: None,
            ..Default::default()
        }
    }

    fn shuttle() -> Script {
        // As the Coruscant shuttle's script: one stop per floor, the
        // planet's stop gated by a mission first.
        let on_mission = Condition {
            subject: Some(Term {
                name: "qst.x.is_on_quest".into(),
                id: Some(1),
                ..Default::default()
            }),
            op: "==".into(),
            value: "true".into(),
            negated: false,
            ..Default::default()
        };
        Script {
            name: "hyd.location.ship.planet_transition.inst_shuttle_coruscant".into(),
            events: vec![
                Event {
                    name: "On Custom:Floor_1".into(),
                    actions: vec![],
                    groups: vec![Group {
                        actions: vec![travel(
                            "Travel to via Path",
                            "4611686198204660000;arrival_shuttle_coruscant",
                        )],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Event {
                    name: "On Custom:Floor_2".into(),
                    actions: vec![],
                    groups: vec![
                        Group {
                            actions: vec![travel("Travel To", "99")],
                            conditions: vec![on_mission],
                            any: false,
                            ..Default::default()
                        },
                        Group {
                            actions: vec![travel("Travel To", "4611686019047870293")],
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
            ],
            toolbox: vec![],
            ..Default::default()
        }
    }

    #[test]
    fn a_trip_reads_its_area_and_its_arrival_path() {
        let names = |n: &str| (n == "republic_fleet").then(|| "7".to_string());
        assert_eq!(
            parse_trip("4611686198204660000;arrival_shuttle_coruscant", &names),
            Some(Trip {
                area: "4611686198204660000".into(),
                path: Some("arrival_shuttle_coruscant".into()),
            })
        );
        assert_eq!(
            parse_trip("Republic_Fleet", &names),
            Some(Trip {
                area: "7".into(),
                path: None
            })
        );
        assert_eq!(parse_trip("nowhere", &names), None);
        assert_eq!(parse_trip("", &names), None);
    }

    #[test]
    fn a_shuttle_skips_the_stop_in_its_own_area() {
        let script = shuttle();
        let none = |_: &str| None;
        // From the fleet, the first stop is the fleet itself: the shuttle
        // goes to the planet, by the group whose conditions hold.
        let from_fleet = |t: &Trip| t.area != "4611686198204660000";
        let mut not_on_mission = |_: &Condition| Some(false);
        let trip = trip_from(&script, &from_fleet, &mut not_on_mission, &none);
        assert_eq!(trip.unwrap().area, "4611686019047870293");
        let mut on_mission = |_: &Condition| Some(true);
        let trip = trip_from(&script, &from_fleet, &mut on_mission, &none);
        assert_eq!(trip.unwrap().area, "99");
        // A stop the install lacks is passed over.
        let no_99 = |t: &Trip| from_fleet(t) && t.area != "99";
        assert_eq!(trip_from(&script, &no_99, &mut on_mission, &none), None);
        // From the planet, the shuttle goes to the fleet's arrival path.
        let from_planet = |t: &Trip| t.area != "4611686019047870293";
        let trip = trip_from(&script, &from_planet, &mut not_on_mission, &none).unwrap();
        assert_eq!(trip.area, "4611686198204660000");
        assert_eq!(trip.path.as_deref(), Some("arrival_shuttle_coruscant"));
    }

    #[test]
    fn hangar_doors_name_their_class() {
        assert_eq!(
            class_of_record("plc.location.ship.jedi_knight.ship_door_exterior"),
            Some("jedi_knight")
        );
        assert_eq!(
            class_of_record("plc.location.ship.sith_sorcerer.ship_hangar_hidden"),
            Some("sith_sorcerer")
        );
        assert_eq!(
            class_of_record("plc.location.coruscant.class.smuggler.race_the_devil.ship_hangar_visible"),
            Some("smuggler")
        );
        assert_eq!(class_of_record("plc.daily_area.ziost.shuttle.ship_door"), None);
    }

    fn info(record: &str, ability: Option<&str>) -> swtor_world::placeables::PlaceableInfo {
        swtor_world::placeables::PlaceableInfo {
            record: record.into(),
            position: [0.0; 3],
            is_dynamic: false,
            is_door: false,
            category: None,
            has_interact_ability: ability.is_some(),
            string_id: None,
            use_ms: None,
            destroys: false,
            use_ability: ability.map(str::to_string),
            use_ability_id: None,
            script: None,
            elevator_package: None,
        }
    }

    #[test]
    fn using_an_exit_queues_its_trip() {
        let mut items = vec![play::interact::Interactable {
            id: 1_000_000,
            name: "ship door exterior".into(),
            record: "plc.location.ship.jedi_knight.ship_door_exterior".into(),
            kind: play::interact::InteractableKind::Door,
            position: [0.0; 3],
            reach_m: 4.0,
            channel_ms: 0,
            restricted: false,
            closed: true,
            collider_index: None,
            destroys: false,
            use_ability: None,
        }];
        let exits = vec![(
            0,
            Exit {
                id: 0,
                record: items[0].record.clone(),
                leads: Leads::Ship,
            },
        )];
        install_exits(&mut items, 1_000_000, exits);
        assert_eq!(items[0].kind, play::interact::InteractableKind::AreaExit);
        assert!(ask(1_000_000, [0.0; 3]));
        assert!(!ask(1_000_001, [0.0; 3]));
        let asked = ASKED.lock().unwrap().take().unwrap();
        assert_eq!(asked.0.leads, Leads::Ship);
    }

    #[test]
    fn only_the_players_own_hangar_door_boards_a_ship() {
        let tatooine = "4611686018427650020";
        let knight = info("plc.location.ship.jedi_knight.ship_door_exterior", Some(BOARD_SHIP));
        assert_eq!(classify(&knight, None, Some("jedi_knight"), tatooine), Some(Leads::Ship));
        assert_eq!(classify(&knight, None, Some("trooper"), tatooine), None);
        // Aboard the Jedi Knight's ship, its own model boards nothing.
        let aboard = crate::charselect::class_info("jedi_knight").ship;
        assert_eq!(classify(&knight, None, Some("jedi_knight"), aboard), None);
        let ziost = info("plc.daily_area.ziost.shuttle.ship_door", Some(BOARD_SHIP));
        assert_eq!(classify(&ziost, None, Some("trooper"), tatooine), Some(Leads::Ship));
        let door = info("plc.location.ship.trooper.ship_door_interior", Some(LEAVE_SHIP));
        assert_eq!(classify(&door, None, Some("trooper"), aboard), Some(Leads::OffShip));
        let crate_ = info("plc.x.crate", Some("abl.placeables.open.medium"));
        assert_eq!(classify(&crate_, None, Some("trooper"), tatooine), None);
        // A hangar door's ability wins over the script it runs; a placeable
        // with no ship ability goes by its script.
        let script = shuttle();
        assert_eq!(
            classify(&knight, Some(script.clone()), Some("jedi_knight"), tatooine),
            Some(Leads::Ship)
        );
        assert_eq!(
            classify(&crate_, Some(script.clone()), Some("trooper"), tatooine),
            Some(Leads::Script(script))
        );
    }

    #[test]
    fn esseles_fallback_remaps_lobby_when_missing_without_affecting_tython_shuttle() {
        let tython = "4611686019869492753";
        let none = |_: &str| None;
        let tython_script = Script {
            name: "hyd.location.ship.planet_transition.inst_shuttle_tython".into(),
            events: vec![
                Event {
                    name: "On Custom:Floor_1".into(),
                    actions: vec![],
                    groups: vec![Group {
                        actions: vec![travel("Travel To", ESSELES_LOBBY)],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Event {
                    name: "On Custom:Floor_2".into(),
                    actions: vec![],
                    groups: vec![Group {
                        actions: vec![travel("Travel To", tython)],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            toolbox: vec![],
            ..Default::default()
        };
        let esseles_script = Script {
            name: "hyd.location.flashpoint.republic.shuttle_esseles".into(),
            events: vec![
                Event {
                    name: "On Custom:Floor_1".into(),
                    actions: vec![],
                    groups: vec![Group {
                        actions: vec![travel("Travel To", REPUBLIC_FLEET)],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Event {
                    name: "On Custom:Floor_2".into(),
                    actions: vec![],
                    groups: vec![Group {
                        actions: vec![travel("Travel to via Path", &format!("{ESSELES_LOBBY};lobby_path"))],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            toolbox: vec![],
            ..Default::default()
        };
        // Install has Republic Fleet, Tython, and The Esseles, but NOT Lobby: Esseles.
        let exists = |id: &str| matches!(id, REPUBLIC_FLEET | "4611686019869492753" | ESSELES);
        let mut always = |_: &Condition| Some(true);

        // Tython shuttle passes over ESSELES_LOBBY and reaches Tython.
        let tython_trip = resolve_script_destination(
            &tython_script,
            "plc.location.ship.planet_transition.shuttle_door_tython",
            REPUBLIC_FLEET,
            &exists,
            &|_| false,
            &mut always,
            &none,
        )
        .unwrap();
        assert_eq!(tython_trip.area, tython);

        // Esseles shuttle remaps ESSELES_LOBBY -> ESSELES, dropping missing path.
        let esseles_trip = resolve_script_destination(
            &esseles_script,
            "plc.location.flashpoint.shuttle_esseles",
            REPUBLIC_FLEET,
            &exists,
            &|p| p == "arrival_esseles",
            &mut always,
            &none,
        )
        .unwrap();
        assert_eq!(esseles_trip.area, ESSELES);
        assert_eq!(esseles_trip.path, None);

        // If Lobby: Esseles DOES exist, no remap occurs.
        let remapped_when_lobby_exists = apply_esseles_fallback(
            Trip {
                area: ESSELES_LOBBY.into(),
                path: Some("lobby_path".into()),
            },
            true,
            true,
            &|_| true,
        );
        assert_eq!(remapped_when_lobby_exists.area, ESSELES_LOBBY);

        // Fleet return script arg resolves republic_fleet;poi_esseles_exit -> REPUBLIC_FLEET.
        let fleet_return = parse_trip("republic_fleet;poi_esseles_exit", &none).unwrap();
        assert_eq!(fleet_return.area, REPUBLIC_FLEET);
        assert_eq!(fleet_return.path.as_deref(), Some("poi_esseles_exit"));
    }

    /// Real areas' exits, read as an area load reads them: the placeables,
    /// their scripts and abilities, each trip with an empty quest log, and
    /// the arrival path it names.
    #[test]
    #[ignore = "reads the game install"]
    fn live_area_exits() {
        let root = tor_vfs::Install::find().expect("install");
        let install = tor_vfs::Install::open(&root).expect("open install");
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let name_to_id = |n: &str| area_ids(&install, &catalog).get(n).cloned();
        let log = sim::quests::Log::default();
        let value_of = |t: &hydra::Term| hydra::quest_value(t, &log);
        let mut found: Vec<String> = Vec::new();
        for (area, class) in [
            (REPUBLIC_FLEET, "jedi_knight"),
            (IMPERIAL_FLEET, "sith_warrior"),
            ("4611686019047870293", "trooper"),
            ("4611686018427650020", "jedi_knight"),
            ("4611686051284476033", "jedi_knight"),
            ("4611686019618382666", "spy"),
        ] {
            let parsed = swtor_world::areas::ParsedArea::read(&install, area).expect("area");
            let spawners = swtor_world::spawners::area_spawners_from(&parsed).1;
            let infos = swtor_world::placeables::placeable_infos(&source, &spawners);
            let exits = read(&install, &catalog, area, Some(class), &infos);
            for (index, exit) in &exits {
                let at = infos[*index].position;
                let line = match &exit.leads {
                    Leads::Script(script) => {
                        let mut test = |c: &hydra::Condition| hydra::test_condition(script, c, &value_of);
                        let usable = |t: &Trip| t.area != area && area_exists(&install, &t.area);
                        match trip_from(script, &usable, &mut test, &name_to_id) {
                            Some(trip) => {
                                let exists = swtor_world::arealist::read_area(&install, &trip.area).is_some();
                                let arrive = trip.path.as_deref().map(|p| {
                                    path_point(&install, &trip.area, p)
                                        .map_or(format!("path {p} MISSING"), |pt| format!("path {p} at {:?}", pt.position))
                                });
                                format!("to {} (in install {exists}) {}", trip.area, arrive.unwrap_or_else(|| "at its arrival".into()))
                            }
                            None => "leads nowhere now".to_string(),
                        }
                    }
                    Leads::Ship => format!("boards the {class} ship {}", crate::charselect::class_info(class).ship),
                    Leads::OffShip => "leaves the ship".to_string(),
                    Leads::GalaxyMap => "opens the galaxy map".to_string(),
                };
                found.push(format!("{area} {class}: {} at {at:?} {line}", exit.record));
            }
        }
        for line in &found {
            eprintln!("{line}");
        }
        let has = |needle: &str| found.iter().any(|l| l.contains(needle));
        // The fleet's shuttle to Coruscant, and Coruscant's back.
        assert!(has("4611686198204660000 jedi_knight: plc.location.ship.planet_transition.shuttle_door_coruscant"));
        assert!(has("path arrival_shuttle_coruscant at"));
        assert!(!has("MISSING"));
        assert!(!has("in install false"));
        assert!(!has("leads nowhere"));
        // The Tython shuttle passes over the Esseles lobby the install lacks.
        assert!(has("shuttle_door_tython at [-6720.5186, 9.098, -4687.1133] to 4611686019869492753"));
        // The Jedi Knight's own ship door, and no other class's hangar.
        assert!(has("leaves the ship"));
        assert!(found.iter().filter(|l| l.contains("boards the")).all(|l| {
            let class = l.split_whitespace().nth(1).unwrap_or("").trim_end_matches(':');
            crate::area_exits::class_of_record(l.split_whitespace().nth(2).unwrap_or(""))
                .is_none_or(|owner| owner == class)
        }));
    }

    #[test]
    fn multi_stop_shuttle_collects_all_valid_destinations_outside_current_area() {
        let here = "100";
        let tython = "200";
        let coruscant = "300";
        let missing = "400";
        let script = Script {
            name: "hyd.shuttle.multi".into(),
            events: vec![
                Event {
                    name: "On Custom:Floor_1".into(),
                    groups: vec![Group {
                        actions: vec![travel("Travel To", here)],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Event {
                    name: "On Custom:Floor_2".into(),
                    groups: vec![Group {
                        actions: vec![
                            Action {
                                name: "Fade to Black".into(),
                                arg: "0.5".into(),
                                ..Default::default()
                            },
                            travel("Travel To", tython),
                        ],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Event {
                    name: "On Custom:Floor_3".into(),
                    groups: vec![Group {
                        actions: vec![travel("Travel To", missing)],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Event {
                    name: "On Custom:Floor_4".into(),
                    groups: vec![Group {
                        actions: vec![travel("Travel to via Path", &format!("{coruscant};arrival_dock"))],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                // Duplicate of Floor_2 should be deduplicated.
                Event {
                    name: "On Custom:Floor_5".into(),
                    groups: vec![Group {
                        actions: vec![travel("Travel To", tython)],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let exists = |id: &str| matches!(id, "100" | "200" | "300");
        let id_to_name = |id: &str| match id {
            "200" => Some("Tython".into()),
            "300" => Some("Coruscant".into()),
            _ => None,
        };
        let mut always = |_: &Condition| Some(true);
        let stops = resolve_script_destinations(
            &script,
            "plc.shuttle.multi",
            here,
            &exists,
            &|_| false,
            &mut always,
            &|_| None,
            &id_to_name,
        );
        assert_eq!(stops.len(), 2);
        assert_eq!(stops[0].label, "Tython");
        assert_eq!(stops[0].trip.area, tython);
        assert!(has_pre_trip_actions(&stops[0].actions));
        assert_eq!(stops[1].label, "Coruscant");
        assert_eq!(stops[1].trip.area, coruscant);
        assert_eq!(stops[1].trip.path.as_deref(), Some("arrival_dock"));
        assert!(!has_pre_trip_actions(&stops[1].actions));
    }

    #[test]
    fn non_quest_conditions_gate_exit_scripts_accurately() {
        let cond = |op: &str, value: &str| Condition {
            subject: None,
            op: op.into(),
            value: value.into(),
            negated: false,
            ..Default::default()
        };
        let script = Script {
            name: "hyd.exit.gated".into(),
            events: vec![
                Event {
                    name: "On Custom:Floor_1".into(),
                    groups: vec![Group {
                        conditions: vec![cond("Is Class", "trooper")],
                        actions: vec![travel("Travel To", "200")],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                Event {
                    name: "On Custom:Floor_2".into(),
                    groups: vec![Group {
                        conditions: vec![
                            cond("Is Class", "jedi_knight"),
                            cond("Is On Planet", "tython"),
                            cond("Is Phase Owner", "true"),
                        ],
                        actions: vec![travel("Travel To", "300")],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut ctx = crate::hydra_runner::EvalContext {
            class: Some("jedi_knight".into()),
            area_id: "4611686019869492753".into(),
            area_name: "tython".into(),
            actor_ctx: crate::hydra_runner::ActorContext {
                instigator: Some("player".into()),
                phase_owner: Some("player".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let exists = |id: &str| matches!(id, "200" | "300");
        {
            let mut test = |c: &Condition| crate::hydra_runner::test_condition_with_ctx(&script, c, &ctx);
            let stops = resolve_script_destinations(
                &script,
                "plc.exit.gated",
                "100",
                &exists,
                &|_| false,
                &mut test,
                &|_| None,
                &|_| None,
            );
            assert_eq!(stops.len(), 1);
            assert_eq!(stops[0].trip.area, "300");
        }
        // Changing planet or phase ownership blocks Floor_2.
        ctx.area_name = "coruscant".into();
        let mut test = |c: &Condition| crate::hydra_runner::test_condition_with_ctx(&script, c, &ctx);
        let stops = resolve_script_destinations(
            &script,
            "plc.exit.gated",
            "100",
            &exists,
            &|_| false,
            &mut test,
            &|_| None,
            &|_| None,
        );
        assert!(stops.is_empty());
    }

    #[test]
    fn galaxy_map_console_classifies_and_updates_docked_exit_destination() {
        let ship_area = crate::charselect::class_info("jedi_knight").ship;
        let console = info("plc.location.ship.jedi_knight.galaxy_map", None);
        assert_eq!(
            classify(&console, None, Some("jedi_knight"), ship_area),
            Some(Leads::GalaxyMap)
        );

        let dir = std::env::temp_dir().join(format!(
            "openhero_galaxymap_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        swtor_world::travel::set_docked_destination(&dir, "char_gm", "4611686019047870293", None)
            .unwrap();
        assert_eq!(
            swtor_world::travel::docked_destination(&dir, "char_gm"),
            Some(("4611686019047870293".to_string(), None))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
