//! What an object of the world asks of its user, and what using it does.
//!
//! A `plc.` record says from how far the object can be used, which level and
//! side its user needs, which codex entry it gives and which state it goes
//! to. The `dyn.` record it shows lists transitions. Each transition names a
//! start state, an end state and an event of one script. That event plays the
//! change (a sound, an effect, an animation) and then sets the end state
//! itself.

use std::collections::HashMap;

use fmt_swtor::gom::fields::{Fields, Value};
use swtor_combat_data::conditions::faction_id;
use swtor_world::catalog::{field, object_field, rows};
use swtor_world::spawners::GR2_TO_METRES;

use super::{PlaceableMeta, non_empty_text, non_neg_u64, state_is_closed_for};

const PLC_USE_DISTANCE: u64 = 0x4000_0008_7545_c31c;
const PLC_REQUIRED_LEVEL: u64 = 0x4000_0049_88ce_4520;
const PLC_FACTION: u64 = 0x4000_000d_429f_fe87;
const PLC_INSTIGATOR_ONLY: u64 = 0x4000_0004_072e_e197;
const PLC_CODEX: u64 = 0x4000_000a_2d7b_8797;
const PLC_PARTIAL_LOOT_TIME: u64 = 0x4000_0008_7e50_8067;
const PLC_LOOT_STATE: u64 = 0x4000_0004_d5a1_3910;
const DYN_TRANSITIONS: u64 = 0x4000_0004_a5db_4db3;
const TRANSITION_START: u64 = 0x4000_0004_a5db_4db0;
const TRANSITION_END: u64 = 0x4000_0004_a5db_4db1;
const TRANSITION_HOOK: u64 = 0x4000_0004_a5db_4db4;
const DYN_TRANSITION_SCRIPT: u64 = 0x4000_000a_4fa1_4a22;

/// The two values of `dynStateToDoorEnum` that records use.
const DOOR_CLOSED: i64 = 2;
const DOOR_OPEN: i64 = 3;

/// The shortest reach an object is given, in metres (estimate). A few records
/// ask for 35 cm, which is less than the player's own body keeps from a wall.
const SHORTEST_REACH_M: f32 = 1.0;

/// The use rules of one `plc.` record.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UseRules {
    /// From how far the object can be used, in metres. `None` when the record
    /// gives no distance.
    pub reach_m: Option<f32>,
    pub required_level: Option<i64>,
    /// The id of the faction that may use the object.
    pub faction: Option<i64>,
    /// Only the player who started the encounter or mission may use it.
    pub instigator_only: bool,
    pub codex_id: Option<u64>,
    /// The codex entry's record name, filled by [`PlaceableMeta::name_records`].
    pub codex: Option<String>,
    /// How long an opened container with something left in it stays.
    pub partial_loot_ms: Option<u64>,
    /// The state a container shows while it is being looted.
    pub loot_state: Option<String>,
}

/// Who wants to use an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct User {
    pub level: i64,
    /// `None` while the player's side is not known.
    pub republic: Option<bool>,
    /// Whether this player started what the object belongs to.
    pub instigator: bool,
}

/// Why a player may not use an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Level(i64),
    /// The object belongs to the Republic (`true`) or the Empire (`false`).
    OtherSide(bool),
    NotInstigator,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Level(level) => write!(f, "You must be level {level} to use this."),
            Self::OtherSide(true) => write!(f, "Only the Republic can use this."),
            Self::OtherSide(false) => write!(f, "Only the Empire can use this."),
            Self::NotInstigator => write!(f, "Only the player who started this can use it."),
        }
    }
}

/// Reads the use rules of a `plc.` record.
pub fn read_use_rules(record: &Fields) -> UseRules {
    let whole = |id| match field(record, id) {
        Some(Value::Int(v) | Value::Enum(v)) => Some(*v),
        _ => None,
    };
    UseRules {
        reach_m: match field(record, PLC_USE_DISTANCE) {
            Some(Value::Float(units)) if units.is_finite() && *units > 0.0 => {
                Some((*units * GR2_TO_METRES).max(SHORTEST_REACH_M))
            }
            _ => None,
        },
        required_level: whole(PLC_REQUIRED_LEVEL).filter(|&level| level > 0),
        faction: whole(PLC_FACTION).filter(|&id| id != 0),
        instigator_only: matches!(field(record, PLC_INSTIGATOR_ONLY), Some(Value::Bool(true))),
        codex_id: match field(record, PLC_CODEX) {
            Some(Value::Ref(id)) if *id != 0 => Some(*id),
            _ => None,
        },
        codex: None,
        partial_loot_ms: field(record, PLC_PARTIAL_LOOT_TIME)
            .and_then(non_neg_u64)
            .filter(|&ms| ms > 0),
        loot_state: non_empty_text(field(record, PLC_LOOT_STATE)),
    }
}

