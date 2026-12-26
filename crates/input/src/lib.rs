//! Devices become **actions**, never the other way round. Gameplay, the UI
//! and the one-button rotation only ever see actions, so keyboard and mouse,
//! a gamepad, or both at once drive the same game, and a control scheme is
//! data (a profile), not code.
//!
//! The Bevy layer feeds `Source` events in (its gamepad support covers
//! Xbox, PlayStation, Switch and Steam Deck pads) and reads `Frame`s out.
//!
//! Gamepads get chords: hold a trigger and a face button picks a slot on
//! another bar (a "cross hotbar"), so 4 face buttons x (none, LT, RT, LT+RT)
//! reach 16 abilities without a mouse.

pub mod graphics;
pub mod options;

use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PadButton {
    South,
    East,
    West,
    North,
    LeftBumper,
    RightBumper,
    LeftTrigger,
    RightTrigger,
    Select,
    Start,
    LeftStick,
    RightStick,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PadAxis {
    LeftX,
    LeftY,
    RightX,
    RightY,
    LeftTrigger,
    RightTrigger,
}

/// A button-like input from any device. Keys are named as the platform
/// layer names them (Bevy's `KeyCode` debug names, e.g. "KeyW").
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    Key(String),
    Mouse(u8),
    Pad(PadButton),
}

/// What the player means. Everything downstream reads these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// Bar 0..4, slot 0..12. The ability in it is the play layer's business.
    Slot {
        bar: u8,
        slot: u8,
    },
    /// The one-button rotation: use whatever the rotation helper suggests.
    Rotation,
    /// The basic attack. Held, it repeats as soon as it can (`play::repeat`).
    Attack,
    /// Lock the current soft target, or unlock (`play::targeting::Soft`).
    LockTarget,
    /// Held: block. Cuts weapon damage, and staggers an enemy whose heavy
    /// blow lands on it (`sim`); no abilities while held.
    Block,
    Jump,
    Dodge,
    Interact,
    Sprint,
    TargetNext,
    TargetPrevious,
    TargetNearest,
    ClearTarget,
    /// Action camera on or off (classic tab-target and mouse cursor otherwise).
    ToggleActionCamera,
    /// In action camera: free the cursor while held, for the UI.
    ShowCursor,
    /// In action camera: free the cursor, or lock it again.
    FreeCursor,
    Menu,
    Map,
    Inventory,
    /// The walk toggle: the player walks instead of running.
    Walk,
    /// Toggles autorun (forward movement until W, S, or AutoRun is pressed again).
    AutoRun,
    /// Swaps the focus target and the primary target (the game's
    /// `SwapFocusAndPrimaryTarget`).
    FocusTarget,
    /// Targets the player character directly (F1).
    TargetSelf,
    /// Toggles crouching in cover.
    TakeCover,
    /// Resets the camera behind the character.
    CameraReset,
    /// Draws the weapon, or puts it away (SWTOR's Z).
    Holster,
    /// Sits on the ground, or stands back up (SWTOR's X).
    Sit,
    /// In action camera: mirrors the over-the-shoulder camera between right and left.
    SwapShoulder,
    /// In action mode: interrupts an enemy cast or channel in a frontal cone.
    Bash,
    /// In action mode: escapes stun, knockdown, or mez with temporary CC immunity.
    BreakFree,
    /// In action mode with Dual 5+1 bars: swaps between Front Bar and Back Bar.
    BarSwap,
    /// In the tactical style: stops the fight, or lets it go on.
    TacticalPause,
    /// In the tactical style: cancels the action lined up last.
    OrderCancel,
    /// In the tactical style: cancels every lined-up action.
    OrderClear,
    /// In the tactical style: moves the action lined up last to the front.
    OrderFirst,
    /// In the tactical style: the chosen card's previous entry.
    PickPrevious,
    /// In the tactical style: the chosen card's next entry.
    PickNext,
    /// In the tactical style: the selector's card to the left.
    PickLeft,
    /// In the tactical style: the selector's card to the right.
    PickRight,
    /// In the tactical style: lines up what the chosen card shows.
    PickUse,
}

/// Held buttons that change what other buttons do (gamepad bars).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    pub lt: bool,
    pub rt: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Binding {
    pub source: Source,
    pub when: Modifiers,
}

/// A control scheme. Several can be active (keyboard and pad together).
#[derive(Debug, Clone)]
pub struct Profile {
    pub binds: HashMap<Binding, Action>,
    pub dead_zone: f32,
    /// Stick look speed, radians a second at full tilt.
    pub look_speed: f32,
    /// Mouse look, as a multiple of the base sensitivity.
    pub mouse_speed: f32,
    /// Looking up and down the other way round.
    pub invert_y: bool,
    /// Which triggers act as bar modifiers. A trigger that isn't one is an
    /// ordinary button (the action scheme's attack on the right trigger).
    pub chord_triggers: Modifiers,
}

impl Default for Profile {
    fn default() -> Self {
        Profile {
            binds: HashMap::new(),
            dead_zone: 0.0,
            look_speed: 1.0,
            mouse_speed: 1.0,
            invert_y: false,
            chord_triggers: Modifiers::default(),
        }
    }
}

/// Where OpenHero keeps its settings (control schemes and the like):
/// `OPENHERO_SETTINGS`, else the platform's data folder
/// (`%APPDATA%\OpenHero\settings`, `~/Library/Application Support/OpenHero/settings`,
/// `~/.local/share/OpenHero/settings`).
pub fn settings_dir() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    if let Ok(p) = std::env::var("OPENHERO_SETTINGS") {
        return Some(PathBuf::from(p));
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.map(|b| b.join("OpenHero").join("settings"))
}

