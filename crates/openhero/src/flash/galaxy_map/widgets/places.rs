//! What the buttons of planets and of landing zones share: the choice of the
//! icon, the label, the group's icons and the words of the tooltip.

use bevy::math::Vec2;

use super::super::stage::{ClipId, Frame};
use super::super::strings::{Line, MapStrings};
use super::super::text::Align;
use super::super::types::{EventInfo, MissionInfo, ZoneInfo};
use super::{Button, Scene, escape, write_label};

/// The letter size of a place's label.
const LABEL_SIZE: f32 = 17.0;
/// How many group members a button has room for.
const GROUP_ICONS: usize = 4;

/// What a place has, as bits. A higher bit wins over all lower ones when
/// several landing zones share one button.
pub(in super::super) mod mark {
    pub(in super::super::super) const PLACE: u32 = 1;
    pub(in super::super::super) const BATTLE: u32 = 1 << 1;
    pub(in super::super::super) const FLEET: u32 = 1 << 2;
    pub(in super::super::super) const EVENT_LOCAL: u32 = 1 << 3;
    pub(in super::super::super) const EVENT_GALACTIC: u32 = 1 << 4;
    pub(in super::super::super) const EXPLORATION: u32 = 1 << 5;
    pub(in super::super::super) const PVP: u32 = 1 << 6;
    pub(in super::super::super) const MISSION: u32 = 1 << 7;
    pub(in super::super::super) const REPEATABLE: u32 = 1 << 8;
    pub(in super::super::super) const CLASS: u32 = 1 << 10;
    pub(in super::super::super) const COMPLETE: u32 = 1 << 11;
    pub(in super::super::super) const EVENT_SHARED: u32 = 1 << 12;
    pub(in super::super::super) const EVENT_META: u32 = 1 << 13;
    pub(in super::super::super) const EVENT_PLANETARY: u32 = 1 << 14;
}

/// SWTOR's bits for the categories of missions and events.
mod kind {
    pub(super) const STORY: u32 = 1 << 4;
    pub(super) const REPEATABLE: u32 = 1 << 5;
    pub(super) const EXPLORATION: u32 = 1 << 6;
    pub(super) const PVP: u32 = 1 << 7;
    /// An event in the world, and one that is a step of a chain.
    pub(super) const WORLD: u32 = (1 << 15) | (1 << 16);
    pub(super) const GALACTIC: u32 = 1 << 19;
    pub(super) const SHARED: u32 = 1 << 20;
    pub(super) const META: u32 = 1 << 21;
    pub(super) const PLANETARY: u32 = 1 << 22;
}

pub(in super::super) fn mission_marks(mission: &MissionInfo) -> u32 {
    let mut marks = mark::MISSION;
    for (kind, mark) in [
        (kind::STORY, mark::CLASS),
        (kind::REPEATABLE, mark::REPEATABLE),
        (kind::EXPLORATION, mark::EXPLORATION),
        (kind::PVP, mark::PVP),
    ] {
        if mission.kinds & kind != 0 {
            marks |= mark;
        }
    }
    if mission.complete {
        marks |= mark::COMPLETE;
    }
    marks
}

fn event_marks(event: &EventInfo) -> u32 {
    [
        (kind::SHARED, mark::EVENT_SHARED),
        (kind::WORLD, mark::EVENT_LOCAL),
        (kind::GALACTIC, mark::EVENT_GALACTIC),
        (kind::META, mark::EVENT_META),
        (kind::PLANETARY, mark::EVENT_PLANETARY),
    ]
    .iter()
    .find(|(kind, _)| event.kind & kind != 0)
    .map_or(0, |(_, mark)| *mark)
}

/// Whether the whole group takes part in an event.
pub(in super::super) fn is_shared(event: &EventInfo) -> bool {
    event.kind & (kind::GALACTIC | kind::SHARED | kind::META | kind::PLANETARY) != 0
}

