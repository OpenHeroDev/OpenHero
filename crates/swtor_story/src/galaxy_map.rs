//! The galaxy map: its regions, planets and landing zones, read from the
//! game's own table with their names, descriptions and pictures.
//!
//! What a character sees also depends on their faction and story. Each
//! landing zone names the conditional records that decide that, and
//! [`GalaxyMap::for_character`] asks the caller to evaluate them.

use std::collections::{HashMap, HashSet};

use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::{
    GALAXY_MAP_RECORD, GalaxyMapRecord, GalaxyRegionRecord, WorldAreaMeta,
};
use fmt_swtor::stb;
use swtor_world::catalog::{PrototypeCatalog, field, object_field};

/// The record that has each class's ship (`utlShipInfoPrototype`).
const SHIPS_RECORD: &str = "utlShipInfoPrototype";
const SHIPS: u64 = 0x4000_0036_013b_acf2;
/// The quest variable that is set once the character has the ship.
const SHIP_UNLOCK: u64 = 0x4000_0035_fd0b_70c2;

/// The record that names every area (`mapAreasDataProto`).
const AREA_NAMES_RECORD: &str = "mapAreasDataProto";
const AREA_NAMES: u64 = 0x4000_0008_0027_bf7b;
/// An area's name in `str.sys.worldmap`, or in `str.gui.map` for the newest
/// places. The upper half of the id says which table it is in, and both tables
/// have the whole id as the key.
const AREA_NAME_ID: u64 = 0x4000_0008_0027_bf7f;
/// A record's localized strings, and one string's id in its table.
const STRINGS: u64 = 0x4000_0013_a787_ee87;
const STRING_ID: u64 = 0x4000_0011_5ce8_7488;
/// The key a codex entry keeps its body text under.
const CODEX_BODY: i64 = 1_078_249_248_256_508_798;

/// Parsecs to one unit of the map. Inferred: the game shows 1,652 parsecs
/// from the Republic Fleet to Tython, which are 55.08 units apart.
const PARSECS_PER_UNIT: f64 = 30.0;
/// Kilometres to one unit between two landing zones of one place.
const KILOMETRES_PER_UNIT: f64 = 10.0;

/// The names of the factions in `str.gui.misc`, by faction number. A neutral
/// landing zone has no name.
const FACTION_NAMES: [(i64, u64); 4] = [
    (FACTION_REPUBLIC, 0x0002_f86b_0000_17cc),
    (FACTION_EMPIRE, 0x0002_f86b_0000_17cd),
    (FACTION_ZAKUUL, 0x0002_f86b_0000_17cb),
    (FACTION_CONTESTED, 0x0002_f86b_0000_17ca),
];

/// The faction numbers the table and the movie use.
pub const FACTION_REPUBLIC: i64 = 2;
pub const FACTION_EMPIRE: i64 = 3;
pub const FACTION_ZAKUUL: i64 = 4;
pub const FACTION_CONTESTED: i64 = 5;

/// A region, named.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Region {
    pub record: GalaxyRegionRecord,
    pub name: String,
}

/// A place to land at a planet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LandingZone {
    pub area: u64,
    pub name: String,
    pub description: String,
    pub at: [i64; 2],
    pub callout: Option<i64>,
    pub icon: i64,
    pub faction: i64,
    pub min_level: i64,
    pub max_level: i64,
    pub visible_if: Option<u64>,
    pub travel_if: Option<u64>,
    /// Whether the character may travel here
    /// ([`GalaxyMap::for_character`] settles it).
    pub open: bool,
}

/// A planet, fleet, station or ship.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Planet {
    pub area: u64,
    pub name: String,
    pub region: i64,
    pub at: [i64; 2],
    pub callout: Option<i64>,
    pub cost: i64,
    pub image: String,
    pub movie: String,
    pub zones: Vec<LandingZone>,
    /// Class record to travel script record.
    pub scripts: Vec<(u64, u64)>,
    /// The perks that make a trip here free.
    pub free_perks: Vec<u64>,
}

/// How far a trip goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distance {
    Parsecs(i64),
    /// Between two landing zones of one place.
    Kilometres(i64),
}

