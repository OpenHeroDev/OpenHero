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

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use swtor_world::map_notes::{AreaNote, fits};
use swtor_world::minimap::{AreaMaps, page_name_text};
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
    /// The area's map pages and parent tree, for resolving interior
    /// entrances and tracked-quest breadcrumbs.
    pub maps: Option<&'a AreaMaps>,
    /// The index into `maps.pages` for the page being collected.
    pub page_index: Option<usize>,
    /// The tags of the map page the player is on (its name and map tags,
    /// lower case: `map_tython_overworld`).
    pub page: Option<&'a [String]>,
    pub missions: Option<&'a Missions>,
    pub log: &'a sim::quests::Log,
    /// Short mission IDs (`(id as u32).max(1)`) that the player untracked.
    pub untracked_quests: &'a HashSet<u32>,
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

/// A tracked quest that routes through a next-hop `MapPage` id.
struct QuestHop {
    short_id: u32,
    class_quest: bool,
    title: String,
    task_text: Option<String>,
}

fn is_map_link(note: &AreaNote) -> bool {
    (note.icon == "DefaultMapLink" || note.icon == "Wonkavator") && note.link_map.is_some()
}

/// Whether an icon is drawn turned the way its note faces. Only the map
/// links are: their arrow points where the way leads. Every other note has a
/// facing too (a quick travel point's is the way its console stands), but its
/// icon is a picture that stays upright.
fn turns_with_note(icon: &str) -> bool {
    icon.contains("MapLink")
}

