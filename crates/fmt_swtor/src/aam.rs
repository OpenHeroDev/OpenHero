//! The action table (`.aam`): the names an effect script asks a body to
//! play, and what each name plays.
//!
//! An ability's effect script (`epp.…`) never names a clip. It asks the
//! character to play an action, such as `SaberSpecial1Attack1` or
//! `cb_consular_saber_strike_3`, and asks the target to play a reaction such
//! as `OverlayDamage`. The action table turns each name into something the
//! animation system can play. It is an XML file whose root element is
//! `<aam>`, and the humanoid table holds about 6,600 actions.
//!
//! - Most actions name their clip outright in `animName`. The table's own
//!   comment calls these "AutoGen" actions, and their state path starts
//!   with `AutoGen|`.
//! - The rest name a state in one of the animation networks
//!   (`CombatSaber|Action|Special|Attack|Sp1`), sometimes with an input the
//!   network reads (`ActionType` 1 to 8). The networks are binary and are
//!   not read yet, so those actions have a state path but no clip.
//! - An action can appear more than once under the same name, each time
//!   with conditions on the character's inputs (`Weapon` is `Saber`,
//!   `Posture` is `Posture_Upright`). The table keeps every copy.
//! - The flags come from the table's own comment. `fullBody` plays the
//!   action over the whole body instead of only the upper body. `locked`
//!   stops the character from moving while it plays. `ambient` loops it.
//!
//! The `<events>` section names the event ids that clips fire while they
//! play. Id 12 is `right_weapon_hit`, which is the moment a melee strike
//! lands, and id 7 is `right_weapon_fire`, the moment a shot leaves a gun.
//! A clip's events are kept in its folder's clip library
//! (`anim_library.mph`), and [`crate::mph`] reads them.
//!
//! Some actions name neither a clip nor a state. They send a request
//! instead (`<rq request="OverlayAction" />`) with an input that picks the
//! reaction (`OverlayActionType` = `Crit`). Damage reactions work this way.

use crate::mat::{Element, MatError, read_xml};

/// The table's defaults, from its `<header>`.
#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    /// Seconds an action takes to blend in when it names no time itself.
    pub blend_in: f32,
    /// Seconds an action takes to blend out when it names no time itself.
    pub blend_out: f32,
    /// The bone mask an action plays on unless it is full body (`upperbody`).
    pub default_mask: String,
}

impl Default for Header {
    fn default() -> Self {
        Header {
            blend_in: 0.2,
            blend_out: 0.4,
            default_mask: "upperbody".into(),
        }
    }
}

/// One condition on a character's inputs, as the table writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    /// The input's name (`Weapon`, `Posture`, `BrainState`).
    pub input: String,
    /// The value the input must have (`Saber`, `Posture_Upright`).
    pub value: String,
    /// True when the condition sits inside a `<not>`.
    pub negated: bool,
}

/// One action the table defines.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Action {
    /// The name an effect script asks for.
    pub name: String,
    /// The clip the action plays, when the table names it.
    pub clip: Option<String>,
    /// The network state the action activates (`AutoGen|animation4`,
    /// `CombatSaber|Action|Special|Attack|Sp1`).
    pub state: Option<String>,
    /// Which part of the animation system plays it (`actionProvider`).
    pub provider: String,
    /// Plays over the whole body instead of the upper body alone.
    pub full_body: bool,
    /// The character cannot move while it plays.
    pub locked: bool,
    /// The action loops until something else replaces it.
    pub ambient: bool,
    /// Ends any looping action that is already playing.
    pub ends_ambient: bool,
    /// Seconds to blend in, when the action names its own time.
    pub blend_in: Option<f32>,
    /// Seconds to blend out, when the action names its own time.
    pub blend_out: Option<f32>,
    /// The request the action sends instead of naming a state
    /// (`OverlayAction`), when it sends one.
    pub request: Option<String>,
    /// A named bone mask, when the action names one.
    pub mask: Option<String>,
    /// The inputs the action sets on the network while it plays
    /// (`ActionType` = `3`).
    pub inputs: Vec<(String, String)>,
    /// Every input condition written under the action, flattened. The
    /// table combines them with `and`, `or` and `not`; the flat list is
    /// enough to tell copies of one action apart by weapon or posture.
    pub conditions: Vec<Condition>,
    /// The same conditions as the table combines them, when it writes any.
    pub when: Option<Cond>,
    /// The control parameters the action sets while it plays, with their
    /// values (`SaberLockDisposition` = `0.6`).
    pub controls: Vec<(String, f32)>,
}