/// The whole map.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GalaxyMap {
    pub regions: Vec<Region>,
    pub planets: Vec<Planet>,
    /// The map's own lines (`str.gui.galaxymap`), by number.
    pub lines: HashMap<u32, String>,
    /// The factions' names, by number.
    pub factions: HashMap<i64, String>,
    /// Class record to the quest variable that is set once a character of
    /// that class has their ship.
    pub ship_unlocks: HashMap<u64, u64>,
}

/// The map's lines a host shows, by number in `str.gui.galaxymap`.
pub mod line {
    /// "You are traveling to <<1>>.".
    pub const TRAVELING: u32 = 29;
    pub const NOT_ENOUGH_CREDITS: u32 = 30;
    pub const NO_DATA: u32 = 33;
    /// For a trip to the current place, or to one that is not on the map.
    pub const BAD_DESTINATION: u32 = 34;
    /// "Distance: <<1>> Parsecs".
    pub const DISTANCE: u32 = 305;
    pub const IN_COMBAT: u32 = 313;
    pub const WHILE_DEAD: u32 = 314;
    pub const NO_SHIP: u32 = 318;
    pub const PROHIBITED: u32 = 324;
    /// "<<1>> KILOMETERS".
    pub const KILOMETRES: u32 = 326;
}

/// One string table, by entry id.
fn table(install: &tor_vfs::Install, name: &str) -> HashMap<u64, String> {
    let Some(Ok(bytes)) = install.read(&stb::path("en-us", name)) else {
        return HashMap::new();
    };
    stb::read(&bytes)
        .unwrap_or_default()
        .into_iter()
        .map(|e| (e.id, e.text.to_string()))
        .collect()
}

fn as_u64(v: &Value) -> Option<u64> {
    match v {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        Value::Int(id) => u64::try_from(*id).ok(),
        _ => None,
    }
}

/// Each area's name id, from `mapAreasDataProto`.
fn area_name_ids(fields: &Fields) -> HashMap<u64, u64> {
    let Some(Value::Map(entries)) = field(fields, AREA_NAMES) else {
        return HashMap::new();
    };
    entries
        .iter()
        .filter_map(|(k, v)| Some((as_u64(k)?, as_u64(object_field(v, AREA_NAME_ID)?)?)))
        .collect()
}

/// The string id of a codex entry's body text.
fn codex_body_id(fields: &Fields) -> Option<u64> {
    let Value::Map(strings) = field(fields, STRINGS)? else {
        return None;
    };
    strings
        .iter()
        .find(|(k, _)| matches!(k, Value::Int(CODEX_BODY)))
        .and_then(|(_, v)| as_u64(object_field(v, STRING_ID)?))
}

/// Each class's ship unlock variable, by class record.
fn ship_unlocks(fields: &Fields) -> HashMap<u64, u64> {
    let Some(Value::Map(entries)) = field(fields, SHIPS) else {
        return HashMap::new();
    };
    entries
        .iter()
        .filter_map(|(k, v)| Some((as_u64(k)?, as_u64(object_field(v, SHIP_UNLOCK)?)?)))
        .collect()
}

/// The title of an area's top map page, for an area whose own name is in
/// neither table.
fn map_title(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    area: u64,
    titles: &HashMap<u64, String>,
) -> Option<String> {
    let pages: Vec<_> = catalog
        .records_starting_with(install, &format!("world.areas.{area}.mapdata"))
        .into_iter()
        .flat_map(|(_, _, fields)| WorldAreaMeta::from_fields(&fields).pages)
        .collect();
    pages
        .iter()
        .filter(|p| p.parent.is_none_or(|parent| Some(parent) == p.id))
        .find_map(|p| titles.get(&p.name_string?))
        .map(|t| swtor_world::minimap::page_name_text(t))
        .filter(|t| !t.is_empty())
}

