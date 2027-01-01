//! When a usable object glows blue.
//!
//! SWTOR lays a soft blue light over an object the player has a reason to
//! use. The record decides whether the object can glow at all. Each row of a
//! `dyn.` record also says in which states its own model takes part, so the
//! screen of a console can glow while the wall around it does not.

use std::collections::{HashMap, HashSet};

use fmt_swtor::gom::fields::{Fields, Value};
use swtor_world::catalog::{as_text, field, object_field, rows};

use super::rigs::{self, STATE_FLAGS};
use super::{DYN_OBJECT_LIST, DYN_OBJECT_STATES, PLC_CATEGORY, piece_states};

/// Keeps the object from glowing (`plcTemplateNoGlow`).
const PLC_NO_GLOW: u64 = 0x4000_000b_0be2_a617;
/// The bit of `plcPropState` that says everyone can use the object at any
/// time, such as a mailbox.
const ALWAYS_USABLE: i64 = 4;
/// The bit of a state's number that says the model glows in that state while
/// the object can be used.
const FLASHES: i64 = 64;

/// What a `plc.` record and its `dyn.` record say about the glow.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlowRules {
    pub never: bool,
    pub always_usable: bool,
    /// The states each piece glows in, both in lower case. `None` for an
    /// object that is a single model, which glows as a whole.
    pub pieces: Option<HashMap<String, HashSet<String>>>,
}

/// What the player has to do with an object at the moment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Interest {
    /// The player can use it now.
    pub usable: bool,
    /// A mission's current task is to use it.
    pub mission: bool,
    /// It has a mission to offer.
    pub offers: bool,
    /// It holds something to take.
    pub loot: bool,
    /// It gives a codex entry the character does not have.
    pub codex: bool,
    /// A conversation is open.
    pub talking: bool,
}

impl GlowRules {
    pub(super) fn read(record: &Fields, dynamic: Option<&Fields>) -> Self {
        let number = match field(record, PLC_CATEGORY) {
            Some(Value::Int(n) | Value::Enum(n)) => *n,
            _ => 0,
        };
        Self {
            never: matches!(field(record, PLC_NO_GLOW), Some(Value::Bool(true))),
            always_usable: number & ALWAYS_USABLE != 0,
            pieces: dynamic.map(pieces),
        }
    }

    /// Whether the object glows by itself, without the mouse over it.
    pub fn pulses(&self, now: Interest) -> bool {
        !self.never
            && !now.talking
            && (self.always_usable
                || now.offers
                || (now.usable && (now.mission || now.loot || now.codex)))
    }

    /// Whether the piece called `piece` takes part in the glow in `state`.
    pub fn piece_glows(&self, piece: &str, state: Option<&str>) -> bool {
        let Some(pieces) = &self.pieces else {
            return true;
        };
        let Some(states) = pieces.get(&piece.to_ascii_lowercase()) else {
            return false;
        };
        state.is_some_and(|state| states.contains(&state.trim().to_ascii_lowercase()))
    }

    /// Whether the piece called `piece` takes part in the glow in any state.
    pub fn piece_can_glow(&self, piece: &str) -> bool {
        self.pieces
            .as_ref()
            .is_none_or(|pieces| pieces.contains_key(&piece.to_ascii_lowercase()))
    }
}

/// The pieces of a `dyn.` record that glow in some state, by the names
/// [`piece_states`] gives them. Each pose of a rig is a piece of its own.
fn pieces(dynamic: &Fields) -> HashMap<String, HashSet<String>> {
    let mut out: HashMap<String, HashSet<String>> = HashMap::new();
    let Some(list) = field(dynamic, DYN_OBJECT_LIST) else {
        return out;
    };
    for (object, row) in rows(list).into_iter().zip(piece_states(dynamic)) {
        let Some(name) = row.visual else {
            continue;
        };
        let Some(Value::Map(entries)) = object_field(object, DYN_OBJECT_STATES) else {
            continue;
        };
        let states: HashSet<String> = entries
            .iter()
            .filter(|(_, entry)| {
                matches!(
                    object_field(entry, STATE_FLAGS),
                    Some(Value::Int(n) | Value::Enum(n)) if n & FLASHES != 0
                )
            })
            .filter_map(|(state, _)| Some(as_text(state)?.trim().to_ascii_lowercase()))
            .collect();
        if states.is_empty() {
            continue;
        }
        if rigs::is_rig(name.split('#').next().unwrap_or(&name)) {
            for pose in rigs::poses(object) {
                out.entry(rigs::piece_name(&name, &pose.pose).to_ascii_lowercase())
                    .or_default()
                    .extend(states.iter().cloned());
            }
        }
        out.entry(name.to_ascii_lowercase())
            .or_default()
            .extend(states);
    }
    out
}

#[cfg(test)]
mod tests {
    use fmt_swtor::gom::fields::Field;

    use super::super::DYN_VISUAL;
    use super::*;

    fn object(pairs: Vec<(u64, Value)>) -> Vec<Field> {
        pairs
            .into_iter()
            .map(|(id, value)| Field { id, kind: 0, value })
            .collect()
    }