/// A condition on a character's inputs, combined the way the table writes
/// it. An `<and>` or an `<or>` holds two or more parts, and a `<not>` one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cond {
    Input { input: String, value: String },
    All(Vec<Cond>),
    Any(Vec<Cond>),
    Not(Box<Cond>),
}

impl Cond {
    /// Whether the condition holds when `value_of` gives each input's
    /// current value. An input it does not give fails its test.
    pub fn holds(&self, value_of: &dyn Fn(&str) -> Option<String>) -> bool {
        match self {
            Cond::Input { input, value } => {
                value_of(input).is_some_and(|v| v.eq_ignore_ascii_case(value))
            }
            Cond::All(parts) => parts.iter().all(|p| p.holds(value_of)),
            Cond::Any(parts) => parts.iter().any(|p| p.holds(value_of)),
            Cond::Not(part) => !part.holds(value_of),
        }
    }
}

/// One network a provider can use, and when it uses it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Literal {
    /// The network's file name (`humanoid_action_combat_melee_saber.mph`).
    pub fqn: String,
    /// When this network is the one used. `None` means always.
    pub when: Option<Cond>,
}

/// A named group of networks (`<symbolic>`), which an action names as its
/// `actionProvider`. The first network whose conditions hold is the one
/// that plays the action.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Symbolic {
    pub name: String,
    /// The layer the group plays on (`loco`, `overlay`), when it names one.
    pub switch_type: Option<String>,
    pub literals: Vec<Literal>,
}

impl Action {
    /// The value a condition asks of `input`, when one asks for a value and
    /// is not negated.
    pub fn requires(&self, input: &str) -> Option<&str> {
        self.conditions
            .iter()
            .find(|c| !c.negated && c.input.eq_ignore_ascii_case(input))
            .map(|c| c.value.as_str())
    }
}

/// A clip event the table names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: u32,
    pub name: String,
}

/// The event id a gun fires when a shot leaves its muzzle. A burst clip
/// fires it once a shot.
pub const RIGHT_WEAPON_FIRE: u32 = 7;

/// Maps a standard `am_humanoid.xml` clip event id to its lowercase note name.
pub fn event_name(id: u32) -> Option<&'static str> {
    match id {
        0 => Some("*BEGIN"),
        1 => Some("*END"),
        2 => Some("*BLENDOUT"),
        RIGHT_WEAPON_FIRE => Some("right_weapon_fire"),
        RIGHT_WEAPON_HIT => Some("right_weapon_hit"),
        RIGHT_WEAPON_SWING_START => Some("right_weapon_swing_start"),
        RIGHT_WEAPON_SWING_STOP => Some("right_weapon_swing_stop"),
        LEFT_WEAPON_SWING_START => Some("left_weapon_swing_start"),
        LEFT_WEAPON_HIT => Some("left_weapon_hit"),
        _ => None,
    }
}

/// Locomotion footstep and landing event ids from `am_humanoid.xml`.
pub const FS_LEFT_TOE_RUN: u32 = 8;
pub const FS_RIGHT_TOE_RUN: u32 = 9;
pub const FS_LEFT_TOE_WALK: u32 = 10;
pub const FS_RIGHT_TOE_WALK: u32 = 11;

/// The event id a melee strike fires when it lands.
pub const RIGHT_WEAPON_HIT: u32 = 12;

/// Jump landing and launch event ids.
pub const LAND: u32 = 13;
pub const LAUNCH: u32 = 14;

/// Paired saberlock clip event ids.
pub const LOCK_END: u32 = 15;
pub const LOCK_START: u32 = 16;

/// Armor movement foley event id.
pub const ARMOR_MOVEMENT_FOLEY: u32 = 17;