/// The frame of an event's icon in the list of events.
pub(in super::super) fn event_icon(event: &EventInfo) -> String {
    let name = [
        (kind::META, "event_meta"),
        (kind::GALACTIC, "event_galactic"),
        (kind::SHARED, "event_shared"),
        (kind::WORLD, "event_local"),
        (kind::PLANETARY, "event_planetary"),
    ]
    .iter()
    .find(|(kind, _)| event.kind & kind != 0)
    .map_or("", |(_, name)| *name);
    format!("{name}{}", event.icon)
}

/// What the map knows about the places so far. The window adds the missions
/// and then the events, and a button takes each step for itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in super::super) enum Known {
    Places,
    Missions,
    Events,
}

impl Known {
    pub(in super::super) const STEPS: [Self; 3] = [Self::Places, Self::Missions, Self::Events];
}

pub(in super::super) fn zone_marks(zone: &ZoneInfo, known: Known) -> u32 {
    let mut marks = match zone.icon {
        3 => mark::FLEET,
        2 => mark::BATTLE,
        _ => mark::PLACE,
    };
    if known >= Known::Missions {
        for mission in &zone.missions {
            marks |= mission_marks(mission);
        }
    }
    if known >= Known::Events {
        for event in &zone.events {
            marks |= event_marks(event);
        }
    }
    marks
}

/// The number that an event adds to the name of a landing zone's icon. It is 0
/// without an event.
pub(in super::super) fn event_number(zone: &ZoneInfo, known: Known) -> u32 {
    if known < Known::Events {
        return 0;
    }
    zone.events.iter().map(|e| e.icon).max().unwrap_or(0)
}

/// The frame of the icon for `marks`. The first rule that fits wins.
pub(in super::super) fn icon_name(marks: u32) -> &'static str {
    let rules: &[(u32, &'static str)] = if marks & mark::MISSION != 0 {
        &[
            (mark::CLASS, "class"),
            (mark::REPEATABLE, "repeatable"),
            (mark::PVP, "pvp"),
            (mark::EXPLORATION, "exploration"),
            (mark::MISSION, "mission"),
        ]
    } else {
        &[
            (mark::EVENT_META, "event_meta"),
            (mark::EVENT_GALACTIC, "event_galactic"),
            (mark::EVENT_SHARED, "event_shared"),
            (mark::EVENT_LOCAL, "event_local"),
            (mark::EVENT_PLANETARY, "event_planetary"),
            (mark::FLEET, "fleet"),
            (mark::BATTLE, "battle"),
        ]
    };
    rules
        .iter()
        .find(|(mark, _)| marks & mark != 0)
        .map_or("locale", |(_, name)| *name)
}

/// The tooltip of a place, for these group members and missions.
pub(in super::super) fn tooltip<'a>(
    strings: &MapStrings,
    player: &str,
    group: impl Iterator<Item = &'a String>,
    missions: impl Iterator<Item = &'a MissionInfo>,
) -> String {
    let mut out = String::new();
    let mut player_here = false;
    let mut members = String::new();
    for name in group {
        let icon = if name == player {
            player_here = true;
            "gm_player"
        } else {
            "gm_group_member"
        };
        // The game puts no line break between two members.
        members += &format!(
            "<img src='img://gfx/symbols/{icon}.dds' width='24' height='24' vspace='-12'/>{}",
            escape(name)
        );
    }
    if !members.is_empty() {
        out += &escape(strings.get(if player_here {
            Line::CurrentLocation
        } else {
            Line::PartyMembers
        }));
        out.push('\n');
        out += &members;
    }

    let mut missions: Vec<_> = missions.map(|m| (mission_marks(m), &m.title)).collect();
    if missions.is_empty() {
        return out;
    }
    missions.sort_by_key(|(marks, _)| std::cmp::Reverse(*marks));
    if !out.is_empty() {
        out += "\n<img src='img://gfx/symbols/tooltip_hdiv.dds' width='160' height='4' />\n";
    }
    out += &escape(strings.get(Line::TrackedMissions));
    for (marks, title) in missions {
        let icon = icon_name(marks);
        let complete = if marks & mark::COMPLETE != 0 {
            "_complete"
        } else {
            ""
        };
        out += &format!(
            "\n<img src='img://gfx/symbols/gm_{icon}{complete}.dds' width='24' height='24' \
             vspace='-18'/> {}",
            escape(title)
        );
    }
    out
}