impl Profile {
    /// The profile saved at `path`, or `default` if there is none or it
    /// can't be read (a broken file is reported, never half-loaded).
    pub fn load_or(path: &std::path::Path, default: Profile) -> (Profile, Option<String>) {
        match std::fs::read_to_string(path) {
            Err(_) => (default, None),
            Ok(text) => match Profile::parse(&text) {
                Ok(p) => (p, None),
                Err(e) => (
                    default,
                    Some(format!(
                        "{}: line {}: {}",
                        path.display(),
                        e.line,
                        e.message
                    )),
                ),
            },
        }
    }

    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_text())
    }

    pub fn bind(&mut self, source: Source, when: Modifiers, action: Action) -> &mut Self {
        self.binds.insert(Binding { source, when }, action);
        self
    }

    /// The classic keyboard and mouse scheme, as SWTOR plays: abilities on
    /// the number keys, Tab to target, Shift to toggle running. No block,
    /// dodge, held attack or action camera: SWTOR has none of them
    /// (`keyboard_action` adds them).
    pub fn keyboard_mouse() -> Self {
        let mut p = Profile {
            dead_zone: 0.0,
            look_speed: 1.0,
            ..Default::default()
        };
        let none = Modifiers::default();
        for (i, k) in [
            "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8",
            "Digit9", "Digit0", "Minus", "Equal",
        ]
        .iter()
        .enumerate()
        {
            p.bind(
                Source::Key(k.to_string()),
                none,
                Action::Slot {
                    bar: 0,
                    slot: i as u8,
                },
            );
        }
        p.bind(Source::Key("Space".into()), none, Action::Jump)
            .bind(Source::Key("KeyF".into()), none, Action::Interact)
            .bind(Source::Key("Tab".into()), none, Action::TargetNext)
            .bind(Source::Key("Escape".into()), none, Action::Menu)
            .bind(Source::Key("KeyM".into()), none, Action::Map)
            .bind(Source::Key("KeyI".into()), none, Action::Inventory)
            .bind(Source::Key("KeyR".into()), none, Action::Rotation)
            .bind(Source::Key("ShiftLeft".into()), none, Action::Sprint)
            // SWTOR's keys: / walks, Z draws or puts away the weapon, X sits.
            .bind(Source::Key("Slash".into()), none, Action::Walk)
            .bind(Source::Key("KeyZ".into()), none, Action::Holster)
            .bind(Source::Key("KeyX".into()), none, Action::Sit)
            .bind(Source::Key("NumLock".into()), none, Action::AutoRun)
            // The game's own defaults: F1 targets the player, and Alt+F
            // swaps the focus target and the primary target. F2 to F5
            // target the group's members, which OpenHero does not have.
            .bind(Source::Key("F1".into()), none, Action::TargetSelf)
            .bind(Source::Key("Alt+KeyF".into()), none, Action::FocusTarget)
            .bind(Source::Key("KeyC".into()), none, Action::TakeCover)
            .bind(Source::Key("Home".into()), none, Action::CameraReset);
        p
    }

    /// The opt-in action style on keyboard and mouse: the classic scheme
    /// plus a held attack on the left mouse button, block on Q or the right
    /// mouse button, dodge on Shift, and V for the action camera.
    pub fn keyboard_action() -> Self {
        let mut p = Profile::keyboard_mouse();
        let none = Modifiers::default();
        p.bind(Source::Mouse(0), none, Action::Attack)
            .bind(Source::Mouse(1), none, Action::Block)
            .bind(Source::Key("KeyQ".into()), none, Action::Block)
            .bind(Source::Key("KeyV".into()), none, Action::ToggleActionCamera)
            .bind(Source::Key("AltLeft".into()), none, Action::ShowCursor)
            .bind(Source::Key("KeyB".into()), none, Action::FreeCursor)
            .bind(Source::Key("ShiftLeft".into()), none, Action::Dodge)
            // Right Shift runs, because Shift is the dodge key here.
            .bind(Source::Key("ShiftRight".into()), none, Action::Sprint)
            .bind(Source::Mouse(2), none, Action::Bash)
            .bind(Source::Key("KeyG".into()), none, Action::BreakFree)
            .bind(Source::Key("KeyH".into()), none, Action::SwapShoulder)
            .bind(Source::Key("Backquote".into()), none, Action::BarSwap);
        p
    }

    /// The opt-in tactical style on keyboard and mouse: the classic scheme,
    /// with Space for the pause, the jump on V, and keys for the line of
    /// actions.
    pub fn keyboard_tactical() -> Self {
        let mut p = Profile::keyboard_mouse();
        let none = Modifiers::default();
        p.bind(Source::Key("Space".into()), none, Action::TacticalPause)
            .bind(Source::Key("KeyV".into()), none, Action::Jump)
            .bind(Source::Key("Backspace".into()), none, Action::OrderCancel)
            .bind(
                Source::Key("Alt+Backspace".into()),
                none,
                Action::OrderClear,
            )
            .bind(Source::Key("End".into()), none, Action::OrderFirst)
            .bind(Source::Key("ArrowUp".into()), none, Action::PickPrevious)
            .bind(Source::Key("ArrowDown".into()), none, Action::PickNext)
            .bind(Source::Key("ArrowLeft".into()), none, Action::PickLeft)
            .bind(Source::Key("ArrowRight".into()), none, Action::PickRight)
            .bind(Source::Key("KeyG".into()), none, Action::PickUse);
        p
    }

    /// The tactical style's gamepad scheme: the classic one, with the pause
    /// and the line of actions on D-pad left (alone, and with a trigger), and
    /// the ability selector on the D-pad with the left trigger.
    pub fn gamepad_tactical() -> Self {
        use PadButton::{DPadDown, DPadLeft, DPadRight, DPadUp};
        let mut p = Profile::gamepad();
        let held = |lt, rt| Modifiers { lt, rt };
        p.bind(
            Source::Pad(DPadLeft),
            held(false, false),
            Action::TacticalPause,
        )
        .bind(
            Source::Pad(DPadLeft),
            held(true, false),
            Action::OrderCancel,
        )
        .bind(Source::Pad(DPadLeft), held(false, true), Action::OrderFirst)
        .bind(Source::Pad(DPadLeft), held(true, true), Action::OrderClear)
        .bind(Source::Pad(DPadUp), held(true, false), Action::PickPrevious)
        .bind(Source::Pad(DPadDown), held(true, false), Action::PickNext)
        .bind(Source::Pad(DPadRight), held(true, false), Action::PickRight)
        .bind(Source::Pad(DPadRight), held(false, true), Action::PickUse);
        p
    }

    /// A starting gamepad scheme: face buttons are bar slots, triggers pick
    /// the bar, bumpers target, sticks move and look.
    pub fn gamepad() -> Self {
        use PadButton::*;
        let mut p = Profile {
            dead_zone: 0.15,
            look_speed: 3.0,
            chord_triggers: Modifiers { lt: true, rt: true },
            ..Default::default()
        };
        let faces = [South, East, West, North];
        let bars = [(false, false), (true, false), (false, true), (true, true)];
        for (bar, (lt, rt)) in bars.iter().enumerate() {
            for (slot, b) in faces.iter().enumerate() {
                p.bind(
                    Source::Pad(*b),
                    Modifiers { lt: *lt, rt: *rt },
                    Action::Slot {
                        bar: bar as u8,
                        slot: slot as u8,
                    },
                );
            }
        }
        let none = Modifiers::default();
        p.bind(Source::Pad(RightBumper), none, Action::TargetNext)
            .bind(Source::Pad(LeftBumper), none, Action::TargetPrevious)
            .bind(Source::Pad(RightStick), none, Action::TargetNearest)
            .bind(Source::Pad(LeftStick), none, Action::Sprint)
            .bind(Source::Pad(DPadDown), none, Action::Interact)
            .bind(Source::Pad(DPadUp), none, Action::Rotation)
            .bind(Source::Pad(DPadRight), none, Action::Jump)
            .bind(Source::Pad(Start), none, Action::Menu)
            .bind(Source::Pad(Select), none, Action::Map);
        p
    }

    /// The Elder Scrolls Online inspired action-camera gamepad scheme:
    /// right trigger attacks (tap light, hold heavy), left trigger blocks,
    /// `West`/`North`/`East`/`LeftBumper`/`RightBumper` fire the five active
    /// bar slots (`LeftBumper + RightBumper` for the 6th Ultimate slot in
    /// `play`), `South` jumps (`LeftTrigger + South` dodges), `DPadLeft` swaps
    /// bars, `DPadDown` interacts, `DPadRight` swaps shoulder, `LeftStick`
    /// sprints, and `RightStick` sets Target Focus.
    pub fn gamepad_action() -> Self {
        use PadButton::*;
        let mut p = Profile {
            dead_zone: 0.15,
            look_speed: 3.0,
            chord_triggers: Modifiers {
                lt: false,
                rt: false,
            },
            ..Default::default()
        };
        let none = Modifiers::default();
        p.bind(Source::Pad(RightTrigger), none, Action::Attack)
            .bind(Source::Pad(LeftTrigger), none, Action::Block)
            .bind(Source::Pad(West), none, Action::Slot { bar: 0, slot: 0 })
            .bind(Source::Pad(North), none, Action::Slot { bar: 0, slot: 1 })
            .bind(Source::Pad(East), none, Action::Slot { bar: 0, slot: 2 })
            .bind(
                Source::Pad(LeftBumper),
                none,
                Action::Slot { bar: 0, slot: 3 },
            )
            .bind(
                Source::Pad(RightBumper),
                none,
                Action::Slot { bar: 0, slot: 4 },
            )
            .bind(Source::Pad(South), none, Action::Jump)
            .bind(Source::Pad(DPadLeft), none, Action::BarSwap)
            .bind(Source::Pad(DPadDown), none, Action::Interact)
            .bind(Source::Pad(DPadUp), none, Action::Rotation)
            .bind(Source::Pad(DPadRight), none, Action::SwapShoulder)
            .bind(Source::Pad(LeftStick), none, Action::Sprint)
            .bind(Source::Pad(RightStick), none, Action::LockTarget)
            .bind(Source::Pad(Start), none, Action::Menu)
            .bind(Source::Pad(Select), none, Action::ToggleActionCamera);
        p
    }
}

