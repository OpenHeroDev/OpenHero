//! What an ability plays on the bodies involved, read from the install.
//!
//! The chain has three links, and each one is the game's own data:
//!
//! 1. The ability record names its effect scripts (`epp.…`,
//!    [`fmt_swtor::gom::epp::ability_scripts`]).
//! 2. Each script asks the caster to play an action, and asks the target to
//!    play a reaction on one of the script's triggers
//!    ([`fmt_swtor::gom::epp`]).
//! 3. The body type's action table turns each action name into a clip and
//!    its flags ([`fmt_swtor::aam`]). Humanoids share one table,
//!    [`HUMANOID_ACTIONS`].
//!
//! An action whose table entry names a network state but no clip is
//! reported with its state, because the networks are not read yet.

use fmt_swtor::aam::{self, Action, ActionTable};
use fmt_swtor::gom::epp::{self, Who};

use swtor_world::catalog::PrototypeCatalog;

/// The action table every humanoid body type uses. Each body type's
/// character spec names it (`AnimMetadataFqn=anim\humanoid\am_humanoid.xml`).
pub const HUMANOID_ACTIONS: &str = "/resources/anim/humanoid/am_humanoid.xml";

/// Reads an action table from the install.
pub fn table(install: &tor_vfs::Install, path: &str) -> Result<ActionTable, String> {
    let bytes = match install.read(path) {
        Some(Ok(bytes)) => bytes,
        Some(Err(e)) => return Err(format!("{path}: {e}")),
        None => return Err(format!("{path}: not in the install")),
    };
    aam::read(&bytes).map_err(|e| format!("{path}: {e}"))
}

/// Reads and merges the action tables named by a body type's character
/// specification (`AnimMetadataFqn`), falling back to [`HUMANOID_ACTIONS`]
/// when the spec is missing or names no readable action table.
pub fn table_for_body(install: &tor_vfs::Install, body_type: &str) -> Result<ActionTable, String> {
    let paths = swtor_world::clips::character_spec(install, body_type)
        .map(|s| s.anim_metadata_paths())
        .unwrap_or_default();
    let mut merged: Option<ActionTable> = None;
    for path in &paths {
        if let Ok(next) = table(install, path) {
            match &mut merged {
                None => merged = Some(next),
                Some(base) => merge_tables(base, next),
            }
        }
    }
    match merged {
        Some(t) => Ok(t),
        None => table(install, HUMANOID_ACTIONS),
    }
}

static TABLE_CACHE: std::sync::Mutex<
    Option<std::collections::HashMap<String, Option<std::sync::Arc<ActionTable>>>>,
> = std::sync::Mutex::new(None);

/// [`table_for_body`], read once per body type and kept for the run.
pub fn cached_table_for_body(
    install: &tor_vfs::Install,
    body_type: &str,
) -> Option<std::sync::Arc<ActionTable>> {
    let key = body_type.trim().to_ascii_lowercase();
    if let Ok(guard) = TABLE_CACHE.lock()
        && let Some(hit) = guard.as_ref().and_then(|m| m.get(&key))
    {
        return hit.clone();
    }
    let table = table_for_body(install, &key).ok().map(std::sync::Arc::new);
    if let Ok(mut guard) = TABLE_CACHE.lock() {
        guard
            .get_or_insert_with(std::collections::HashMap::new)
            .insert(key, table.clone());
    }
    table
}

fn merge_tables(base: &mut ActionTable, extra: ActionTable) {
    base.actions.extend(extra.actions);
    for evt in extra.events {
        if !base.events.iter().any(|e| e.id == evt.id) {
            base.events.push(evt);
        }
    }
    for net in extra.networks {
        if !base.networks.contains(&net) {
            base.networks.push(net);
        }
    }
    for group in extra.symbolics {
        if !base.symbolics.iter().any(|g| g.name == group.name) {
            base.symbolics.push(group);
        }
    }
    for input in extra.inputs {
        if !base.inputs.iter().any(|(n, _)| *n == input.0) {
            base.inputs.push(input);
        }
    }
}

/// One action an ability's script plays, joined to the table.
#[derive(Debug, Clone, PartialEq)]
pub struct Played {
    /// The action's name, as the script writes it.
    pub action: String,
    pub who: Who,
    /// True for an overlay reaction such as damage.
    pub overlay: bool,
    /// The script trigger that starts it, or `None` at the start.
    pub trigger: Option<u32>,
    /// The table's entry, when the table has one.
    pub entry: Option<Action>,
}

