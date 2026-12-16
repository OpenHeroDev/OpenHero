//! The icons the HUD's area map and minimap draw (`MapDataProvider`'s map
//! notes), from the area's own notes and the player's missions.
//!
//! The HUD's `MapUtility.getMapNoteFrameName` turns a note's icon name and
//! type into `MapIcon`'s frame; a frame name it does not know passes
//! through. So each marker carries the frame SWTOR's map would end on:
//! - an area note keeps its template's icon (`Taxi`, `BindPoint`, `Vendor`,
//!   `DefaultMapLink`, `Wonkavator`…); a taxi pad the character has not been
//!   to is `TaxiUndiscovered`;
//! - a held mission's note fitting the open task of the step it is at shows:
//!   a place to go as `QuestNpcEnd`, a hunting ground (a task with foes to
//!   defeat) as `QuestArea` with its radius, a door to an interior as
//!   `MapLinkMission`, a taxi breadcrumb as the pad's quest variant
//!   (`TaxiQuest`); a class mission's take the `Story` variant;
//! - an NPC a held mission sends the player to talk to is `QuestNpcEnd`
//!   (`QuestNpcEndStory` for a class mission), as over its head.

use std::collections::HashMap;

use bevy::prelude::*;
use swtor_world::map_notes::{AreaNote, fits};
use swtor_world::quests::{MapTarget, Mission, MissionTask, Missions};

use super::panel_data::MapMarker;

/// Whether `name` is the name of one of `missions`, checked in O(1) via
/// [`Missions::contains_name_ignore_ascii_case`].
fn names_mission(missions: &Missions, name: &str) -> bool {
    missions.contains_name_ignore_ascii_case(name)
}

fn note_log_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OPENHERO_NOTE_LOG").is_ok_and(|v| v == "1"))
}

/// Ids for markers that are not area notes (NPCs).
const NPC_MARKER_IDS: u32 = 900_000;
/// How near a mission's note has to be to a taxi pad to be its breadcrumb.
const BREADCRUMB_REACH_M: f32 = 3.0;
/// A hunting ground's radius when its foes are not about: an estimate.
const HUNTING_RADIUS_DEFAULT_M: f32 = 40.0;
/// Foes this far from a hunting ground's note are not its own.
const HUNTING_FOES_REACH_M: f32 = 250.0;

/// What the map and minimap show, from the live state.
pub(crate) struct Live<'a> {
    pub notes: &'a [AreaNote],
    /// The tags of the map page the player is on (its name and map tags,
    /// lower case: `map_tython_overworld`).
    pub page: Option<&'a [String]>,
    pub missions: Option<&'a Missions>,
    pub log: &'a sim::quests::Log,
    pub npcs: &'a [viewer::Npc],
    /// Living foes, with their record and where they are (metres).
    pub foes: &'a [(&'a str, Vec3)],
    /// Whether the character has been to a taxi terminal (`tax.*` id).
    pub knows_taxi: &'a dyn Fn(u64) -> bool,
    /// The player's class, as the data names class folders (`jedi_knight`).
    pub class: Option<&'a str>,
    /// The missions an NPC would offer now ([`crate::map_givers`]).
    pub offers: &'a dyn Fn(&viewer::Npc) -> Vec<u64>,
    /// The character's level, for the missions they can take.
    pub level: i64,
    /// Where the area's placed things stand (metres), by the spawner or
    /// encounter that places them and by their own record, for the
    /// targets a task names ([`MapTarget`]).
    pub spots: &'a [(&'a str, Vec3)],
}

/// A mission giver's frame: a class mission's story variant, a repeatable
/// one's, or the plain one; `None` when nothing offered can be taken yet
/// (hidden, or above the character's level).
fn giver_frame(offered: &[&Mission], level: i64) -> Option<&'static str> {
    let open: Vec<&&Mission> = offered
        .iter()
        .filter(|m| !m.hidden && m.min_level.is_none_or(|min| min <= level))
        .collect();
    if open.is_empty() {
        None
    } else if open.iter().any(|m| m.class_quest) {
        Some("QuestNpcGrantStory")
    } else if open.iter().all(|m| m.repeatable) {
        Some("QuestNpcGrantRepeat")
    } else {
        Some("QuestNpcGrant")
    }
}

