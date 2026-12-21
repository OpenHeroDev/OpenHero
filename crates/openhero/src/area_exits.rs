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
    /// Leaves the ship for where the player boarded it.
    OffShip,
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

/// The area a trip goes to and where in it the player arrives, or why it
/// goes nowhere.
fn destination(
    world: &World,
    exit: &Exit,
    here: &str,
) -> Result<(String, Option<swtor_world::areas::TaxiPoint>), &'static str> {
    let (Some(install), Some(catalog)) = (
        world.get_resource::<viewer::SharedInstall>(),
        world.get_resource::<viewer::SharedCatalog>(),
    ) else {
        return Err("the game data is not loaded");
    };
    let (install, catalog) = (&*install.0, &*catalog.0);
    match &exit.leads {
        Leads::Script(script) => {
            let log = world
                .get_resource::<crate::Game>()
                .map(|g| g.world.quests.clone())
                .unwrap_or_default();
            let republic = crate::elevators::player_is_republic();
            let mut test =
                |c: &hydra::Condition| crate::hydra_runner::test_for_player(script, c, &log, republic);
            let name_to_id = |name: &str| area_ids(install, catalog).get(name).cloned();
            let trip = resolve_script_destination(
                script,
                &exit.record,
                here,
                &|id| area_exists(install, id),
                &|p| path_point(install, ESSELES, p).is_some(),
                &mut test,
                &name_to_id,
            )
            .ok_or("its script leads nowhere for this character now")?;
            let spawn = trip
                .path
                .as_deref()
                .and_then(|p| path_point(install, &trip.area, p));
            Ok((trip.area, spawn))
        }
        Leads::Ship => {
            #[cfg(feature = "flash_hud")]
            {
                let class = player_class().ok_or("no character is being played")?;
                let ship = crate::charselect::class_info(&class).ship;
                Ok((ship.to_string(), None))
            }
            #[cfg(not(feature = "flash_hud"))]
            {
                Err("ship lookup requires the flash_hud feature")
            }
        }
        Leads::OffShip => {
            if let Some((area, at)) = BOARDED_FROM.lock().ok().and_then(|b| b.clone())
                && area != here
            {
                return Ok((area, point_at(at, "where the player boarded")));
            }
            let republic = player_class()
                .map(|c| {
                    #[cfg(feature = "flash_hud")]
                    {
                        crate::charselect::class_info(&c).republic
                    }
                    #[cfg(not(feature = "flash_hud"))]
                    {
                        matches!(
                            c.as_str(),
                            "jedi_knight" | "jedi_consular" | "trooper" | "smuggler"
                        )
                    }
                })
                .ok_or("no character is being played")?;
            let fleet = if republic { REPUBLIC_FLEET } else { IMPERIAL_FLEET };
            Ok((fleet.to_string(), None))
        }
    }
}

/// Starts the trip the player asked for, if any: works out where it
/// leads, remembers where they boarded their ship, then loads the
/// destination area through the loading screen.
pub(crate) fn travel_when_asked(world: &mut World) {
    if let Some(trip) = SCRIPTED_TRIP.lock().ok().and_then(|mut t| t.take()) {
        let spawn = match (
            world.get_resource::<viewer::SharedInstall>(),
            trip.path.as_deref(),
        ) {
            (Some(install), Some(path)) => path_point(&install.0, &trip.area, path),
            _ => None,
        };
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
    let Some((exit, from)) = ASKED.lock().ok().and_then(|mut a| a.take()) else {
        return;
    };
    let Some(here) = world.get_resource::<viewer::AreaPlay>().map(|a| a.id.clone()) else {
        return;
    };
    let (dest, spawn) = match destination(world, &exit, &here) {
        Ok(found) => found,
        Err(why) => {
            info!("area exit: {} leads nowhere: {why}", exit.record);
            if let Some(mut game) = world.get_resource_mut::<crate::Game>() {
                game.log.push(format!("This door leads nowhere: {why}."));
            }
            return;
        }
    };
    if exit.leads == Leads::Ship {
        if let Ok(mut boarded) = BOARDED_FROM.lock() {
            *boarded = Some((here.clone(), from));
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
}