impl Played {
    /// The clip the action plays, when the table names one.
    pub fn clip(&self) -> Option<&str> {
        self.entry.as_ref().and_then(|e| e.clip.as_deref())
    }
}

/// One script and what it plays.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptPlays {
    pub script: String,
    /// What went wrong reading the script, if anything.
    pub error: Option<String>,
    pub played: Vec<Played>,
    /// The effects it starts: particles, and sounds named by Wwise event.
    pub effects: Vec<epp::PlayFx>,
    /// Per-step conditions (`effAppearanceConditions`), keyed by 1-based step.
    pub step_conditions: Vec<(usize, Vec<epp::StepCondition>)>,
    /// Explicit `StopFX` commands referencing a handle name.
    pub stop_effects: Vec<epp::StopFx>,
    /// `SetHitNote` commands that fire animation/hit notes mid-script.
    pub hit_notes: Vec<epp::HitNote>,
    /// `CameraShake` commands from the script.
    pub camera_shakes: Vec<epp::CameraShake>,
    /// Weapon draw/stow/toggle commands from the script.
    pub weapon_events: Vec<epp::WeaponEvent>,
    /// Combat grunt and bark voice cues from the script.
    pub voice_cues: Vec<epp::VoiceCue>,
    /// Weighted random rolls (`ROLL`) from the script.
    pub rolls: Vec<epp::RollCmd>,
    /// Steps guaranteed to fire if their trigger never arrives (`TRIGGERS_GUARANTEED`).
    pub guaranteed_steps: Vec<usize>,
}

/// What each of `scripts` plays, resolved through `table`. `weapon` picks
/// between copies of an action that differ by weapon (`Saber`, `Pistol`).
pub fn plays(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    scripts: &[String],
    table: &ActionTable,
    weapon: Option<&str>,
) -> Vec<ScriptPlays> {
    scripts
        .iter()
        .map(|name| match catalog.fields_by_name(install, name) {
            Ok(fields) => {
                let script = epp::read(&fields.fields);
                ScriptPlays {
                    script: name.clone(),
                    error: None,
                    played: join(&script, table, weapon),
                    effects: script.effects,
                    step_conditions: script.step_conditions,
                    stop_effects: script.stop_effects,
                    hit_notes: script.hit_notes,
                    camera_shakes: script.camera_shakes,
                    weapon_events: script.weapon_events,
                    voice_cues: script.voice_cues,
                    rolls: script.rolls,
                    guaranteed_steps: script.guaranteed_steps,
                }
            }
            Err(e) => ScriptPlays {
                script: name.clone(),
                error: Some(e),
                played: vec![],
                effects: vec![],
                step_conditions: vec![],
                stop_effects: vec![],
                hit_notes: vec![],
                camera_shakes: vec![],
                weapon_events: vec![],
                voice_cues: vec![],
                rolls: vec![],
                guaranteed_steps: vec![],
            },
        })
        .collect()
}

static NETWORK_CACHE: std::sync::Mutex<
    Option<std::collections::HashMap<String, Option<std::sync::Arc<fmt_swtor::mph::Network>>>>,
> = std::sync::Mutex::new(None);

/// A network from the install, read once and kept for the run.
pub fn cached_network(
    install: &tor_vfs::Install,
    path: &str,
) -> Option<std::sync::Arc<fmt_swtor::mph::Network>> {
    if let Ok(guard) = NETWORK_CACHE.lock()
        && let Some(map) = guard.as_ref()
        && let Some(hit) = map.get(path)
    {
        return hit.clone();
    }
    let parsed = install
        .read(path)
        .and_then(Result::ok)
        .and_then(|bytes| fmt_swtor::mph::read(&bytes).ok())
        .map(std::sync::Arc::new);
    if let Ok(mut guard) = NETWORK_CACHE.lock() {
        guard
            .get_or_insert_with(std::collections::HashMap::new)
            .insert(path.to_string(), parsed.clone());
    }
    parsed
}

/// The character's state that picks an action's copy, its network and its
/// clip.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActionInputs {
    /// Named input values, as the action table writes them (`Weapon` =
    /// `Saber`, `Stance` = `Combat`, `EnemyQuadrant` = `E`).
    pub values: Vec<(String, String)>,
    /// Control parameters given as numbers (`ImpactDirection` = `-90`).
    pub controls: Vec<(String, f32)>,
}

