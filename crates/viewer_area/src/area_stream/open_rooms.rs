//! Which rooms of an area count as open ground when the rooms out of sight are
//! left out of the picture.
//!
//! From open ground every room is drawn. A room can also call itself outdoor
//! only to show the sky behind a window, as the bridge of the Esseles does. Such
//! a room has no sun and no great size, a doorway leads out of it, and it says
//! itself which rooms can be seen from it. Without any one of these it counts as
//! open ground: streets at night and wide vistas have no sun either.

use std::collections::{HashMap, HashSet};

use swtor_world::lighting::{RoomPortal, RoomZone};

/// How many doorways away from a room with such a window its own list still
/// decides. The window is seen along the hall that leads to it.
const DOORWAYS_TO_WINDOW: usize = 2;

/// The largest horizontal size of a room with a window, in metres. This limit is
/// chosen and not read from the data. The largest hangars that only have a
/// window measure 160 to 173 m, and city streets and landing sites are larger.
const WINDOWED_ROOM_M: f32 = 200.0;

/// What [`OpenRooms::new`] asks about a room.
#[derive(Debug, Clone, Copy)]
pub struct RoomLook<'a> {
    pub name: &'a str,
    /// Whether the room calls itself outdoor.
    pub outdoor: bool,
    /// Whether it has a real sun ([`viewer_lighting::has_outdoor_sun`]).
    pub sun: bool,
    /// The longer of its two horizontal sides, in metres.
    pub size_m: f32,
}

impl<'a> RoomLook<'a> {
    pub fn of(zone: &'a RoomZone) -> Self {
        // The bounds have y up.
        let side = |axis: usize| zone.max[axis] - zone.min[axis];
        Self {
            name: &zone.room,
            outdoor: zone.lighting.outdoor,
            sun: viewer_lighting::has_outdoor_sun(&zone.lighting),
            size_m: side(0).max(side(2)),
        }
    }
}

/// The rooms of an area by what can be seen from them. All names are lower
/// case.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct OpenRooms {
    /// Open ground.
    pub outdoor: HashSet<String>,
    /// Rooms with a window to the sky, and those near them that no doorway
    /// leads out of to open ground. From these only the rooms they list and
    /// the ones through their doorways are seen, and not all of the outdoors.
    pub windowed: HashSet<String>,
}

