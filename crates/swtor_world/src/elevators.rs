//! Elevator panels, which the game's data calls "wonkavators".
//!
//! An elevator panel is a placeable whose record names an elevator package
//! (`wnkPackageID`). The same record is placed once on every floor. The
//! package table (`wnkPackagesPrototype`) lists each package's floors: one
//! name, one description and one destination per floor, where the
//! destination is the instance id of that floor's panel. The panel's hydra
//! script has one event per floor ("On Custom:Floor_1", "On Custom:Floor_2"
//! and so on), and that event fades the screen and moves the player to a
//! named marker with "Teleport To".
//!
//! `docs/ELEVATOR-PANELS-SPEC.md` describes the whole sequence.

use std::collections::{HashMap, HashSet};

use fmt_swtor::area::Prop;
use fmt_swtor::gom::fields::{Fields, Value};

use crate::catalog::{PrototypeSource, field, object_field, rows};
use crate::spawners::{GR2_TO_METRES, world_transform};

/// A placeable record's elevator package (`wnkPackageID`). A package's own
/// entry in the table holds the same field.
pub const PACKAGE_ID: u64 = 0x4000_0009_effe_9004;
/// The record holding every package.
pub const PACKAGES_RECORD: &str = "wnkPackagesPrototype";
/// The package table's map, package id to package (`wnkPackages`).
const PACKAGES: u64 = 0x4000_0009_effe_9009;
/// A package's window title, as a string id (`wnkDisplayNameStringID`).
const TITLE: u64 = 0x4000_0009_effe_9005;
/// Each floor's name, as a string id (`wnkDestinationNameStringIDs`).
const FLOOR_NAMES: u64 = 0x4000_0009_effe_9006;
/// Each floor's description, as a string id
/// (`wnkDestinationDescriptionStringIDs`).
const FLOOR_DESCRIPTIONS: u64 = 0x4000_0009_effe_9007;
/// Each floor's panel, as an instance id (`wnkDestinationGUIDs`).
const FLOOR_PANELS: u64 = 0x4000_0009_f16c_c5f7;
/// The room instance property holding an instance's own name.
const INSTANCE_NAME: u32 = 0x3980_1eba;
/// Archive hash of the `.stb` table holding elevator floor names
/// (`wnkDestinationNameStringIDs`, keyed by low 32-bit entry ID).
pub const FLOOR_NAMES_STB_HASH: u64 = 0x9256_9271_21c6_8bfb;
/// Archive hash of the `.stb` table holding elevator window titles
/// (`wnkDisplayNameStringID`, keyed by low 32-bit entry ID).
pub const TITLES_STB_HASH: u64 = 0xd2cc_99c2_1188_8025;

/// One floor of an elevator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Floor {
    /// The floor's name, as a string id in [`FLOOR_NAMES_STB_HASH`].
    pub name_string: Option<i64>,
    /// The floor's description, as a string id. The table holding these
    /// ids is not known.
    pub description_string: Option<i64>,
    /// The instance id of the floor's panel. A shuttle's panel may stand in
    /// another area.
    pub panel: Option<u64>,
}

/// One elevator package: its title and its floors, floor 1 first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub id: i64,
    /// The window's title, as a string id in [`TITLES_STB_HASH`].
    pub title_string: Option<i64>,
    pub floors: Vec<Floor>,
}

/// Resolved elevator floor names and window titles loaded from the install's
/// `.stb` entries by archive hash.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ElevatorStrings {
    floor_names: HashMap<u32, String>,
    titles: HashMap<u32, String>,
}

impl ElevatorStrings {
    /// Reads [`FLOOR_NAMES_STB_HASH`] and [`TITLES_STB_HASH`] from `install`.
    /// Missing or unreadable entries leave the corresponding lookup empty.
    pub fn load(install: &tor_vfs::Install) -> Self {
        let floor_bytes = install.read_hash(FLOOR_NAMES_STB_HASH).and_then(Result::ok);
        let title_bytes = install.read_hash(TITLES_STB_HASH).and_then(Result::ok);
        Self::from_stb_bytes(floor_bytes.as_deref(), title_bytes.as_deref())
    }

