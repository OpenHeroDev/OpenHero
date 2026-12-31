//! `tor spawners <area id>`: every spawner an area's rooms place, where it
//! stands, and the record it names, as a table or as JSON. The same walk
//! the viewer assembles the area with, without a window.

use swtor_world::spawners::{Spawner, SpawnerKind, area_spawners_with_problems};
use tor_vfs::Install;

use crate::json;

/// An area's name, its spawners, and the rooms that could not be read.
pub fn collect(install: &Install, id: &str) -> Result<(String, Vec<Spawner>, Vec<String>), String> {
    let (area, spawners, problems) = area_spawners_with_problems(install, id)?;
    Ok((area.name, spawners, problems))
}

fn kind(kind: SpawnerKind) -> &'static str {
    match kind {
        SpawnerKind::Creature => "creature",
        SpawnerKind::Placeable => "placeable",
    }
}

/// The table, a line at a time.
pub fn lines(area: &str, spawners: &[Spawner], problems: &[String]) -> Vec<String> {
    let creatures = spawners
        .iter()
        .filter(|s| s.kind == SpawnerKind::Creature)
        .count();
    let mut out = vec![format!(
        "{area}: {} spawners ({creatures} creatures, {} placeables)",
        spawners.len(),
        spawners.len() - creatures
    )];
    for spawner in spawners {
        let mut line = format!(
            "  {:<9} {}  at {:.1},{:.1},{:.1}  {}  {}",
            kind(spawner.kind),
            spawner.name,
            spawner.position[0],
            spawner.position[1],
            spawner.position[2],
            spawner.fqn,
            spawner.path
        );
        if let Some(encounter) = &spawner.encounter {
            line.push_str(&format!(
                "  encounter {} slot {}",
                encounter.fqn, encounter.slot
            ));
        }
        out.push(line);
    }
    for problem in problems {
        out.push(format!("  room not read: {problem}"));
    }
    out
}

/// The same table as JSON, for a diff between two game builds.
pub fn json(area: &str, spawners: &[Spawner], problems: &[String]) -> String {
    let rows: Vec<String> = spawners
        .iter()
        .map(|spawner| {
            format!(
                "{{\"name\":{},\"kind\":{},\"path\":{},\"fqn\":{},\"encounter\":{},\"position\":[{},{},{}]}}",
                json::str(&spawner.name),
                json::str(kind(spawner.kind)),
                json::str(&spawner.path),
                json::str(&spawner.fqn),
                spawner
                    .encounter
                    .as_ref()
                    .map(|e| format!(
                        "{{\"fqn\":{},\"slot\":{}}}",
                        json::str(&e.fqn),
                        json::str(&e.slot)
                    ))
                    .unwrap_or_else(|| "null".into()),
                spawner.position[0],
                spawner.position[1],
                spawner.position[2]
            )
        })
        .collect();
    let problems: Vec<String> = problems.iter().map(|p| json::str(p)).collect();
    format!(
        "{{\"area\":{},\"spawners\":[{}],\"rooms_not_read\":[{}]}}",
        json::str(area),
        rows.join(","),
        problems.join(",")
    )
}

/// The table, printed; exits non-zero when the area has no `area.dat`.
pub fn show(install: &Install, id: &str, as_json: bool) {
    match collect(install, id) {
        Ok((area, spawners, problems)) => {
            if as_json {
                println!("{}", json(&area, &spawners, &problems));
                return;
            }
            for line in lines(&area, &spawners, &problems) {
                println!("{line}");
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::math::{Quat, V3};

    fn spawner(name: &str, kind: SpawnerKind, encounter: bool) -> Spawner {
        Spawner {
            name: name.into(),
            path: r"\world\areas\a\creature\c".into(),
            fqn: format!("npc.{name}"),
            kind,
            encounter: encounter.then(|| swtor_world::spawners::EncounterSlot {
                fqn: "enc.one".into(),
                slot: "0".into(),
            }),
            encounter_instance: None,
            idle: None,
            position: [1.0, 2.0, 3.0],
            rotation: Quat::from_axis_degrees(V3::Y, 90.0),
        }
    }

    #[test]
    fn the_table_counts_both_kinds_and_names_the_record() {
        let spawners = vec![
            spawner("npc.one", SpawnerKind::Creature, false),
            spawner("plc.two", SpawnerKind::Placeable, true),
        ];
        let lines = lines("Ship", &spawners, &["room_a: no .dat".to_string()]);
        assert!(
            lines[0].contains("2 spawners (1 creatures, 1 placeables)"),
            "{lines:?}"
        );
        assert!(lines[1].contains("creature  npc.one"), "{lines:?}");
        assert!(lines[1].contains("at 1.0,2.0,3.0"), "{lines:?}");
        assert!(lines[1].contains("npc.npc.one"), "{lines:?}");
        assert!(lines[2].contains("encounter enc.one slot 0"), "{lines:?}");
        assert!(lines[3].contains("room not read: room_a"), "{lines:?}");
    }

    #[test]
    fn json_carries_every_field() {
        let spawners = vec![spawner("npc.one", SpawnerKind::Creature, true)];
        let out = json("Ship", &spawners, &[]);
        assert!(
            out.starts_with(r#"{"area":"Ship","spawners":[{"name":"npc.one""#),
            "{out}"
        );
        assert!(out.contains(r#""kind":"creature""#), "{out}");
        assert!(
            out.contains(r#""encounter":{"fqn":"enc.one","slot":"0"}"#),
            "{out}"
        );
        assert!(out.ends_with(r#""rooms_not_read":[]}"#), "{out}");
    }
}
