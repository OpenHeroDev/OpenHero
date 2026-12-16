//! The front end's root movies beside the in-game HUD: character select
//! (`bwaui_character_select`) and the character creator
//! (`bwaui_character_create`). Which root a HUD starts, the commands of
//! theirs the host acts on, and the answers the host gives their calls.

use std::collections::HashMap;

use crate::Value;

/// The in-game HUD's root movie.
pub const HUD_ROOT: &str = "ui_hud";
/// The front end's character select: the character list, Play, Create,
/// Delete and the origin stories, over the 3D scene behind it.
pub const CHARACTER_SELECT_ROOT: &str = "bwaui_character_select";
/// The front end's character creator: Allegiance, Origin and Customize.
pub const CHARACTER_CREATE_ROOT: &str = "bwaui_character_create";

/// Character select's commands the host acts on (pick, Play, Create,
/// Delete, Quit), which do not start with `cmd` as the HUD's do.
const FRONT_END_COMMANDS: &[&str] = &[
    "cssSelect",
    "cssGuiSelect",
    "login",
    "cssDoLoginSelectedCharacter",
    "ccsCreate",
    "cssDoCreateNewCharacter",
    "cssDoDeleteCharacter",
    "cssDoRotate",
    "create",
    "cssDelete",
    "quitgame",
    "cssShardSelect",
    // The taxi window's close.
    "hideTaxiMap",
];

/// Whether the host acts on a front-end command: one of character
/// select's, or any of the character creator's (`ccs...`).
pub(crate) fn forwarded(name: &str) -> bool {
    FRONT_END_COMMANDS.contains(&name) || name.starts_with("ccs")
}

/// The factor the movie's `Multiply` shapes would multiply the scene under
/// it by, last frame (red, green, blue in the movie's gamma space), when the
/// movie hands them to the host (the character creator). `None` when nothing
/// multiplied.
pub fn multiply_tint() -> Option<[f32; 3]> {
    *ruffle_core::loader::SCALEFORM_MULTIPLY_TINT.lock().ok()?
}

/// Answers the host sets for calls nothing else answers, such as the
/// character creator's `cmdGetClassesInfo`. A call is looked up as
/// `name:first argument` first (`cmdGetClassDetails:3`), then by its name.
static ANSWERS: std::sync::Mutex<Option<HashMap<String, Value>>> = std::sync::Mutex::new(None);

/// Sets the answer to a call (see [`ANSWERS`]); `Value::Undefined` clears it.
pub fn set_answer(key: &str, value: Value) {
    if let Ok(mut slot) = ANSWERS.lock() {
        let map = slot.get_or_insert_with(HashMap::new);
        if matches!(value, Value::Undefined) {
            map.remove(key);
        } else {
            map.insert(key.to_string(), value);
        }
    }
}

/// Sets or clears (`Value::Undefined`) many answers under a single lock.
pub fn set_answers_batch(entries: impl IntoIterator<Item = (String, Value)>) {
    if let Ok(mut slot) = ANSWERS.lock() {
        let map = slot.get_or_insert_with(HashMap::new);
        for (key, value) in entries {
            if matches!(value, Value::Undefined) {
                map.remove(&key);
            } else {
                map.insert(key, value);
            }
        }
    }
}

/// A host function asked first for every call, on the HUD's own thread,
/// as the movie makes it: for answers that follow what the movie just did,
/// such as the creator's styles after it picks a class.
type Answerer = Box<dyn FnMut(&str, &[Value]) -> Option<Value> + Send>;
static ANSWERER: std::sync::Mutex<Option<Answerer>> = std::sync::Mutex::new(None);

/// Sets the host function asked before anything else answers a call.
pub fn set_answerer(answerer: impl FnMut(&str, &[Value]) -> Option<Value> + Send + 'static) {
    if let Ok(mut slot) = ANSWERER.lock() {
        *slot = Some(Box::new(answerer));
    }
}

/// Stops answering the movie's calls with the host's answerer.
pub fn clear_answerer() {
    if let Ok(mut slot) = ANSWERER.lock() {
        *slot = None;
    }
}

/// The host's answer to a call, if it has one: its answerer's, else one it
/// set, else character select's own (`getsLegacySurname`, ...).
pub(crate) fn host_answer(name: &str, args: &[Value]) -> Option<Value> {
    if let Ok(mut slot) = ANSWERER.lock()
        && let Some(answer) = slot.as_mut().and_then(|f| f(name, args))
    {
        return Some(answer);
    }
    let set = ANSWERS.lock().ok().and_then(|slot| {
        let map = slot.as_ref()?;
        let key = |v: Option<&Value>| match v {
            Some(Value::Number(n)) => Some(format!("{n}")),
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Bool(b)) => Some(format!("{b}")),
            _ => None,
        };
        let (first, second) = (key(args.first()), key(args.get(1)));
        // `name:first:second` (`getsTaxiRoute:1:3`), then `name:first`, then
        // the name alone.
        first
            .as_ref()
            .zip(second.as_ref())
            .and_then(|(f, s)| map.get(&format!("{name}:{f}:{s}")))
            .or_else(|| first.as_ref().and_then(|f| map.get(&format!("{name}:{f}"))))
            .or_else(|| map.get(name))
            .cloned()
    });
    set.or_else(|| select_answer(name, args))
}