/// Maps each next-hop `MapPage` id from `live.page_index` to the tracked
/// quests whose active open tasks lead through that hop.
fn quest_hops(live: &Live<'_>, held: &[Held<'_>]) -> HashMap<u64, Vec<QuestHop>> {
    let mut out: HashMap<u64, Vec<QuestHop>> = HashMap::new();
    let (Some(maps), Some(from_idx)) = (live.maps, live.page_index) else {
        return out;
    };
    let page_id_at = |at: Vec3| -> Option<u64> {
        let idx = maps.page_at(fmt_swtor::math::V3::new(at.x, at.y, at.z), None)?;
        maps.pages.get(idx).map(|p| p.id())
    };
    for h in held {
        let short_id = (h.mission.id as u32).max(1);
        if live.untracked_quests.contains(&short_id) {
            continue;
        }
        let title = mission_title(h.mission);
        for task in &h.open {
            let mut dest_pages: Vec<u64> = Vec::new();
            if let Some(mp) = task.map_page {
                dest_pages.push(mp);
            }
            for target in &task.map_targets {
                match target {
                    MapTarget::Note(name) => {
                        if let Some(note) = live
                            .notes
                            .iter()
                            .find(|n| n.record.eq_ignore_ascii_case(name))
                        {
                            for tag in &note.pages {
                                for p in &maps.pages {
                                    if p.tags.iter().any(|t| t == tag)
                                        || p.name.eq_ignore_ascii_case(tag)
                                    {
                                        dest_pages.push(p.id());
                                    }
                                }
                            }
                        }
                    }
                    MapTarget::Spawner { spawner, record } => {
                        for name in [spawner.as_str(), record.as_str()] {
                            if name.is_empty() {
                                continue;
                            }
                            if let Some((_, at)) = live
                                .spots
                                .iter()
                                .find(|(s, _)| s.eq_ignore_ascii_case(name))
                                && let Some(pid) = page_id_at(*at)
                            {
                                dest_pages.push(pid);
                            }
                        }
                    }
                    MapTarget::Encounter(e) => {
                        if !e.is_empty()
                            && let Some((_, at)) =
                                live.spots.iter().find(|(s, _)| s.eq_ignore_ascii_case(e))
                            && let Some(pid) = page_id_at(*at)
                        {
                            dest_pages.push(pid);
                        }
                    }
                }
            }
            if let Some(missions) = live.missions {
                for npc in live.npcs.iter().filter(|n| !n.phased_out) {
                    let matches_npc = missions
                        .talks(&npc.record)
                        .iter()
                        .chain(missions.kills(&npc.record).iter())
                        .any(|o| o.mission == h.index && o.step == h.step && o.key == task.key);
                    if matches_npc && let Some(pid) = page_id_at(crate::to_bevy(npc.stands_at())) {
                        dest_pages.push(pid);
                    }
                }
            }
            dest_pages.sort_unstable();
            dest_pages.dedup();
            for dest_id in dest_pages {
                let Some(hop_id) = maps.next_hop(from_idx, dest_id) else {
                    continue;
                };
                let entry = out.entry(hop_id).or_default();
                if !entry.iter().any(|q| q.short_id == short_id) {
                    entry.push(QuestHop {
                        short_id,
                        class_quest: h.mission.class_quest,
                        title: title.clone(),
                        task_text: task.text.clone(),
                    });
                }
            }
        }
    }
    out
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
    let derived_tags = live.page_index.and_then(|i| live.maps?.page_tags(i));
    let page_tags = live.page.or(derived_tags.as_deref());
    // Another class's notes never show; the player's own class's only as
    // its held missions' or as area labels.
    let on_page: Vec<&AreaNote> = live
        .notes
        .iter()
        .filter(|n| !n.hidden && page_tags.is_none_or(|p| n.on_page(p)))
        .filter(|n| {
            n.class()
                .is_none_or(|c| live.class.is_none_or(|mine| c == mine))
        })
        .collect();
    let hops = quest_hops(live, &held);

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
    let mut push = |mut m: MapMarker, on_minimap: bool| {
        if !turns_with_note(&m.icon_frame) {
            m.rotation_y = 0.0;
        }
        if on_minimap {
            mini.push(m.clone());
        }
        world.push(m);
    };

    // The area's own icons.
    let mut emitted_links: HashSet<u64> = HashSet::new();
    for note in &on_page {
        if is_map_link(note) && !is_mission(note) && note.class().is_none() {
            let link_map = note.link_map.unwrap();
            let in_area = live.maps.is_none_or(|m| m.page_by_id(link_map).is_some());
            let matched = if !in_area || note.do_not_breadcrumb {
                None
            } else {
                hops.get(&link_map)
            };
            let dest_title = note
                .text
                .as_deref()
                .map(page_name_text)
                .or_else(|| live.maps?.page_by_id(link_map)?.display_name.clone())
                .unwrap_or_default();
            if let Some(matched_quests) = matched {
                let any_story = matched_quests.iter().any(|q| q.class_quest);
                let note_type = if any_story {
                    1
                } else if matched_quests.len() > 1 {
                    4
                } else {
                    2
                };
                let quests: Vec<u32> = matched_quests.iter().map(|q| q.short_id).collect();
                let detail = if matched_quests.len() == 1 {
                    match matched_quests[0].task_text.as_deref() {
                        Some(t) if !t.is_empty() => format!("{}: {t}", matched_quests[0].title),
                        _ => matched_quests[0].title.clone(),
                    }
                } else {
                    matched_quests
                        .iter()
                        .map(|q| q.title.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                emitted_links.insert(note.id);
                push(
                    MapMarker {
                        id: note_id(note.id),
                        pos: Vec3::from(note.at),
                        icon_frame: note.icon.clone(),
                        arrow_if_offscreen: true,
                        note_type,
                        is_ghost: note.show_ghosted,
                        rotation_y: note.rotation_y,
                        hunting_area: 0.0,
                        quests,
                        tooltip: Some((dest_title, detail)),
                    },
                    true,
                );
                continue;
            }
            if note.breadcrumb_only {
                continue;
            }
            let tooltip = (!dest_title.is_empty()).then_some((dest_title, String::new()));
            emitted_links.insert(note.id);
            push(
                MapMarker {
                    id: note_id(note.id),
                    pos: Vec3::from(note.at),
                    icon_frame: note.icon.clone(),
                    arrow_if_offscreen: note.offmap_arrow,
                    note_type: 0,
                    is_ghost: note.show_ghosted,
                    rotation_y: note.rotation_y,
                    hunting_area: 0.0,
                    quests: vec![],
                    tooltip,
                },
                !note.hidden_on_minimap,
            );
            continue;
        }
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
                is_ghost: note.show_ghosted,
                rotation_y: note.rotation_y,
                hunting_area: 0.0,
                quests: vec![],
                tooltip: None,
            },
            !note.hidden_on_minimap,
        );
    }

    // The held missions' own notes.
    for (note, h, task) in &shown {
        if emitted_links.contains(&note.id) {
            continue;
        }
        let at = Vec3::from(note.at);
        let near_pad = on_page
            .iter()
            .any(|p| p.icon == "Taxi" && Vec3::from(p.at).distance(at) <= BREADCRUMB_REACH_M);
        if near_pad {
            continue;
        }
        let short_id = (h.mission.id as u32).max(1);
        let story = h.mission.class_quest;
        let suffix = if story { "Story" } else { "" };
        let (frame, note_type, radius) =
            if note.icon == "DefaultMapLink" || note.icon == "Wonkavator" {
                if live.untracked_quests.contains(&short_id) {
                    continue;
                }
                (note.icon.clone(), if story { 1 } else { 2 }, 0.0)
            } else if !task.kills.is_empty() {
                let radius = live.missions.map_or(HUNTING_RADIUS_DEFAULT_M, |m| {
                    hunting_radius(at, task, h, m, live.foes)
                });
                (format!("QuestArea{suffix}"), 0, radius)
            } else {
                (format!("QuestNpcEnd{suffix}"), 0, 0.0)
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
                note_type,
                is_ghost: note.show_ghosted,
                rotation_y: note.rotation_y,
                hunting_area: radius,
                quests: vec![short_id],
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
                        is_ghost: false,
                        rotation_y: 0.0,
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
                pos: crate::to_bevy(npc.stands_at()),
                icon_frame: frame.to_string(),
                arrow_if_offscreen: true,
                note_type: 0,
                is_ghost: false,
                rotation_y: 0.0,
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
            do_not_breadcrumb: false,
            show_ghosted: false,
            rotation_y: 0.0,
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
        let mut notes = vec![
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
        // The way the travel point's console stands doesn't turn its icon.
        notes[1].rotation_y = 120.0;
        let log = sim::quests::Log::default();
        let knows = |_: u64| false;
        let offers = |_: &viewer::Npc| Vec::new();
        let overworld = vec!["map_tython_overworld".to_string()];
        let untracked = HashSet::new();
        let live = Live {
            notes: &notes,
            maps: None,
            page_index: None,
            page: Some(&overworld),
            missions: None,
            log: &log,
            untracked_quests: &untracked,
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
        assert_eq!(world[1].rotation_y, 0.0);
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
            note(
                "mpn.tython.raider_hunt.camp",
                "QuestCircle",
                [20.0, 0.0, 0.0],
            ),
        ];
        let overworld = vec!["map_tython_overworld".to_string()];
        let offers = |_: &viewer::Npc| Vec::new();
        let foes = [("npc.raider", Vec3::new(35.0, 0.0, 0.0))];
        let spots = [("spn.raider_camp", Vec3::new(30.0, 0.0, 0.0))];

        let known_false = |_: u64| false;
        let untracked = HashSet::new();
        let live_undiscovered = Live {
            notes: &notes,
            maps: None,
            page_index: None,
            page: Some(&overworld),
            missions: Some(&missions),
            log: &log,
            untracked_quests: &untracked,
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

    fn test_page(
        name: &str,
        display_name: &str,
        parent: Option<u64>,
    ) -> swtor_world::minimap::Page {
        swtor_world::minimap::Page {
            name: name.into(),
            tags: vec![name.to_ascii_lowercase()],
            min_xz: [-100.0, -100.0],
            max_xz: [100.0, 100.0],
            texture: String::new(),
            trigger_names: vec![],
            has_parent: parent.is_some(),
            parent,
            display_name: Some(display_name.into()),
            mini: None,
        }
    }

    fn link_note(
        id: u64,
        page_tag: &str,
        icon: &str,
        link_map: u64,
        breadcrumb_only: bool,
        do_not_breadcrumb: bool,
    ) -> AreaNote {
        AreaNote {
            id,
            at: [10.0, 0.0, 20.0],
            pages: vec![page_tag.into()],
            record: format!("mpn.test.links.note_{id}"),
            icon: icon.into(),
            hidden: false,
            hidden_on_minimap: false,
            offmap_arrow: false,
            breadcrumb_only,
            do_not_breadcrumb,
            show_ghosted: false,
            rotation_y: 45.0,
            text: None,
            taxi: None,
            link_area: None,
            link_map: Some(link_map),
            metadata_int: None,
            metadata_id: None,
        }
    }

    fn page_mission(
        id: u64,
        name: &str,
        title: &str,
        class_quest: bool,
        target_page: u64,
    ) -> Mission {
        use swtor_world::quests::{MissionStep, MissionTask};
        Mission {
            id,
            name: name.into(),
            title: Some(title.into()),
            class_quest,
            steps: vec![MissionStep {
                branch: 1,
                number: 1,
                tasks: vec![MissionTask {
                    number: 1,
                    key: fmt_swtor::qst::task_key(1, 1, 1),
                    count: 1,
                    text: Some("Enter the chamber".into()),
                    map_page: Some(target_page),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn interior_entrances_highlight_only_for_tracked_quests_and_support_exits() {
        let world_pg = test_page("map_overworld", "Tython", None);
        let world_id = world_pg.id();
        let fl01_pg = test_page("map_temple_fl01", "Jedi Temple", Some(world_id));
        let fl01_id = fl01_pg.id();
        let fl02_pg = test_page("map_temple_fl02", "Jedi Temple - Level 2", Some(fl01_id));
        let fl02_id = fl02_pg.id();
        let cave_pg = test_page("map_cave", "Gnarls Cavern", Some(world_id));
        let cave_id = cave_pg.id();

        let maps = AreaMaps {
            pages: vec![world_pg, fl01_pg, fl02_pg, cave_pg],
            triggers: vec![],
        };

        let notes = vec![
            // Non-breadcrumb temple door on overworld -> fl01
            link_note(
                100,
                "map_overworld",
                "DefaultMapLink",
                fl01_id,
                false,
                false,
            ),
            // Breadcrumb-only cave door on overworld -> cave
            link_note(101, "map_overworld", "DefaultMapLink", cave_id, true, false),
            // DoNotBreadcrumb elevator on overworld -> cave
            link_note(102, "map_overworld", "Wonkavator", cave_id, false, true),
            // Exit door on fl02 -> fl01
            link_note(
                103,
                "map_temple_fl02",
                "DefaultMapLink",
                fl01_id,
                false,
                false,
            ),
        ];

        let q_side1 = page_mission(0x1001, "qst.side1", "Temple Trial", false, fl02_id);
        let q_side2 = page_mission(0x1002, "qst.side2", "Another Trial", false, fl02_id);
        let q_story = page_mission(0x1003, "qst.story", "Class Saga", true, fl02_id);
        let q_cave = page_mission(0x1004, "qst.cave", "Cave Hunt", false, cave_id);
        let q_exit = page_mission(0x1005, "qst.exit", "Return Outside", false, world_id);
        let missions = Missions::from_list(vec![q_side1, q_side2, q_story, q_cave, q_exit]);

        let knows = |_: u64| true;
        let offers = |_: &viewer::Npc| Vec::new();

        // 1. No active quests: non-breadcrumb temple door & elevator show with note_type 0;
        //    breadcrumb_only cave door is hidden.
        let empty_log = sim::quests::Log::default();
        let untracked = HashSet::new();
        let (world, mini) = collect(&Live {
            notes: &notes,
            maps: Some(&maps),
            page_index: Some(0),
            page: None,
            missions: Some(&missions),
            log: &empty_log,
            untracked_quests: &untracked,
            npcs: &[],
            foes: &[],
            knows_taxi: &knows,
            class: None,
            offers: &offers,
            level: 1,
            spots: &[],
        });
        assert_eq!(world.len(), 2);
        assert_eq!(mini.len(), 2);
        assert_eq!(world[0].icon_frame, "DefaultMapLink");
        assert_eq!(world[0].rotation_y, 45.0);
        assert_eq!(world[0].note_type, 0);
        assert_eq!(world[0].tooltip.as_ref().unwrap().0, "Jedi Temple");
        assert_eq!(world[1].icon_frame, "Wonkavator");
        assert_eq!(world[1].note_type, 0);

        // 2. Tracked single non-story quest -> note_type 2, and breadcrumb_only cave door appears.
        let mut log = sim::quests::Log::default();
        log.take(0x1001);
        log.take(0x1004);
        let (world, mini) = collect(&Live {
            notes: &notes,
            maps: Some(&maps),
            page_index: Some(0),
            page: None,
            missions: Some(&missions),
            log: &log,
            untracked_quests: &untracked,
            npcs: &[],
            foes: &[],
            knows_taxi: &knows,
            class: None,
            offers: &offers,
            level: 1,
            spots: &[],
        });
        assert_eq!(world.len(), 3);
        assert_eq!(mini.len(), 3);
        assert_eq!(world[0].note_type, 2);
        assert_eq!(world[0].quests, vec![0x1001]);
        assert!(world[0].arrow_if_offscreen);
        assert_eq!(world[1].note_type, 2);
        assert_eq!(world[1].quests, vec![0x1004]);
        // DoNotBreadcrumb note stays unhighlighted (note_type 0).
        assert_eq!(world[2].note_type, 0);

        // 3. Untracking 0x1001 and 0x1004 removes highlights and hides breadcrumb_only again.
        let mut untracked_both = HashSet::new();
        untracked_both.insert(0x1001);
        untracked_both.insert(0x1004);
        let (world, _) = collect(&Live {
            notes: &notes,
            maps: Some(&maps),
            page_index: Some(0),
            page: None,
            missions: Some(&missions),
            log: &log,
            untracked_quests: &untracked_both,
            npcs: &[],
            foes: &[],
            knows_taxi: &knows,
            class: None,
            offers: &offers,
            level: 1,
            spots: &[],
        });
        assert_eq!(world.len(), 2);
        assert_eq!(world[0].note_type, 0);

        // 4. Two non-story tracked quests -> note_type 4 (Multi).
        log.take(0x1002);
        let (world, _) = collect(&Live {
            notes: &notes,
            maps: Some(&maps),
            page_index: Some(0),
            page: None,
            missions: Some(&missions),
            log: &log,
            untracked_quests: &untracked,
            npcs: &[],
            foes: &[],
            knows_taxi: &knows,
            class: None,
            offers: &offers,
            level: 1,
            spots: &[],
        });
        assert_eq!(world[0].note_type, 4);
        assert_eq!(world[0].quests, vec![0x1001, 0x1002]);

        // 5. Adding a Story tracked quest -> note_type 1 (Story priority).
        log.take(0x1003);
        let (world, _) = collect(&Live {
            notes: &notes,
            maps: Some(&maps),
            page_index: Some(0),
            page: None,
            missions: Some(&missions),
            log: &log,
            untracked_quests: &untracked,
            npcs: &[],
            foes: &[],
            knows_taxi: &knows,
            class: None,
            offers: &offers,
            level: 1,
            spots: &[],
        });
        assert_eq!(world[0].note_type, 1);

        // 6. Exit breadcrumb: player on fl02, tracked quest objective on overworld -> exit door highlighted.
        let mut exit_log = sim::quests::Log::default();
        exit_log.take(0x1005);
        let (world, mini) = collect(&Live {
            notes: &notes,
            maps: Some(&maps),
            page_index: Some(2),
            page: None,
            missions: Some(&missions),
            log: &exit_log,
            untracked_quests: &untracked,
            npcs: &[],
            foes: &[],
            knows_taxi: &knows,
            class: None,
            offers: &offers,
            level: 1,
            spots: &[],
        });
        assert_eq!(world.len(), 1);
        assert_eq!(mini.len(), 1);
        assert_eq!(world[0].note_type, 2);
        assert_eq!(world[0].quests, vec![0x1005]);

        // 7. Cross-area DefaultMapLink (`link_map` outside `live.maps`):
        //    non-breadcrumb stays visible unhighlighted; breadcrumb_only stays hidden.
        let mut cross_visible = link_note(
            200,
            "map_overworld",
            "DefaultMapLink",
            0x9999_9999,
            false,
            false,
        );
        cross_visible.text = Some("To Republic Fleet".into());
        let cross_bc = link_note(
            201,
            "map_overworld",
            "DefaultMapLink",
            0x9999_9998,
            true,
            false,
        );
        let cross_notes = vec![cross_visible, cross_bc];
        let (world, mini) = collect(&Live {
            notes: &cross_notes,
            maps: Some(&maps),
            page_index: Some(0),
            page: None,
            missions: Some(&missions),
            log: &empty_log,
            untracked_quests: &untracked,
            npcs: &[],
            foes: &[],
            knows_taxi: &knows,
            class: None,
            offers: &offers,
            level: 1,
            spots: &[],
        });
        assert_eq!(world.len(), 1);
        assert_eq!(mini.len(), 1);
        assert_eq!(world[0].note_type, 0);
        assert_eq!(world[0].tooltip.as_ref().unwrap().0, "To Republic Fleet");
    }

    #[test]
    #[ignore]
    fn real_tor_interior_entrances_and_tracked_quests_pipeline() {
        let root = tor_vfs::Install::find().expect("no install");
        let install = tor_vfs::Install::open(&root).expect("open install");
        let gom = swtor_world::catalog::PrototypeCatalog::new(&install);
        let missions = Missions::load(&install, &gom, "en-us");

        let areas = [
            ("Tython", "4611686019869492753"),
            ("Korriban", "4611686022825732973"),
            ("Dromund Kaas", "4611686019618382666"),
            ("Coruscant", "4611686019047870293"),
        ];
        let knows = |_: u64| true;
        let offers = |_: &viewer::Npc| Vec::new();
        let untracked = HashSet::new();

        let mut traced = 0usize;
        for (area_name, area_id) in areas {
            let area_u64: u64 = area_id.parse().unwrap();
            let Some(maps) = AreaMaps::load(&install, &gom, area_u64) else {
                continue;
            };
            let notes = swtor_world::map_notes::load(&install, &gom, area_id);
            // Find a (viewed_page, mission) pair in this area where a task's
            // `map_page` routes through a real `DefaultMapLink` / `Wonkavator`
            // on `viewed_page`.
            let mut found: Option<(usize, u64, String, i64, u64)> = None;
            for i in 0..missions.len() {
                let Some(m) = missions.by_index(i) else {
                    continue;
                };
                if m.hidden {
                    continue;
                }
                for step in &m.steps {
                    for task in &step.tasks {
                        let Some(mp) = task.map_page else { continue };
                        for (page_idx, _) in maps.pages.iter().enumerate() {
                            let Some(tags) = maps.page_tags(page_idx) else {
                                continue;
                            };
                            let Some(hop) = maps.next_hop(page_idx, mp) else {
                                continue;
                            };
                            if notes.iter().any(|n| {
                                !n.hidden
                                    && !n.do_not_breadcrumb
                                    && n.on_page(&tags)
                                    && (n.icon == "DefaultMapLink" || n.icon == "Wonkavator")
                                    && n.link_map == Some(hop)
                            }) {
                                found = Some((page_idx, m.id, m.name.clone(), step.number, mp));
                                break;
                            }
                        }
                        if found.is_some() {
                            break;
                        }
                    }
                    if found.is_some() {
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }

            let Some((view_idx, qid, qname, step_num, target_page)) = found else {
                continue;
            };
            let mut log = sim::quests::Log::default();
            log.take(qid);
            log.set_step(qid, step_num);
            let live = Live {
                notes: &notes,
                maps: Some(&maps),
                page_index: Some(view_idx),
                page: None,
                missions: Some(&missions),
                log: &log,
                untracked_quests: &untracked,
                npcs: &[],
                foes: &[],
                knows_taxi: &knows,
                class: None,
                offers: &offers,
                level: 10,
                spots: &[],
            };
            let (world, mini) = collect_with_npcs(&live, &[]);
            let world_args = super::super::panel_data::build_map_notes_args(&world);
            let mini_args = super::super::panel_data::build_map_notes_args(&mini);
            assert!(!world_args.is_empty());
            assert!(!mini_args.is_empty());

            for m in world.iter().filter(|m| {
                !m.quests.is_empty()
                    && (m.icon_frame == "DefaultMapLink" || m.icon_frame == "Wonkavator")
            }) {
                let on_minimap = mini.iter().any(|mm| mm.id == m.id);
                let target_name = maps
                    .page_by_id(target_page)
                    .and_then(|p| p.display_name.as_deref())
                    .unwrap_or("?");
                eprintln!(
                    "TRACE [{area_name}] quest={qname} target_page={target_name:?} ({target_page}) -> marker_id={} pos=({:.2},{:.2},{:.2}) frame={} note_type={} quests={:?} on_minimap={} rot_y={:.1} tooltip={:?}",
                    m.id,
                    m.pos.x,
                    m.pos.y,
                    m.pos.z,
                    m.icon_frame,
                    m.note_type,
                    m.quests,
                    on_minimap,
                    m.rotation_y,
                    m.tooltip
                );
                assert!(on_minimap);
                assert!(matches!(m.note_type, 1 | 2 | 4));
                traced += 1;
            }
        }
        assert!(
            traced >= 3,
            "expected at least 3 live interior entrance traces, got {traced}"
        );
    }
}