/// Right-hand weapon swing, draw, ignition, extinguishing, and stow event ids.
pub const RIGHT_WEAPON_SWING_START: u32 = 18;
pub const RIGHT_WEAPON_SWING_STOP: u32 = 19;
pub const RIGHT_WEAPON_DRAWN: u32 = 22;
pub const RIGHT_WEAPON_OFF: u32 = 23;
pub const RIGHT_WEAPON_ON: u32 = 24;
pub const RIGHT_WEAPON_STOWED: u32 = 25;

/// Combat vocalization, bodyfall, knockdown, stun, and dropped-weapon event ids.
pub const SOUND_VOC_DEATH: u32 = 27;
pub const SOUND_VOC_HIT_LIGHT: u32 = 28;
pub const SOUND_BODYFALL_HEAD_ARMS: u32 = 29;
pub const SOUND_BODYFALL_LEGS: u32 = 30;
pub const SOUND_BODYFALL_TORSO: u32 = 31;
pub const KNOCKDOWN_BACK: u32 = 34;
pub const KNOCKDOWN_FRONT: u32 = 35;
pub const STUN_FORWARD: u32 = 36;
pub const STUN_BACK: u32 = 37;
pub const SOUND_RIGHT_WEAPON_FALL: u32 = 38;
pub const SOUND_LEFT_WEAPON_FALL: u32 = 39;
pub const SOUND_VOC_HIT_HEAVY: u32 = 40;
pub const SOUND_VOC_ATTACK_LIGHT: u32 = 41;
pub const SOUND_VOC_ATTACK_HEAVY: u32 = 42;
pub const SOUND_VOC_VOCALIZE: u32 = 43;

/// Left-hand weapon swing, hit, ignition, extinguishing, foley, draw, and stow event ids.
pub const LEFT_WEAPON_SWING_START: u32 = 64;
pub const LEFT_WEAPON_HIT: u32 = 65;
pub const LEFT_WEAPON_OFF: u32 = 66;
pub const LEFT_WEAPON_ON: u32 = 67;
pub const LEFT_WEAPON_SLOW_SWING_START: u32 = 69;
pub const RIGHT_WEAPON_SLOW_SWING_START: u32 = 70;
pub const RIGHT_WEAPON_HANDLING_FOLEY: u32 = 71;
pub const LEFT_WEAPON_HANDLING_FOLEY: u32 = 72;
pub const SOUND_CHOKE: u32 = 74;
pub const LEFT_WEAPON_DRAWN: u32 = 75;
pub const LEFT_WEAPON_STOWED: u32 = 76;
pub const SFX_ROLL: u32 = 77;
pub const SFX_WEAPON_MOVEMENT_FOLEY: u32 = 78;

/// A whole action table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActionTable {
    pub header: Header,
    /// Every action, in the order the table writes them.
    pub actions: Vec<Action>,
    /// The clip events by id.
    pub events: Vec<Event>,
    /// The animation network files the table names, without duplicates.
    pub networks: Vec<String>,
    /// The named network groups, in the table's order.
    pub symbolics: Vec<Symbolic>,
    /// Every input and its values, in order. A network's control parameter
    /// `input_X` holds the 1-based index of input `X`'s value.
    pub inputs: Vec<(String, Vec<String>)>,
    /// Case-folded action name -> indices in `actions` for O(1) lookup.
    by_name: std::collections::HashMap<String, Vec<usize>>,
}

impl ActionTable {
    /// Every copy of the action called `name`, matched without regard to
    /// case. Effect scripts write some names in a different case from the
    /// table (`overlayCritDamage` against `OverlayCritDamage`).
    pub fn all(&self, name: &str) -> impl Iterator<Item = &Action> {
        let lower = name.to_ascii_lowercase();
        let indices = self.by_name.get(&lower).map(Vec::as_slice).unwrap_or(&[]);
        indices.iter().map(|&i| &self.actions[i])
    }

    /// The first copy of `name` whose weapon condition matches `weapon`, or
    /// that has no weapon condition, else the first copy of all.
    pub fn find(&self, name: &str, weapon: Option<&str>) -> Option<&Action> {
        let lower = name.to_ascii_lowercase();
        let indices = self.by_name.get(&lower)?;
        if let Some(weapon) = weapon {
            for &i in indices {
                let a = &self.actions[i];
                if a.requires("Weapon")
                    .is_some_and(|w| w.eq_ignore_ascii_case(weapon))
                {
                    return Some(a);
                }
            }
        }
        for &i in indices {
            let a = &self.actions[i];
            if a.requires("Weapon").is_none() {
                return Some(a);
            }
        }
        indices.first().map(|&i| &self.actions[i])
    }

