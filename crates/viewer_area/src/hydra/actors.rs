//! Actor selector resolution and per-actor/world Hydra state registries.
//!
//! Resolves built-in Hydra actor selectors (`SELF`, `OBJECT SELF`, `INSTIGATOR`,
//! `INSTIGATOR GROUP`, `INSTIGATOR OWNER`, `INSTIGATOR COMPANION`, `PHASE OWNER`,
//! `PHASE OWNER GROUP`, `PHASE OCCUPANTS`, `EFFECT TARGET`, `CURRENT`) and
//! maintains runtime state for actor tags, states, morphs, trigger memberships,
//! encounters, contacts, and player progression flags.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use super::queues::ActorContext;

/// Canonical identifier for the solo local player when an actor selector
/// resolves to the player and no explicit FQN was supplied.
pub const PLAYER_ACTOR: &str = "player";

/// Parsed Hydra actor selector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActorSelector {
    SelfActor,
    ObjectSelf,
    Instigator,
    InstigatorGroup,
    InstigatorOwner,
    InstigatorCompanion,
    PhaseOwner,
    PhaseOwnerGroup,
    PhaseOccupants,
    EffectTarget,
    Current,
    Raid,
    Named(String),
}

impl ActorSelector {
    /// Parses a raw subject/target string into a typed [`ActorSelector`].
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("<none>") {
            return None;
        }
        let upper = trimmed.to_ascii_uppercase();
        Some(match upper.as_str() {
            "SELF" => Self::SelfActor,
            "OBJECT SELF" | "OBJECT_SELF" => Self::ObjectSelf,
            "INSTIGATOR" => Self::Instigator,
            "INSTIGATOR GROUP" | "INSTIGATOR_GROUP" => Self::InstigatorGroup,
            "INSTIGATOR OWNER" | "INSTIGATOR_OWNER" => Self::InstigatorOwner,
            "INSTIGATOR COMPANION" | "INSTIGATOR_COMPANION" => Self::InstigatorCompanion,
            "PHASE OWNER" | "PHASE_OWNER" => Self::PhaseOwner,
            "PHASE OWNER GROUP" | "PHASE_OWNER_GROUP" => Self::PhaseOwnerGroup,
            "PHASE OCCUPANTS" | "PHASE_OCCUPANTS" => Self::PhaseOccupants,
            "EFFECT TARGET" | "EFFECT_TARGET" => Self::EffectTarget,
            "CURRENT" => Self::Current,
            "RAID" => Self::Raid,
            _ => Self::Named(trimmed.to_string()),
        })
    }

    /// Resolves this selector against `ctx` and `thread_target` into a concrete
    /// actor identifier (or `PLAYER_ACTOR` for solo-player group/phase selectors).
    pub fn resolve(&self, ctx: &ActorContext, thread_target: Option<&str>) -> Option<String> {
        match self {
            Self::SelfActor => ctx.self_actor.clone().or_else(|| ctx.object_self.clone()),
            Self::ObjectSelf => ctx.object_self.clone().or_else(|| ctx.self_actor.clone()),
            Self::Instigator => ctx
                .instigator
                .clone()
                .or_else(|| Some(PLAYER_ACTOR.to_string())),
            Self::InstigatorGroup => ctx
                .instigator
                .clone()
                .or_else(|| Some(PLAYER_ACTOR.to_string())),
            // OpenHero is played alone, so whatever no script gave another
            // owner belongs to the player.
            Self::InstigatorOwner => Some(
                ctx.instigator
                    .as_deref()
                    .and_then(actor_owner)
                    .unwrap_or_else(|| PLAYER_ACTOR.to_string()),
            ),
            Self::InstigatorCompanion => Some("companion".to_string()),
            Self::PhaseOwner | Self::PhaseOwnerGroup | Self::PhaseOccupants => ctx
                .phase_owner
                .clone()
                .or_else(|| ctx.instigator.clone())
                .or_else(|| Some(PLAYER_ACTOR.to_string())),
            Self::EffectTarget => ctx
                .effect_target
                .clone()
                .or_else(|| thread_target.map(str::to_string))
                .or_else(|| ctx.current.clone()),
            Self::Current => thread_target
                .map(str::to_string)
                .or_else(|| ctx.current.clone())
                .or_else(|| ctx.self_actor.clone()),
            Self::Raid => ctx
                .instigator
                .clone()
                .or_else(|| Some(PLAYER_ACTOR.to_string())),
            Self::Named(name) => Some(name.clone()),
        }
    }
}