    /// Parses raw `.stb` payloads into [`ElevatorStrings`], keying rows by the
    /// low 32 bits of each entry id (`entry.id as u32`), trimming whitespace,
    /// and rejecting empty or whitespace-only strings.
    pub fn from_stb_bytes(floor_names_stb: Option<&[u8]>, titles_stb: Option<&[u8]>) -> Self {
        Self {
            floor_names: floor_names_stb.map(parse_stb_low32).unwrap_or_default(),
            titles: titles_stb.map(parse_stb_low32).unwrap_or_default(),
        }
    }

    /// Resolves a floor name (`wnkDestinationNameStringIDs`) by low 32-bit id.
    /// Returns `None` for non-positive ids, ids outside `u32`, or absent/empty
    /// entries.
    pub fn floor_name(&self, id: i64) -> Option<&str> {
        let key = u32::try_from(id).ok().filter(|&n| n > 0)?;
        self.floor_names
            .get(&key)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    /// Resolves a window title (`wnkDisplayNameStringID`) by low 32-bit id.
    /// Returns `None` for non-positive ids, ids outside `u32`, or absent/empty
    /// entries.
    pub fn title(&self, id: i64) -> Option<&str> {
        let key = u32::try_from(id).ok().filter(|&n| n > 0)?;
        self.titles
            .get(&key)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }
}

fn parse_stb_low32(bytes: &[u8]) -> HashMap<u32, String> {
    let Ok(entries) = fmt_swtor::stb::read(bytes) else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    for entry in entries {
        let key = entry.id as u32;
        if key == 0 {
            continue;
        }
        let trimmed = entry.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.entry(key).or_insert_with(|| trimmed.to_string());
    }
    out
}

/// A placeable record's package id, if it names one.
pub fn package_of(fields: &Fields) -> Option<i64> {
    match field(fields, PACKAGE_ID)? {
        Value::Int(n) => Some(*n),
        _ => None,
    }
}

fn int_of(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) | Value::Enum(n) => Some(*n),
        _ => None,
    }
}

fn ref_of(v: &Value) -> Option<u64> {
    match v {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        _ => None,
    }
}

/// Every package in the package record's fields, by package id.
pub fn packages_from(fields: &Fields) -> HashMap<i64, Package> {
    let Some(Value::Map(entries)) = field(fields, PACKAGES) else {
        return HashMap::new();
    };
    let mut out = HashMap::with_capacity(entries.len());
    for (key, entry) in entries {
        let Some(id) = object_field(entry, PACKAGE_ID)
            .and_then(int_of)
            .or_else(|| int_of(key))
        else {
            continue;
        };
        let list = |f: u64| -> Vec<&Value> { object_field(entry, f).map(rows).unwrap_or_default() };
        let (names, descriptions, panels) = (
            list(FLOOR_NAMES),
            list(FLOOR_DESCRIPTIONS),
            list(FLOOR_PANELS),
        );
        let count = names.len().max(descriptions.len()).max(panels.len());
        let floors = (0..count)
            .map(|i| Floor {
                name_string: names.get(i).and_then(|v| int_of(v)),
                description_string: descriptions.get(i).and_then(|v| int_of(v)),
                panel: panels.get(i).and_then(|v| ref_of(v)),
            })
            .collect();
        out.insert(
            id,
            Package {
                id,
                title_string: object_field(entry, TITLE).and_then(int_of),
                floors,
            },
        );
    }
    out
}

/// Every package in the game, by package id. Empty when the package record
/// does not read.
pub fn read_packages(source: &dyn PrototypeSource) -> HashMap<i64, Package> {
    source
        .fields_by_name(PACKAGES_RECORD)
        .map(|f| packages_from(&f))
        .unwrap_or_default()
}

/// A named object placed in an area, such as the blue design flag an
/// elevator's "Teleport To" names.
#[derive(Debug, Clone, PartialEq)]
pub struct Marker {
    /// Its name as the room file gives it.
    pub name: String,
    /// Where it stands, in metres (the viewer's world space).
    pub at: [f32; 3],
    /// The way it faces on the ground, a unit vector in the viewer's world
    /// space: its placement's negative Z, the way a spawner faces.
    pub facing: [f32; 3],
}