/// The button of a planet or of a landing zone.
#[derive(Debug)]
pub(in super::super) struct PlaceButton {
    pub(in super::super) button: Button,
    /// The clip with the label and its line. It is `None` for a place without
    /// a label.
    pub(in super::super) callout: Option<ClipId>,
    /// The width of the label's text.
    pub(in super::super) label_width: f32,
    /// Whether the icons of the group show.
    pub(in super::super) has_group: bool,
}

impl PlaceButton {
    pub(in super::super) fn new(
        scene: &mut Scene,
        clip: ClipId,
        name: &str,
        at: Vec2,
        callout: Option<u8>,
    ) -> Self {
        let mut button = Button::new(scene, clip);
        button.docked = false;
        scene.stage.set_position(clip, at);
        scene.show(clip, "m_buttonBG.mc_iconMC.mc_completeMC", false);
        scene.show(clip, "mc_groupMC", false);
        for i in 0..GROUP_ICONS {
            scene.show(clip, &format!("mc_groupMC.mc_groupIcon{i}"), false);
        }
        let mut place = Self {
            button,
            callout: None,
            label_width: 0.0,
            has_group: false,
        };
        let Some(side) = callout else { return place };
        place.callout = scene.find(clip, "mc_calloutMC");
        scene.stop_at(clip, "mc_calloutMC", Frame::Number(u16::from(side)));
        if let Some(label) = place.label(scene) {
            let (align, above) = (label_side(side), label_above(side));
            place.label_width = write_label(scene, label, name, LABEL_SIZE, align, above);
        }
        place
    }

    pub(in super::super) fn label(&self, scene: &Scene) -> Option<ClipId> {
        scene.find(self.callout?, "mc_txtbxLabel")
    }

    /// Shows the icon for `marks`. `event` is added to the icon's name unless
    /// it is 0. The game has no icon for some of these names, and the button
    /// keeps its old icon then.
    pub(in super::super) fn set_icon(&self, scene: &mut Scene, marks: u32, event: u32) {
        let clip = self.button.clip;
        scene.stop_at(clip, "m_buttonBG", Frame::Label("default"));
        let complete = marks & mark::COMPLETE != 0;
        scene.show(clip, "m_buttonBG.mc_iconMC.mc_completeMC", complete);
        let name = icon_name(marks);
        if event == 0 {
            scene.stop_at(clip, "m_buttonBG.mc_iconMC", Frame::Label(name));
        } else {
            let name = format!("{name}{event}");
            scene.stop_at(clip, "m_buttonBG.mc_iconMC", Frame::Label(&name));
        }
    }

    pub(in super::super) fn set_group<'a>(
        &mut self,
        scene: &mut Scene,
        player: &str,
        group: impl Iterator<Item = &'a String>,
    ) {
        let clip = self.button.clip;
        let names: Vec<_> = group.collect();
        for i in 0..GROUP_ICONS {
            let icon = format!("mc_groupMC.mc_groupIcon{i}");
            let name = names.get(i);
            scene.show(clip, &icon, name.is_some());
            if let Some(name) = name {
                let frame = if *name == player {
                    "player"
                } else {
                    "groupMember"
                };
                scene.stop_at(clip, &icon, Frame::Label(frame));
            }
        }
        self.has_group = !names.is_empty();
        scene.show(clip, "mc_groupMC", self.has_group);
    }
}