/// Resolves an optional raw actor selector string against `ctx` and `thread_target`.
pub fn resolve_actor(
    raw: Option<&str>,
    ctx: &ActorContext,
    thread_target: Option<&str>,
) -> Option<String> {
    let selector = ActorSelector::parse(raw?)?;
    selector.resolve(ctx, thread_target)
}

/// Resolves an actor from an optional toolbox name or a built-in FNV-1a-64 key
/// (`Action::subject_key` / `Condition::subject_key`). In the script of one
/// placed character, a word without an actor means that character.
pub fn resolve_actor_with_key(
    raw: Option<&str>,
    subject_key: Option<i64>,
    ctx: &ActorContext,
    thread_target: Option<&str>,
) -> Option<String> {
    if let Some(resolved) = resolve_actor(raw, ctx, thread_target) {
        return Some(resolved);
    }
    match subject_key.and_then(swtor_story::hydra::builtin_actor_name) {
        Some(builtin) => resolve_actor(Some(builtin), ctx, thread_target),
        None => ctx.self_actor.clone().filter(|me| is_one_character(me)),
    }
}

/// Returns true when `actor` refers to the local player.
pub fn is_player_actor(actor: Option<&str>) -> bool {
    match actor.map(str::trim) {
        None | Some("") => true,
        Some(a) => {
            a.eq_ignore_ascii_case(PLAYER_ACTOR)
                || a.eq_ignore_ascii_case("INSTIGATOR")
                || a.eq_ignore_ascii_case("PHASE OWNER")
                || a.eq_ignore_ascii_case("INSTIGATOR GROUP")
                || a.eq_ignore_ascii_case("PHASE OWNER GROUP")
        }
    }
}

/// The record of an actor. The name of one placed copy is its record, `#` and
/// what tells it apart, which is its place for a character
/// ([`swtor_story::phases::copy_key`]) and its number for an object.
pub fn record_of(actor: &str) -> &str {
    actor.split_once('#').map_or(actor, |(record, _)| record)
}

/// Whether `actor` is the name of one placed character.
pub fn is_one_character(actor: &str) -> bool {
    actor
        .split_once('#')
        .is_some_and(|(_, place)| place.contains(','))
}

/// Matches a full FQN or its dot-separated tail segment case-insensitively.
/// The name of one placed copy matches its record, and no other copy.
pub fn target_matches(candidate: &str, needle: &str) -> bool {
    let (candidate, needle) = match (candidate.contains('#'), needle.contains('#')) {
        (true, true) => return candidate.eq_ignore_ascii_case(needle),
        _ => (record_of(candidate), record_of(needle)),
    };
    if candidate.is_empty() || needle.is_empty() {
        return false;
    }
    candidate.eq_ignore_ascii_case(needle)
        || candidate
            .rsplit('.')
            .next()
            .is_some_and(|tail| tail.eq_ignore_ascii_case(needle))
        || needle
            .rsplit('.')
            .next()
            .is_some_and(|tail| candidate.eq_ignore_ascii_case(tail))
}

/// Companion/alliance contact state tracked by Hydra `Contact *` commands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContactState {
    pub status: String,
    pub influence: i64,
    pub role: String,
}

/// Phase/instance difficulty mode (1 = Story, 2 = Veteran/Hard, 3 = Master/Nightmare).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(dead_code)]
pub enum PhaseDifficulty {
    #[default]
    Story = 1,
    Veteran = 2,
    Nightmare = 3,
}