impl UseRules {
    /// Whether `user` may use the object, and why not. The neutral and
    /// friendly factions are open to both sides.
    pub fn may_use(&self, user: User) -> Result<(), Refusal> {
        if let Some(level) = self.required_level
            && user.level < level
        {
            return Err(Refusal::Level(level));
        }
        if let Some(republic) = user.republic
            && self.faction == Some(faction_id(!republic))
        {
            return Err(Refusal::OtherSide(!republic));
        }
        if self.instigator_only && !user.instigator {
            return Err(Refusal::NotInstigator);
        }
        Ok(())
    }
}

/// One row of a `dyn.` record's transitions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition {
    pub from: String,
    pub to: String,
    /// The event of the transition script that plays the change.
    pub hook: Option<String>,
    /// What that event does, filled by [`Transitions::read_events`]. `None`
    /// when the script has no such event.
    pub event: Option<HookEvent>,
}

/// What the event of a transition does to its own object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HookEvent {
    /// The event has an action that sets a state on its own object. The action
    /// can stand behind a condition, so it may still not run.
    pub sets_state: bool,
    /// When the last of those actions runs, in milliseconds after the event.
    pub last_ms: u64,
}

/// A change's event, and what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hook<'a> {
    pub script: &'a str,
    pub event: &'a str,
    pub does: HookEvent,
}

/// A `dyn.` record's transitions and the script that plays them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Transitions {
    pub script_id: Option<u64>,
    /// The script's record name, filled by [`PlaceableMeta::name_records`].
    pub script: Option<String>,
    pub rows: Vec<Transition>,
}

/// Reads the transitions of a `dyn.` record.
pub fn read_transitions(dynamic: &Fields) -> Transitions {
    let rows = field(dynamic, DYN_TRANSITIONS)
        .map(rows)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|row| {
            Some(Transition {
                from: non_empty_text(object_field(row, TRANSITION_START))?,
                to: non_empty_text(object_field(row, TRANSITION_END))?,
                // The record writes the arrow of `Closed->Open` escaped, and
                // the script's event name carries the same text.
                hook: non_empty_text(object_field(row, TRANSITION_HOOK)),
                event: None,
            })
        })
        .collect();
    Transitions {
        script_id: match field(dynamic, DYN_TRANSITION_SCRIPT) {
            Some(Value::Ref(id)) if *id != 0 => Some(*id),
            _ => None,
        },
        script: None,
        rows,
    }
}

impl Transitions {
    /// Looks up each row's event in the transition script.
    pub fn read_events(&mut self, script: &crate::hydra::Script) {
        for row in &mut self.rows {
            row.event = row
                .hook
                .as_deref()
                .and_then(|hook| script.event_named(hook.trim()))
                .map(read_hook_event);
        }
    }

    /// The event that plays the change from one state to another. `None` means
    /// nothing is played and the state is simply set.
    pub fn hook(&self, from: Option<&str>, to: &str) -> Option<Hook<'_>> {
        let from = from?;
        let row = self
            .rows
            .iter()
            .find(|row| same_state(&row.from, from) && same_state(&row.to, to))?;
        Some(Hook {
            script: self.script.as_deref()?,
            event: row.hook.as_deref()?,
            does: row.event?,
        })
    }
}

/// Whether an action sets a state of a `dyn.` object.
fn is_state_action(name: &str) -> bool {
    [
        "Set State",
        "Set Dynamic Placeable State",
        "Transition to State",
    ]
    .iter()
    .any(|known| name.trim().eq_ignore_ascii_case(known))
}

fn read_hook_event(event: &crate::hydra::Event) -> HookEvent {
    let mut does = HookEvent::default();
    for block in event.groups.iter().flat_map(|group| &group.action_blocks) {
        let mut at_s = block.action_time.max(0.0);
        for action in block.actions.iter().filter(|action| !action.ignored) {
            if action.name.trim().eq_ignore_ascii_case("Wait") {
                at_s += action.arg.trim().parse::<f32>().unwrap_or(0.0).max(0.0);
            }
            // The object itself is named by a key and not by a toolbox entry.
            let own = action.subject.is_none()
                && action
                    .subject_key
                    .and_then(crate::hydra::builtin_actor_name)
                    .is_some_and(|name| matches!(name, "OBJECT SELF" | "SELF"));
            if own && is_state_action(&action.name) && !action.arg.trim().is_empty() {
                does.sets_state = true;
                does.last_ms = does.last_ms.max((at_s * 1000.0) as u64);
            }
        }
    }
    does
}

/// How an object is used, as far as its state goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsedAs {
    Door,
    Container,
    Object,
}