/// The way an instance with turn `turn` faces on the ground: its
/// placement's negative Z, the way a spawner faces.
fn ground_facing(turn: fmt_swtor::math::Quat) -> [f32; 3] {
    let ahead = turn.rotate(fmt_swtor::math::V3::new(0.0, 0.0, -1.0));
    let flat = (ahead.x * ahead.x + ahead.z * ahead.z).sqrt();
    if flat > 1e-4 {
        [ahead.x / flat, 0.0, ahead.z / flat]
    } else {
        [0.0, 0.0, -1.0]
    }
}

fn instance_name(inst: &fmt_swtor::area::Instance) -> Option<&str> {
    inst.props.iter().find_map(|(p, v)| match v {
        Prop::Str(s) if *p == INSTANCE_NAME && !s.trim().is_empty() => Some(s.trim()),
        _ => None,
    })
}

/// Every named instance in an area's rooms, by lower-case name. When two
/// instances share a name, the first one read is kept.
pub fn markers(parsed: &crate::areas::ParsedArea) -> HashMap<String, Marker> {
    let mut out = HashMap::new();
    for (_, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        let objects: HashMap<u64, &fmt_swtor::area::Instance> =
            instances.iter().map(|i| (i.id, i)).collect();
        for inst in instances {
            let Some(name) = instance_name(inst) else {
                continue;
            };
            let key = name.to_ascii_lowercase();
            if out.contains_key(&key) {
                continue;
            }
            let Some((at, turn)) = world_transform(&objects, inst.id) else {
                continue;
            };
            out.insert(
                key,
                Marker {
                    name: name.to_string(),
                    at: [
                        at.x * GR2_TO_METRES,
                        at.y * GR2_TO_METRES,
                        at.z * GR2_TO_METRES,
                    ],
                    facing: ground_facing(turn),
                },
            );
        }
    }
    out
}

/// The instances `ids` as markers: where each stands, in metres, and the
/// way it faces. Ids the area does not place are left out. A marker's name
/// is its instance's own name, else `wb.<id>`.
pub fn instance_markers(
    parsed: &crate::areas::ParsedArea,
    ids: &HashSet<u64>,
) -> HashMap<u64, Marker> {
    let mut out = HashMap::new();
    if ids.is_empty() {
        return out;
    }
    for (_, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        if !instances.iter().any(|i| ids.contains(&i.id)) {
            continue;
        }
        let objects: HashMap<u64, &fmt_swtor::area::Instance> =
            instances.iter().map(|i| (i.id, i)).collect();
        for inst in instances.iter().filter(|i| ids.contains(&i.id)) {
            if let Some((at, turn)) = world_transform(&objects, inst.id) {
                out.insert(
                    inst.id,
                    Marker {
                        name: instance_name(inst)
                            .map_or_else(|| format!("wb.{}", inst.id), str::to_string),
                        at: [
                            at.x * GR2_TO_METRES,
                            at.y * GR2_TO_METRES,
                            at.z * GR2_TO_METRES,
                        ],
                        facing: ground_facing(turn),
                    },
                );
            }
        }
    }
    out
}

/// Where each of the instances `ids` stands in the area, in metres. Ids the
/// area does not place are left out.
pub fn instance_places(
    parsed: &crate::areas::ParsedArea,
    ids: &HashSet<u64>,
) -> HashMap<u64, [f32; 3]> {
    instance_markers(parsed, ids)
        .into_iter()
        .map(|(id, m)| (id, m.at))
        .collect()
}

/// What a "Teleport To" argument names. Most name an instance in the
/// area's rooms. Some give an instance's id as `wb.<id>`, and some give a
/// map note's record (`mpn.housing.rishi.to_wnk_sky_deck`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Named(String),
    Instance(u64),
    MapNote(String),
}

/// Reads a "Teleport To" argument. `None` when it is empty.
pub fn target_of(arg: &str) -> Option<Target> {
    let arg = arg.trim();
    if arg.is_empty() {
        return None;
    }
    let lower = arg.to_ascii_lowercase();
    if let Some(id) = lower
        .strip_prefix("wb.")
        .and_then(|n| n.parse::<u64>().ok())
    {
        return Some(Target::Instance(id));
    }
    if lower.starts_with("mpn.") {
        return Some(Target::MapNote(lower));
    }
    Some(Target::Named(lower))
}