// ---------------------------------------------------------------------
// Profiles as files: what an options screen saves and players share
// ---------------------------------------------------------------------
//
// ```text
// dead_zone 0.15
// look_speed 3
// chord lt            # which triggers pick bars: lt, rt, both, none
// bind pad:south lt = slot 1 0
// bind key:KeyR = rotation
// bind mouse:0 = attack
// ```

impl PadButton {
    const ALL: [(PadButton, &'static str); 16] = [
        (PadButton::South, "south"),
        (PadButton::East, "east"),
        (PadButton::West, "west"),
        (PadButton::North, "north"),
        (PadButton::LeftBumper, "lb"),
        (PadButton::RightBumper, "rb"),
        (PadButton::LeftTrigger, "lt"),
        (PadButton::RightTrigger, "rt"),
        (PadButton::Select, "select"),
        (PadButton::Start, "start"),
        (PadButton::LeftStick, "ls"),
        (PadButton::RightStick, "rs"),
        (PadButton::DPadUp, "up"),
        (PadButton::DPadDown, "down"),
        (PadButton::DPadLeft, "left"),
        (PadButton::DPadRight, "right"),
    ];
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(b, _)| *b == self).unwrap().1
    }
    pub fn from_name(n: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, s)| *s == n).map(|(b, _)| *b)
    }
}