/// An area's own name without its notes: "(Republic) Tython" is Tython and
/// "Enigma (Main)" is Enigma.
fn plain_name(raw: &str) -> String {
    let mut depth = 0u32;
    let kept: String = raw
        .chars()
        .filter(|c| {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    return false;
                }
                _ => {}
            }
            depth == 0
        })
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl GalaxyMap {
    /// Reads the map. `None` when the install does not hold its table.
    pub fn load(install: &tor_vfs::Install, catalog: &PrototypeCatalog) -> Option<Self> {
        let record =
            GalaxyMapRecord::from_fields(&catalog.fields_by_name(install, GALAXY_MAP_RECORD).ok()?);
        if record.pois.is_empty() {
            return None;
        }
        let area_ids = catalog
            .fields_by_name(install, AREA_NAMES_RECORD)
            .map(|f| area_name_ids(&f))
            .unwrap_or_default();
        let (areas, new_areas, map, misc, codex) = (
            table(install, "sys.worldmap"),
            table(install, "gui.map"),
            table(install, "gui.galaxymap"),
            table(install, "gui.misc"),
            table(install, "cdx"),
        );
        let area_name = |area: u64| {
            area_ids
                .get(&area)
                .and_then(|id| areas.get(id).or_else(|| new_areas.get(id)))
                .map(|n| swtor_world::minimap::page_name_text(n))
                .filter(|n| !n.is_empty())
                .or_else(|| map_title(install, catalog, area, &areas))
                .or_else(|| {
                    let named = swtor_world::arealist::read_area(install, &area.to_string())?;
                    Some(plain_name(&named.name)).filter(|n| !n.is_empty())
                })
        };
        let regions = record
            .regions
            .into_iter()
            .map(|r| Region {
                name: r
                    .name_id
                    .and_then(|id| map.get(&id))
                    .cloned()
                    .unwrap_or_default(),
                record: r,
            })
            .collect();
        let planets = record
            .pois
            .into_iter()
            .filter_map(|poi| {
                let name = area_name(poi.area_id)?;
                let zones = poi
                    .landing_zones
                    .into_iter()
                    .map(|z| LandingZone {
                        area: z.area_id,
                        name: area_name(z.area_id).unwrap_or_else(|| name.clone()),
                        description: z
                            .codex_id
                            .and_then(|id| catalog.fields_and_name_by_id(install, id).ok())
                            .and_then(|(_, f)| codex.get(&codex_body_id(&f)?).cloned())
                            .unwrap_or_default(),
                        at: z.at,
                        callout: z.callout,
                        icon: z.icon.unwrap_or(1),
                        faction: z.faction.unwrap_or(1),
                        min_level: z.min_level,
                        max_level: z.max_level,
                        visible_if: z.visible_if,
                        travel_if: z.travel_if,
                        open: false,
                    })
                    .collect();
                Some(Planet {
                    area: poi.area_id,
                    name,
                    region: poi.region,
                    at: poi.at,
                    callout: poi.callout,
                    cost: poi.travel_cost,
                    image: poi.image,
                    movie: poi.movie,
                    zones,
                    scripts: poi.travel_scripts,
                    free_perks: poi.free_perks,
                })
            })
            .collect();
        let lines = map.into_iter().map(|(id, t)| (id as u32, t)).collect();
        let factions = FACTION_NAMES
            .into_iter()
            .filter_map(|(faction, id)| Some((faction, misc.get(&id)?.clone())))
            .collect();
        let ship_unlocks = catalog
            .fields_by_name(install, SHIPS_RECORD)
            .map(|f| ship_unlocks(&f))
            .unwrap_or_default();
        Some(Self {
            regions,
            planets,
            lines,
            factions,
            ship_unlocks,
        })
    }

    /// The map as one character sees it: only the landing zones whose
    /// visibility condition holds and whose area `exists`, each marked open
    /// when its travel condition holds, and only planets with one left.
    pub fn for_character(
        &self,
        mut holds: impl FnMut(u64) -> bool,
        exists: impl Fn(u64) -> bool,
    ) -> Self {
        let mut seen: HashMap<u64, bool> = HashMap::new();
        let mut test =
            |id: Option<u64>| id.is_none_or(|id| *seen.entry(id).or_insert_with(|| holds(id)));
        let planets = self
            .planets
            .iter()
            .filter_map(|p| {
                let zones: Vec<LandingZone> = p
                    .zones
                    .iter()
                    .filter(|z| exists(z.area) && test(z.visible_if))
                    .cloned()
                    .collect();
                let zones: Vec<LandingZone> = zones
                    .into_iter()
                    .map(|mut z| {
                        z.open = test(z.travel_if);
                        z
                    })
                    .collect();
                (!zones.is_empty()).then(|| Planet { zones, ..p.clone() })
            })
            .collect();
        Self {
            regions: self.regions.clone(),
            planets,
            lines: self.lines.clone(),
            factions: self.factions.clone(),
            ship_unlocks: self.ship_unlocks.clone(),
        }
    }

    /// The landing zones that a trip may ask for: those whose visibility or
    /// travel condition holds. SWTOR's own check before a trip refuses a
    /// landing zone only when both fail.
    pub fn reachable(&self, mut holds: impl FnMut(u64) -> bool) -> HashSet<u64> {
        let mut seen: HashMap<u64, bool> = HashMap::new();
        let mut test =
            |id: Option<u64>| id.is_none_or(|id| *seen.entry(id).or_insert_with(|| holds(id)));
        let zones = self.planets.iter().flat_map(|p| &p.zones);
        zones
            .filter(|z| test(z.visible_if) || test(z.travel_if))
            .map(|z| z.area)
            .collect()
    }

    /// The place that `area` belongs to. `area` is a landing zone or the id
    /// of the place itself.
    pub fn place_of(&self, area: u64) -> Option<&Planet> {
        self.zone(area)
            .map(|(place, _)| place)
            .or_else(|| self.planets.iter().find(|p| p.area == area))
    }

    /// A faction's name as the map shows it, empty for a neutral one.
    pub fn faction_name(&self, faction: i64) -> &str {
        self.factions.get(&faction).map_or("", String::as_str)
    }

    /// The planet that landing zone `area` is on, and the zone.
    pub fn zone(&self, area: u64) -> Option<(&Planet, &LandingZone)> {
        self.planets
            .iter()
            .find_map(|p| Some((p, p.zones.iter().find(|z| z.area == area)?)))
    }

    /// One of the map's own lines ([`line`]), empty when the install lacks it.
    pub fn line(&self, number: u32) -> &str {
        self.lines.get(&number).map_or("", String::as_str)
    }

    /// How far it is to the landing zone `to`. A trip from nowhere on the map
    /// is measured from the map's origin, as SWTOR does.
    pub fn distance(&self, from: Option<u64>, to: u64) -> Option<Distance> {
        let between = |a: [i64; 2], b: [i64; 2], scale: f64| {
            let (dx, dy) = ((a[0] - b[0]) as f64, (a[1] - b[1]) as f64);
            ((dx * dx + dy * dy).sqrt() * scale) as i64
        };
        let target = self.place_of(to)?;
        let origin = from.and_then(|from| Some((from, self.place_of(from)?)));
        if let Some((from, place)) = origin
            && place.area == target.area
            && from != to
            && let (Some((_, a)), Some((_, b))) = (self.zone(from), self.zone(to))
        {
            let far = between(a.at, b.at, KILOMETRES_PER_UNIT);
            return Some(Distance::Kilometres(far));
        }
        let start = origin.map_or([0, 0], |(_, place)| place.at);
        let far = between(start, target.at, PARSECS_PER_UNIT);
        Some(Distance::Parsecs(far))
    }

    /// What a trip to the landing zone `to` costs. It is free inside one
    /// place, from nowhere on the map, and with one of the place's perks.
    pub fn cost(&self, from: Option<u64>, to: u64, has_perk: impl Fn(u64) -> bool) -> i64 {
        let Some(target) = self.place_of(to) else {
            return 0;
        };
        let origin = from.and_then(|from| self.place_of(from));
        let free = origin.is_none_or(|place| place.area == target.area)
            || target.free_perks.iter().any(|perk| has_perk(*perk));
        if free { 0 } else { target.cost.max(0) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planet(area: u64, at: [i64; 2], zones: Vec<LandingZone>) -> Planet {
        Planet {
            area,
            at,
            zones,
            ..Default::default()
        }
    }

    fn zone(area: u64, visible_if: Option<u64>, travel_if: Option<u64>) -> LandingZone {
        LandingZone {
            area,
            visible_if,
            travel_if,
            ..Default::default()
        }
    }

    #[test]
    fn a_character_sees_only_what_their_conditions_allow() {
        let map = GalaxyMap {
            planets: vec![
                planet(1, [0, 0], vec![zone(1, Some(100), Some(101))]),
                planet(2, [0, 0], vec![zone(2, Some(200), None)]),
                planet(
                    3,
                    [0, 0],
                    vec![zone(3, None, None), zone(4, Some(200), None)],
                ),
                planet(5, [0, 0], vec![zone(5, None, None)]),
            ],
            ..Default::default()
        };
        let seen = map.for_character(|id| id == 100, |area| area != 5);
        let areas: Vec<u64> = seen.planets.iter().map(|p| p.area).collect();
        assert_eq!(areas, vec![1, 3], "hidden and missing planets are left out");
        assert!(
            !seen.zone(1).unwrap().1.open,
            "shown, but not open to travel"
        );
        assert!(seen.zone(3).unwrap().1.open);
        assert!(seen.zone(4).is_none());
    }

    #[test]
    fn an_areas_own_name_loses_its_notes() {
        assert_eq!(plain_name("(Republic) Tython"), "Tython");
        assert_eq!(plain_name("Enigma (Main)"), "Enigma");
        assert_eq!(plain_name("Mek-Sha"), "Mek-Sha");
    }

    #[test]
    fn the_fleet_is_1652_parsecs_from_tython() {
        let map = GalaxyMap {
            planets: vec![
                planet(1, [672, 293], vec![zone(1, None, None)]),
                planet(2, [687, 346], vec![zone(2, None, None)]),
            ],
            ..Default::default()
        };
        assert_eq!(map.distance(Some(1), 2), Some(Distance::Parsecs(1652)));
        assert_eq!(map.distance(Some(1), 9), None);
        // Sqrt(672 * 672 + 293 * 293) is 733.09.
        assert_eq!(map.distance(None, 1), Some(Distance::Parsecs(21_992)));
        assert_eq!(map.distance(Some(9), 1), map.distance(None, 1));
    }

    /// A place with landing zones 1 and 2, and a place with landing zone 3.
    fn two_places() -> GalaxyMap {
        let mut first = planet(1, [0, 0], vec![zone(1, None, None), zone(2, None, None)]);
        first.zones[1].at = [30, 40];
        first.cost = 500;
        let mut second = planet(3, [30, 40], vec![zone(3, None, None)]);
        (second.cost, second.free_perks) = (750, vec![70, 71]);
        GalaxyMap {
            planets: vec![first, second],
            ..Default::default()
        }
    }

    #[test]
    fn landing_zones_of_one_place_are_kilometres_apart() {
        let map = two_places();
        assert_eq!(map.distance(Some(1), 2), Some(Distance::Kilometres(500)));
        assert_eq!(map.distance(Some(1), 1), Some(Distance::Parsecs(0)));
        assert_eq!(map.distance(Some(1), 3), Some(Distance::Parsecs(1500)));
    }

    #[test]
    fn a_trip_is_free_at_home_from_nowhere_and_with_a_perk() {
        let map = two_places();
        let none = |_| false;
        assert_eq!(map.cost(Some(1), 3, none), 750);
        assert_eq!(map.cost(Some(3), 1, none), 500);
        assert_eq!(map.cost(Some(1), 2, none), 0);
        assert_eq!(map.cost(None, 3, none), 0);
        assert_eq!(map.cost(Some(99), 3, none), 0);
        assert_eq!(map.cost(Some(1), 99, none), 0);
        assert_eq!(map.cost(Some(1), 3, |perk| perk == 71), 0);
    }

    #[test]
    fn a_landing_zone_is_out_of_reach_only_when_both_conditions_fail() {
        let zones = vec![
            zone(1, Some(100), Some(200)),
            zone(2, Some(200), Some(100)),
            zone(3, Some(200), Some(200)),
            zone(4, None, Some(200)),
        ];
        let map = GalaxyMap {
            planets: vec![planet(1, [0, 0], zones)],
            ..Default::default()
        };
        let reachable = map.reachable(|id| id == 100);
        assert_eq!(reachable, HashSet::from([1, 2, 4]));
    }

    #[test]
    fn the_ids_of_the_faction_names_are_in_one_table() {
        for (_, id) in FACTION_NAMES {
            assert_eq!(id >> 32, 0x2f86b);
            assert!((6090..=6093).contains(&(id as u32)));
        }
    }
}