    /// The 1-based index of `value` among the values of input `input`, as a
    /// network's `input_<input>` control parameter holds it.
    pub fn input_index(&self, input: &str, value: &str) -> Option<usize> {
        let (_, values) = self
            .inputs
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(input))?;
        values
            .iter()
            .position(|v| v.eq_ignore_ascii_case(value))
            .map(|i| i + 1)
    }

    /// The network an action provider plays on, for the character's
    /// current input values: the first of its group whose conditions hold.
    pub fn network_for(
        &self,
        provider: &str,
        value_of: &dyn Fn(&str) -> Option<String>,
    ) -> Option<&str> {
        let group = self
            .symbolics
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(provider))?;
        group
            .literals
            .iter()
            .filter(|l| !l.fqn.is_empty())
            .find(|l| l.when.as_ref().is_none_or(|c| c.holds(value_of)))
            .map(|l| l.fqn.as_str())
    }

    /// The name of the event with id `id`.
    pub fn event_name(&self, id: u32) -> Option<&str> {
        self.events
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.name.as_str())
    }

    /// The id of the event called `name`, matched without regard to case.
    pub fn event_id(&self, name: &str) -> Option<u32> {
        self.events
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .map(|e| e.id)
    }

    /// The event id for `right_weapon_hit` from this table's `<events>`,
    /// falling back to [`RIGHT_WEAPON_HIT`] when the table omits it.
    pub fn right_weapon_hit_id(&self) -> u32 {
        self.event_id("right_weapon_hit")
            .unwrap_or(RIGHT_WEAPON_HIT)
    }

    /// The event id for `right_weapon_fire` from this table's `<events>`,
    /// falling back to [`RIGHT_WEAPON_FIRE`] when the table omits it.
    pub fn right_weapon_fire_id(&self) -> u32 {
        self.event_id("right_weapon_fire")
            .unwrap_or(RIGHT_WEAPON_FIRE)
    }
}

/// Whether `bytes` look like an action table: XML whose root is `<aam>`.
/// Only the first kilobyte is looked at, past the table's leading comment.
pub fn is_action_table(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(head);
    text.trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with("<?xml")
        && text.contains("<aam>")
}

/// Reads an action table.
pub fn read(bytes: &[u8]) -> Result<ActionTable, MatError> {
    let text = std::str::from_utf8(bytes).map_err(|e| MatError(format!("not UTF-8: {e}")))?;
    let root = read_xml(text)?;
    if !root.name.eq_ignore_ascii_case("aam") {
        return Err(MatError(format!("the root is <{}>, not <aam>", root.name)));
    }
    let mut table = ActionTable::default();
    if let Some(header) = root.child("header") {
        if let Some(v) = number(header.attribute("blendInTime")) {
            table.header.blend_in = v;
        }
        if let Some(v) = number(header.attribute("blendOutTime")) {
            table.header.blend_out = v;
        }
        if let Some(mask) = header.attribute("DefaultMask") {
            table.header.default_mask = mask.to_string();
        }
    }
    if let Some(events) = root.child("events") {
        for evt in events.children.iter().filter(|e| e.name == "evt") {
            if let (Some(name), Some(id)) = (
                evt.attribute("name"),
                evt.attribute("id").and_then(|v| v.trim().parse().ok()),
            ) {
                table.events.push(Event {
                    id,
                    name: name.to_string(),
                });
            }
        }
    }
    if let Some(inputs) = root.child("inputs") {
        for input in inputs.children.iter().filter(|e| e.name == "input") {
            let Some(name) = input.attribute("name") else {
                continue;
            };
            let values = input
                .children
                .iter()
                .filter(|e| e.name == "value")
                .filter_map(|e| e.attribute("name").map(str::to_string))
                .collect();
            table.inputs.push((name.to_string(), values));
        }
    }
    if let Some(networks) = root.child("networks") {
        for group in networks.children.iter().filter(|e| e.name == "symbolic") {
            let literals = group
                .children
                .iter()
                .filter(|e| e.name == "literal")
                .map(|l| Literal {
                    fqn: l.attribute("fqn").unwrap_or_default().trim().to_string(),
                    when: l.child("conditions").and_then(cond_of_children),
                })
                .collect();
            table.symbolics.push(Symbolic {
                name: group.attribute("name").unwrap_or_default().to_string(),
                switch_type: group.attribute("switchType").map(str::to_string),
                literals,
            });
        }
        let mut found = Vec::new();
        collect_fqns(networks, &mut found);
        for fqn in found {
            if !fqn.is_empty() && !table.networks.contains(&fqn) {
                table.networks.push(fqn);
            }
        }
    }
    if let Some(actions) = root.child("actions") {
        for element in actions.children.iter().filter(|e| e.name == "action") {
            let act = action(element);
            let idx = table.actions.len();
            table
                .by_name
                .entry(act.name.to_ascii_lowercase())
                .or_default()
                .push(idx);
            table.actions.push(act);
        }
    }
    Ok(table)
}