const SIMPLE_ACTIONS: [(Action, &str); 39] = [
    (Action::Rotation, "rotation"),
    (Action::Attack, "attack"),
    (Action::LockTarget, "lock_target"),
    (Action::Block, "block"),
    (Action::Jump, "jump"),
    (Action::Dodge, "dodge"),
    (Action::Interact, "interact"),
    (Action::Sprint, "sprint"),
    (Action::Walk, "walk"),
    (Action::AutoRun, "autorun"),
    (Action::TargetNext, "target_next"),
    (Action::TargetPrevious, "target_previous"),
    (Action::TargetNearest, "target_nearest"),
    (Action::ClearTarget, "clear_target"),
    (Action::FocusTarget, "focus_target"),
    (Action::TargetSelf, "target_self"),
    (Action::TakeCover, "take_cover"),
    (Action::CameraReset, "camera_reset"),
    (Action::ToggleActionCamera, "toggle_action_camera"),
    (Action::ShowCursor, "show_cursor"),
    (Action::FreeCursor, "free_cursor"),
    (Action::Menu, "menu"),
    (Action::Map, "map"),
    (Action::Inventory, "inventory"),
    (Action::Holster, "holster"),
    (Action::Sit, "sit"),
    (Action::SwapShoulder, "swap_shoulder"),
    (Action::Bash, "bash"),
    (Action::BreakFree, "break_free"),
    (Action::BarSwap, "bar_swap"),
    (Action::TacticalPause, "tactical_pause"),
    (Action::OrderCancel, "order_cancel"),
    (Action::OrderClear, "order_clear"),
    (Action::OrderFirst, "order_first"),
    (Action::PickPrevious, "pick_previous"),
    (Action::PickNext, "pick_next"),
    (Action::PickLeft, "pick_left"),
    (Action::PickRight, "pick_right"),
    (Action::PickUse, "pick_use"),
];

impl Action {
    pub fn to_text(self) -> String {
        match self {
            Action::Slot { bar, slot } => format!("slot {bar} {slot}"),
            a => SIMPLE_ACTIONS
                .iter()
                .find(|(x, _)| *x == a)
                .unwrap()
                .1
                .to_string(),
        }
    }
    pub fn parse(t: &str) -> Option<Self> {
        let w: Vec<_> = t.split_whitespace().collect();
        match w.as_slice() {
            ["slot", bar, slot] => Some(Action::Slot {
                bar: bar.parse().ok()?,
                slot: slot.parse().ok()?,
            }),
            [name] => SIMPLE_ACTIONS
                .iter()
                .find(|(_, s)| s == name)
                .map(|(a, _)| *a),
            _ => None,
        }
    }
}

impl Source {
    pub fn to_text(&self) -> String {
        match self {
            Source::Key(k) => format!("key:{k}"),
            Source::Mouse(b) => format!("mouse:{b}"),
            Source::Pad(b) => format!("pad:{}", b.name()),
        }
    }
    pub fn parse(t: &str) -> Option<Self> {
        let (kind, v) = t.split_once(':')?;
        match kind {
            "key" => Some(Source::Key(v.into())),
            "mouse" => v.parse().ok().map(Source::Mouse),
            "pad" => PadButton::from_name(v).map(Source::Pad),
            _ => None,
        }
    }
}

fn modifiers_text(m: Modifiers) -> &'static str {
    match (m.lt, m.rt) {
        (false, false) => "none",
        (true, false) => "lt",
        (false, true) => "rt",
        (true, true) => "both",
    }
}
fn parse_modifiers(t: &str) -> Option<Modifiers> {
    Some(match t {
        "none" => Modifiers::default(),
        "lt" => Modifiers {
            lt: true,
            rt: false,
        },
        "rt" => Modifiers {
            lt: false,
            rt: true,
        },
        "both" => Modifiers { lt: true, rt: true },
        _ => return None,
    })
}

#[derive(Debug, PartialEq)]
pub struct ProfileError {
    pub line: usize,
    pub message: String,
}

