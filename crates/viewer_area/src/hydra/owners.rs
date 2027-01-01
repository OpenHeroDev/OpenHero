//! The placed characters whose spawner gives them a script.
//!
//! Many copies of one character can stand in an area, and each of them runs
//! the script for itself. A script therefore knows its own character by a name
//! that no other copy has ([`copy_key`]). That name stays the same when the
//! character walks away, is sent out of the area or comes back to life.
//!
//! Only characters that have a script are kept here, so the others cost
//! nothing.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use play::EntityId;
use swtor_story::hydra::Group;
use swtor_story::phases::copy_key;

use super::actors::record_of;
use super::queues::ActorContext;

/// Whether characters run the script their spawner gives them.
pub const RUN_SCRIPTS: bool = false;

/// The events that start a staged scene or go on with it.
const SCENE_EVENTS: [&str; 3] = ["On Spawn", "On Enter Idle", "On Timer Callback"];

/// One placed character with a script.
#[derive(Debug, Clone, PartialEq)]
pub struct Owner {
    /// The spawner's record, or its encounter's.
    pub record: String,
    /// Where the area data puts the character, in centimetres.
    pub place: [i32; 3],
    /// The name of the script.
    pub script: String,
    /// Its unit, when it can fight.
    pub unit: Option<EntityId>,
    /// Whether the unit's staged scenes play. Those are played by themselves.
    pub stages: bool,
}

#[derive(Default)]
struct Owners {
    known: HashMap<String, Owner>,
    by_unit: HashMap<EntityId, String>,
    /// Those whose script has been told that they came.
    came: std::collections::HashSet<String>,
    /// Those who cannot fight and whose script has yet to be told.
    waiting: Vec<String>,
    /// The units whose staged scene goes on after a timer.
    scene_timers: Vec<EntityId>,
}

fn owners() -> &'static Mutex<Owners> {
    static OWNERS: OnceLock<Mutex<Owners>> = OnceLock::new();
    OWNERS.get_or_init(Default::default)
}

/// Keeps the script of a placed character, as its body is made ready. Doing it
/// again when the body comes back later changes only its unit.
pub fn register(owner: Owner) {
    let Ok(mut all) = owners().lock() else {
        return;
    };
    let name = copy_key(&owner.record, owner.place);
    let before = all.known.get(&name).and_then(|known| known.unit);
    if let Some(unit) = before.filter(|_| owner.unit.is_some()) {
        all.by_unit.remove(&unit);
    }
    match owner.unit {
        Some(unit) => {
            all.by_unit.insert(unit, name.clone());
            all.waiting.retain(|other| *other != name);
        }
        // A character that got a unit keeps it.
        None if before.is_some() => return,
        None if !all.came.contains(&name) && !all.waiting.contains(&name) => {
            all.waiting.push(name.clone());
        }
        None => {}
    }
    all.known.insert(name, owner);
}

/// The character with the name `name`.
pub fn owner(name: &str) -> Option<Owner> {
    if !name.contains('#') {
        return None;
    }
    owners().lock().ok()?.known.get(name).cloned()
}

/// The character at `place` of the record `record`, with its name.
pub fn owner_at(record: &str, place: [i32; 3]) -> Option<(String, Owner)> {
    let all = owners().lock().ok()?;
    if all.known.is_empty() {
        return None;
    }
    let name = copy_key(record, place);
    let owner = all.known.get(&name)?.clone();
    Some((name, owner))
}

/// The character whose unit is `unit`, with its name.
pub fn owner_of_unit(unit: EntityId) -> Option<(String, Owner)> {
    let all = owners().lock().ok()?;
    let name = all.by_unit.get(&unit)?;
    Some((name.clone(), all.known.get(name)?.clone()))
}

/// The name of the character that the record `record` means when it has the
/// script `script`. `None` when several copies have it.
pub fn only_one(record: &str, script: &str) -> Option<String> {
    let all = owners().lock().ok()?;
    let mut named = all.known.iter().filter(|(_, owner)| {
        owner.record.eq_ignore_ascii_case(record) && owner.script.eq_ignore_ascii_case(script)
    });
    let (name, _) = named.next()?;
    named.next().is_none().then(|| name.clone())
}

/// Where the area data puts the character whose unit is `unit`.
pub fn place_of_unit(unit: EntityId) -> Option<[i32; 3]> {
    let all = owners().lock().ok()?;
    Some(all.known.get(all.by_unit.get(&unit)?)?.place)
}

/// Notes that the character came. Answers false when it was here before, such
/// as when its body is made again.
pub fn comes(name: &str) -> bool {
    owners().lock().is_ok_and(|mut all| {
        all.waiting.retain(|other| other != name);
        all.came.insert(name.to_string())
    })
}

/// Notes that the character fell. Its script is told again when it comes back.
pub fn falls(name: &str) {
    if let Ok(mut all) = owners().lock() {
        all.came.remove(name);
    }
}

/// Those who cannot fight and whose script has yet to be told that they came.
pub fn waiting() -> Vec<(String, Owner)> {
    let Ok(all) = owners().lock() else {
        return Vec::new();
    };
    all.waiting
        .iter()
        .filter_map(|name| Some((name.clone(), all.known.get(name)?.clone())))
        .collect()
}

/// What the script of the character `name` runs as. `at` is where it stands.
pub fn context(name: &str, instigator: Option<&str>, at: Option<[f32; 3]>) -> ActorContext {
    ActorContext {
        self_actor: Some(name.to_string()),
        object_self: Some(name.to_string()),
        instigator: instigator.map(str::to_string),
        phase_owner: Some(super::actors::PLAYER_ACTOR.to_string()),
        self_pos: at,
        ..Default::default()
    }
}