impl OpenRooms {
    /// Sorts the `rooms` of an area by its doorways and by the rooms each one
    /// lists as visible.
    pub fn new<'a>(
        rooms: impl IntoIterator<Item = RoomLook<'a>>,
        portals: &[RoomPortal],
        lists: &HashMap<String, Vec<String>>,
    ) -> Self {
        let mut doorways: HashMap<String, Vec<String>> = HashMap::new();
        for portal in portals {
            let (from, to) = (
                portal.from.to_ascii_lowercase(),
                portal.to.to_ascii_lowercase(),
            );
            doorways.entry(from.clone()).or_default().push(to.clone());
            doorways.entry(to).or_default().push(from);
        }
        let mut out = Self::default();
        for room in rooms {
            if !room.outdoor {
                continue;
            }
            let name = room.name.to_ascii_lowercase();
            let windowed = !room.sun
                && doorways.contains_key(&name)
                && lists.get(&name).is_some_and(|list| !list.is_empty())
                && room.size_m <= WINDOWED_ROOM_M;
            if windowed {
                out.windowed.insert(name);
            } else {
                out.outdoor.insert(name);
            }
        }
        let mut edge: Vec<String> = out.windowed.iter().cloned().collect();
        for _ in 0..DOORWAYS_TO_WINDOW {
            let mut next = Vec::new();
            for other in edge.iter().filter_map(|room| doorways.get(room)).flatten() {
                let leads_out = out.outdoor.contains(other)
                    || doorways
                        .get(other)
                        .into_iter()
                        .flatten()
                        .any(|room| out.outdoor.contains(room));
                if !leads_out && !out.windowed.contains(other) {
                    next.push(other.clone());
                }
            }
            out.windowed.extend(next.iter().cloned());
            edge = next;
        }
        out
    }

    /// The outdoor rooms to go by when looking out of `room`: none from one
    /// with a window, since its own list names what stands outside.
    pub fn seen_from<'a>(&'a self, room: &str, none: &'a HashSet<String>) -> &'a HashSet<String> {
        if self.windowed.contains(room) {
            none
        } else {
            &self.outdoor
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::lighting::visible_rooms_with_pvs;

    fn door(from: &str, to: &str) -> RoomPortal {
        RoomPortal {
            from: from.into(),
            to: to.into(),
            center: [0.0, 1.0, -2.0],
            corners: [
                [-1.0, 0.0, -2.0],
                [1.0, 0.0, -2.0],
                [1.0, 2.0, -2.0],
                [-1.0, 2.0, -2.0],
            ],
            normal: [0.0, 0.0, 1.0],
            axis_u: [1.0, 0.0, 0.0],
            axis_v: [0.0, 1.0, 0.0],
            half_extents_xz: [1.0, 1.0],
        }
    }

    fn look(name: &str, outdoor: bool, sun: bool, size_m: f32) -> RoomLook<'_> {
        RoomLook {
            name,
            outdoor,
            sun,
            size_m,
        }
    }

    /// A room without a sun has a window only when it has a doorway, lists
    /// rooms and is no larger than a hangar.
    #[test]
    fn a_room_without_a_sun_can_still_be_open_ground() {
        let portals = [
            door("bridge", "hall"),
            door("bare", "hall"),
            door("empty", "hall"),
            door("street", "hall"),
        ];
        let list = |room: &str| (room.to_string(), vec!["hall".to_string()]);
        let lists = HashMap::from([
            list("bridge"),
            list("no_doorway"),
            list("street"),
            ("empty".to_string(), Vec::new()),
        ]);
        let open = OpenRooms::new(
            [
                look("bridge", true, false, 200.0),
                look("no_doorway", true, false, 60.0),
                look("bare", true, false, 60.0),
                look("empty", true, false, 60.0),
                look("street", true, false, 201.0),
                look("hall", false, false, 10.0),
            ],
            &portals,
            &lists,
        );
        // The hall also leads to open ground, so it shows all of that.
        assert_eq!(open.windowed, HashSet::from(["bridge".to_string()]));
        let outdoor = ["no_doorway", "bare", "empty", "street"].map(str::to_string);
        assert_eq!(open.outdoor, HashSet::from(outdoor));
    }

    /// The bridge of the Esseles: it calls itself outdoor without a sun, and
    /// lists the one ship outside its window.
    #[test]
    fn a_ships_bridge_shows_only_the_rooms_it_lists() {
        let portals = [door("bridge", "hall"), door("hangar", "space_hangar")];
        let lists = HashMap::from([
            (
                "bridge".to_string(),
                vec!["hall".to_string(), "space_bridge".to_string()],
            ),
            (
                "hall".to_string(),
                vec!["bridge".to_string(), "space_bridge".to_string()],
            ),
        ]);
        let rooms = [
            look("Bridge", true, false, 76.0),
            look("Hall", false, false, 15.0),
            look("Hangar", false, false, 93.0),
            look("space_bridge", true, true, 0.0),
            look("space_hangar", true, true, 2389.0),
            look("adrift", true, false, 20.0),
        ];
        let open = OpenRooms::new(rooms, &portals, &lists);
        let names = |of: &[&str]| of.iter().map(|n| n.to_string()).collect::<HashSet<_>>();
        assert_eq!(open.windowed, names(&["bridge", "hall"]));
        // A room nothing is known of still shows everything.
        assert_eq!(
            open.outdoor,
            names(&["space_bridge", "space_hangar", "adrift"])
        );

        let none = HashSet::new();
        let still = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let seen = |room: &str| {
            let outdoor = open.seen_from(room, &none);
            visible_rooms_with_pvs(room, false, outdoor, [0.0; 3], still, &portals, &lists)
        };
        for room in ["bridge", "hall"] {
            let seen = seen(room).expect("it lists its rooms");
            assert!(seen.contains("space_bridge"));
            assert!(
                !seen.contains("space_hangar"),
                "{room} shows the hangar's ship"
            );
        }
        assert_eq!(seen("space_hangar"), None);
        // The hangar opens onto open ground, so all of it is there.
        assert!(seen("hangar").is_some_and(|seen| seen.contains("space_bridge")));
    }
}