/// One held mission at its step, with its open tasks.
struct Held<'a> {
    index: usize,
    mission: &'a Mission,
    step: i64,
    open: Vec<&'a MissionTask>,
}

fn held<'a>(missions: &'a Missions, log: &sim::quests::Log) -> Vec<Held<'a>> {
    let mut out = Vec::new();
    for (id, progress) in log.iter() {
        let sim::quests::Progress::At(step) = progress else {
            continue;
        };
        let (Some(index), Some(mission)) = (missions.index_of(id), missions.get(id)) else {
            continue;
        };
        if mission.hidden {
            continue;
        }
        let open = mission
            .tasks_at(step)
            .iter()
            .filter(|t| t.count <= 0 || log.task_count(id, t.key) < t.count)
            .collect();
        out.push(Held {
            index,
            mission,
            step,
            open,
        });
    }
    out
}

/// The open task a mission note belongs to: one that names the note among
/// its map targets, else, among the tasks that name no targets at all, the
/// one whose line shares the most words with the note's name.
fn task_of<'a>(note: &AreaNote, h: &Held<'a>) -> Option<&'a MissionTask> {
    if let Some(t) = h.open.iter().find(|t| {
        t.map_targets
            .iter()
            .any(|m| matches!(m, MapTarget::Note(n) if n.eq_ignore_ascii_case(&note.record)))
    }) {
        return Some(t);
    }
    h.open
        .iter()
        .filter(|t| t.map_targets.is_empty())
        .filter_map(|t| {
            let line = t.text.as_deref()?;
            let score = fits(note.stem(), line);
            (score > 0).then_some((score, *t))
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, t)| t)
}

/// A hunting ground's radius: out to its farthest foe still about.
fn hunting_radius(
    at: Vec3,
    task: &MissionTask,
    h: &Held<'_>,
    missions: &Missions,
    foes: &[(&str, Vec3)],
) -> f32 {
    let farthest = foes
        .iter()
        .filter(|(record, _)| {
            missions
                .kills(record)
                .iter()
                .any(|o| o.mission == h.index && o.step == h.step && o.key == task.key)
        })
        .map(|(_, p)| Vec2::new(p.x - at.x, p.z - at.z).length())
        .filter(|d| *d <= HUNTING_FOES_REACH_M)
        .fold(None::<f32>, |m, d| Some(m.map_or(d, |m| m.max(d))));
    farthest.map_or(HUNTING_RADIUS_DEFAULT_M, |d| (d + 8.0).clamp(15.0, 120.0))
}

/// A mission's on-screen title, else its internal name.
fn mission_title(m: &Mission) -> String {
    m.title.clone().unwrap_or_else(|| m.name.clone())
}

/// The hover tooltip of a held mission's icon: its title and the task.
fn task_tooltip(h: &Held<'_>, task: &MissionTask) -> Option<(String, String)> {
    Some((
        mission_title(h.mission),
        task.text.clone().unwrap_or_default(),
    ))
}

/// A taxi pad's frame: undiscovered or not, and a held mission's variant.
fn taxi_frame(known: bool, quest: Option<bool>) -> &'static str {
    match (known, quest) {
        (true, None) => "Taxi",
        (true, Some(true)) => "TaxiStory",
        (true, Some(false)) => "TaxiQuest",
        (false, None) => "TaxiUndiscovered",
        (false, Some(true)) => "TaxiUndiscoveredStory",
        (false, Some(false)) => "TaxiUndiscoveredQuest",
    }
}

/// The markers for the map page the player is on, and the minimap's.
#[cfg(test)]
pub(crate) fn collect(live: &Live<'_>) -> (Vec<MapMarker>, Vec<MapMarker>) {
    collect_with_npcs(live, &npc_markers(live))
}