impl ActionInputs {
    /// Sets the named input `input` to `value`, replacing any earlier value.
    pub fn set(&mut self, input: &str, value: &str) -> &mut Self {
        self.values.retain(|(k, _)| !k.eq_ignore_ascii_case(input));
        self.values.push((input.to_string(), value.to_string()));
        self
    }

    /// Sets the control parameter `name` to `value`.
    pub fn set_control(&mut self, name: &str, value: f32) -> &mut Self {
        self.controls.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        self.controls.push((name.to_string(), value));
        self
    }

    fn value(&self, input: &str) -> Option<String> {
        self.values
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(input))
            .map(|(_, v)| v.clone())
    }
}

/// The clip an action plays, as the action table and its network pick it.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedAction {
    /// The copy of the action whose conditions held.
    pub action: Action,
    /// The clip's name, without `.jba`.
    pub clip: String,
    /// The network file that picked it, or `None` for a clip the table
    /// names outright.
    pub network: Option<String>,
}

/// Whether an action plays a different swing for each blow of a flurry:
/// whether its first and second blows (`ChainCounter` 1 and 2) resolve to
/// different clips, as `Knight|SlashChain` does. A random switch takes its
/// first child for the check. An action whose clip stays the same (a gun's
/// burst) shows every blow in its one clip.
pub fn changes_with_blows(
    install: &tor_vfs::Install,
    body_folder: &str,
    table: &ActionTable,
    name: &str,
    inputs: &ActionInputs,
) -> bool {
    let clip = |n: u32| {
        let mut i = inputs.clone();
        i.set("ChainCounter", &n.to_string());
        resolve_action(install, body_folder, table, name, &i, &mut |_| 0)
            .map(|r| r.clip)
            .ok()
    };
    match (clip(1), clip(2)) {
        (Some(a), Some(b)) => !a.eq_ignore_ascii_case(&b),
        _ => false,
    }
}

/// Resolves the action called `name` for a body whose clips live in
/// `body_folder` (`/resources/anim/humanoid/bmanew`).
///
/// 1. The first copy of the action whose conditions hold for `inputs` is
///    the one used. An action none of whose copies fit (a `Parry` asked of
///    a body with a gun) plays nothing.
/// 2. A copy that names its clip plays that clip.
/// 3. Otherwise its `actionProvider` names a group of networks, and the
///    first network of the group whose conditions hold is the one used.
/// 4. The inputs the action sets (`OverlayActionType` = `Crit`) and its
///    control parameters (`SaberLockDisposition` = `0.6`) are laid over
///    `inputs`, and the network's graph is walked from the action's state to
///    one clip. An action that sends a request instead of naming a state
///    (the damage overlays) starts from the network's top state machine's
///    second state, the one the request moves to from its idle state
///    (inferred from the overlay network, whose first state is empty).
pub fn resolve_action(
    install: &tor_vfs::Install,
    body_folder: &str,
    table: &ActionTable,
    name: &str,
    inputs: &ActionInputs,
    pick: &mut dyn FnMut(&[f32]) -> usize,
) -> Result<ResolvedAction, String> {
    let base = |input: &str| inputs.value(input);
    let action = table
        .all(name)
        .find(|a| a.when.as_ref().is_none_or(|c| c.holds(&base)))
        .ok_or_else(|| format!("no copy of action {name} fits these inputs"))?
        .clone();
    if let Some(clip) = &action.clip {
        return Ok(ResolvedAction {
            clip: clip.clone(),
            action,
            network: None,
        });
    }
    let value_of = |input: &str| {
        action
            .inputs
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(input))
            .map(|(_, v)| v.clone())
            .or_else(|| inputs.value(input))
    };
    let fqn = table
        .network_for(&action.provider, &value_of)
        .ok_or_else(|| {
            format!(
                "provider {} has no network for these inputs",
                action.provider
            )
        })?
        .to_string();
    let path = format!(
        "{}/{}",
        body_folder.trim_end_matches('/'),
        fqn.replace('\\', "/").to_ascii_lowercase()
    );
    let network = cached_network(install, &path).ok_or_else(|| format!("{path}: not read"))?;
    let control = |cp: &str| -> Option<f32> {
        if let Some(input) = cp.strip_prefix("input_") {
            let value = value_of(input)?;
            return table.input_index(input, &value).map(|i| i as f32);
        }
        action
            .controls
            .iter()
            .chain(inputs.controls.iter())
            .find(|(k, _)| k.eq_ignore_ascii_case(cp))
            .map(|(_, v)| *v)
    };
    let clip = match (&action.state, &action.request) {
        (Some(state), _) => network
            .state_clip(state, &control, pick)
            .map_err(|e| format!("{path} {state}: {e:?}"))?,
        (None, Some(_)) => {
            let graph = network
                .graph
                .as_ref()
                .ok_or_else(|| format!("{path}: no graph"))?;
            let start = graph
                .nodes
                .iter()
                .find_map(|n| match n {
                    fmt_swtor::mph_graph::Node::StateMachine { children, .. } => {
                        children.get(1).copied()
                    }
                    _ => None,
                })
                .ok_or_else(|| format!("{path}: no state for a request"))?;
            network
                .node_clip(start, &control, pick)
                .map_err(|e| format!("{path} request: {e:?}"))?
        }
        (None, None) => return Err(format!("action {name} names no clip, state or request")),
    };
    Ok(ResolvedAction {
        action,
        clip,
        network: Some(fqn),
    })
}