/// Runtime registries for Hydra actor state and world flags.
#[derive(Default, Clone)]
struct HydraWorldState {
    /// Actor (lowercase) -> set of active tags (lowercase).
    actor_tags: HashMap<String, HashSet<String>>,
    /// Actor (lowercase) -> current state string.
    actor_states: HashMap<String, String>,
    /// Actor (lowercase) -> active morph FQN.
    actor_morphs: HashMap<String, String>,
    /// Trigger script FQN (lowercase) -> set of actors (lowercase) currently inside.
    trigger_members: HashMap<String, HashSet<String>>,
    /// Cleared encounters (lowercase FQN or name).
    cleared_encounters: HashSet<String>,
    /// Actor (lowercase) -> faction override string.
    actor_factions: HashMap<String, String>,
    /// Named contacts (lowercase) -> contact state.
    contacts: HashMap<String, ContactState>,
    /// Actor (lowercase) -> the owner a script gave it.
    actor_owners: HashMap<String, String>,
    /// The names each character who fights goes by (lowercase), by its unit.
    fighting: HashMap<u32, Vec<String>>,
    /// Quick travel forbidden flag in current area/phase.
    quick_travel_forbidden: bool,
    /// Current phase difficulty mode.
    difficulty: PhaseDifficulty,
}

static WORLD_STATE: OnceLock<Mutex<HydraWorldState>> = OnceLock::new();

fn state() -> &'static Mutex<HydraWorldState> {
    WORLD_STATE.get_or_init(|| Mutex::new(HydraWorldState::default()))
}

fn norm(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

/// What `map` holds for `actor`. What a script gave a whole record holds for
/// each placed copy of it too.
fn of_actor<'a, V>(map: &'a HashMap<String, V>, actor: &str) -> Option<&'a V> {
    map.get(actor).or_else(|| map.get(record_of(actor)))
}

/// Notes that the character with the number `unit` fights. `names` are the
/// names that scripts can mean it by.
pub fn set_fighting(unit: u32, names: impl IntoIterator<Item = String>) {
    if let Ok(mut s) = state().lock() {
        s.fighting
            .insert(unit, names.into_iter().map(|n| norm(&n)).collect());
    }
}

/// Notes that the character with the number `unit` no longer fights.
pub fn stop_fighting(unit: u32) {
    if let Ok(mut s) = state().lock() {
        s.fighting.remove(&unit);
    }
}

/// Whether the character `actor` fights. A record stands for all of its
/// copies, and one of them is enough.
pub fn is_fighting(actor: &str) -> bool {
    state().lock().is_ok_and(|s| {
        s.fighting
            .values()
            .flatten()
            .any(|name| target_matches(name, actor))
    })
}

/// Clears per-area runtime state (trigger memberships, cleared encounters,
/// non-player actor tags/states/morphs, quick-travel forbid flag).
pub fn clear_area_registries() {
    if let Ok(mut s) = state().lock() {
        s.trigger_members.clear();
        s.cleared_encounters.clear();
        s.actor_states.clear();
        s.actor_factions.clear();
        s.actor_owners.clear();
        s.fighting.clear();
        s.quick_travel_forbidden = false;
        let player_key = norm(PLAYER_ACTOR);
        s.actor_tags.retain(|k, _| k == &player_key);
        s.actor_morphs.retain(|k, _| k == &player_key);
    }
}

/// A copy of what scripts have told the registries.
pub struct KeptActors(HydraWorldState);

impl KeptActors {
    /// Copies the registries as they are now.
    pub fn now() -> Self {
        Self(state().lock().map(|s| s.clone()).unwrap_or_default())
    }

    /// Puts the registries back as they were. Who stands in which volume and
    /// who fights is left as it is, and an encounter cleared since stays
    /// cleared, because none of that is a script's doing.
    pub fn put_back(self) {
        if let Ok(mut s) = state().lock() {
            let now = std::mem::replace(&mut *s, self.0);
            s.trigger_members = now.trigger_members;
            s.cleared_encounters.extend(now.cleared_encounters);
            s.fighting = now.fighting;
        }
    }
}

/// Resets all registries (used in tests).
#[cfg(test)]
pub fn clear_all_registries() {
    if let Ok(mut s) = state().lock() {
        *s = HydraWorldState::default();
    }
}