impl PlaceableMeta {
    /// Fills in the names of the records this one points to. `name_of` gives
    /// a record's name by its id.
    pub fn name_records(&mut self, name_of: &mut dyn FnMut(u64) -> Option<String>) {
        self.rules.codex = self.rules.codex_id.and_then(&mut *name_of);
        self.transitions.script = self.transitions.script_id.and_then(name_of);
    }

    /// Whether a door of this record is closed in `state`. The record's own
    /// table decides; the state's name decides where the table is silent.
    pub fn closed_in(&self, record: &str, state: &str) -> Option<bool> {
        match self.door_states.get(&state.trim().to_ascii_lowercase()) {
            Some(&DOOR_CLOSED) => Some(true),
            Some(&DOOR_OPEN) => Some(false),
            _ => state_is_closed_for(record, state),
        }
    }

    /// Whether the object can be used in `state`. `None` leaves it to the
    /// caller. A record lists only the states that can be used, so a state it
    /// leaves out cannot be. 648 records leave out their own start state, and
    /// those are not judged there. A container being looted is closed to other
    /// players, but the one who opened it can look inside again.
    pub fn usable_in(&self, state: &str) -> Option<bool> {
        let is = |name: &Option<String>| name.as_deref().is_some_and(|s| same_state(s, state));
        if is(&self.rules.loot_state) && !is(&self.end_state) {
            return Some(true);
        }
        let key = state.trim().to_ascii_lowercase();
        self.usable_states
            .get(&key)
            .or_else(|| self.scannable_states.get(&key))
            .copied()
            .or_else(|| (!self.usable_states.is_empty() && !is(&self.start_state)).then_some(false))
    }

    /// Whether the record says if the object can be used in `state`.
    pub fn lists_state(&self, state: &str) -> bool {
        let key = state.trim().to_ascii_lowercase();
        self.usable_states.contains_key(&key) || self.scannable_states.contains_key(&key)
    }

    /// The state the object goes to once it was used, or `None` when it stays
    /// as it is. A door goes to its other side. A container is looted first.
    pub fn state_after_use(
        &self,
        record: &str,
        used_as: UsedAs,
        current: Option<&str>,
    ) -> Option<String> {
        let to = match used_as {
            UsedAs::Door => {
                let close = !self.closed_in(record, current?)?;
                self.door_state(record, current, close)?
            }
            UsedAs::Container => self
                .rules
                .loot_state
                .as_ref()
                .or(self.end_state.as_ref())?
                .clone(),
            // Its script sets a state of its own, so that one counts.
            UsedAs::Object if self.script_sets_state => return None,
            UsedAs::Object => self.end_state.clone()?,
        };
        (!current.is_some_and(|c| same_state(c, &to))).then_some(to)
    }

    fn door_state(&self, record: &str, current: Option<&str>, close: bool) -> Option<String> {
        let fits = |state: &str| self.closed_in(record, state) == Some(close);
        self.end_state
            .iter()
            .chain(self.start_state.iter())
            .find(|state| fits(state))
            .cloned()
            .or_else(|| {
                self.transitions
                    .rows
                    .iter()
                    .find(|row| current.is_some_and(|c| same_state(&row.from, c)) && fits(&row.to))
                    .map(|row| row.to.clone())
            })
    }
}

/// Whether an object's own script changes the state of that same object when
/// it is used.
pub fn script_sets_own_state(record: &str, script: &crate::hydra::Script) -> bool {
    script.event_named("On Use").is_some_and(|event| {
        event
            .groups
            .iter()
            .flat_map(|group| &group.actions)
            .any(|action| {
                let name = action.name.trim();
                let own = match &action.subject {
                    Some(subject) => subject.name.trim().eq_ignore_ascii_case(record),
                    None => action
                        .subject_key
                        .is_none_or(|key| key == crate::hydra::ACTOR_OBJECT_SELF),
                };
                !action.ignored
                    && own
                    && (name.eq_ignore_ascii_case("Transition to State")
                        || name.eq_ignore_ascii_case("Set Dynamic Placeable State"))
            })
    })
}

fn same_state(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// The key one placed object's own state is stored under. Several objects can
/// share a record, and using one leaves the others as they are.
pub fn object_key(record: &str, id: u64) -> String {
    format!("{record}#{id}")
}

/// Whether `key` belongs to one placed object of `record`.
pub fn is_object_of(key: &str, record: &str) -> bool {
    key.strip_prefix(record)
        .is_some_and(|rest| rest.starts_with('#'))
}

/// The state set for an object: its own, or the one all objects of its record
/// were given.
pub fn object_state<'a>(
    states: &'a HashMap<String, String>,
    record: &str,
    id: Option<u64>,
) -> Option<&'a String> {
    id.and_then(|id| states.get(&object_key(record, id)))
        .or_else(|| states.get(record))
}

#[cfg(test)]
mod tests;