/// The side of a label's text that stands at its line, by the label's place
/// around the button.
fn label_side(callout: u8) -> Align {
    match callout {
        1..=3 => Align::Right,
        4..=6 => Align::Left,
        _ => Align::Center,
    }
}

/// How much of a label lies above its line's end, as a share of its height. A
/// label over the button stands on the line, one beside it has the line at its
/// middle, and one under it hangs from the line.
fn label_above(callout: u8) -> f32 {
    match callout {
        1 | 4 | 7 => 1.0,
        2 | 5 => 0.5,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mission(title: &str, kinds: u32, complete: bool) -> MissionInfo {
        MissionInfo {
            title: title.into(),
            kinds,
            complete,
            ..Default::default()
        }
    }

    fn event(kind: u32, icon: u32) -> EventInfo {
        EventInfo {
            kind,
            icon,
            ..Default::default()
        }
    }

    #[test]
    fn missions_choose_the_icon_first() {
        let icon = |kinds| icon_name(mission_marks(&mission("", kinds, false)));
        assert_eq!(icon(kind::STORY | kind::PVP), "class");
        assert_eq!(icon(kind::REPEATABLE | kind::PVP), "repeatable");
        assert_eq!(icon(kind::PVP | kind::EXPLORATION), "pvp");
        assert_eq!(icon(kind::EXPLORATION), "exploration");
        assert_eq!(icon(0), "mission");
    }

    #[test]
    fn events_win_over_fleets_and_places() {
        let mut zone = ZoneInfo {
            icon: 3,
            events: vec![event(kind::GALACTIC, 2), event(kind::WORLD, 3)],
            ..Default::default()
        };
        assert_eq!(icon_name(zone_marks(&zone, Known::Missions)), "fleet");
        assert_eq!(
            icon_name(zone_marks(&zone, Known::Events)),
            "event_galactic"
        );
        assert_eq!(event_number(&zone, Known::Missions), 0);
        assert_eq!(event_number(&zone, Known::Events), 3);
        zone.missions.push(mission("", 0, false));
        assert_eq!(icon_name(zone_marks(&zone, Known::Events)), "mission");
        assert_eq!(icon_name(mark::BATTLE), "battle");
        assert_eq!(icon_name(mark::PLACE), "locale");
        assert_eq!(icon_name(0), "locale");
    }

    #[test]
    fn an_events_own_icon_has_its_number() {
        assert_eq!(event_icon(&event(kind::WORLD, 1)), "event_local1");
        assert_eq!(
            event_icon(&event(kind::META | kind::SHARED, 4)),
            "event_meta4"
        );
        assert!(!is_shared(&event(kind::WORLD, 1)));
        assert!(is_shared(&event(kind::PLANETARY, 1)));
    }

    #[test]
    fn a_tooltip_lists_the_group_and_then_the_missions() {
        let strings = MapStrings::english();
        let group = ["Me".to_string(), "Kira".to_string()];
        let missions = [
            mission("Side & more", kind::EXPLORATION, true),
            mission("Story", kind::STORY, false),
        ];
        let text = tooltip(&strings, "Me", group.iter(), missions.iter());
        assert!(text.starts_with("CURRENT LOCATION:\n<img src='img://gfx/symbols/gm_player.dds'"));
        assert!(text.contains("tooltip_hdiv"));
        assert!(text.contains("TRACKED MISSIONS:\n"));
        assert!(text.contains("gm_exploration_complete.dds"));
        assert!(text.contains("Side &amp; more"));
        // A finished mission has the highest bit.
        assert!(text.find("Side").unwrap() < text.find("Story").unwrap());

        let others = tooltip(&strings, "Me", group[1..].iter(), [].iter());
        assert!(others.starts_with("PARTY MEMBERS:\n"));
        assert!(!others.contains("tooltip_hdiv"));
        assert_eq!(tooltip(&strings, "Me", [].iter(), [].iter()), "");
    }
}
