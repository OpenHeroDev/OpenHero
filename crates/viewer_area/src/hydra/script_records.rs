//! The records a few mission script commands look their argument up in.

use fmt_swtor::gom::fields::{Field, Fields, Value};
use swtor_story::hydra::fnv1a_64_upper;

/// The groups of world events, of which one runs at a time.
pub const EVENT_GROUPS_RECORD: &str = "wevAreaControlledEventsInfoPrototype";
const EVENT_SETS: u64 = 0x4000_03d3_8dbf_fbe5;
const EVENT_SET_GROUP: u64 = 0x4000_03d3_991b_64c0;
const EVENT_SET_EVENTS: u64 = 0x4000_03d3_8dbf_fbe7;

/// What each contact reaction pays.
pub const REACTIONS_RECORD: &str = "cnvReactionsDataPrototype";
const REACTIONS: u64 = 0x4000_0042_70f2_8f35;
const REACTION_INFLUENCE: u64 = 0x4000_0042_70f2_8f32;

/// The story seasons, with the mission that marks each one's earlier missions
/// as done.
pub const SEASONS_RECORD: &str = "ccsBoostLevelDataPrototype";
const SEASONS: u64 = 0x4000_0043_29b1_06d5;
const SEASON_NUMBER: u64 = 0x4000_004e_d372_19a6;
const SEASON_MARKER: u64 = 0x4000_0043_2c63_2db1;

fn at(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn int(value: &Value) -> Option<i64> {
    match value {
        Value::Int(n) | Value::Enum(n) => Some(*n),
        _ => None,
    }
}

/// The key and fields of each row of the map `id`.
fn rows(record: &Fields, id: u64) -> impl Iterator<Item = (&Value, &[Field])> {
    let entries = match at(&record.fields, id) {
        Some(Value::Map(entries)) => entries.as_slice(),
        _ => &[],
    };
    entries.iter().filter_map(|(key, row)| match row {
        Value::Object(fields) => Some((key, fields.as_slice())),
        _ => None,
    })
}

/// The world events in `group`.
pub fn events_in_group(record: &Fields, group: i64) -> Vec<i64> {
    rows(record, EVENT_SETS)
        .filter(|(_, row)| at(row, EVENT_SET_GROUP).and_then(int) == Some(group))
        .filter_map(|(_, row)| match at(row, EVENT_SET_EVENTS)? {
            Value::List(events) => Some(events.iter().filter_map(int)),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The influence the reaction called `name` pays. The table keeps a reaction
/// under the hash of its name.
pub fn reaction_influence(record: &Fields, name: &str) -> Option<i64> {
    let wanted = fnv1a_64_upper(name.trim()) as i64;
    let (_, row) = rows(record, REACTIONS).find(|(key, _)| int(key) == Some(wanted))?;
    at(row, REACTION_INFLUENCE).and_then(int)
}

/// The mission that marks everything before `season` as done.
pub fn season_marker(record: &Fields, season: i64) -> Option<u64> {
    let (_, row) =
        rows(record, SEASONS).find(|(_, r)| at(r, SEASON_NUMBER).and_then(int) == Some(season))?;
    match at(row, SEASON_MARKER)? {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn table(id: u64, rows: Vec<(i64, Vec<Field>)>) -> Fields {
        let rows = rows
            .into_iter()
            .map(|(key, row)| (Value::Int(key), Value::Object(row)))
            .collect();
        Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: vec![field(id, Value::Map(rows))],
        }
    }

    #[test]
    fn a_group_names_its_events() {
        let set = |group: i64, events: [i64; 2]| {
            vec![
                field(EVENT_SET_GROUP, Value::Int(group)),
                field(
                    EVENT_SET_EVENTS,
                    Value::List(events.map(Value::Int).to_vec()),
                ),
            ]
        };
        let record = table(
            EVENT_SETS,
            vec![(1, set(-7, [10, -11])), (2, set(8, [12, 13]))],
        );
        assert_eq!(events_in_group(&record, -7), [10, -11]);
        assert!(events_in_group(&record, 9).is_empty());
    }

    #[test]
    fn a_reaction_is_found_by_its_name() {
        let name = "star_fortress_bonus_current_companion";
        let record = table(
            REACTIONS,
            vec![(
                8_837_945_222_426_390_879,
                vec![field(REACTION_INFLUENCE, Value::Int(500))],
            )],
        );
        assert_eq!(reaction_influence(&record, name), Some(500));
        assert_eq!(reaction_influence(&record, "other"), None);
    }

    #[test]
    fn a_season_names_its_marker_mission() {
        let record = table(
            SEASONS,
            vec![(
                70,
                vec![
                    field(SEASON_NUMBER, Value::Int(3)),
                    field(SEASON_MARKER, Value::Ref(0xe000_9ee2_c06f_3d51)),
                ],
            )],
        );
        assert_eq!(season_marker(&record, 3), Some(0xe000_9ee2_c06f_3d51));
        assert_eq!(season_marker(&record, 1), None);
    }

    #[test]
    fn the_installs_records_answer_the_scripts_arguments() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let read = |name| catalog.fields_by_name(&install, name).unwrap();
        let events = events_in_group(&read(EVENT_GROUPS_RECORD), -8_672_788_541_770_549_190);
        assert!(events.contains(&-6_332_292_889_657_994_153), "{events:?}");
        let reactions = read(REACTIONS_RECORD);
        assert_eq!(
            reaction_influence(&reactions, "star_fortress_bonus_planetary_contact"),
            Some(250)
        );
        let marker = season_marker(&read(SEASONS_RECORD), 3).unwrap();
        assert_eq!(
            catalog.name_by_id(&install, marker).as_deref(),
            Some("qst.exp.seasons.02.flags.quests_cleared")
        );
    }
}