#[allow(dead_code)]
pub fn set_actor_tag(actor: &str, tag: &str, present: bool) {
    let actor_key = norm(if actor.trim().is_empty() {
        PLAYER_ACTOR
    } else {
        actor
    });
    let tag_key = norm(tag);
    if tag_key.is_empty() {
        return;
    }
    if let Ok(mut s) = state().lock() {
        let entry = s.actor_tags.entry(actor_key).or_default();
        if present {
            entry.insert(tag_key);
        } else {
            entry.remove(&tag_key);
        }
    }
}

pub fn has_actor_tag(actor: &str, tag: &str) -> bool {
    let actor_key = norm(if actor.trim().is_empty() {
        PLAYER_ACTOR
    } else {
        actor
    });
    let tag_key = norm(tag);
    if tag_key.is_empty() {
        return false;
    }
    state()
        .lock()
        .ok()
        .and_then(|s| {
            let held = |tags: &HashSet<String>| {
                tags.contains(&tag_key) || tags.iter().any(|t| target_matches(t, &tag_key))
            };
            if actor_key.contains('#') {
                return of_actor(&s.actor_tags, &actor_key).map(held);
            }
            // A record has the tag when one of its copies has it.
            Some(
                s.actor_tags
                    .iter()
                    .any(|(actor, tags)| record_of(actor) == actor_key && held(tags)),
            )
        })
        .unwrap_or(false)
}

pub fn set_actor_state(actor: &str, new_state: &str) {
    let actor_key = norm(actor);
    let val = new_state.trim();
    if actor_key.is_empty() || val.is_empty() {
        return;
    }
    if let Ok(mut s) = state().lock() {
        s.actor_states.insert(actor_key, val.to_string());
    }
}

pub fn actor_state(actor: &str) -> Option<String> {
    let actor_key = norm(actor);
    state()
        .lock()
        .ok()
        .and_then(|s| of_actor(&s.actor_states, &actor_key).cloned())
}

pub fn set_actor_morph(actor: &str, morph: Option<&str>) {
    let actor_key = norm(if actor.trim().is_empty() {
        PLAYER_ACTOR
    } else {
        actor
    });
    if let Ok(mut s) = state().lock() {
        match morph.map(str::trim).filter(|m| !m.is_empty()) {
            Some(m) => {
                s.actor_morphs.insert(actor_key, m.to_string());
            }
            None => {
                s.actor_morphs.remove(&actor_key);
            }
        }
    }
}

pub fn is_actor_morphed(actor: &str, expected_morph: Option<&str>) -> bool {
    let actor_key = norm(if actor.trim().is_empty() {
        PLAYER_ACTOR
    } else {
        actor
    });
    let expected = expected_morph.map(str::trim).filter(|m| !m.is_empty());
    let Ok(s) = state().lock() else {
        return false;
    };
    match of_actor(&s.actor_morphs, &actor_key) {
        None => expected.is_some_and(|v| v.eq_ignore_ascii_case("false") || v == "0"),
        Some(active) => match expected {
            None => true,
            Some(v) if v.eq_ignore_ascii_case("true") || v == "1" => true,
            Some(v) if v.eq_ignore_ascii_case("false") || v == "0" => false,
            Some(v) => target_matches(active, v),
        },
    }
}

pub fn register_trigger_membership(trigger_script: &str, actor: &str, inside: bool) {
    let trig = norm(trigger_script);
    let act = norm(if actor.trim().is_empty() {
        PLAYER_ACTOR
    } else {
        actor
    });
    if trig.is_empty() {
        return;
    }
    if let Ok(mut s) = state().lock() {
        let members = s.trigger_members.entry(trig).or_default();
        if inside {
            members.insert(act);
        } else {
            members.remove(&act);
        }
    }
}

pub fn is_in_trigger(trigger_script: &str, actor: &str) -> bool {
    let trig = norm(trigger_script);
    let act = norm(if actor.trim().is_empty() {
        PLAYER_ACTOR
    } else {
        actor
    });
    state()
        .lock()
        .ok()
        .map(|s| {
            s.trigger_members.iter().any(|(k, members)| {
                (k == &trig || target_matches(k, &trig)) && members.contains(&act)
            })
        })
        .unwrap_or(false)
}