/// What the front end's character select asks the game for besides its
/// list of characters: the account's slots, the legacy name and the eight
/// origin stories. The host sets it ([`set_front_end`]) before the list.
#[derive(Debug, Clone, Default)]
pub struct FrontEnd {
    /// The legacy's surname ("Fuwar" shows as THE FUWAR LEGACY).
    pub legacy: String,
    /// How many characters the account has, and may have.
    pub characters: u32,
    pub max_characters: u32,
    /// Each origin story's icon under `gfx/icons/larger/` and whether it
    /// was finished, in the panel's order: at any difficulty, as a Classic
    /// Venture character and as an Expert one.
    pub stories: Vec<(String, [bool; 3])>,
}

static FRONT_END: std::sync::Mutex<Option<FrontEnd>> = std::sync::Mutex::new(None);

/// Sets what character select is told about the account.
pub fn set_front_end(front: FrontEnd) {
    if let Ok(mut slot) = FRONT_END.lock() {
        *slot = Some(front);
    }
}

fn front_end() -> FrontEnd {
    FRONT_END
        .lock()
        .ok()
        .and_then(|f| f.clone())
        .unwrap_or_default()
}

/// The origin stories panel's three buttons, by the number the movie asks
/// for each one's stories with, and their names in the game's `tooltips`
/// strings: Origin, Veteran and Master Status.
const STORY_STATUSES: [(f64, &str); 3] = [
    (1.0, "loc:818:tooltips:u"),
    (2.0, "loc:817:tooltips:u"),
    (3.0, "loc:816:tooltips:u"),
];

/// `Enums.SUB_SUBSCRIPTION_LEVEL_PREMIUM`: with no account behind the game,
/// the player is a subscriber, and nothing offers a subscription.
const SUBSCRIBER: f64 = 3.0;

/// Character select's questions about the account, answered from
/// [`FrontEnd`] while it is up.
fn select_answer(name: &str, args: &[Value]) -> Option<Value> {
    let root = chosen_root();
    if name == "getsSubscriptionLevel" && root != HUD_ROOT {
        return Some(Value::Number(SUBSCRIBER));
    }
    if root != CHARACTER_SELECT_ROOT {
        return None;
    }
    Some(match name {
        // The account's slots, as six numbers: on this server and in all,
        // the characters and the most allowed, then the active ones here
        // and in all.
        "GetsMaxCharacters" | "getsMaxCharacters" => {
            let f = front_end();
            let (n, max) = (f64::from(f.characters), f64::from(f.max_characters.max(1)));
            Value::List(vec![
                Value::Number(n),
                Value::Number(max),
                Value::Number(n),
                Value::Number(max),
                Value::Number(n),
                Value::Number(n),
            ])
        }
        "getsLegacySurname" => Value::String(front_end().legacy),
        // The panel's buttons: number and name, in turn.
        "cmdGetClassStoryMetaData" => Value::List(
            STORY_STATUSES
                .iter()
                .flat_map(|(id, name)| [Value::Number(*id), Value::String((*name).into())])
                .collect(),
        ),
        // One button's origin stories: icon and finished, in turn.
        "cmdGetClassStoryCompletionData" => {
            let asked = match args.first() {
                Some(Value::Number(n)) => Some(*n),
                Some(Value::String(s)) => s.parse().ok(),
                _ => None,
            };
            let status = STORY_STATUSES
                .iter()
                .position(|(id, _)| Some(*id) == asked)
                .unwrap_or(0);
            Value::List(
                front_end()
                    .stories
                    .into_iter()
                    .flat_map(|(icon, done)| [Value::String(icon), Value::Bool(done[status])])
                    .collect(),
            )
        }
        "GetRotHCEnabled" | "cssIsCharacterLoggedIn" => Value::Bool(false),
        _ => return None,
    })
}

static ROOT: std::sync::Mutex<&'static str> = std::sync::Mutex::new(HUD_ROOT);

/// Which root movie the next HUD starts: [`HUD_ROOT`] unless the host asks
/// for another, such as [`CHARACTER_SELECT_ROOT`] for the front end.
pub fn use_root(root: &'static str) {
    if let Ok(mut slot) = ROOT.lock() {
        *slot = root;
    }
}