/// [`collect`] with the NPCs' icons ([`npc_markers`]) already worked out:
/// they change only with the mission log, what NPCs offer and who is
/// phased, while weighing them walks every NPC of the area (36-100 ms a
/// frame on a busy loading screen).
pub(crate) fn collect_with_npcs(
    live: &Live<'_>,
    npcs: &[MapMarker],
) -> (Vec<MapMarker>, Vec<MapMarker>) {
    let held = live.missions.map(|m| held(m, live.log)).unwrap_or_default();
    let by_name: HashMap<String, &Held<'_>> = held
        .iter()
        .map(|h| (h.mission.name.to_ascii_lowercase(), h))
        .collect();
    // Another class's notes never show; the player's own class's only as
    // its held missions' or as area labels.
    let on_page: Vec<&AreaNote> = live
        .notes
        .iter()
        .filter(|n| !n.hidden && live.page.is_none_or(|p| n.on_page(p)))
        .filter(|n| {
            n.class()
                .is_none_or(|c| live.class.is_none_or(|mine| c == mine))
        })
        .collect();

    // A note is a mission's when its folder is a mission the install has.
    let is_mission = |n: &AreaNote| {
        n.mission()
            .is_some_and(|m| live.missions.is_some_and(|ms| names_mission(ms, &m)))
    };
    // `OPENHERO_NOTE_LOG=1`: the held missions' notes in the area, each
    // time what decides them changes.
    if note_log_enabled() {
        static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
        let lines: Vec<String> = live
            .notes
            .iter()
            .filter_map(|n| {
                let h = by_name.get(&n.mission()?.to_ascii_lowercase())?;
                Some(format!(
                    "{} icon {} hidden {} on page {} fits {:?}",
                    n.record,
                    n.icon,
                    n.hidden,
                    live.page.is_none_or(|p| n.on_page(p)),
                    task_of(n, h).and_then(|t| t.text.as_deref())
                ))
            })
            .collect();
        let text = lines.join("\n");
        if let Ok(mut last) = LAST.lock()
            && *last != text
        {
            info!("map notes of held missions (page {:?}):\n{text}", live.page);
            *last = text;
        }
    }
    // A held mission's notes fitting its open tasks, with the task.
    let mut shown: Vec<(&AreaNote, &Held<'_>, &MissionTask)> = Vec::new();
    for note in &on_page {
        // A task may name a note of another mission's folder ("Return to
        // the Jedi Temple" names `multi_new.jedi_temple`).
        let targeted = held.iter().find_map(|h| {
            let t = h.open.iter().find(|t| {
                t.map_targets.iter().any(
                    |m| matches!(m, MapTarget::Note(n) if n.eq_ignore_ascii_case(&note.record)),
                )
            })?;
            Some((h, *t))
        });
        if let Some((h, task)) = targeted {
            shown.push((note, h, task));
            continue;
        }
        let Some(mission) = note.mission() else {
            continue;
        };
        let Some(h) = by_name.get(&mission.to_ascii_lowercase()) else {
            continue;
        };
        if let Some(task) = task_of(note, h) {
            shown.push((note, h, task));
        }
    }
    // A task with an area note of its own (template `QuestCircle`) is
    // marked by it alone: the mission's other notes the task's words fit
    // (`instance_air_defense_station`, a `DefaultIcon` note for the
    // interior beyond) don't mark the same task again.
    let circled: Vec<(usize, u32)> = shown
        .iter()
        .filter(|(n, _, _)| n.icon == "QuestCircle")
        .map(|(_, h, t)| (h.index, t.key))
        .collect();
    shown.retain(|(n, h, t)| n.icon == "QuestCircle" || !circled.contains(&(h.index, t.key)));
    // Taxi pads a shown mission note marks (its breadcrumb).
    let mut quest_taxis: HashMap<u64, bool> = HashMap::new();
    for (note, h, _) in &shown {
        let at = Vec3::from(note.at);
        for pad in on_page.iter().filter(|n| n.icon == "Taxi") {
            if Vec3::from(pad.at).distance(at) <= BREADCRUMB_REACH_M {
                let class = h.mission.class_quest;
                quest_taxis
                    .entry(pad.id)
                    .and_modify(|c| *c |= class)
                    .or_insert(class);
            }
        }
    }

    let mut world = Vec::new();
    let mut mini = Vec::new();
    let mut push = |m: MapMarker, on_minimap: bool| {
        if on_minimap {
            mini.push(m.clone());
        }
        world.push(m);
    };

    // The area's own icons.
    for note in &on_page {
        // A mission's notes show only while it is held (above); a quest
        // icon outside any mission (a dynamic event's, a heroic's) waits on
        // the server too.
        let label = matches!(note.icon.as_str(), "LargeText" | "SmallText");
        if is_mission(note)
            || note.icon.is_empty()
            || note.icon.starts_with("Quest")
            || note.icon == "DefaultIcon"
            || note.breadcrumb_only
            || note.record.starts_with("mpn.dynamic_events.")
            || (note.class().is_some() && !label)
            || (label && note.text.is_none())
        {
            continue;
        }
        let frame = if note.icon == "Taxi" {
            let known = note.taxi.is_none_or(|t| (live.knows_taxi)(t));
            taxi_frame(known, quest_taxis.get(&note.id).copied()).to_string()
        } else {
            note.icon.clone()
        };
        push(
            MapMarker {
                id: note_id(note.id),
                pos: Vec3::from(note.at),
                icon_frame: frame,
                arrow_if_offscreen: note.offmap_arrow || quest_taxis.contains_key(&note.id),
                note_type: 0,
                hunting_area: 0.0,
                quests: vec![],
                tooltip: None,
            },
            !note.hidden_on_minimap,
        );
    }

    // The held missions' own notes.
    for (note, h, task) in &shown {
        let at = Vec3::from(note.at);
        let near_pad = on_page
            .iter()
            .any(|p| p.icon == "Taxi" && Vec3::from(p.at).distance(at) <= BREADCRUMB_REACH_M);
        if near_pad {
            continue;
        }
        let story = h.mission.class_quest;
        let suffix = if story { "Story" } else { "" };
        let (frame, radius) = if note.icon == "DefaultMapLink" || note.icon == "Wonkavator" {
            (
                if story {
                    "MapLinkStory"
                } else {
                    "MapLinkMission"
                }
                .to_string(),
                0.0,
            )
        } else if !task.kills.is_empty() {
            let radius = live.missions.map_or(HUNTING_RADIUS_DEFAULT_M, |m| {
                hunting_radius(at, task, h, m, live.foes)
            });
            (format!("QuestArea{suffix}"), radius)
        } else {
            (format!("QuestNpcEnd{suffix}"), 0.0)
        };
        if note_log_enabled() {
            static LAST: std::sync::Mutex<Vec<(u64, String)>> = std::sync::Mutex::new(vec![]);
            let key = (note.id, format!("{frame} {radius:.0}"));
            if let Ok(mut last) = LAST.lock()
                && !last.contains(&key)
            {
                info!(
                    "map marker {} at {:?}: {} radius {radius:.0} m",
                    note.record, note.at, frame
                );
                last.push(key);
            }
        }
        push(
            MapMarker {
                id: note_id(note.id),
                pos: at,
                icon_frame: frame,
                arrow_if_offscreen: true,
                note_type: 0,
                hunting_area: radius,
                quests: vec![(h.mission.id as u32).max(1)],
                tooltip: task_tooltip(h, task),
            },
            true,
        );
    }

    // The placed spawners and encounters an open task names, where no NPC
    // icon already stands (a speak-to target has one).
    let mut next = NPC_MARKER_IDS + 50_000;
    for h in &held {
        for task in &h.open {
            for target in &task.map_targets {
                let names: Vec<&str> = match target {
                    MapTarget::Note(_) => continue,
                    MapTarget::Spawner { spawner, record } => {
                        vec![spawner.as_str(), record.as_str()]
                    }
                    MapTarget::Encounter(e) => vec![e.as_str()],
                };
                let Some(at) = names.iter().find_map(|n| {
                    live.spots
                        .iter()
                        .find(|(s, _)| !n.is_empty() && s.eq_ignore_ascii_case(n))
                        .map(|(_, p)| *p)
                }) else {
                    continue;
                };
                if npcs.iter().any(|m| m.pos.distance(at) < 1.5) {
                    continue;
                }
                let story = if h.mission.class_quest { "Story" } else { "" };
                let (frame, radius) = if task.kills.is_empty() {
                    (format!("QuestNpcEnd{story}"), 0.0)
                } else {
                    let radius = live.missions.map_or(HUNTING_RADIUS_DEFAULT_M, |m| {
                        hunting_radius(at, task, h, m, live.foes)
                    });
                    (format!("QuestArea{story}"), radius)
                };
                next += 1;
                push(
                    MapMarker {
                        id: next,
                        pos: at,
                        icon_frame: frame,
                        arrow_if_offscreen: true,
                        note_type: 0,
                        hunting_area: radius,
                        quests: vec![(h.mission.id as u32).max(1)],
                        tooltip: task_tooltip(h, task),
                    },
                    true,
                );
            }
        }
    }

    // NPCs a held mission sends the player to talk to, and those who would
    // offer one.
    for marker in npcs {
        push(marker.clone(), true);
    }
    (world, mini)
}

/// The icons of NPCs a held mission sends the player to talk to, and of
/// those who would offer one.
pub(crate) fn npc_markers(live: &Live<'_>) -> Vec<MapMarker> {
    let mut out = Vec::new();
    if let Some(missions) = live.missions {
        let mut next = NPC_MARKER_IDS;
        for npc in live.npcs.iter().filter(|n| !n.phased_out) {
            let talk = crate::mission_markers::marker_for(
                missions.talks(&npc.record),
                missions.kills(&npc.record),
                |i| missions.by_index(i),
                live.log,
            );
            // An NPC's tooltip names them, and for a giver the first
            // mission they offer.
            let (frame, detail) = match talk {
                Some(crate::mission_markers::Marker::Talk { class: true }) => {
                    ("QuestNpcEndStory", String::new())
                }
                Some(crate::mission_markers::Marker::Talk { class: false }) => {
                    ("QuestNpcEnd", String::new())
                }
                None => {
                    let offered: Vec<&Mission> = (live.offers)(npc)
                        .into_iter()
                        .filter_map(|q| missions.get(q))
                        .collect();
                    let Some(frame) = giver_frame(&offered, live.level) else {
                        continue;
                    };
                    let first = offered
                        .iter()
                        .find(|m| !m.hidden && m.min_level.is_none_or(|min| min <= live.level))
                        .map(|m| mission_title(m))
                        .unwrap_or_default();
                    (frame, first)
                }
            };
            next += 1;
            out.push(MapMarker {
                id: next,
                pos: crate::to_bevy(npc.position),
                icon_frame: frame.to_string(),
                arrow_if_offscreen: true,
                note_type: 0,
                hunting_area: 0.0,
                quests: vec![],
                tooltip: Some((npc.name.clone(), detail)),
            });
        }
    }
    out
}

/// A note's id as the HUD keeps it (a number it can hold exactly).
pub(super) fn note_id(id: u64) -> u32 {
    (id & 0x0fff_ffff) as u32 + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taxi_frames_follow_the_map_icons() {
        assert_eq!(taxi_frame(true, None), "Taxi");
        assert_eq!(taxi_frame(false, None), "TaxiUndiscovered");
        assert_eq!(taxi_frame(true, Some(true)), "TaxiStory");
        assert_eq!(taxi_frame(false, Some(false)), "TaxiUndiscoveredQuest");
    }

    fn note(record: &str, icon: &str, at: [f32; 3]) -> AreaNote {
        AreaNote {
            id: 4_611_686_039_863_670_006,
            at,
            pages: vec!["map_tython_overworld".into()],
            record: record.into(),
            icon: icon.into(),
            hidden: false,
            hidden_on_minimap: false,
            offmap_arrow: false,
            breadcrumb_only: false,
            text: None,
            taxi: Some(7),
            link_area: None,
            link_map: None,
            metadata_int: None,
            metadata_id: None,
        }
    }

    #[test]
    fn area_icons_show_on_their_page_and_undiscovered_taxis_say_so() {
        let notes = vec![
            note(
                "mpn.location.tython.taxi.jeditemple",
                "Taxi",
                [0.0, 0.0, 0.0],
            ),
            note(
                "mpn.location.tython.hearth_stone.hearth_poi08",
                "BindPoint",
                [10.0, 0.0, 0.0],
            ),
        ];
        let log = sim::quests::Log::default();
        let knows = |_: u64| false;
        let offers = |_: &viewer::Npc| Vec::new();
        let overworld = vec!["map_tython_overworld".to_string()];
        let live = Live {
            notes: &notes,
            page: Some(&overworld),
            missions: None,
            log: &log,
            npcs: &[],
            foes: &[],
            knows_taxi: &knows,
            class: Some("jedi_knight"),
            offers: &offers,
            level: 1,
            spots: &[],
        };
        let (world, mini) = collect(&live);
        let frames: Vec<&str> = world.iter().map(|m| m.icon_frame.as_str()).collect();
        assert_eq!(frames, ["TaxiUndiscovered", "BindPoint"]);
        assert_eq!(mini.len(), 2);
        let temple = vec!["map_int_jedi_temple_fl01".to_string()];
        let other = Live {
            page: Some(&temple),
            ..live
        };
        assert!(collect(&other).0.is_empty(), "another page shows none");
    }

    fn mission(class_quest: bool, repeatable: bool, min_level: Option<i64>) -> Mission {
        Mission {
            class_quest,
            repeatable,
            min_level,
            ..Mission::default()
        }
    }

    #[test]
    fn mission_givers_show_what_the_character_can_take() {
        let class = mission(true, false, None);
        let side = mission(false, false, Some(2));
        let daily = mission(false, true, None);
        assert_eq!(giver_frame(&[&side, &class], 5), Some("QuestNpcGrantStory"));
        assert_eq!(giver_frame(&[&side], 5), Some("QuestNpcGrant"));
        assert_eq!(giver_frame(&[&daily], 1), Some("QuestNpcGrantRepeat"));
        assert_eq!(giver_frame(&[&side], 1), None, "too high a level yet");
        assert_eq!(giver_frame(&[], 50), None);
    }

    #[test]
    fn borrowed_live_collects_mission_targets_spots_and_taxis() {
        use swtor_world::quests::{MissionStep, MissionTask};
        let mission = Mission {
            id: 0xe000_0000_0000_0042,
            name: "qst.tython.raider_hunt".into(),
            class_quest: true,
            steps: vec![MissionStep {
                branch: 1,
                number: 1,
                tasks: vec![MissionTask {
                    number: 1,
                    key: fmt_swtor::qst::task_key(1, 1, 1),
                    count: 1,
                    text: Some("Defeat Raiders".into()),
                    kills: vec![0xaa],
                    map_targets: vec![MapTarget::Spawner {
                        spawner: "spn.raider_camp".into(),
                        record: "npc.raider".into(),
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let missions = Missions::from_list(vec![mission]);
        let mut log = sim::quests::Log::default();
        log.take(0xe000_0000_0000_0042);

        let notes = vec![
            note("mpn.location.tython.taxi.temple", "Taxi", [0.0, 0.0, 0.0]),
            note("mpn.tython.raider_hunt.camp", "QuestCircle", [20.0, 0.0, 0.0]),
        ];
        let overworld = vec!["map_tython_overworld".to_string()];
        let offers = |_: &viewer::Npc| Vec::new();
        let foes = [("npc.raider", Vec3::new(35.0, 0.0, 0.0))];
        let spots = [("spn.raider_camp", Vec3::new(30.0, 0.0, 0.0))];

        let known_false = |_: u64| false;
        let live_undiscovered = Live {
            notes: &notes,
            page: Some(&overworld),
            missions: Some(&missions),
            log: &log,
            npcs: &[],
            foes: &foes,
            knows_taxi: &known_false,
            class: Some("jedi_knight"),
            offers: &offers,
            level: 1,
            spots: &spots,
        };
        let (world_a, mini_a) = collect(&live_undiscovered);
        assert_eq!(world_a.len(), mini_a.len());
        assert_eq!(world_a[0].icon_frame, "TaxiUndiscovered");
        assert!(world_a.iter().any(|m| m.icon_frame == "QuestAreaStory"));

        let known_true = |_: u64| true;
        let live_discovered = Live {
            knows_taxi: &known_true,
            ..live_undiscovered
        };
        let (world_b, _) = collect(&live_discovered);
        assert_eq!(world_b[0].icon_frame, "Taxi");
    }
}