impl Profile {
    /// The profile as text, sorted so saving the same profile twice gives
    /// the same file.
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "dead_zone {}\nlook_speed {}\nmouse_speed {}\ninvert_y {}\nchord {}\n",
            self.dead_zone,
            self.look_speed,
            self.mouse_speed,
            self.invert_y,
            modifiers_text(self.chord_triggers)
        );
        let mut binds: Vec<_> = self
            .binds
            .iter()
            .map(|(b, a)| {
                let when = if b.when == Modifiers::default() {
                    String::new()
                } else {
                    format!(" {}", modifiers_text(b.when))
                };
                format!("bind {}{} = {}\n", b.source.to_text(), when, a.to_text())
            })
            .collect();
        binds.sort();
        out.extend(binds);
        out
    }

    /// Reads a profile. Unknown lines are errors with their line number, so
    /// a hand-edited file never half-loads silently.
    pub fn parse(text: &str) -> Result<Profile, ProfileError> {
        let mut p = Profile::default();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap().trim();
            if line.is_empty() {
                continue;
            }
            let err = |m: &str| ProfileError {
                line: n + 1,
                message: m.into(),
            };
            let (key, rest) = line
                .split_once(' ')
                .ok_or_else(|| err("expected a setting and a value"))?;
            match key {
                "dead_zone" => {
                    p.dead_zone = rest
                        .trim()
                        .parse()
                        .map_err(|_| err("dead_zone needs a number"))?
                }
                "look_speed" => {
                    p.look_speed = rest
                        .trim()
                        .parse()
                        .map_err(|_| err("look_speed needs a number"))?
                }
                "mouse_speed" => {
                    p.mouse_speed = rest
                        .trim()
                        .parse()
                        .map_err(|_| err("mouse_speed needs a number"))?
                }
                "invert_y" => {
                    p.invert_y = rest
                        .trim()
                        .parse()
                        .map_err(|_| err("invert_y is true or false"))?
                }
                "chord" => {
                    p.chord_triggers = parse_modifiers(rest.trim())
                        .ok_or_else(|| err("chord is lt, rt, both or none"))?
                }
                "bind" => {
                    let (lhs, action) =
                        rest.split_once('=').ok_or_else(|| err("bind needs `=`"))?;
                    let mut w = lhs.split_whitespace();
                    let source = w
                        .next()
                        .and_then(Source::parse)
                        .ok_or_else(|| err("unknown input, e.g. key:KeyR, mouse:0, pad:south"))?;
                    let when = match w.next() {
                        None => Modifiers::default(),
                        Some(m) => {
                            parse_modifiers(m).ok_or_else(|| err("modifier is lt, rt or both"))?
                        }
                    };
                    let action =
                        Action::parse(action.trim()).ok_or_else(|| err("unknown action"))?;
                    p.binds.insert(Binding { source, when }, action);
                }
                _ => return Err(err(&format!("unknown setting `{key}`"))),
            }
        }
        Ok(p)
    }

    /// Rebinds `action` to `source` (an options screen's "press a button"),
    /// freeing whatever `source` did before. Returns the action it replaced.
    pub fn rebind(&mut self, action: Action, source: Source, when: Modifiers) -> Option<Action> {
        self.binds.retain(|_, a| *a != action);
        self.binds.insert(Binding { source, when }, action)
    }
}

/// Compact zero-allocation bitset of held [`Action`]s (`Copy`, 16 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HeldActions(u128);

impl HeldActions {
    fn bit(action: Action) -> Option<u128> {
        let idx = match action {
            Action::Slot { bar, slot } if bar < 4 && slot < 12 => (bar as u32) * 12 + slot as u32,
            Action::Slot { .. } => return None,
            Action::Rotation => 48,
            Action::Attack => 49,
            Action::LockTarget => 50,
            Action::Block => 51,
            Action::Jump => 52,
            Action::Dodge => 53,
            Action::Interact => 54,
            Action::Sprint => 55,
            Action::TargetNext => 56,
            Action::TargetPrevious => 57,
            Action::TargetNearest => 58,
            Action::ClearTarget => 59,
            Action::ToggleActionCamera => 60,
            Action::ShowCursor => 61,
            Action::Menu => 62,
            Action::Map => 63,
            Action::Inventory => 64,
            Action::Walk => 65,
            Action::AutoRun => 66,
            Action::FocusTarget => 67,
            Action::TargetSelf => 68,
            Action::TakeCover => 69,
            Action::CameraReset => 70,
            Action::Holster => 71,
            Action::Sit => 72,
            Action::FreeCursor => 73,
            Action::SwapShoulder => 74,
            Action::Bash => 75,
            Action::BreakFree => 76,
            Action::BarSwap => 77,
            Action::TacticalPause => 78,
            Action::OrderCancel => 79,
            Action::OrderClear => 80,
            Action::OrderFirst => 81,
            Action::PickPrevious => 82,
            Action::PickNext => 83,
            Action::PickLeft => 84,
            Action::PickRight => 85,
            Action::PickUse => 86,
        };
        Some(1u128 << idx)
    }

    pub fn insert(&mut self, action: Action) -> bool {
        let Some(b) = Self::bit(action) else {
            return false;
        };
        let was_absent = (self.0 & b) == 0;
        self.0 |= b;
        was_absent
    }

    pub fn remove(&mut self, action: &Action) -> bool {
        let Some(b) = Self::bit(*action) else {
            return false;
        };
        let was_present = (self.0 & b) != 0;
        self.0 &= !b;
        was_present
    }

    pub fn contains(&self, action: &Action) -> bool {
        Self::bit(*action).is_some_and(|b| (self.0 & b) != 0)
    }

    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    pub fn len(&self) -> usize {
        self.0.count_ones() as usize
    }
}

/// One frame of input, as actions.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub pressed: Vec<Action>,
    pub held: HeldActions,
    pub released: Vec<Action>,
    /// Movement, x right / y forward, length at most 1.
    pub movement: (f32, f32),
    /// Camera look, radians this frame (mouse delta or right stick).
    pub look: (f32, f32),
    /// Which bar a gamepad's triggers are selecting, for the UI to show.
    pub modifiers: Modifiers,
    /// The device that last gave input: the UI shows its button prompts.
    pub last_device: Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Device {
    #[default]
    KeyboardMouse,
    Gamepad,
}