/// Every clip the action called `name` could play for a body whose inputs
/// are `inputs`, for any attacker side, height or stroke: a table clip, or
/// every clip its network state can reach.
pub fn action_clips(
    install: &tor_vfs::Install,
    body_folder: &str,
    table: &ActionTable,
    name: &str,
    inputs: &ActionInputs,
) -> Vec<String> {
    let base = |input: &str| inputs.value(input);
    let Some(action) = table
        .all(name)
        .find(|a| a.when.as_ref().is_none_or(|c| c.holds(&base)))
    else {
        return Vec::new();
    };
    if let Some(clip) = &action.clip {
        return vec![clip.clone()];
    }
    let value_of = |input: &str| {
        action
            .inputs
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(input))
            .map(|(_, v)| v.clone())
            .or_else(|| inputs.value(input))
    };
    let Some(fqn) = table.network_for(&action.provider, &value_of) else {
        return Vec::new();
    };
    let path = format!(
        "{}/{}",
        body_folder.trim_end_matches('/'),
        fqn.replace('\\', "/").to_ascii_lowercase()
    );
    let Some(network) = cached_network(install, &path) else {
        return Vec::new();
    };
    match &action.state {
        Some(state) => network.state_clips(state),
        None => network.records.clone(),
    }
}

/// Joins a script's actions to the table's entries.
pub fn join(script: &epp::Script, table: &ActionTable, weapon: Option<&str>) -> Vec<Played> {
    script
        .actions
        .iter()
        .map(|a| Played {
            action: a.action.clone(),
            who: a.who,
            overlay: a.overlay,
            trigger: a.trigger,
            entry: table.find(&a.action, weapon).cloned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::epp::PlayAction;

    #[test]
    fn joins_a_scripts_actions_to_their_clips() {
        let table = aam::read(
            b"<?xml version=\"1.0\"?><aam><actions>
                <action name=\"swing\" animName=\"test_swing\" fullBody=\"\" />
                <action name=\"Hurt\" ><sa path=\"Damage|Normal\" /></action>
              </actions></aam>",
        )
        .unwrap();
        let script = epp::Script {
            actions: vec![
                PlayAction {
                    action: "swing".into(),
                    overlay: false,
                    who: Who::Caster,
                    step: 1,
                    trigger: None,
                    float_87: None,
                    clip_end: None,
                    clip_speed: None,
                },
                PlayAction {
                    action: "hurt".into(),
                    overlay: true,
                    who: Who::Target,
                    step: 3,
                    trigger: Some(12),
                    float_87: None,
                    clip_end: None,
                    clip_speed: None,
                },
                PlayAction {
                    action: "missing".into(),
                    overlay: false,
                    who: Who::Caster,
                    step: 2,
                    trigger: None,
                    float_87: None,
                    clip_end: None,
                    clip_speed: None,
                },
            ],
            ..Default::default()
        };
        let played = join(&script, &table, None);
        assert_eq!(played[0].clip(), Some("test_swing"));
        assert!(played[0].entry.as_ref().unwrap().full_body);
        assert_eq!(played[1].clip(), None);
        assert_eq!(
            played[1].entry.as_ref().unwrap().state.as_deref(),
            Some("Damage|Normal")
        );
        assert_eq!(played[1].trigger, Some(12));
        assert!(played[2].entry.is_none());
    }
}