    fn fields(pairs: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: object(pairs),
        }
    }

    fn row(visual: &str, states: &[(&str, i64)]) -> Value {
        let states = states
            .iter()
            .map(|(name, flags)| {
                (
                    Value::Str((*name).into()),
                    Value::Object(object(vec![(STATE_FLAGS, Value::Int(*flags))])),
                )
            })
            .collect();
        Value::Object(object(vec![
            (DYN_VISUAL, Value::Str(visual.into())),
            (DYN_OBJECT_STATES, Value::Map(states)),
        ]))
    }

    const MISSION: Interest = Interest {
        usable: true,
        mission: true,
        offers: false,
        loot: false,
        codex: false,
        talking: false,
    };

    #[test]
    fn an_object_glows_only_with_a_reason_to_use_it() {
        let rules = GlowRules::default();
        assert!(rules.pulses(MISSION));
        let usable = Interest {
            usable: true,
            ..Default::default()
        };
        assert!(!rules.pulses(usable));
        assert!(rules.pulses(Interest {
            loot: true,
            ..usable
        }));
        assert!(rules.pulses(Interest {
            codex: true,
            ..usable
        }));
        assert!(!rules.pulses(Interest {
            usable: false,
            ..MISSION
        }));
        assert!(!rules.pulses(Interest {
            talking: true,
            ..MISSION
        }));
        // A mission to give needs no other reason.
        assert!(rules.pulses(Interest {
            offers: true,
            ..Default::default()
        }));
    }

    #[test]
    fn a_record_can_keep_an_object_dark_or_always_lit() {
        let mailbox = GlowRules::read(
            &fields(vec![
                (PLC_NO_GLOW, Value::Bool(true)),
                (PLC_CATEGORY, Value::Int(7)),
            ]),
            None,
        );
        assert!(mailbox.always_usable);
        assert!(!mailbox.pulses(MISSION));
        let station = GlowRules::read(&fields(vec![(PLC_CATEGORY, Value::Int(7))]), None);
        assert!(station.pulses(Interest::default()));
        let plain = GlowRules::read(&fields(vec![(PLC_CATEGORY, Value::Int(3))]), None);
        assert!(!plain.pulses(Interest::default()));
    }

    #[test]
    fn a_model_glows_only_in_the_states_that_say_so() {
        let list = Value::List(vec![
            row("/art/desk.gr2", &[("Off", 3), ("On", 3)]),
            row("/art/screen.gr2", &[("Off", 3), ("On", 71)]),
            row("/art/screen.gr2", &[("Off", 71)]),
            row("/art/arm.mag", &[("On", 71)]),
        ]);
        let dynamic = fields(vec![(DYN_OBJECT_LIST, list)]);
        let rules = GlowRules::read(&fields(vec![]), Some(&dynamic));
        assert!(rules.piece_glows("/art/Screen.gr2", Some("On")));
        assert!(!rules.piece_glows("/art/screen.gr2", Some("Off")));
        assert!(rules.piece_glows("/art/screen.gr2#2", Some("off")));
        assert!(!rules.piece_glows("/art/screen.gr2", None));
        assert!(!rules.piece_can_glow("/art/desk.gr2"));
        assert!(rules.piece_glows("/art/arm.mag@state:on", Some("On")));
        // An object that is one model glows as a whole.
        assert!(GlowRules::default().piece_glows("/art/beacon.gr2", None));
    }

    /// Objects of the game itself: two panels of the Esseles and a healing
    /// station glow, a mailbox and a crate of Tython do not.
    #[test]
    fn live_objects_glow_as_their_records_say() {
        use swtor_world::catalog::{InstallSource, PrototypeCatalog, PrototypeSource};
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let catalog = PrototypeCatalog::new(&install);
        let source = InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let read = |name: &str| {
            let meta = super::super::placeable_meta(&source, &source.fields_by_name(name).unwrap());
            let state = meta.start_state.clone();
            let lit = meta
                .piece_states
                .iter()
                .filter_map(|p| p.visual.as_deref())
                .filter(|p| meta.glow.piece_glows(p, state.as_deref()))
                .count();
            (meta.glow, lit)
        };
        let esseles = "plc.location.flashpoint.republic.act_one.capital.event";
        let (console, lit) = read(&format!("{esseles}.rep_engineering.comm_console"));
        assert!(console.pulses(MISSION) && !console.pulses(Interest::default()));
        assert!(lit > 0);
        let (override_panel, lit) = read(&format!("{esseles}.rep_bridge_hub.door_override"));
        assert!(override_panel.pulses(MISSION) && lit > 0);
        let (station, lit) = read("plc.generic.flashpoint.healing_station_emergency");
        assert!(station.pulses(Interest::default()) && lit > 0);
        let (mailbox, _) = read("plc.location.tython.mailbox.mailbox");
        assert!(!mailbox.pulses(MISSION));
        let (_, lit) = read("plc.location.tython.world.early_lessons.flesh_raider_supplies");
        // Of its ten models only one heap of junk glows.
        assert_eq!(lit, 1);
        let (beacon, _) = read("plc.location.tython.world.early_lessons.signal_beacon");
        assert!(beacon.pieces.is_none() && beacon.pulses(MISSION));
    }
}