/// Finds the markers for every "Teleport To" argument in `args` in an
/// area, by the argument in lower case. Named instances come from `named`
/// ([`markers`]), ids from the rooms, and map notes from `notes`, facing
/// north (a map note has no turn here).
pub fn resolve_targets<'a>(
    parsed: &crate::areas::ParsedArea,
    named: &HashMap<String, Marker>,
    notes: &[crate::map_notes::AreaNote],
    args: impl IntoIterator<Item = &'a str>,
) -> HashMap<String, Marker> {
    let mut out = HashMap::new();
    let mut by_id: Vec<(String, u64)> = Vec::new();
    for arg in args {
        let key = arg.trim().to_ascii_lowercase();
        if out.contains_key(&key) {
            continue;
        }
        match target_of(arg) {
            Some(Target::Named(name)) => {
                if let Some(m) = named.get(&name) {
                    out.insert(key, m.clone());
                }
            }
            Some(Target::Instance(id)) => by_id.push((key, id)),
            Some(Target::MapNote(record)) => {
                if let Some(note) = notes
                    .iter()
                    .find(|n| n.record.eq_ignore_ascii_case(&record))
                {
                    out.insert(
                        key,
                        Marker {
                            name: record,
                            at: note.at,
                            facing: [0.0, 0.0, 0.0],
                        },
                    );
                }
            }
            None => {}
        }
    }
    let ids: HashSet<u64> = by_id.iter().map(|(_, id)| *id).collect();
    let found = instance_markers(parsed, &ids);
    for (key, id) in by_id {
        if let Some(m) = found.get(&id) {
            out.insert(key, m.clone());
        }
    }
    out
}

/// The floor number (from 1) of a floor event's name: 2 for
/// "On Custom:Floor_2". `None` for any other event.
pub fn floor_of_event(name: &str) -> Option<usize> {
    let rest = name.trim().strip_prefix("On Custom:")?;
    let (word, number) = rest.split_once('_')?;
    if !word.eq_ignore_ascii_case("floor") {
        return None;
    }
    number.trim().parse::<usize>().ok().filter(|n| *n >= 1)
}

/// The event name of floor `n` (from 1).
pub fn floor_event(n: usize) -> String {
    format!("On Custom:Floor_{n}")
}