pub fn set_encounter_cleared(encounter: &str, cleared: bool) {
    let key = norm(encounter);
    if key.is_empty() {
        return;
    }
    if let Ok(mut s) = state().lock() {
        if cleared {
            s.cleared_encounters.insert(key);
        } else {
            s.cleared_encounters.remove(&key);
        }
    }
}

pub fn is_encounter_cleared(encounter: &str) -> bool {
    let key = norm(encounter);
    if key.is_empty() {
        return false;
    }
    state()
        .lock()
        .ok()
        .map(|s| {
            s.cleared_encounters
                .iter()
                .any(|e| e == &key || target_matches(e, &key))
        })
        .unwrap_or(false)
}

pub fn set_actor_faction(actor: &str, faction: &str) {
    let actor_key = norm(if actor.trim().is_empty() {
        PLAYER_ACTOR
    } else {
        actor
    });
    let fac = faction.trim();
    if fac.is_empty() {
        return;
    }
    if let Ok(mut s) = state().lock() {
        s.actor_factions.insert(actor_key, fac.to_string());
    }
}

pub fn actor_faction(actor: &str) -> Option<String> {
    let actor_key = norm(if actor.trim().is_empty() {
        PLAYER_ACTOR
    } else {
        actor
    });
    state()
        .lock()
        .ok()
        .and_then(|s| of_actor(&s.actor_factions, &actor_key).cloned())
}

/// Gives `actor` an owner (`Set Owner`, `Set Active and Owned`).
pub fn set_actor_owner(actor: &str, owner: &str) {
    let (actor, owner) = (norm(actor), owner.trim());
    if !actor.is_empty()
        && !owner.is_empty()
        && let Ok(mut s) = state().lock()
    {
        s.actor_owners.insert(actor, owner.to_string());
    }
}

/// The owner a script gave `actor`.
pub fn actor_owner(actor: &str) -> Option<String> {
    of_actor(&state().lock().ok()?.actor_owners, &norm(actor)).cloned()
}

pub fn update_contact(op: &str, contact: &str, arg: &str) {
    let key = norm(contact);
    if key.is_empty() {
        return;
    }
    if let Ok(mut s) = state().lock() {
        let entry = s.contacts.entry(key).or_default();
        match op.trim().to_ascii_lowercase().as_str() {
            "contact add at status" | "contact set status" | "contact revive" => {
                entry.status = arg.trim().to_string();
            }
            "contact modify influence" => {
                if let Ok(delta) = arg.trim().parse::<i64>() {
                    entry.influence += delta;
                }
            }
            "contact set influence level" => {
                if let Ok(lvl) = arg.trim().parse::<i64>() {
                    entry.influence = lvl;
                }
            }
            "contact set role" => {
                entry.role = arg.trim().to_string();
            }
            _ => {}
        }
    }
}

pub fn has_contact(contact: &str) -> bool {
    let key = norm(contact);
    if key.is_empty() {
        return false;
    }
    state()
        .lock()
        .ok()
        .map(|s| {
            s.contacts
                .keys()
                .any(|c| c == &key || target_matches(c, &key))
        })
        .unwrap_or(false)
}

pub fn set_quick_travel_forbidden(forbid: bool) {
    if let Ok(mut s) = state().lock() {
        s.quick_travel_forbidden = forbid;
    }
}

#[allow(dead_code)]
pub fn is_quick_travel_forbidden() -> bool {
    state()
        .lock()
        .map(|s| s.quick_travel_forbidden)
        .unwrap_or(false)
}

#[allow(dead_code)]
pub fn set_phase_difficulty(diff: PhaseDifficulty) {
    if let Ok(mut s) = state().lock() {
        s.difficulty = diff;
    }
}

pub fn phase_difficulty() -> PhaseDifficulty {
    state().lock().map(|s| s.difficulty).unwrap_or_default()
}
