//! `tor coverage <area id>`: what an area's spawners can actually do in the
//! viewer — which wear a head resolved from the install, which link to a
//! conversation, and which of those conversations have a voice bank — so a
//! slice's gaps are a table rather than a surprise once the window opens.
//! Every lookup is the shared one (`swtor_world`), and nothing that does
//! not resolve is dropped: it is named with the reason.

use std::collections::BTreeSet;

use fmt_swtor::appearance::Index;
use swtor_world::appearance::{creature_heads, head_index, listed};
use swtor_world::areas::ParsedArea;
use swtor_world::catalog::PrototypeCatalog;
use swtor_world::spawners::{Spawner, SpawnerKind, area_spawners_from};
use tor_vfs::Install;

use crate::json;

/// One spawner as the report shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub creature: bool,
    /// The head's mesh, or why it could not be resolved.
    pub head: Result<String, String>,
    /// The conversation's name, when the spawner links to one.
    pub conversation: Option<String>,
    /// That conversation's own bank is in the install.
    pub voiced: bool,
}

/// What an area's spawners came to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Content {
    pub area: String,
    pub rows: Vec<Row>,
    /// Rooms that could not be read, with the reason.
    pub problems: BTreeSet<String>,
}

impl Content {
    pub fn creatures(&self) -> usize {
        self.rows.iter().filter(|row| row.creature).count()
    }

    pub fn placeables(&self) -> usize {
        self.rows.len() - self.creatures()
    }

    pub fn linked(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.conversation.is_some())
            .count()
    }

    pub fn headed(&self) -> usize {
        self.rows.iter().filter(|row| row.head.is_ok()).count()
    }

    pub fn voiced(&self) -> usize {
        self.rows.iter().filter(|row| row.voiced).count()
    }

    /// The spawners that resolved to no head, with the reason.
    pub fn headless(&self) -> BTreeSet<String> {
        self.rows
            .iter()
            .filter_map(|row| match &row.head {
                Ok(_) => None,
                Err(e) => Some(format!("{}: {e}", row.name)),
            })
            .collect()
    }

    /// The conversations whose bank is not in the install.
    pub fn unvoiced(&self) -> BTreeSet<String> {
        self.rows
            .iter()
            .filter(|row| row.conversation.is_some() && !row.voiced)
            .filter_map(|row| row.conversation.clone())
            .collect()
    }

    /// The report, a line at a time, so the command prints it and a test can
    /// check it without an install.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "{}: {} spawners ({} creatures, {} placeables), {} linked to conversations",
            self.area,
            self.rows.len(),
            self.creatures(),
            self.placeables(),
            self.linked()
        )];
        out.push(format!(
            "heads: {} of {} creatures resolved from the install; conversations: {} of {} voiced",
            self.headed(),
            self.creatures(),
            self.voiced(),
            self.linked()
        ));
        for row in &self.rows {
            let kind = if row.creature {
                "creature"
            } else {
                "placeable"
            };
            let head = match &row.head {
                Ok(mesh) => format!("head {mesh}"),
                Err(e) => format!("no head ({e})"),
            };
            let conversation = match &row.conversation {
                Some(name) if row.voiced => format!("cnv {name}, voiced"),
                Some(name) => format!("cnv {name}, no bank"),
                None => "no conversation".to_string(),
            };
            out.push(format!("  {kind:<9} {}  {head}  {conversation}", row.name));
        }
        for (label, set) in [
            ("rooms not read", &self.problems),
            ("spawners with no head", &self.headless()),
            ("conversations with no bank", &self.unvoiced()),
        ] {
            if let Some(line) = names(label, set) {
                out.push(line);
            }
        }
        out
    }

    /// The same table as JSON, for a script or a diff between builds.
    pub fn json(&self) -> String {
        let rows: Vec<String> = self
            .rows
            .iter()
            .map(|row| {
                format!(
                    "{{\"name\":{},\"kind\":{},\"head\":{},\"head_error\":{},\"conversation\":{},\"voiced\":{}}}",
                    json::str(&row.name),
                    json::str(if row.creature { "creature" } else { "placeable" }),
                    row.head
                        .as_ref()
                        .map(|mesh| json::str(mesh))
                        .unwrap_or_else(|_| "null".into()),
                    match &row.head {
                        Ok(_) => "null".to_string(),
                        Err(e) => json::str(e),
                    },
                    row.conversation
                        .as_ref()
                        .map(|name| json::str(name))
                        .unwrap_or_else(|| "null".into()),
                    row.voiced
                )
            })
            .collect();
        format!(
            "{{\"area\":{},\"spawners\":[{}],\"counts\":{{\"creatures\":{},\"placeables\":{},\"linked\":{},\"headed\":{},\"voiced\":{}}},\"rooms_not_read\":{}}}",
            json::str(&self.area),
            rows.join(","),
            self.creatures(),
            self.placeables(),
            self.linked(),
            self.headed(),
            self.voiced(),
            json::list(&self.problems)
        )
    }
}

/// An area's spawners, with the head and conversation each one reaches.
pub fn collect(install: &Install, id: &str) -> Result<Content, String> {
    let parsed = ParsedArea::read(install, id)?;
    let index = head_index(install).ok();
    let catalog = PrototypeCatalog::new(install);
    Ok(collect_from(install, &catalog, index.as_ref(), &parsed))
}