/// Splits an "Execute Hydra Script" argument into the script's name and
/// the event it runs: `hyd.generic.wonkavator.master_fade:Fade_Out` is the
/// script `hyd.generic.wonkavator.master_fade` and its event
/// "On Custom:Fade_Out". With no event named, the script's "On Use" runs.
pub fn script_call(arg: &str) -> Option<(String, String)> {
    let arg = arg.trim();
    if arg.is_empty() {
        return None;
    }
    match arg.split_once(':') {
        Some((script, event)) if !event.trim().is_empty() => {
            let event = event.trim();
            let event = if event.to_ascii_lowercase().starts_with("on ") {
                event.to_string()
            } else {
                format!("On Custom:{event}")
            };
            Some((script.trim().to_string(), event))
        }
        Some((script, _)) => Some((script.trim().to_string(), "On Use".into())),
        None => Some((arg.to_string(), "On Use".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::Field;

    fn f(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    #[test]
    fn packages_list_their_floors_in_order() {
        // As the Iokath raid entrance's package: three floors, each panel
        // an instance in the area.
        let entry = Value::Object(vec![
            f(PACKAGE_ID, Value::Int(6_216_838_946_210_373_154)),
            f(TITLE, Value::Int(4)),
            f(
                FLOOR_NAMES,
                Value::List(vec![Value::Int(5755), Value::Int(5756), Value::Int(5757)]),
            ),
            f(
                FLOOR_DESCRIPTIONS,
                Value::List(vec![Value::Int(1), Value::Int(1), Value::Int(1)]),
            ),
            f(
                FLOOR_PANELS,
                Value::List(vec![
                    Value::Ref(0x4000_0043_5841_5aa7),
                    Value::Ref(0x4000_0043_5841_5acd),
                    Value::Ref(0x4000_0043_5841_5ad0),
                ]),
            ),
        ]);
        let fields = Fields {
            fields: vec![f(
                PACKAGES,
                Value::Map(vec![(Value::Int(6_216_838_946_210_373_154), entry)]),
            )],
            header_ids: vec![],
            class: 0,
        };
        let all = packages_from(&fields);
        let p = &all[&6_216_838_946_210_373_154];
        assert_eq!(p.title_string, Some(4));
        assert_eq!(p.floors.len(), 3);
        assert_eq!(p.floors[0].name_string, Some(5755));
        assert_eq!(p.floors[2].panel, Some(0x4000_0043_5841_5ad0));
    }

    #[test]
    fn floor_events_and_script_calls_read() {
        assert_eq!(floor_of_event("On Custom:Floor_2"), Some(2));
        assert_eq!(floor_of_event("On Custom:floor_10"), Some(10));
        assert_eq!(floor_of_event("On Custom:Fade_Out"), None);
        assert_eq!(floor_of_event("On Use"), None);
        assert_eq!(floor_event(3), "On Custom:Floor_3");
        assert_eq!(
            script_call("hyd.generic.wonkavator.master_fade:Fade_Out"),
            Some((
                "hyd.generic.wonkavator.master_fade".into(),
                "On Custom:Fade_Out".into()
            ))
        );
        assert_eq!(
            script_call("hyd.x.y"),
            Some(("hyd.x.y".into(), "On Use".into()))
        );
        assert_eq!(script_call("  "), None);
    }

    #[test]
    fn teleport_targets_read_their_three_forms() {
        assert_eq!(
            target_of("wonka_raid_entrance_floor_2"),
            Some(Target::Named("wonka_raid_entrance_floor_2".into()))
        );
        assert_eq!(
            target_of("wb.4611690222698110004"),
            Some(Target::Instance(4_611_690_222_698_110_004))
        );
        assert_eq!(
            target_of("mpn.housing.rishi.to_wnk_sky_deck"),
            Some(Target::MapNote("mpn.housing.rishi.to_wnk_sky_deck".into()))
        );
        assert_eq!(target_of(" "), None);
    }

    fn build_stb(rows: &[(u64, &str)]) -> Vec<u8> {
        let header_size = 7usize;
        let entry_size = 26usize;
        let mut out = vec![1, 0, 0];
        out.extend((rows.len() as u32).to_le_bytes());
        let mut offset = header_size + rows.len() * entry_size;
        for (id, text) in rows {
            out.extend(id.to_le_bytes());
            out.extend([65u8, 1u8]);
            out.extend(1.0f32.to_le_bytes());
            let len = text.len() as u32;
            out.extend(len.to_le_bytes());
            out.extend((offset as u32).to_le_bytes());
            out.extend(len.to_le_bytes());
            offset += text.len();
        }
        for (_, text) in rows {
            out.extend(text.as_bytes());
        }
        out
    }

    #[test]
    fn elevator_strings_resolve_low32_ids_and_reject_empty_values() {
        let floors_stb = build_stb(&[
            ((0x2f638u64 << 32) | 1, "  Level 1  "),
            ((0x2f638u64 << 32) | 5452, "Karagga's Palace"),
            ((0x2f638u64 << 32) | 7, ""),
            ((0x2f638u64 << 32) | 8, "   \t\n "),
            ((0x2f638u64 << 32) | 0, "Zero Entry"),
        ]);
        let titles_stb = build_stb(&[
            ((0x361bdu64 << 32) | 1, "Elevator"),
            ((0x361bdu64 << 32) | 10020, "  One-Way Matter Transfer "),
            ((0x361bdu64 << 32) | 99, "   "),
        ]);

        let strings = ElevatorStrings::from_stb_bytes(Some(&floors_stb), Some(&titles_stb));

        assert_eq!(strings.floor_name(1), Some("Level 1"));
        assert_eq!(strings.floor_name(5452), Some("Karagga's Palace"));
        assert_eq!(strings.floor_name(7), None);
        assert_eq!(strings.floor_name(8), None);
        assert_eq!(strings.floor_name(0), None);
        assert_eq!(strings.floor_name(-1), None);
        assert_eq!(strings.floor_name(i64::from(u32::MAX) + 1), None);
        assert_eq!(strings.floor_name(999), None);

        assert_eq!(strings.title(1), Some("Elevator"));
        assert_eq!(strings.title(10020), Some("One-Way Matter Transfer"));
        assert_eq!(strings.title(99), None);
        assert_eq!(strings.title(0), None);
        assert_eq!(strings.title(-5), None);
        assert_eq!(strings.title(i64::from(u32::MAX) + 1), None);
    }
}