/// Turns device state into `Frame`s.
#[derive(Default)]
pub struct Mapper {
    pub profiles: Vec<Profile>,
    down: HashSet<Source>,
    /// Which action each held source started, so releasing a face button
    /// after letting go of its trigger releases the right action.
    active: HashMap<Source, Action>,
    axes: HashMap<PadAxis, f32>,
    keys_move: (f32, f32),
    mouse: (f32, f32),
    frame: Frame,
}

/// Trigger travel that counts as held for chords.
const TRIGGER_HELD: f32 = 0.5;

impl Mapper {
    pub fn new(profiles: Vec<Profile>) -> Self {
        Mapper {
            profiles,
            ..Default::default()
        }
    }

    /// Lets go of everything held, as if every button were released: for
    /// when a menu takes over input. Each held action comes back released.
    pub fn release_all(&mut self) {
        let sources: Vec<Source> = self.down.iter().cloned().collect();
        for s in sources {
            self.release(s);
        }
        self.axes.clear();
        self.keys_move = (0.0, 0.0);
        self.mouse = (0.0, 0.0);
    }

    /// The bar modifiers held right now (for rebinding a chord).
    pub fn modifiers(&self) -> Modifiers {
        let chord = |f: fn(&Modifiers) -> bool| self.profiles.iter().any(|p| f(&p.chord_triggers));
        let t = |b| self.down.contains(&Source::Pad(b));
        Modifiers {
            lt: chord(|m| m.lt) && t(PadButton::LeftTrigger),
            rt: chord(|m| m.rt) && t(PadButton::RightTrigger),
        }
    }

    fn lookup(&self, source: &Source) -> Option<Action> {
        // Keyboard and mouse ignore pad chords.
        let when = if matches!(source, Source::Pad(_)) {
            self.modifiers()
        } else {
            Modifiers::default()
        };
        self.profiles.iter().find_map(|p| {
            p.binds
                .get(&Binding {
                    source: source.clone(),
                    when,
                })
                .copied()
        })
    }

    fn device(&mut self, s: &Source) {
        self.frame.last_device = if matches!(s, Source::Pad(_)) {
            Device::Gamepad
        } else {
            Device::KeyboardMouse
        };
    }

    /// The chord a key makes with the Ctrl, Alt, and Shift keys held now,
    /// such as `Alt+KeyF` or `Shift+KeyF`. `None` when no modifier is held or
    /// `s` is not a key or is a modifier itself.
    fn chord_of(&self, s: &Source) -> Option<Source> {
        let Source::Key(k) = s else { return None };
        const CTRL: [&str; 2] = ["ControlLeft", "ControlRight"];
        const ALT: [&str; 2] = ["AltLeft", "AltRight"];
        const SHIFT: [&str; 2] = ["ShiftLeft", "ShiftRight"];
        if CTRL.contains(&k.as_str()) || ALT.contains(&k.as_str()) || SHIFT.contains(&k.as_str()) {
            return None;
        }
        let held = |names: [&str; 2]| {
            names
                .iter()
                .any(|n| self.down.contains(&Source::Key((*n).into())))
        };
        let mut prefix = String::new();
        if held(CTRL) {
            prefix.push_str("Ctrl+");
        }
        if held(ALT) {
            prefix.push_str("Alt+");
        }
        if held(SHIFT) {
            prefix.push_str("Shift+");
        }
        (!prefix.is_empty()).then(|| Source::Key(format!("{prefix}{k}")))
    }

    /// Presses `s`. A key pressed with Ctrl or Alt held starts the chord's
    /// action when the chord is bound (`Alt+KeyF`), and the key's own
    /// action otherwise, so a held modifier never stops movement keys.
    pub fn press(&mut self, s: Source) {
        self.device(&s);
        if !self.down.insert(s.clone()) {
            return;
        }
        let action = self
            .chord_of(&s)
            .and_then(|c| self.lookup(&c))
            .or_else(|| self.lookup(&s));
        if let Some(a) = action {
            self.active.insert(s, a);
            // Already held from another device: one action, not two presses.
            if self.frame.held.insert(a) {
                self.frame.pressed.push(a);
            }
        }
    }

    pub fn release(&mut self, s: Source) {
        self.down.remove(&s);
        if let Some(a) = self.active.remove(&s) {
            self.frame.released.push(a);
            if !self.active.values().any(|x| *x == a) {
                self.frame.held.remove(&a);
            }
        }
    }

    pub fn axis(&mut self, a: PadAxis, v: f32) {
        if v.abs() > 0.3 {
            self.frame.last_device = Device::Gamepad;
        }
        let before = self.axes.insert(a, v).unwrap_or(0.0);
        // Analog triggers act as buttons past the halfway point.
        let button = match a {
            PadAxis::LeftTrigger => Some(PadButton::LeftTrigger),
            PadAxis::RightTrigger => Some(PadButton::RightTrigger),
            _ => None,
        };
        if let Some(b) = button {
            match (before > TRIGGER_HELD, v > TRIGGER_HELD) {
                (false, true) => self.press(Source::Pad(b)),
                (true, false) => self.release(Source::Pad(b)),
                _ => {}
            }
        }
    }
    /// WASD-style movement from the platform layer, x right / y forward.
    pub fn key_movement(&mut self, x: f32, y: f32) {
        self.keys_move = (x, y);
    }
    pub fn mouse_motion(&mut self, dx: f32, dy: f32) {
        self.mouse.0 += dx;
        self.mouse.1 += dy;
        self.frame.last_device = Device::KeyboardMouse;
    }