/// Whether a group does nothing but stage a scene. It only looks at whether
/// somebody fights.
pub fn stages_a_scene(group: &Group) -> bool {
    const KNOWN: [&str; 5] = [
        "Set Target",
        "Play Appearance",
        "Set Callback Timer",
        "Wait",
        "Clear Actions",
    ];
    let known = |name: &str| KNOWN.iter().any(|k| name.trim().eq_ignore_ascii_case(k));
    group
        .actions
        .iter()
        .filter(|a| !a.ignored)
        .all(|a| known(&a.name))
        && group
            .conditions
            .iter()
            .filter(|c| !c.ignored)
            .all(|c| c.op.trim().eq_ignore_ascii_case("Is In Combat"))
}

/// Leaves out the groups of `event` that the staged scenes play for the
/// character `name`, so that nothing is played twice. A timer that leads to
/// such a group is handed on to the scene.
pub fn without_scenes<'a>(
    name: Option<&str>,
    event: &str,
    groups: Vec<&'a Group>,
) -> Vec<&'a Group> {
    let scene_event = SCENE_EVENTS.iter().any(|e| event.eq_ignore_ascii_case(e));
    let unit = name
        .filter(|_| scene_event)
        .and_then(owner)
        .filter(|owner| owner.stages)
        .and_then(|owner| owner.unit);
    let Some(unit) = unit else {
        return groups;
    };
    let (scenes, others): (Vec<_>, Vec<_>) =
        groups.into_iter().partition(|group| stages_a_scene(group));
    if !scenes.is_empty()
        && event.eq_ignore_ascii_case(SCENE_EVENTS[2])
        && let Ok(mut all) = owners().lock()
    {
        all.scene_timers.push(unit);
    }
    others
}

/// The units whose staged scene goes on after a timer of their script.
pub fn take_scene_timers() -> Vec<EntityId> {
    owners()
        .lock()
        .map(|mut all| std::mem::take(&mut all.scene_timers))
        .unwrap_or_default()
}

/// Forgets everyone, as an area is left.
pub fn clear() {
    if let Ok(mut all) = owners().lock() {
        *all = Owners::default();
    }
}

/// The record of the character or object `name`, and where the area puts it
/// when `name` means one placed character.
pub fn record_and_place(name: &str) -> (&str, Option<[i32; 3]>) {
    let place = name.split_once('#').and_then(|(_, place)| {
        let mut parts = place.split(',').map(|n| n.parse::<i32>().ok());
        Some([parts.next()??, parts.next()??, parts.next()??])
    });
    (record_of(name), place)
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_story::hydra::Action;

    const RECORD: &str = "enc.test.guards";

    fn guard(x: i32, unit: Option<u32>) -> Owner {
        Owner {
            record: RECORD.into(),
            place: [x, 0, 0],
            script: "hyd.test.guard".into(),
            unit: unit.map(EntityId),
            stages: false,
        }
    }

    #[test]
    fn a_character_comes_once_until_it_falls() {
        let _guard = super::super::test_guard();
        clear();
        register(guard(1, None));
        register(guard(2, Some(7)));
        let names: Vec<String> = waiting().into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, [copy_key(RECORD, [1, 0, 0])]);
        assert!(comes(&names[0]));
        assert!(waiting().is_empty());
        assert_eq!(only_one(RECORD, "hyd.test.guard"), None, "there are two");
        // Its body is made again when the player comes back to it.
        register(guard(1, None));
        assert!(waiting().is_empty());
        assert!(!comes(&names[0]));

        let (fighter, _) = owner_of_unit(EntityId(7)).unwrap();
        assert!(comes(&fighter));
        // It fell, and another unit takes its place.
        falls(&fighter);
        register(guard(2, Some(9)));
        assert!(owner_of_unit(EntityId(7)).is_none());
        assert_eq!(place_of_unit(EntityId(9)), Some([2, 0, 0]));
        assert!(comes(&fighter));
        clear();
        assert!(owner(&fighter).is_none());
    }

    #[test]
    fn a_staged_scene_is_left_to_itself() {
        let _guard = super::super::test_guard();
        clear();
        let does = |name: &str| Group {
            actions: vec![Action {
                name: name.into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let (scene, other) = (does("Play Appearance"), does("Set Active"));
        let name = copy_key(RECORD, [1, 0, 0]);
        let left = |event: &str| without_scenes(Some(&name), event, vec![&scene, &other]).len();
        register(guard(1, Some(7)));
        assert_eq!(left("On Spawn"), 2);
        register(Owner {
            stages: true,
            ..guard(1, Some(7))
        });
        assert_eq!(left("On Spawn"), 1);
        assert!(take_scene_timers().is_empty());
        assert_eq!(left("On Timer Callback"), 1);
        assert_eq!(take_scene_timers(), [EntityId(7)]);
        // The scene does not play this event.
        assert_eq!(left("On Enter Combat"), 2);
        clear();
    }

    #[test]
    fn a_name_gives_its_record_and_place() {
        let name = copy_key(RECORD, [1, -2, 30]);
        assert_eq!(record_and_place(&name), (RECORD, Some([1, -2, 30])));
        assert_eq!(record_and_place(RECORD), (RECORD, None));
        assert_eq!(record_and_place("plc.test#7"), ("plc.test", None));
    }
}
