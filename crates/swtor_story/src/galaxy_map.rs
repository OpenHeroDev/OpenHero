//! The galaxy map: its regions, planets and landing zones, read from the
//! game's own table with their names, descriptions and pictures.
//!
//! What a character sees also depends on their faction and story. Each
//! landing zone names the conditional records that decide that, and
//! [`GalaxyMap::for_character`] asks the caller to evaluate them.

use std::collections::HashMap;

use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::{
    GALAXY_MAP_RECORD, GalaxyMapRecord, GalaxyRegionRecord, WorldAreaMeta,
};
use fmt_swtor::stb;
use swtor_world::catalog::{PrototypeCatalog, field, object_field};

/// The record that names every area (`mapAreasDataProto`).
const AREA_NAMES_RECORD: &str = "mapAreasDataProto";
const AREA_NAMES: u64 = 0x4000_0008_0027_bf7b;
/// An area's name in `str.sys.worldmap`.
const AREA_NAME_ID: u64 = 0x4000_0008_0027_bf7f;
/// A record's localized strings, and one string's id in its table.
const STRINGS: u64 = 0x4000_0013_a787_ee87;
const STRING_ID: u64 = 0x4000_0011_5ce8_7488;
/// The key a codex entry keeps its body text under.
const CODEX_BODY: i64 = 1_078_249_248_256_508_798;

/// Parsecs to one unit of the map. Inferred: the game shows 1,652 parsecs
/// from the Republic Fleet to Tython, which are 55.08 units apart.
const PARSECS_PER_UNIT: f64 = 30.0;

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
}

/// The whole map.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GalaxyMap {
    pub regions: Vec<Region>,
    pub planets: Vec<Planet>,
    /// The map's own lines (`str.gui.galaxymap`), by number.
    pub lines: HashMap<u32, String>,
}

/// The map's lines a host shows, by number in `str.gui.galaxymap`.
pub mod line {
    /// "Distance: <<1>> Parsecs".
    pub const DISTANCE: u32 = 305;
    pub const CANNOT_AFFORD: u32 = 308;
    pub const IN_COMBAT: u32 = 313;
    pub const WHILE_DEAD: u32 = 314;
    pub const NO_SHIP: u32 = 318;
    pub const PROHIBITED: u32 = 324;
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

/// The title of an area's top map page. The newest places (Onderon, Mek-Sha,
/// Ruhnuk, Ryloth and the Enigma) name a string that no known table holds,
/// and their maps are titled all the same.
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
        let (areas, map, codex) = (
            table(install, "sys.worldmap"),
            table(install, "gui.galaxymap"),
            table(install, "cdx"),
        );
        let area_name = |area: u64| {
            area_ids
                .get(&area)
                .and_then(|id| areas.get(id))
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
                })
            })
            .collect();
        let lines = map.into_iter().map(|(id, t)| (id as u32, t)).collect();
        Some(Self {
            regions,
            planets,
            lines,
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
        }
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

    /// Whole parsecs between the planets of two landing zones.
    pub fn parsecs(&self, from: u64, to: u64) -> Option<i64> {
        let ((a, _), (b, _)) = (self.zone(from)?, self.zone(to)?);
        let (dx, dy) = ((a.at[0] - b.at[0]) as f64, (a.at[1] - b.at[1]) as f64);
        Some((dx.hypot(dy) * PARSECS_PER_UNIT) as i64)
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
        assert_eq!(map.parsecs(1, 2), Some(1652));
        assert_eq!(map.parsecs(1, 9), None);
    }
}