    /// This frame's actions. Pressed and released lists start empty again.
    pub fn finish(&mut self, dt: f32) -> Frame {
        let dead = self
            .profiles
            .iter()
            .map(|p| p.dead_zone)
            .fold(0.0, f32::max);
        let look_speed = self
            .profiles
            .iter()
            .map(|p| p.look_speed)
            .fold(1.0, f32::max);
        let stick = |x: f32, y: f32| radial_dead_zone(x, y, dead);
        let ax = |a| self.axes.get(&a).copied().unwrap_or(0.0);
        let (mx, my) = stick(ax(PadAxis::LeftX), ax(PadAxis::LeftY));
        let (kx, ky) = self.keys_move;
        let (x, y) = (mx + kx, my + ky);
        let len = (x * x + y * y).sqrt();
        self.frame.movement = if len > 1.0 {
            (x / len, y / len)
        } else {
            (x, y)
        };
        let (rx, ry) = stick(ax(PadAxis::RightX), ax(PadAxis::RightY));
        let mouse_speed = self
            .profiles
            .iter()
            .map(|p| p.mouse_speed)
            .fold(0.0, f32::max)
            .max(0.01);
        let invert = if self.profiles.iter().any(|p| p.invert_y) {
            -1.0
        } else {
            1.0
        };
        self.frame.look = (
            self.mouse.0 * 0.0025 * mouse_speed + rx * look_speed * dt,
            (self.mouse.1 * 0.0025 * mouse_speed + ry * look_speed * dt) * invert,
        );
        self.mouse = (0.0, 0.0);
        self.frame.modifiers = self.modifiers();
        let next = Frame {
            held: self.frame.held,
            last_device: self.frame.last_device,
            ..Default::default()
        };
        std::mem::replace(&mut self.frame, next)
    }
}

