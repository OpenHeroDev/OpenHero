//! Which rooms of an area count as open ground when the rooms out of sight are
//! left out of the picture.
//!
//! From open ground every room is drawn. A room can also call itself outdoor
//! only to show the sky behind a window, as the bridge of the Esseles does. It
//! has no sun, and it says itself which rooms can be seen from it.

use std::collections::{HashMap, HashSet};

use swtor_world::lighting::RoomPortal;

/// How many doorways away from a room with such a window its own list still
/// decides. The window is seen along the hall that leads to it.
const DOORWAYS_TO_WINDOW: usize = 2;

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
    /// `rooms` gives each room's name, whether it calls itself outdoor and
    /// whether it has a real sun ([`viewer_lighting::has_outdoor_sun`]).
    pub fn new<'a>(
        rooms: impl IntoIterator<Item = (&'a str, bool, bool)>,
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
        for (name, outdoor, sun) in rooms {
            if !outdoor {
                continue;
            }
            let name = name.to_ascii_lowercase();
            // Without a list and a doorway nothing says what is seen from it,
            // so everything is.
            let told = doorways.contains_key(&name) || lists.contains_key(&name);
            if sun || !told {
                out.outdoor.insert(name);
            } else {
                out.windowed.insert(name);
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
            ("Bridge", true, false),
            ("Hall", false, false),
            ("Hangar", false, false),
            ("space_bridge", true, true),
            ("space_hangar", true, true),
            ("adrift", true, false),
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