/// [`collect`] for an area already read, with the caller's catalog and head
/// index: they are the expensive reads, and `tor planet` goes through several
/// areas with the same ones.
pub fn collect_from(
    install: &Install,
    catalog: &PrototypeCatalog,
    index: Option<&Index>,
    parsed: &ParsedArea,
) -> Content {
    let (area, spawners, problems) = area_spawners_from(parsed);
    let heads = creature_heads(install, catalog, index, &spawners);
    let by_name: std::collections::HashMap<&str, &str> = heads
        .resolved
        .iter()
        .map(|(name, head)| (name.as_str(), head.mesh.as_str()))
        .collect();
    let mut rows = Vec::with_capacity(spawners.len());
    for spawner in &spawners {
        let conversation = conversation_of(install, catalog, spawner);
        let voiced = conversation.as_deref().is_some_and(|name| {
            install
                .read(&fmt_swtor::cnv::voice_bank_path("en-us", name))
                .is_some()
        });
        rows.push(row(spawner, &by_name, conversation, voiced));
    }
    let mut content = Content {
        area: area.name,
        rows,
        problems: problems.into_iter().collect(),
    };
    // A spawner that reached no head is named by the shared resolution; the
    // per-row reasons are shown in the table, so nothing is added twice.
    content.problems.retain(|problem| !problem.is_empty());
    content
}

/// One row from what the walk found.
fn row(
    spawner: &Spawner,
    heads: &std::collections::HashMap<&str, &str>,
    conversation: Option<String>,
    voiced: bool,
) -> Row {
    let head = if spawner.kind == SpawnerKind::Creature {
        match heads.get(spawner.name.as_str()) {
            Some(mesh) => Ok((*mesh).to_string()),
            None => Err("no head resolved".to_string()),
        }
    } else {
        Err("placeables wear none".to_string())
    };
    Row {
        name: spawner.name.clone(),
        creature: spawner.kind == SpawnerKind::Creature,
        head,
        conversation,
        voiced,
    }
}

/// The conversation a spawner links to, by name, decoded once per name.
fn conversation_of(
    install: &Install,
    catalog: &PrototypeCatalog,
    spawner: &Spawner,
) -> Option<String> {
    let spec = catalog
        .conversation_spec_for_spawner(install, spawner)
        .ok()?;
    catalog
        .find_conversation(install, &spec)
        .ok()
        .map(|(name, _)| name)
}

/// `label` with the first few of `set`, and how many are left out.
fn names(label: &str, set: &BTreeSet<String>) -> Option<String> {
    if set.is_empty() {
        return None;
    }
    Some(format!("  {label}: {}", listed(set)))
}

/// The report, printed; exits non-zero when the area has no `area.dat`.
pub fn show(install: &Install, id: &str, as_json: bool) {
    match collect(install, id) {
        Ok(content) => {
            if as_json {
                println!("{}", content.json());
                return;
            }
            for line in content.lines() {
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

    fn row(
        name: &str,
        creature: bool,
        head: Result<&str, &str>,
        cnv: Option<&str>,
        voiced: bool,
    ) -> Row {
        Row {
            name: name.into(),
            creature,
            head: head.map(str::to_string).map_err(str::to_string),
            conversation: cnv.map(str::to_string),
            voiced,
        }
    }

    fn content() -> Content {
        Content {
            area: "Ship".into(),
            rows: vec![
                row(
                    "npc.droid",
                    true,
                    Ok("head_a.gr2"),
                    Some("cnv.republic.c2n2"),
                    true,
                ),
                row("npc.guard", true, Err("no npp appearance"), None, false),
                row(
                    "plc.door",
                    false,
                    Err("placeables wear none"),
                    Some("cnv.republic.door"),
                    false,
                ),
            ],
            problems: BTreeSet::from(["room_b: no .dat".to_string()]),
        }
    }

    #[test]
    fn the_report_counts_what_resolved_and_names_what_did_not() {
        let lines = content().lines();
        assert!(
            lines[0].starts_with("Ship: 3 spawners (2 creatures, 1 placeables), 2 linked"),
            "{lines:?}"
        );
        assert!(
            lines[1].starts_with(
                "heads: 1 of 2 creatures resolved from the install; conversations: 1 of 2 voiced"
            ),
            "{lines:?}"
        );
        assert!(
            lines[2]
                .contains("creature  npc.droid  head head_a.gr2  cnv cnv.republic.c2n2, voiced"),
            "{lines:?}"
        );
        assert!(
            lines[3].contains("no head (no npp appearance)"),
            "{lines:?}"
        );
        assert!(
            lines[4].contains(
                "plc.door  no head (placeables wear none)  cnv cnv.republic.door, no bank"
            ),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("spawners with no head: npc.guard")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("conversations with no bank: cnv.republic.door")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line == "  rooms not read: room_b: no .dat"),
            "{lines:?}"
        );
    }

    #[test]
    fn json_carries_the_row_and_the_counts() {
        let out = content().json();
        assert!(
            out.starts_with(r#"{"area":"Ship","spawners":[{"name":"npc.droid""#),
            "{out}"
        );
        assert!(
            out.contains(r#""head":"head_a.gr2","head_error":null"#),
            "{out}"
        );
        assert!(
            out.contains(r#""head":null,"head_error":"no npp appearance""#),
            "{out}"
        );
        assert!(
            out.contains(
                r#""counts":{"creatures":2,"placeables":1,"linked":2,"headed":1,"voiced":1}"#
            ),
            "{out}"
        );
        assert!(
            out.ends_with(r#""rooms_not_read":["room_b: no .dat"]}"#),
            "{out}"
        );
    }
}