/// A radial dead zone, rescaled so motion starts smoothly at its edge.
pub fn radial_dead_zone(x: f32, y: f32, dead: f32) -> (f32, f32) {
    let len = (x * x + y * y).sqrt();
    if len <= dead || len == 0.0 {
        return (0.0, 0.0);
    }
    let scaled = ((len - dead) / (1.0 - dead)).min(1.0);
    (x / len * scaled, y / len * scaled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use PadButton::*;

    #[test]
    fn alt_f_swaps_the_focus_and_f_still_interacts() {
        let key = |k: &str| Source::Key(k.into());
        let mut m = Mapper::new(vec![Profile::keyboard_mouse()]);
        m.press(key("KeyF"));
        assert_eq!(m.finish(0.016).pressed, vec![Action::Interact]);
        m.release(key("KeyF"));
        m.finish(0.016);
        m.press(key("AltLeft"));
        m.press(key("KeyF"));
        assert_eq!(m.finish(0.016).pressed, vec![Action::FocusTarget]);
        // Releasing the key releases the chord's action, whatever the
        // modifier did first.
        m.release(key("AltLeft"));
        m.release(key("KeyF"));
        assert_eq!(m.finish(0.016).released, vec![Action::FocusTarget]);
    }

    #[test]
    fn a_modifier_held_does_not_stop_an_unbound_chord_key() {
        let key = |k: &str| Source::Key(k.into());
        let mut m = Mapper::new(vec![Profile::keyboard_mouse()]);
        m.press(key("ControlLeft"));
        m.press(key("F1"));
        assert_eq!(m.finish(0.016).pressed, vec![Action::TargetSelf]);
    }

    #[test]
    fn shift_chords_fire_without_breaking_standalone_shift() {
        let key = |k: &str| Source::Key(k.into());
        let mut p = Profile::keyboard_action();
        p.bind(key("Shift+KeyF"), Modifiers::default(), Action::FocusTarget);
        let mut m = Mapper::new(vec![p]);

        m.press(key("ShiftLeft"));
        assert_eq!(m.finish(0.016).pressed, vec![Action::Dodge]);

        m.press(key("KeyF"));
        assert_eq!(m.finish(0.016).pressed, vec![Action::FocusTarget]);

        m.release(key("ShiftLeft"));
        m.release(key("KeyF"));
        let released = m.finish(0.016).released;
        assert!(released.contains(&Action::Dodge));
        assert!(released.contains(&Action::FocusTarget));
    }

    #[test]
    fn f2_no_longer_sets_the_focus() {
        let mut m = Mapper::new(vec![Profile::keyboard_mouse()]);
        m.press(Source::Key("F2".into()));
        assert!(m.finish(0.016).pressed.is_empty());
    }

    #[test]
    fn chords_pick_bars() {
        let mut m = Mapper::new(vec![Profile::gamepad()]);
        m.press(Source::Pad(South));
        assert_eq!(
            m.finish(0.016).pressed,
            vec![Action::Slot { bar: 0, slot: 0 }]
        );
        m.release(Source::Pad(South));
        m.axis(PadAxis::LeftTrigger, 1.0);
        m.press(Source::Pad(North));
        let f = m.finish(0.016);
        assert_eq!(f.pressed, vec![Action::Slot { bar: 1, slot: 3 }]);
        assert!(f.modifiers.lt);
        // Letting go of the trigger first still releases bar 1's slot.
        m.axis(PadAxis::LeftTrigger, 0.0);
        m.release(Source::Pad(North));
        assert_eq!(
            m.finish(0.016).released,
            vec![Action::Slot { bar: 1, slot: 3 }]
        );
    }

    #[test]
    fn action_scheme_eso_triggers_and_slots() {
        let mut m = Mapper::new(vec![Profile::gamepad_action()]);
        m.axis(PadAxis::RightTrigger, 0.9);
        m.axis(PadAxis::LeftTrigger, 0.9);
        let f = m.finish(0.016);
        assert_eq!(f.pressed, vec![Action::Attack, Action::Block]);
        assert!(
            !f.modifiers.rt && !f.modifiers.lt,
            "triggers are ordinary buttons in ESO action scheme"
        );
        m.press(Source::Pad(West));
        assert_eq!(
            m.finish(0.016).pressed,
            vec![Action::Slot { bar: 0, slot: 0 }]
        );
        m.release(Source::Pad(West));
        m.press(Source::Pad(RightBumper));
        assert_eq!(
            m.finish(0.016).pressed,
            vec![Action::Slot { bar: 0, slot: 4 }]
        );
        m.release(Source::Pad(RightBumper));
        m.press(Source::Pad(DPadLeft));
        assert_eq!(m.finish(0.016).pressed, vec![Action::BarSwap]);
        m.release(Source::Pad(DPadLeft));
        m.axis(PadAxis::RightTrigger, 0.1);
        m.axis(PadAxis::LeftTrigger, 0.1);
        let released = m.finish(0.016).released;
        assert!(released.contains(&Action::Attack) && released.contains(&Action::Block));
    }

    #[test]
    fn both_devices_at_once() {
        let mut m = Mapper::new(vec![Profile::keyboard_action(), Profile::gamepad()]);
        m.press(Source::Key("KeyR".into()));
        m.press(Source::Pad(DPadUp));
        let f = m.finish(0.016);
        assert_eq!(f.pressed, vec![Action::Rotation]);
        assert_eq!(f.last_device, Device::Gamepad);
    }

    #[test]
    fn profiles_round_trip_as_text() {
        for p in [
            Profile::keyboard_mouse(),
            Profile::keyboard_action(),
            Profile::gamepad(),
            Profile::gamepad_action(),
        ] {
            let text = p.to_text();
            let back = Profile::parse(&text).unwrap();
            assert_eq!(back.binds, p.binds);
            assert_eq!(back.chord_triggers, p.chord_triggers);
            assert_eq!(back.to_text(), text);
        }
        let e = Profile::parse("dead_zone 0.1\nbind pad:nope = jump\n").unwrap_err();
        assert_eq!(e.line, 2);
    }

    #[test]
    fn settings_save_and_load() {
        let dir = std::env::temp_dir().join(format!("input_settings_{}", std::process::id()));
        let path = dir.join("pad.txt");
        let mut p = Profile::gamepad_action();
        p.look_speed = 4.5;
        p.invert_y = true;
        p.save(&path).unwrap();
        let (back, warn) = Profile::load_or(&path, Profile::default());
        assert!(warn.is_none());
        assert_eq!((back.look_speed, back.invert_y), (4.5, true));
        std::fs::write(&path, "look_speed fast\n").unwrap();
        let (back, warn) = Profile::load_or(&path, Profile::gamepad_action());
        assert!(warn.unwrap().contains("line 1"));
        assert_eq!(
            back.binds,
            Profile::gamepad_action().binds,
            "a broken file falls back whole"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn release_all_lets_go() {
        let mut m = Mapper::new(vec![Profile::gamepad_action()]);
        m.axis(PadAxis::RightTrigger, 1.0);
        m.axis(PadAxis::LeftTrigger, 1.0);
        m.finish(0.016);
        m.release_all();
        let f = m.finish(0.016);
        assert!(f.released.contains(&Action::Attack) && f.released.contains(&Action::Block));
        assert!(f.held.is_empty());
    }

    #[test]
    fn invert_and_mouse_speed() {
        let mut p = Profile::keyboard_mouse();
        p.mouse_speed = 2.0;
        p.invert_y = true;
        let mut m = Mapper::new(vec![p]);
        m.mouse_motion(100.0, 100.0);
        let (x, y) = m.finish(0.016).look;
        assert!((x - 0.5).abs() < 1e-6 && (y + 0.5).abs() < 1e-6);
    }

    #[test]
    fn rebinding_moves_an_action() {
        let mut p = Profile::gamepad_action();
        let old = p.rebind(
            Action::Rotation,
            Source::Pad(DPadLeft),
            Modifiers::default(),
        );
        assert_eq!(old, Some(Action::BarSwap), "bar swap lost its button");
        assert_eq!(
            p.binds.values().filter(|a| **a == Action::Rotation).count(),
            1
        );
    }

    #[test]
    fn dead_zone_and_clamped_movement() {
        assert_eq!(radial_dead_zone(0.1, 0.0, 0.15), (0.0, 0.0));
        let (x, _) = radial_dead_zone(1.0, 0.0, 0.15);
        assert!((x - 1.0).abs() < 1e-6);
        let mut m = Mapper::new(vec![Profile::gamepad()]);
        m.axis(PadAxis::LeftX, 1.0);
        m.axis(PadAxis::LeftY, 1.0);
        let (x, y) = m.finish(0.016).movement;
        assert!(((x * x + y * y).sqrt() - 1.0).abs() < 1e-5);
    }
}