fn action(element: &Element) -> Action {
    let flag = |name: &str| element.attribute(name).is_some();
    // `ambient` is a boolean when it has a value; present and empty means on.
    let ambient = match element.attribute("ambient") {
        None => false,
        Some(v) => !v.trim().eq_ignore_ascii_case("false"),
    };
    let has_duration = flag("duration") || ambient;
    let explicit_blend_in = number(
        element
            .attribute("blendInTime")
            .or(element.attribute("blendIn")),
    );
    let blend_in = if has_duration {
        explicit_blend_in
    } else {
        Some(0.0)
    };
    let mut out = Action {
        name: element.attribute("name").unwrap_or_default().to_string(),
        clip: element
            .attribute("animName")
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string),
        provider: element
            .attribute("actionProvider")
            .unwrap_or_default()
            .to_string(),
        full_body: flag("fullBody"),
        locked: flag("locked"),
        ambient,
        ends_ambient: flag("ambientTerminator"),
        blend_in,
        blend_out: number(element.attribute("blendOutTime")),
        mask: element
            .attribute("mask")
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string),
        ..Action::default()
    };
    for child in &element.children {
        match child.name.as_str() {
            "sa" => {
                if out.state.is_none() {
                    out.state = child.attribute("path").map(str::to_string);
                }
            }
            "rq" => {
                if out.request.is_none() {
                    out.request = child.attribute("request").map(str::to_string);
                }
            }
            "in" => {
                if let (Some(name), Some(value)) =
                    (child.attribute("name"), child.attribute("value"))
                {
                    out.inputs.push((name.to_string(), value.to_string()));
                }
            }
            "conditions" => {
                collect_conditions(child, false, &mut out.conditions);
                out.when = cond_of_children(child);
            }
            "cp" => {
                if let (Some(name), Some(value)) =
                    (child.attribute("name"), number(child.attribute("value")))
                {
                    out.controls.push((name.to_string(), value));
                }
            }
            _ => {}
        }
    }
    out
}

fn collect_conditions(element: &Element, negated: bool, out: &mut Vec<Condition>) {
    for child in &element.children {
        match child.name.as_str() {
            "input" => {
                if let (Some(input), Some(value)) =
                    (child.attribute("name"), child.attribute("value"))
                {
                    out.push(Condition {
                        input: input.to_string(),
                        value: value.to_string(),
                        negated,
                    });
                }
            }
            "not" => collect_conditions(child, !negated, out),
            _ => collect_conditions(child, negated, out),
        }
    }
}

/// The condition an element's children make, combined with `and`.
fn cond_of_children(element: &Element) -> Option<Cond> {
    let mut parts: Vec<Cond> = element.children.iter().filter_map(cond_of).collect();
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(Cond::All(parts)),
    }
}

fn cond_of(element: &Element) -> Option<Cond> {
    match element.name.as_str() {
        "input" => Some(Cond::Input {
            input: element.attribute("name")?.to_string(),
            value: element.attribute("value")?.to_string(),
        }),
        "and" => Some(Cond::All(
            element.children.iter().filter_map(cond_of).collect(),
        )),
        "or" => Some(Cond::Any(
            element.children.iter().filter_map(cond_of).collect(),
        )),
        "not" => cond_of_children(element).map(|c| Cond::Not(Box::new(c))),
        _ => cond_of_children(element),
    }
}

