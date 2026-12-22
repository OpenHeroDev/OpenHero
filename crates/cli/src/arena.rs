//! `tor arena <area id>`: where the player enters the area, and the enemies
//! its spawners post — each spawner, the `npc.` record its rows name, its
//! anchor in the sim's own space — with every room or spawner that could not
//! be read, as a table or as JSON. The same walk
//! `swtor_combat_data::encounter::from_area` takes, so both sides can be checked
//! against an install without the viewer.

use swtor_world::catalog::{InstallSource, PrototypeCatalog};
use swtor_combat_data::encounter::{Posting, arrival_position, postings};
use swtor_world::spawners::area_spawners_with_problems;
use tor_vfs::Install;

use crate::json;

/// An area's own arena, as the probe reads it: its name, where the player
/// enters (when it has an arrival point), the enemies its spawners post, and
/// every note — a room that could not be read, or a spawner whose rows name
/// no creature.
pub struct Report {
    pub area: String,
    pub player: Option<[i32; 3]>,
    pub enemies: Vec<Posting>,
    pub notes: Vec<String>,
}

pub fn collect(install: &Install, id: &str) -> Result<Report, String> {
    let (area, spawners, room_problems) = area_spawners_with_problems(install, id)?;
    let player = arrival_position(&area);
    let mut notes: Vec<String> = room_problems
        .into_iter()
        .map(|problem| format!("room not read: {problem}"))
        .collect();
    if player.is_none() {
        let named: Vec<String> = area
            .paths
            .iter()
            .filter(|p| !p.points.is_empty())
            .map(|p| format!("{} ({} points)", p.name, p.points.len()))
            .collect();
        notes.push(format!("its paths: {}", named.join(", ")));
    }
    let catalog = PrototypeCatalog::new(install);
    let source = InstallSource {
        catalog: &catalog,
        install,
    };
    let (posted, spawner_notes) = postings(&source, &spawners);
    notes.extend(spawner_notes);
    Ok(Report {
        area: area.name,
        player,
        enemies: posted,
        notes,
    })
}

/// The table, a line at a time.
pub fn lines(
    area: &str,
    player: Option<[i32; 3]>,
    posted: &[Posting],
    notes: &[String],
) -> Vec<String> {
    let mut out = vec![format!(
        "{area}: {} enemies posted by its spawners",
        posted.len()
    )];
    out.push(match player {
        Some([x, y, z]) => format!("  player at ({x}, {y}, {z}) cm"),
        None => "  player has no arrival point".to_string(),
    });
    for enemy in posted {
        out.push(format!(
            "  {} | {} | ({}, {}, {}) cm",
            enemy.spawner, enemy.record, enemy.position[0], enemy.position[1], enemy.position[2]
        ));
    }
    for note in notes {
        out.push(format!("  note: {note}"));
    }
    out
}

/// The same postings as JSON, for a diff between two game builds.
pub fn json(area: &str, player: Option<[i32; 3]>, posted: &[Posting], notes: &[String]) -> String {
    let player = player.map_or_else(|| "null".to_string(), |[x, y, z]| format!("[{x},{y},{z}]"));
    let enemies: Vec<String> = posted
        .iter()
        .map(|enemy| {
            format!(
                "{{\"spawner\":{},\"record\":{},\"position\":[{},{},{}]}}",
                json::str(&enemy.spawner),
                json::str(&enemy.record),
                enemy.position[0],
                enemy.position[1],
                enemy.position[2]
            )
        })
        .collect();
    let notes: Vec<String> = notes.iter().map(|note| json::str(note)).collect();
    format!(
        "{{\"area\":{},\"player_position\":{player},\"enemies\":[{}],\"notes\":[{}]}}",
        json::str(area),
        enemies.join(","),
        notes.join(",")
    )
}

/// The table, printed; exits non-zero when the area has no `area.dat`.
pub fn show(install: &Install, id: &str, as_json: bool) {
    match collect(install, id) {
        Ok(report) => {
            if as_json {
                println!(
                    "{}",
                    json(&report.area, report.player, &report.enemies, &report.notes)
                );
                return;
            }
            for line in lines(&report.area, report.player, &report.enemies, &report.notes) {
                println!("{line}");
            }
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posted() -> Vec<Posting> {
        vec![
            Posting {
                spawner: "guard".into(),
                record: "npc.ship.guard".into(),
                position: [150, 200, 0],
            },
            Posting {
                spawner: "c2n2".into(),
                record: "npc.ship.c2n2".into(),
                position: [0, 0, 0],
            },
        ]
    }

    #[test]
    fn the_table_names_the_player_spawner_record_and_anchor() {
        let lines = lines(
            "Ship",
            Some([1_000, 2_000, 0]),
            &posted(),
            &["empty: its spawner rows name no npc record".into()],
        );
        assert!(lines[0].contains("2 enemies posted"), "{lines:?}");
        assert_eq!(lines[1], "  player at (1000, 2000, 0) cm", "{lines:?}");
        assert!(lines[2].contains("guard"), "{lines:?}");
        assert!(lines[2].contains("npc.ship.guard"), "{lines:?}");
        assert!(lines[2].contains("(150, 200, 0) cm"), "{lines:?}");
        assert!(lines[4].contains("note: empty"), "{lines:?}");
    }

    #[test]
    fn json_carries_the_player_and_every_field() {
        let out = json(
            "Ship",
            Some([1_000, 2_000, 0]),
            &posted(),
            &["plain: no npc record".into()],
        );
        assert!(
            out.starts_with(
                r#"{"area":"Ship","player_position":[1000,2000,0],"enemies":[{"spawner":"guard""#
            ),
            "{out}"
        );
        assert!(
            out.contains(r#""record":"npc.ship.guard","position":[150,200,0]"#),
            "{out}"
        );
        assert!(
            out.ends_with(r#""notes":["plain: no npc record"]}"#),
            "{out}"
        );
    }

    #[test]
    fn an_area_with_no_arrival_point_says_so() {
        let lines = lines("Ship", None, &[], &[]);
        assert_eq!(lines[1], "  player has no arrival point", "{lines:?}");
        let out = json("Ship", None, &[], &[]);
        assert!(out.contains(r#""player_position":null"#), "{out}");
    }
}