pub(crate) fn chosen_root() -> &'static str {
    ROOT.lock().map(|r| *r).unwrap_or(HUD_ROOT)
}

/// Sets the Scaleform behaviours the front end's movies are drawn with,
/// for the root about to start.
pub(crate) fn scaleform_switches(root: &str) {
    use std::sync::atomic::Ordering::Relaxed;
    let select = root == CHARACTER_SELECT_ROOT;
    let create = root == CHARACTER_CREATE_ROOT;
    // The front end's glows are additive pictures that are opaque black
    // around their light (the creator's gender buttons); Scaleform adds
    // their light without covering what is under the HUD.
    ruffle_render_wgpu::SCALEFORM_ADD_KEEPS_ALPHA.store(select || create, Relaxed);
    // Character select is laid out by Scaleform's measure of a clip, which
    // leaves hidden children out: the selected row's collapsed status
    // window would otherwise count its hidden 320-pixel text and stretch
    // the row's end cap far to the left. The in-game HUD keeps Flash's.
    ruffle_core::loader::SCALEFORM_VISIBLE_BOUNDS.store(select, Relaxed);
    // Except the mission log's rewards box: it sizes its background and
    // scroll bar by its icon rows' height, and Flash's measure counts the
    // spare icon slots it hides, so a box SWTOR shows without a scroll bar
    // grew one.
    ruffle_core::loader::set_scaleform_visible_bounds_clips(&[
        "mc_contRewards",
        "mc_contAllRewardIcons",
        "mc_contSelectRewardIcons",
    ]);
    // Its selected row's glow is additive inside a filtered group, and
    // Scaleform lets it brighten the name and icon under it; the creator's
    // gender buttons glow the same way.
    ruffle_core::loader::SCALEFORM_ADDITIVE_GROUPS.store(select || create, Relaxed);
    // The creator's faction page tints the scene with a full-screen
    // multiply (`mc_factionSelect.screenTint`): the host applies it
    // ([`multiply_tint`]).
    ruffle_core::loader::SCALEFORM_MULTIPLY_TO_HOST.store(create, Relaxed);
}

/// Typing for the HUD's text fields, such as the character creator's
/// name: a character, or an editing key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typing {
    Char(char),
    Backspace,
    Delete,
    Left,
    Right,
    Enter,
}

impl Typing {
    /// The same as the HUD's own key input.
    pub fn key(self) -> crate::KeyInput {
        use crate::{KeyInput, TextControlCode};
        match self {
            Typing::Char(c) => KeyInput::Text(c),
            Typing::Backspace => KeyInput::Control(TextControlCode::Backspace),
            Typing::Delete => KeyInput::Control(TextControlCode::Delete),
            Typing::Left => KeyInput::Control(TextControlCode::MoveLeft),
            Typing::Right => KeyInput::Control(TextControlCode::MoveRight),
            Typing::Enter => KeyInput::Control(TextControlCode::Enter),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_answers_batch_inserts_overwrites_and_removes_undefined() {
        let k1 = "testBatchNoteData:101".to_string();
        let k2 = "testBatchNoteText:102".to_string();
        let k3 = "testBatchNoteData:103".to_string();
        set_answer(&k3, Value::Number(9.0));
        set_answers_batch([
            (k1.clone(), Value::Number(12.5)),
            (k2.clone(), Value::String("Jedi Temple".into())),
            (k3.clone(), Value::Undefined),
        ]);
        assert_eq!(host_answer(&k1, &[]), Some(Value::Number(12.5)));
        assert_eq!(
            host_answer(&k2, &[]),
            Some(Value::String("Jedi Temple".into()))
        );
        assert_eq!(host_answer(&k3, &[]), None);
        // Clean up test keys.
        set_answers_batch([
            (k1, Value::Undefined),
            (k2, Value::Undefined),
        ]);
    }

    #[test]
    fn set_answers_batch_preserves_in_batch_order_on_duplicate_keys() {
        let k_remove_after = "testBatchOrder:1".to_string();
        let k_revive_after = "testBatchOrder:2".to_string();
        set_answer(&k_revive_after, Value::Number(1.0));
        set_answers_batch([
            (k_remove_after.clone(), Value::Number(10.0)),
            (k_remove_after.clone(), Value::Number(20.0)),
            (k_remove_after.clone(), Value::Undefined),
            (k_revive_after.clone(), Value::Undefined),
            (k_revive_after.clone(), Value::String("revived".into())),
        ]);
        assert_eq!(host_answer(&k_remove_after, &[]), None);
        assert_eq!(
            host_answer(&k_revive_after, &[]),
            Some(Value::String("revived".into()))
        );
        set_answers_batch([(k_revive_after, Value::Undefined)]);
    }
}