fn collect_fqns(element: &Element, out: &mut Vec<String>) {
    for child in &element.children {
        if let Some(fqn) = child.attribute("fqn") {
            out.push(fqn.trim().to_string());
        }
        collect_fqns(child, out);
    }
}

fn number(value: Option<&str>) -> Option<f32> {
    value.and_then(|v| v.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up table in the shape of the game's, with no game content.
    const TABLE: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<!-- a leading comment, as the real table has -->
<aam>
  <header blendInTime=\"0.25\" blendOutTime=\"0.5\" DefaultMask=\"upperbody\" />
  <networks>
    <symbolic name=\"loco\" switchType=\"loco\">
      <literal fqn=\"net_a.mph\" />
      <literal fqn=\"\" />
    </symbolic>
    <symbolic name=\"other\"><literal fqn=\"net_a.mph\" /><literal fqn=\"net_b.mph\" /></symbolic>
  </networks>
  <events>
    <evt name=\"*BEGIN\" id=\"0\" />
    <evt name=\"right_weapon_hit\" id=\"12\"><rq request=\"X\" /></evt>
  </events>
  <actions>
    <action name=\"swing_one\" duration=\"\" actionProvider=\"p\" animName=\"test_swing_1\" blendInTime=\"0.1\">
      <sa path=\"AutoGen|animation1\" />
    </action>
    <action name=\"Chop\" duration=\"\" fullBody=\"\" locked=\"\" actionProvider=\"q\">
      <in name=\"ActionType\" value=\"3\" />
      <conditions><and><input name=\"Weapon\" value=\"Saber\" /><not><input name=\"BrainState\" value=\"Dead\" /></not></and></conditions>
      <sa path=\"Combat|Chop\" />
    </action>
    <action name=\"Chop\" duration=\"\" actionProvider=\"q\">
      <conditions><input name=\"Weapon\" value=\"Pistol\" /></conditions>
      <sa path=\"Combat|ChopPistol\" />
    </action>
    <action name=\"Crit\"><in name=\"OverlayActionType\" value=\"Crit\" /><rq request=\"OverlayAction\" /></action>
    <action name=\"Loop\" ambient=\"\" ambientTerminator=\"\" animName=\"test_loop\" mask=\"lowerbody\" />
    <action name=\"NotLoop\" ambient=\"false\" animName=\"x\" />
  </actions>
</aam>";

    #[test]
    fn reads_the_header_events_and_networks() {
        let t = read(TABLE.as_bytes()).unwrap();
        assert_eq!(t.header.blend_in, 0.25);
        assert_eq!(t.header.blend_out, 0.5);
        assert_eq!(t.event_name(RIGHT_WEAPON_HIT), Some("right_weapon_hit"));
        assert_eq!(t.event_id("right_weapon_hit"), Some(RIGHT_WEAPON_HIT));
        assert_eq!(t.event_id("RIGHT_WEAPON_HIT"), Some(RIGHT_WEAPON_HIT));
        assert_eq!(t.right_weapon_hit_id(), RIGHT_WEAPON_HIT);
        assert_eq!(t.right_weapon_fire_id(), RIGHT_WEAPON_FIRE);
        assert_eq!(t.networks, vec!["net_a.mph", "net_b.mph"]);
        assert!(is_action_table(TABLE.as_bytes()));
        assert!(!is_action_table(b"<?xml version=\"1.0\"?><Material/>"));
    }

    #[test]
    fn reads_an_actions_clip_flags_and_conditions() {
        let t = read(TABLE.as_bytes()).unwrap();
        let swing = t.find("SWING_ONE", None).unwrap();
        assert_eq!(swing.clip.as_deref(), Some("test_swing_1"));
        assert_eq!(swing.state.as_deref(), Some("AutoGen|animation1"));
        assert_eq!(swing.blend_in, Some(0.1));
        let crit = t.find("Crit", None).unwrap();
        assert_eq!(crit.blend_in, Some(0.0));
        let lp = t.find("Loop", None).unwrap();
        assert!(lp.ambient);
        assert_eq!(lp.blend_in, None);
        assert!(!swing.full_body && !swing.locked && !swing.ambient);

        let chop = t.find("Chop", Some("saber")).unwrap();
        assert!(chop.full_body && chop.locked);
        assert_eq!(chop.clip, None);
        assert_eq!(chop.inputs, vec![("ActionType".into(), "3".into())]);
        assert_eq!(chop.requires("Weapon"), Some("Saber"));
        assert_eq!(
            chop.requires("BrainState"),
            None,
            "a negated condition is not a requirement"
        );

        let pistol = t.find("Chop", Some("Pistol")).unwrap();
        assert_eq!(pistol.state.as_deref(), Some("Combat|ChopPistol"));
        assert_eq!(t.all("chop").count(), 2);

        let looping = t.find("Loop", None).unwrap();
        assert!(looping.ambient && looping.ends_ambient);
        assert_eq!(looping.mask.as_deref(), Some("lowerbody"));
        assert!(!t.find("NotLoop", None).unwrap().ambient);

        let crit = t.find("Crit", None).unwrap();
        assert_eq!(crit.request.as_deref(), Some("OverlayAction"));
        assert_eq!(
            crit.inputs,
            vec![("OverlayActionType".into(), "Crit".into())]
        );
    }

    /// A made-up table with inputs and conditional network groups.
    const CHOOSER: &str = "<?xml version=\"1.0\"?>
<aam>
  <inputs>
    <input name=\"Weapon\"><value name=\"None\" /><value name=\"Saber\" /><value name=\"Pistol\" /></input>
  </inputs>
  <networks>
    <symbolic name=\"by_weapon\" switchType=\"overlay\">
      <literal fqn=\"saber.mph\"><conditions><input name=\"Weapon\" value=\"Saber\" /></conditions></literal>
      <literal fqn=\"ranged.mph\"><conditions><or><input name=\"Weapon\" value=\"Pistol\" /><input name=\"Weapon\" value=\"Rifle\" /></or></conditions></literal>
      <literal fqn=\"other.mph\"><conditions><not><input name=\"Weapon\" value=\"None\" /></not></conditions></literal>
    </symbolic>
  </networks>
  <actions>
    <action name=\"Parry\" actionProvider=\"by_weapon\">
      <conditions><and><input name=\"Weapon\" value=\"Saber\" /><not><input name=\"BrainState\" value=\"Dead\" /></not></and></conditions>
      <sa path=\"A|Parry\" />
    </action>
  </actions>
</aam>";

    #[test]
    fn picks_networks_and_actions_by_their_conditions() {
        let t = read(CHOOSER.as_bytes()).unwrap();
        assert_eq!(t.input_index("weapon", "Pistol"), Some(3));
        assert_eq!(t.input_index("Weapon", "Rifle"), None);
        let group = &t.symbolics[0];
        assert_eq!(group.switch_type.as_deref(), Some("overlay"));
        let with = |weapon: &'static str| {
            move |input: &str| (input == "Weapon").then(|| weapon.to_string())
        };
        assert_eq!(
            t.network_for("BY_WEAPON", &with("Saber")),
            Some("saber.mph")
        );
        assert_eq!(
            t.network_for("by_weapon", &with("Rifle")),
            Some("ranged.mph")
        );
        assert_eq!(
            t.network_for("by_weapon", &with("Polearm")),
            Some("other.mph")
        );
        assert_eq!(t.network_for("by_weapon", &with("None")), None);
        assert_eq!(t.network_for("missing", &with("Saber")), None);

        let parry = t.find("Parry", None).unwrap();
        let cond = parry.when.as_ref().unwrap();
        let state = |weapon: &'static str, brain: &'static str| {
            move |input: &str| match input {
                "Weapon" => Some(weapon.to_string()),
                "BrainState" => Some(brain.to_string()),
                _ => None,
            }
        };
        assert!(cond.holds(&state("Saber", "Lucid")));
        assert!(!cond.holds(&state("Saber", "Dead")));
        assert!(!cond.holds(&state("Pistol", "Lucid")));
    }

    #[test]
    fn refuses_a_document_that_is_not_a_table() {
        assert!(read(b"<?xml version=\"1.0\"?><Material/>").is_err());
    }
}
