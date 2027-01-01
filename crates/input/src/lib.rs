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
//! reach 16 abilities without a mouse. The action scheme holds a bumper
//! instead, because its triggers block and attack.

pub mod graphics;
pub mod options;
pub mod window_sizes;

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
    /// Held: the keys for slots 1 to 6 of the main bar use slots 7 to 12
    /// (`Mapper::press`).
    AbilityGroup,
    /// Held: the ability wheel is open, if its option is on (`play::wheel`).
    AbilityWheel,
    /// Held: moves to the left without turning (SWTOR's Q).
    StrafeLeft,
    /// Held: moves to the right without turning (SWTOR's E).
    StrafeRight,
    /// Held: turns the character to the left (SWTOR's A). It strafes while
    /// the right mouse button is held, and in the action camera.
    TurnLeft,
    /// Held: turns the character to the right (SWTOR's D). It strafes while
    /// the right mouse button is held, and in the action camera.
    TurnRight,
    /// Hides the whole HUD, or shows it again.
    ToggleHud,
    /// Opens or closes the character sheet.
    CharacterSheet,
    /// Opens or closes the abilities window.
    Abilities,
    /// Opens or closes the mission log.
    MissionLog,
    /// Opens or closes the companions window.
    Companions,
    /// Opens or closes the mail window.
    Mail,
    /// Opens or closes the codex.
    Codex,
    /// Opens or closes the collections window.
    Collections,
    /// Opens or closes the crew skills window.
    CrewSkills,
    /// Opens or closes the Preferences window.
    Preferences,
    /// Opens the ring of windows. Holding a gamepad's menu button gives it
    /// too ([`Mapper::pass_hold_time`]).
    WindowRing,
}

/// Held buttons that change what other buttons do (gamepad bars).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    pub lt: bool,
    pub rt: bool,
    pub lb: bool,
    pub rb: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers::triggers(false, false);
    pub const LB: Modifiers = Modifiers {
        lb: true,
        ..Modifiers::NONE
    };
    pub const RB: Modifiers = Modifiers {
        rb: true,
        ..Modifiers::NONE
    };

    /// The triggers alone, with no bumper held.
    pub const fn triggers(lt: bool, rt: bool) -> Modifiers {
        Modifiers {
            lt,
            rt,
            lb: false,
            rb: false,
        }
    }

    /// Each modifier with its name in a profile file.
    fn named(self) -> [(bool, &'static str); 4] {
        [
            (self.lt, "lt"),
            (self.rt, "rt"),
            (self.lb, "lb"),
            (self.rb, "rb"),
        ]
    }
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
    /// A bumper works the same way.
    pub chord_triggers: Modifiers,
    /// Which set of default action controls this profile has been brought up
    /// to ([`Profile::migrate_action`]). It is 0 in the other styles, and in
    /// a file saved before the marker existed.
    pub action_version: u32,
    /// This profile had the ability wheel's key once
    /// ([`Profile::add_wheel_key`]). A player who removed the key does not
    /// get it back.
    pub wheel_key: bool,
    /// This profile had the default keys for strafing and turning once
    /// ([`Profile::add_steer_keys`]). A player who removed one does not get
    /// it back.
    pub steer_keys: bool,
    /// This profile had the default key for hiding the HUD once
    /// ([`Profile::add_hud_key`]). A player who removed it does not get it
    /// back.
    pub hud_key: bool,
    /// This profile had the default gamepad chord for the inventory once
    /// ([`Profile::add_inventory_button`]). A player who removed it does not
    /// get it back.
    pub inventory_button: bool,
}

/// The default key for hiding the HUD.
const HUD_KEY: &str = "Alt+KeyZ";

/// SWTOR's keys for strafing. The action style uses both keys for something
/// else.
const STRAFE_KEYS: [(&str, Action); 2] =
    [("KeyQ", Action::StrafeLeft), ("KeyE", Action::StrafeRight)];
/// SWTOR's keys for turning. Every style has them.
const TURN_KEYS: [(&str, Action); 2] = [("KeyA", Action::TurnLeft), ("KeyD", Action::TurnRight)];

/// The current set of default action controls.
pub const ACTION_VERSION: u32 = 1;

/// What the action scheme's gamepad does while a bumper is held. The first
/// list is the right bumper's, and the second is the left bumper's.
const RB_CHORDS: [(PadButton, Action); 5] = [
    (PadButton::West, Action::Slot { bar: 0, slot: 3 }),
    (PadButton::North, Action::Slot { bar: 0, slot: 4 }),
    (PadButton::East, Action::Slot { bar: 0, slot: 5 }),
    (PadButton::South, Action::Slot { bar: 0, slot: 6 }),
    (PadButton::DPadDown, Action::Slot { bar: 0, slot: 11 }),
];
const LB_CHORDS: [(PadButton, Action); 5] = [
    (PadButton::West, Action::Slot { bar: 0, slot: 7 }),
    (PadButton::North, Action::Slot { bar: 0, slot: 8 }),
    (PadButton::East, Action::Slot { bar: 0, slot: 9 }),
    (PadButton::South, Action::Slot { bar: 0, slot: 10 }),
    (PadButton::DPadUp, Action::Rotation),
];

impl Default for Profile {
    fn default() -> Self {
        Profile {
            binds: HashMap::new(),
            dead_zone: 0.0,
            look_speed: 1.0,
            mouse_speed: 1.0,
            invert_y: false,
            chord_triggers: Modifiers::default(),
            action_version: 0,
            wheel_key: false,
            steer_keys: false,
            hud_key: false,
            inventory_button: false,
        }
    }
}

/// The other bumper, for a bumper.
fn other_bumper(s: &Source) -> Option<Source> {
    match s {
        Source::Pad(PadButton::LeftBumper) => Some(Source::Pad(PadButton::RightBumper)),
        Source::Pad(PadButton::RightBumper) => Some(Source::Pad(PadButton::LeftBumper)),
        _ => None,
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
            .bind(Source::Key("Home".into()), none, Action::CameraReset)
            .bind(Source::Key("KeyT".into()), none, Action::AbilityWheel)
            .bind(Source::Key(HUD_KEY.into()), none, Action::ToggleHud);
        for (key, action) in STRAFE_KEYS.into_iter().chain(TURN_KEYS) {
            p.bind(Source::Key(key.into()), none, action);
        }
        p.wheel_key = true;
        p.steer_keys = true;
        p.hud_key = true;
        p
    }

    /// The opt-in action style on keyboard and mouse: the classic scheme
    /// plus a held attack on the left mouse button, block on Q or the right
    /// mouse button, target lock on the middle mouse button, dodge on Shift,
    /// and V for the action camera. The client turns block into aim for a
    /// ranged character. Bash has no key, because a left click while
    /// blocking bashes. E held turns the keys 1 to 6 into slots 7 to 12.
    /// Q and E are taken, so strafing has no key of its own here.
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
            .bind(Source::Mouse(2), none, Action::LockTarget)
            .bind(Source::Key("KeyE".into()), none, Action::AbilityGroup)
            .bind(Source::Key("KeyG".into()), none, Action::BreakFree)
            .bind(Source::Key("KeyH".into()), none, Action::SwapShoulder)
            .bind(Source::Key("Backquote".into()), none, Action::BarSwap);
        p.action_version = ACTION_VERSION;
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
        let held = Modifiers::triggers;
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
    /// the bar, bumpers target, sticks move and look. Select opens the map,
    /// and the inventory while the left trigger is held.
    pub fn gamepad() -> Self {
        use PadButton::*;
        let mut p = Profile {
            dead_zone: 0.15,
            look_speed: 3.0,
            chord_triggers: Modifiers::triggers(true, true),
            ..Default::default()
        };
        let faces = [South, East, West, North];
        let bars = [(false, false), (true, false), (false, true), (true, true)];
        for (bar, (lt, rt)) in bars.iter().enumerate() {
            for (slot, b) in faces.iter().enumerate() {
                p.bind(
                    Source::Pad(*b),
                    Modifiers::triggers(*lt, *rt),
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
        p.add_inventory_button();
        p
    }

    /// The action style's gamepad scheme. The left trigger blocks or aims,
    /// and the right trigger attacks. X, Y and B use slots 1 to 3. With the
    /// right bumper held, X, Y, B, A and D-pad down use slots 4 to 7 and 12.
    /// With the left bumper held, X, Y, B and A use slots 8 to 11, and D-pad
    /// up is the one-button rotation. A jumps, and dodges while the left
    /// trigger is held. The right stick's click locks the target, the left
    /// stick's click sprints, D-pad up takes cover, D-pad down interacts,
    /// D-pad left swaps bars and D-pad right swaps the camera's shoulder.
    /// Both bumpers held together open the ability wheel. Select switches the
    /// action camera, and opens the inventory while the left bumper is held.
    pub fn gamepad_action() -> Self {
        use PadButton::*;
        let mut p = Profile {
            dead_zone: 0.15,
            look_speed: 3.0,
            chord_triggers: Modifiers {
                lb: true,
                rb: true,
                ..Modifiers::NONE
            },
            action_version: ACTION_VERSION,
            wheel_key: true,
            ..Default::default()
        };
        let none = Modifiers::default();
        p.bind(Source::Pad(RightTrigger), none, Action::Attack)
            .bind(Source::Pad(LeftTrigger), none, Action::Block)
            .bind(Source::Pad(West), none, Action::Slot { bar: 0, slot: 0 })
            .bind(Source::Pad(North), none, Action::Slot { bar: 0, slot: 1 })
            .bind(Source::Pad(East), none, Action::Slot { bar: 0, slot: 2 })
            .bind(Source::Pad(South), none, Action::Jump)
            .bind(Source::Pad(DPadLeft), none, Action::BarSwap)
            .bind(Source::Pad(DPadDown), none, Action::Interact)
            .bind(Source::Pad(DPadUp), none, Action::TakeCover)
            .bind(Source::Pad(DPadRight), none, Action::SwapShoulder)
            .bind(Source::Pad(LeftStick), none, Action::Sprint)
            .bind(Source::Pad(RightStick), none, Action::LockTarget)
            .bind(Source::Pad(Start), none, Action::Menu)
            .bind(Source::Pad(Select), none, Action::ToggleActionCamera)
            // The bumpers can go down in either order (`Mapper::lookup`).
            .bind(Source::Pad(RightBumper), Modifiers::LB, Action::AbilityWheel);
        for (when, chords) in [(Modifiers::RB, RB_CHORDS), (Modifiers::LB, LB_CHORDS)] {
            for (button, action) in chords {
                p.bind(Source::Pad(button), when, action);
            }
        }
        p.add_inventory_button();
        p
    }

    /// Whether any key or button does `action`.
    pub fn has_action(&self, action: Action) -> bool {
        self.binds.values().any(|a| *a == action)
    }

    /// Binds `source` only if nothing is bound to it with these modifiers.
    fn bind_unused(&mut self, source: Source, when: Modifiers, action: Action) {
        self.binds.entry(Binding { source, when }).or_insert(action);
    }

    /// Brings a saved action profile up to the current default controls, once.
    /// Only a button that still does what the old defaults gave it changes,
    /// so a key the player chose stays. Returns true when the profile has to
    /// be saved, which keeps the marker that stops a second run.
    ///
    /// Call it only on a profile of the action style.
    pub fn migrate_action(&mut self) -> bool {
        if self.action_version >= ACTION_VERSION {
            return false;
        }
        self.action_version = ACTION_VERSION;
        let is_pad = |b: &Binding| matches!(b.source, Source::Pad(_));
        let has_pad = self.binds.keys().any(is_pad);
        let has_keys = self.binds.keys().any(|b| !is_pad(b));
        if has_keys {
            self.migrate_action_keys();
        }
        if has_pad {
            self.migrate_action_pad();
            self.add_inventory_button();
        }
        true
    }

    /// The middle mouse button moves from Bash to the target lock, and the
    /// new ability group key is added.
    fn migrate_action_keys(&mut self) {
        let none = Modifiers::default();
        // A file this old names no style, so reading it added the strafe
        // keys if Q or E was free ([`Profile::add_steer_keys`]). The action
        // style has none, and E is the ability group key.
        for (key, action) in STRAFE_KEYS {
            let default = Binding {
                source: Source::Key(key.into()),
                when: none,
            };
            if self.binds.get(&default) == Some(&action) {
                self.binds.remove(&default);
            }
        }
        let middle = Binding {
            source: Source::Mouse(2),
            when: none,
        };
        if !self.has_action(Action::LockTarget) && self.binds.get(&middle) == Some(&Action::Bash) {
            self.binds.insert(middle, Action::LockTarget);
        }
        if !self.has_action(Action::AbilityGroup) {
            self.bind_unused(Source::Key("KeyE".into()), none, Action::AbilityGroup);
        }
    }

    /// The bumpers become modifiers if both still have their old slots, or
    /// none at all. D-pad up then takes cover if it is still the rotation.
    fn migrate_action_pad(&mut self) {
        let none = Modifiers::default();
        let plain = |b: PadButton| Binding {
            source: Source::Pad(b),
            when: none,
        };
        let bumpers = [(PadButton::LeftBumper, 3), (PadButton::RightBumper, 4)];
        let free = bumpers.iter().all(|(b, slot)| {
            self.binds.get(&plain(*b)).is_none_or(|a| {
                *a == Action::Slot {
                    bar: 0,
                    slot: *slot,
                }
            })
        });
        if free {
            for (b, _) in bumpers {
                self.binds.remove(&plain(b));
            }
            self.chord_triggers.lb = true;
            self.chord_triggers.rb = true;
            for (when, chords) in [(Modifiers::RB, RB_CHORDS), (Modifiers::LB, LB_CHORDS)] {
                for (button, action) in chords {
                    self.bind_unused(Source::Pad(button), when, action);
                }
            }
            let up = plain(PadButton::DPadUp);
            if !self.has_action(Action::TakeCover) && self.binds.get(&up) == Some(&Action::Rotation)
            {
                self.binds.insert(up, Action::TakeCover);
            }
        }
        if !self.has_action(Action::TakeCover) {
            self.bind_unused(Source::Pad(PadButton::DPadUp), none, Action::TakeCover);
        }
    }

    /// Gives a profile saved before the ability wheel its default key, once:
    /// T on the keyboard, and both bumpers on a pad that uses them as
    /// modifiers. A key that already does something stays as it is. Returns
    /// true when the profile has to be saved.
    ///
    /// Call it when the player switches the wheel on, and when a profile is
    /// loaded with the wheel on. `has_action` then says whether the wheel has
    /// a key at all.
    pub fn add_wheel_key(&mut self) -> bool {
        if self.wheel_key {
            return false;
        }
        if !self.has_action(Action::AbilityWheel) {
            if self
                .binds
                .keys()
                .any(|b| !matches!(b.source, Source::Pad(_)))
            {
                self.bind_unused(
                    Source::Key("KeyT".into()),
                    Modifiers::default(),
                    Action::AbilityWheel,
                );
            }
            let (left, right) = (PadButton::LeftBumper, PadButton::RightBumper);
            let taken = self.binds.contains_key(&Binding {
                source: Source::Pad(left),
                when: Modifiers::RB,
            });
            if self.chord_triggers.lb && self.chord_triggers.rb && !taken {
                self.bind_unused(Source::Pad(right), Modifiers::LB, Action::AbilityWheel);
            }
        }
        self.wheel_key = self.has_action(Action::AbilityWheel);
        self.wheel_key
    }

    /// Gives a keyboard profile saved before strafing and turning could be
    /// rebound their default keys, once: A and D turn, and Q and E strafe. A
    /// key that already does something stays as it is, and the action
    /// style's profile gets no strafe keys. [`Profile::parse`] calls it, so
    /// every loaded profile has the keys.
    fn add_steer_keys(&mut self) {
        let is_pad = |b: &Binding| matches!(b.source, Source::Pad(_));
        if self.steer_keys || self.binds.keys().all(is_pad) {
            return;
        }
        self.steer_keys = true;
        let strafes = self.action_version == 0;
        let strafe = STRAFE_KEYS.into_iter().filter(|_| strafes);
        for (key, action) in strafe.chain(TURN_KEYS) {
            if !self.has_action(action) {
                self.bind_unused(Source::Key(key.into()), Modifiers::default(), action);
            }
        }
    }

    /// Gives a keyboard profile saved before the HUD could be hidden the
    /// default key for it, once. A key that already does something stays as
    /// it is. [`Profile::parse`] calls it.
    fn add_hud_key(&mut self) {
        let is_pad = |b: &Binding| matches!(b.source, Source::Pad(_));
        if self.hud_key || self.binds.keys().all(is_pad) {
            return;
        }
        self.hud_key = true;
        if !self.has_action(Action::ToggleHud) {
            self.bind_unused(
                Source::Key(HUD_KEY.into()),
                Modifiers::default(),
                Action::ToggleHud,
            );
        }
    }

    /// Gives a gamepad profile saved before the inventory had a button its
    /// default chord, once: Select with the left trigger held, or with the
    /// left bumper where the bumpers are the modifiers. A chord that already
    /// does something stays as it is. A profile without either modifier has
    /// no chord to give. [`Profile::parse`] calls it.
    fn add_inventory_button(&mut self) {
        let is_pad = |b: &Binding| matches!(b.source, Source::Pad(_));
        if self.inventory_button || !self.binds.keys().any(is_pad) {
            return;
        }
        let when = if self.chord_triggers.lt {
            Modifiers::triggers(true, false)
        } else if self.chord_triggers.lb {
            Modifiers::LB
        } else {
            return;
        };
        self.inventory_button = true;
        if !self.has_action(Action::Inventory) {
            self.bind_unused(Source::Pad(PadButton::Select), when, Action::Inventory);
        }
    }

    /// The modifiers to save with a button pressed while `held` were down.
    /// Only the ones this profile uses as modifiers count, and a bumper is
    /// not its own modifier.
    pub fn chord_for(&self, source: &Source, held: Modifiers) -> Modifiers {
        let used = self.chord_triggers;
        Modifiers {
            lt: held.lt && used.lt,
            rt: held.rt && used.rt,
            lb: held.lb && used.lb && *source != Source::Pad(PadButton::LeftBumper),
            rb: held.rb && used.rb && *source != Source::Pad(PadButton::RightBumper),
        }
    }
}

// ---------------------------------------------------------------------
// Profiles as files: what an options screen saves and players share
// ---------------------------------------------------------------------
//
// ```text
// dead_zone 0.15
// look_speed 3
// chord lt            # what picks bars: none, both (lt and rt), or any of
//                     # lt, rt, lb and rb joined with +
// action_controls 1   # the action style's default controls, already updated
// wheel_key true      # the ability wheel's default key was added already
// steer_keys true     # the strafe and turn keys were added already
// hud_key true        # the key that hides the HUD was added already
// inventory_button true   # the pad's inventory chord was added already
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

const SIMPLE_ACTIONS: [(Action, &str); 56] = [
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
    (Action::AbilityGroup, "ability_group"),
    (Action::AbilityWheel, "ability_wheel"),
    (Action::StrafeLeft, "strafe_left"),
    (Action::StrafeRight, "strafe_right"),
    (Action::TurnLeft, "turn_left"),
    (Action::TurnRight, "turn_right"),
    (Action::ToggleHud, "toggle_hud"),
    (Action::CharacterSheet, "character_sheet"),
    (Action::Abilities, "abilities"),
    (Action::MissionLog, "mission_log"),
    (Action::Companions, "companions"),
    (Action::Mail, "mail"),
    (Action::Codex, "codex"),
    (Action::Collections, "collections"),
    (Action::CrewSkills, "crew_skills"),
    (Action::Preferences, "preferences"),
    (Action::WindowRing, "window_ring"),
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

fn modifiers_text(m: Modifiers) -> String {
    if m == Modifiers::default() {
        return "none".into();
    }
    if m == Modifiers::triggers(true, true) {
        return "both".into();
    }
    let held: Vec<_> = m
        .named()
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
    held.join("+")
}
fn parse_modifiers(t: &str) -> Option<Modifiers> {
    match t {
        "none" => return Some(Modifiers::default()),
        "both" => return Some(Modifiers::triggers(true, true)),
        _ => {}
    }
    let mut m = Modifiers::default();
    for name in t.split('+') {
        match name {
            "lt" => m.lt = true,
            "rt" => m.rt = true,
            "lb" => m.lb = true,
            "rb" => m.rb = true,
            _ => return None,
        }
    }
    Some(m)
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
        // Only the action style's files have the marker.
        if self.action_version > 0 {
            out.push_str(&format!("action_controls {}\n", self.action_version));
        }
        if self.wheel_key {
            out.push_str("wheel_key true\n");
        }
        if self.steer_keys {
            out.push_str("steer_keys true\n");
        }
        if self.hud_key {
            out.push_str("hud_key true\n");
        }
        if self.inventory_button {
            out.push_str("inventory_button true\n");
        }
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
                    p.chord_triggers = parse_modifiers(rest.trim()).ok_or_else(|| {
                        err("chord is none, both, or lt, rt, lb and rb joined with +")
                    })?
                }
                "wheel_key" => {
                    p.wheel_key = rest
                        .trim()
                        .parse()
                        .map_err(|_| err("wheel_key is true or false"))?
                }
                "steer_keys" => {
                    p.steer_keys = rest
                        .trim()
                        .parse()
                        .map_err(|_| err("steer_keys is true or false"))?
                }
                "hud_key" => {
                    p.hud_key = rest
                        .trim()
                        .parse()
                        .map_err(|_| err("hud_key is true or false"))?
                }
                "inventory_button" => {
                    p.inventory_button = rest
                        .trim()
                        .parse()
                        .map_err(|_| err("inventory_button is true or false"))?
                }
                "action_controls" => {
                    p.action_version = rest
                        .trim()
                        .parse()
                        .map_err(|_| err("action_controls needs a whole number"))?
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
                        Some(m) => parse_modifiers(m).ok_or_else(|| {
                            err("modifier is both, or lt, rt, lb and rb joined with +")
                        })?,
                    };
                    let action =
                        Action::parse(action.trim()).ok_or_else(|| err("unknown action"))?;
                    p.binds.insert(Binding { source, when }, action);
                }
                _ => return Err(err(&format!("unknown setting `{key}`"))),
            }
        }
        p.add_steer_keys();
        p.add_hud_key();
        p.add_inventory_button();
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
            Action::AbilityGroup => 87,
            Action::AbilityWheel => 88,
            Action::StrafeLeft => 89,
            Action::StrafeRight => 90,
            Action::TurnLeft => 91,
            Action::TurnRight => 92,
            Action::ToggleHud => 93,
            Action::CharacterSheet => 94,
            Action::Abilities => 95,
            Action::MissionLog => 96,
            Action::Companions => 97,
            Action::Mail => 98,
            Action::Codex => 99,
            Action::Collections => 100,
            Action::CrewSkills => 101,
            Action::Preferences => 102,
            Action::WindowRing => 103,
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
    /// Actions that no key or button holds any more.
    pub released: Vec<Action>,
    /// Movement, x right / y forward, length at most 1. The left stick alone
    /// always gives a length of 1, because its tilt chooses between walking
    /// and running (`stick_walk`) and not the speed.
    pub movement: (f32, f32),
    /// The left stick is tilted only a little, so the character walks for as
    /// long as it is. The walk toggle is separate and stays as it was.
    pub stick_walk: bool,
    /// Camera look, radians this frame (mouse delta or right stick).
    pub look: (f32, f32),
    /// The right stick itself after its dead zone, x right / y down, length
    /// at most 1. The ability wheel points with it.
    pub right_stick: (f32, f32),
    /// Which bar a gamepad's triggers or bumpers are selecting, for the UI
    /// to show.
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
    /// The left stick was tilted far enough to run ([`STICK_RUN_TILT`]) and
    /// has not come back below [`STICK_WALK_TILT`] since.
    stick_runs: bool,
    mouse: (f32, f32),
    /// A gamepad button bound to [`Action::Menu`] that is down.
    pad_menu: Option<PadMenu>,
    frame: Frame,
}

/// A gamepad's menu button from its press to its release. The press alone
/// does nothing, because a tap and a hold mean different things.
struct PadMenu {
    source: Source,
    /// How long it has been held, in seconds.
    held: f32,
    /// It went down since the last [`Mapper::pass_hold_time`], so the time
    /// that passed before the press does not count.
    fresh: bool,
    /// The hold gave [`Action::WindowRing`], so the release gives nothing.
    rang: bool,
}

/// How long a gamepad's menu button has to be held for the ring of windows,
/// in seconds. A shorter press is a tap and opens the menu.
pub const START_HOLD_SECONDS: f32 = 0.35;

/// Trigger travel that counts as held for chords.
const TRIGGER_HELD: f32 = 0.5;

/// A left stick tilted at least this far makes the character run. The tilt is
/// measured from the edge of the dead zone (0) to the rim (1). SWTOR has no
/// value to copy, so both thresholds are OpenHero's own choice.
pub const STICK_RUN_TILT: f32 = 0.6;
/// A running character goes back to a walk below this tilt. It is lower than
/// [`STICK_RUN_TILT`], so a stick held near the edge does not switch back and
/// forth.
pub const STICK_WALK_TILT: f32 = 0.5;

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
        // The player did not let go of the menu button, so this is no tap.
        self.pad_menu = None;
        let sources: Vec<Source> = self.down.iter().cloned().collect();
        for s in sources {
            self.release(s);
        }
        self.axes.clear();
        self.keys_move = (0.0, 0.0);
        self.mouse = (0.0, 0.0);
    }

    /// Lets go of everything the gamepad holds, for when a menu takes the
    /// gamepad and leaves the keyboard and the mouse to the game. A menu
    /// button that was still down does not count as a tap.
    pub fn release_pad(&mut self) {
        self.pad_menu = None;
        let sources: Vec<Source> = self
            .down
            .iter()
            .filter(|s| matches!(s, Source::Pad(_)))
            .cloned()
            .collect();
        for s in sources {
            self.release(s);
        }
        self.axes.clear();
    }

    /// The gamepad was used outside the game, such as in a menu, so the HUD
    /// shows its button prompts.
    pub fn saw_gamepad(&mut self) {
        self.frame.last_device = Device::Gamepad;
    }

    /// Counts `seconds` of real time for a held gamepad menu button. The
    /// game's clock would be wrong, because the ability wheel slows it. After
    /// [`START_HOLD_SECONDS`] the frame gets [`Action::WindowRing`], once.
    /// Call it each frame after the presses and releases, before
    /// [`Mapper::finish`].
    pub fn pass_hold_time(&mut self, seconds: f32) {
        let Some(menu) = &mut self.pad_menu else {
            return;
        };
        if std::mem::take(&mut menu.fresh) || menu.rang {
            return;
        }
        menu.held += seconds;
        if menu.held >= START_HOLD_SECONDS {
            menu.rang = true;
            self.frame.pressed.push(Action::WindowRing);
        }
    }

    /// The bar modifiers held right now (for rebinding a chord).
    pub fn modifiers(&self) -> Modifiers {
        let chord = |f: fn(&Modifiers) -> bool| self.profiles.iter().any(|p| f(&p.chord_triggers));
        let t = |b| self.down.contains(&Source::Pad(b));
        Modifiers {
            lt: chord(|m| m.lt) && t(PadButton::LeftTrigger),
            rt: chord(|m| m.rt) && t(PadButton::RightTrigger),
            lb: chord(|m| m.lb) && t(PadButton::LeftBumper),
            rb: chord(|m| m.rb) && t(PadButton::RightBumper),
        }
    }

    /// What a bumper does while the other one is held. The two make one
    /// chord, so it does not matter which of them the binding names.
    fn bumper_pair(&self, source: &Source) -> Option<Action> {
        let other = other_bumper(source)?;
        [source.clone(), other].into_iter().find_map(|source| {
            let when = if source == Source::Pad(PadButton::LeftBumper) {
                Modifiers::RB
            } else {
                Modifiers::LB
            };
            let chord = Binding { source, when };
            self.profiles
                .iter()
                .find_map(|p| p.binds.get(&chord).copied())
        })
    }

    fn lookup(&self, source: &Source) -> Option<Action> {
        // Keyboard and mouse ignore pad chords.
        let when = if matches!(source, Source::Pad(_)) {
            self.modifiers()
        } else {
            Modifiers::default()
        };
        let find = |when: Modifiers| {
            self.profiles.iter().find_map(|p| {
                p.binds
                    .get(&Binding {
                        source: source.clone(),
                        when,
                    })
                    .copied()
            })
        };
        if when.lb
            && when.rb
            && let Some(a) = self.bumper_pair(source)
        {
            return Some(a);
        }
        // A button with no meaning under the held bumpers keeps its plain
        // one, so the player can attack and block with a bumper held.
        find(when)
            .or_else(|| find(Modifiers { lb: false, ..when }))
            .or_else(|| find(Modifiers { rb: false, ..when }))
            .or_else(|| find(Modifiers::triggers(when.lt, when.rt)))
    }

    fn device(&mut self, s: &Source) {
        self.frame.last_device = if matches!(s, Source::Pad(_)) {
            Device::Gamepad
        } else {
            Device::KeyboardMouse
        };
    }

    /// Whether any key or button holds `action` now.
    pub fn is_held(&self, action: Action) -> bool {
        self.frame.held.contains(&action)
    }

    /// The action that `s` started and still holds.
    pub fn action_of(&self, s: &Source) -> Option<Action> {
        self.active.get(s).copied()
    }

    /// Lets go of every key that `is_down` says is up. A key can come up
    /// while a conversation or a list has the keyboard, and the mapper never
    /// hears of it. Without this the character would go on turning.
    pub fn release_missed_keys(&mut self, is_down: impl Fn(&str) -> bool) {
        let up: Vec<Source> = self
            .down
            .iter()
            .filter(|s| matches!(s, Source::Key(k) if !is_down(k)))
            .cloned()
            .collect();
        for s in up {
            self.release(s);
        }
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
    /// action otherwise, so a held modifier never stops movement keys. With
    /// the ability group key held, slots 1 to 6 become slots 7 to 12.
    ///
    /// A gamepad button bound to [`Action::Menu`] gives nothing yet. Its
    /// release gives the menu, unless it was held long enough for the ring of
    /// windows ([`Mapper::pass_hold_time`]).
    pub fn press(&mut self, s: Source) {
        self.device(&s);
        if !self.down.insert(s.clone()) {
            return;
        }
        let action = self
            .chord_of(&s)
            .and_then(|c| self.lookup(&c))
            .or_else(|| self.lookup(&s));
        let grouped =
            !matches!(s, Source::Pad(_)) && self.frame.held.contains(&Action::AbilityGroup);
        let action = match action {
            Some(Action::Slot { bar: 0, slot }) if grouped && slot < 6 => Some(Action::Slot {
                bar: 0,
                slot: slot + 6,
            }),
            a => a,
        };
        if action == Some(Action::Menu) && matches!(s, Source::Pad(_)) {
            if self.pad_menu.is_none() {
                self.pad_menu = Some(PadMenu {
                    source: s,
                    held: 0.0,
                    fresh: true,
                    rang: false,
                });
            }
            return;
        }
        if let Some(a) = action {
            self.active.insert(s, a);
            // Already held from another device: one action, not two presses.
            if self.frame.held.insert(a) {
                self.frame.pressed.push(a);
            }
        }
    }

    /// Lets go of `s`. Its action counts as released only when no other key
    /// or button still holds it, so a block held with Q and the right mouse
    /// button goes on until both are up. What both bumpers together started
    /// ends with the first bumper that goes up.
    pub fn release(&mut self, s: Source) {
        if let Some(menu) = self.pad_menu.take_if(|menu| menu.source == s)
            && !menu.rang
        {
            self.frame.pressed.push(Action::Menu);
        }
        let m = self.modifiers();
        let pair = other_bumper(&s).filter(|other| {
            m.lb && m.rb
                && self.active.contains_key(other)
                && self.active.get(other).copied() == self.bumper_pair(other)
        });
        self.down.remove(&s);
        self.end(&s);
        if let Some(other) = pair {
            self.end(&other);
        }
    }

    /// Ends what `s` started, unless something else still holds it.
    fn end(&mut self, s: &Source) {
        if let Some(a) = self.active.remove(s)
            && !self.active.values().any(|x| *x == a)
        {
            self.frame.released.push(a);
            self.frame.held.remove(&a);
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
        let tilt = (mx * mx + my * my).sqrt();
        self.stick_runs = tilt >= STICK_RUN_TILT || (self.stick_runs && tilt >= STICK_WALK_TILT);
        // Movement keys always run, also with the stick tilted a little.
        let stick_alone = tilt > 0.0 && (kx, ky) == (0.0, 0.0);
        self.frame.stick_walk = stick_alone && !self.stick_runs;
        let (x, y) = if stick_alone {
            (mx / tilt, my / tilt)
        } else {
            (mx + kx, my + ky)
        };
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
        self.frame.right_stick = (rx, ry);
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
    fn the_action_pad_blocks_and_attacks_with_the_triggers() {
        let mut m = Mapper::new(vec![Profile::gamepad_action()]);
        m.axis(PadAxis::RightTrigger, 0.9);
        m.axis(PadAxis::LeftTrigger, 0.9);
        let f = m.finish(0.016);
        assert_eq!(f.pressed, vec![Action::Attack, Action::Block]);
        assert_eq!(f.modifiers, Modifiers::default());
        m.press(Source::Pad(South));
        assert_eq!(m.finish(0.016).pressed, vec![Action::Jump]);
        m.release(Source::Pad(South));
        m.axis(PadAxis::RightTrigger, 0.1);
        m.axis(PadAxis::LeftTrigger, 0.1);
        let released = m.finish(0.016).released;
        assert!(released.contains(&Action::Attack) && released.contains(&Action::Block));
        // A held bumper does nothing alone and leaves the triggers working.
        m.press(Source::Pad(RightBumper));
        m.axis(PadAxis::RightTrigger, 0.9);
        let f = m.finish(0.016);
        assert_eq!(f.pressed, vec![Action::Attack]);
        assert!(f.modifiers.rb && !f.modifiers.lb);
    }

    /// Everything the pad reaches with each bumper alone, or neither.
    fn pad_reach(p: &Profile) -> Vec<Action> {
        let mut out = vec![];
        for bumper in [None, Some(LeftBumper), Some(RightBumper)] {
            for (button, _) in PadButton::ALL {
                if [LeftBumper, RightBumper].contains(&button) {
                    continue;
                }
                let mut m = Mapper::new(vec![p.clone()]);
                if let Some(b) = bumper {
                    m.press(Source::Pad(b));
                    m.finish(0.016);
                }
                m.press(Source::Pad(button));
                out.extend(m.finish(0.016).pressed);
            }
        }
        out
    }

    fn assert_pad_reaches_everything(p: &Profile) {
        let reach = pad_reach(p);
        for slot in 0..12 {
            assert!(
                reach.contains(&Action::Slot { bar: 0, slot }),
                "slot {slot}"
            );
        }
        for a in [
            Action::Jump,
            Action::Interact,
            Action::LockTarget,
            Action::Sprint,
            Action::TakeCover,
            Action::Rotation,
            Action::Attack,
            Action::Block,
        ] {
            assert!(reach.contains(&a), "{a:?}");
        }
    }

    #[test]
    fn the_action_pad_reaches_all_twelve_slots() {
        assert_pad_reaches_everything(&Profile::gamepad_action());
        // Letting go of the bumper first still releases its slot.
        let mut m = Mapper::new(vec![Profile::gamepad_action()]);
        m.press(Source::Pad(RightBumper));
        m.press(Source::Pad(West));
        assert_eq!(
            m.finish(0.016).pressed,
            vec![Action::Slot { bar: 0, slot: 3 }]
        );
        m.release(Source::Pad(RightBumper));
        m.release(Source::Pad(West));
        assert_eq!(
            m.finish(0.016).released,
            vec![Action::Slot { bar: 0, slot: 3 }]
        );
    }

    #[test]
    fn bumpers_change_nothing_in_the_other_styles() {
        for p in [Profile::gamepad(), Profile::gamepad_tactical()] {
            assert!(!p.chord_triggers.lb && !p.chord_triggers.rb);
            assert!(!p.to_text().contains("action_controls"));
            let mut m = Mapper::new(vec![p]);
            m.press(Source::Pad(RightBumper));
            m.press(Source::Pad(South));
            let f = m.finish(0.016);
            assert_eq!(
                f.pressed,
                vec![Action::TargetNext, Action::Slot { bar: 0, slot: 0 }]
            );
            assert_eq!(f.modifiers, Modifiers::default());
        }
    }

    #[test]
    fn block_goes_on_while_either_button_holds_it() {
        let q = || Source::Key("KeyQ".into());
        for (first, second) in [(q(), Source::Mouse(1)), (Source::Mouse(1), q())] {
            let mut m = Mapper::new(vec![Profile::keyboard_action()]);
            m.press(q());
            m.press(Source::Mouse(1));
            assert_eq!(m.finish(0.016).pressed, vec![Action::Block]);
            m.release(first);
            let f = m.finish(0.016);
            assert!(f.released.is_empty());
            assert!(f.held.contains(&Action::Block));
            m.release(second);
            let f = m.finish(0.016);
            assert_eq!(f.released, vec![Action::Block]);
            assert!(!f.held.contains(&Action::Block));
        }
        // Letting go of everything reports the shared action once.
        let mut m = Mapper::new(vec![Profile::keyboard_action()]);
        m.press(q());
        m.press(Source::Mouse(1));
        m.finish(0.016);
        m.release_all();
        assert_eq!(m.finish(0.016).released, vec![Action::Block]);
    }

    #[test]
    fn the_ability_group_key_reaches_the_second_half_of_the_bar() {
        let key = |k: &str| Source::Key(k.into());
        let slot = |slot| Action::Slot { bar: 0, slot };
        let mut m = Mapper::new(vec![Profile::keyboard_action()]);
        m.press(key("KeyE"));
        m.finish(0.016);
        for (i, k) in ["Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6"]
            .iter()
            .enumerate()
        {
            m.press(key(k));
            assert_eq!(m.finish(0.016).pressed, vec![slot(i as u8 + 6)]);
            m.release(key(k));
            m.finish(0.016);
        }
        // Key 7 keeps its own slot. The group key can come up first.
        m.press(key("Digit7"));
        assert_eq!(m.finish(0.016).pressed, vec![slot(6)]);
        m.release(key("Digit7"));
        m.press(key("Digit1"));
        m.finish(0.016);
        m.release(key("KeyE"));
        m.release(key("Digit1"));
        assert_eq!(
            m.finish(0.016).released,
            vec![Action::AbilityGroup, slot(6)]
        );
        m.press(key("Digit1"));
        assert_eq!(m.finish(0.016).pressed, vec![slot(0)]);
    }

    /// The action keyboard's defaults before the target lock had a button.
    fn old_action_keys() -> Profile {
        let mut p = Profile::keyboard_action();
        p.binds
            .retain(|_, a| ![Action::AbilityGroup, Action::AbilityWheel].contains(a));
        p.bind(Source::Mouse(2), Modifiers::default(), Action::Bash);
        p.action_version = 0;
        p.wheel_key = false;
        p
    }

    /// The action pad's defaults before the bumpers were modifiers.
    fn old_action_pad() -> Profile {
        let mut p = Profile::gamepad_action();
        p.binds.retain(|b, _| b.when == Modifiers::default());
        p.chord_triggers = Modifiers::default();
        let none = Modifiers::default();
        p.bind(Source::Pad(DPadUp), none, Action::Rotation)
            .bind(
                Source::Pad(LeftBumper),
                none,
                Action::Slot { bar: 0, slot: 3 },
            )
            .bind(
                Source::Pad(RightBumper),
                none,
                Action::Slot { bar: 0, slot: 4 },
            );
        p.action_version = 0;
        p.wheel_key = false;
        p.inventory_button = false;
        p
    }

    #[test]
    fn untouched_old_action_profiles_get_the_new_defaults() {
        for (old, new) in [
            (old_action_keys(), Profile::keyboard_action()),
            (old_action_pad(), Profile::gamepad_action()),
        ] {
            let text = old.to_text();
            assert!(!text.contains("action_controls"));
            let mut p = Profile::parse(&text).unwrap();
            assert!(p.migrate_action());
            assert!(!p.has_action(Action::AbilityWheel));
            assert!(p.add_wheel_key());
            assert_eq!(p.binds, new.binds);
            assert_eq!(p.chord_triggers, new.chord_triggers);
            assert!(!p.migrate_action(), "it runs once");
        }
    }

    #[test]
    fn the_migration_runs_once_even_after_a_save() {
        let mut p = old_action_keys();
        assert!(p.migrate_action());
        // The player wants Bash back on the middle button.
        p.rebind(Action::Bash, Source::Mouse(2), Modifiers::default());
        let mut back = Profile::parse(&p.to_text()).unwrap();
        assert!(!back.migrate_action());
        assert_eq!(back.binds, p.binds);
        // The defaults never need it, so no file is written for them.
        assert!(!Profile::keyboard_action().migrate_action());
        assert!(!Profile::gamepad_action().migrate_action());
    }

    #[test]
    fn the_migration_never_takes_a_key_the_player_chose() {
        let none = Modifiers::default();
        let plain = |source| Binding { source, when: none };
        let middle = plain(Source::Mouse(2));
        let e = plain(Source::Key("KeyE".into()));

        // The lock already has a key, so the middle button stays Bash.
        let mut p = old_action_keys();
        p.bind(Source::Key("KeyT".into()), none, Action::LockTarget)
            .bind(e.source.clone(), none, Action::Holster);
        let before = p.binds.clone();
        assert!(p.migrate_action());
        assert_eq!(p.binds, before);

        // The middle button does something else, so it stays.
        let mut p = old_action_keys();
        p.bind(Source::Mouse(2), none, Action::Jump);
        p.migrate_action();
        assert_eq!(p.binds.get(&middle), Some(&Action::Jump));
        assert_eq!(p.binds.get(&e), Some(&Action::AbilityGroup));

        // A bumper has the player's own action, so both stay buttons.
        let mut p = old_action_pad();
        p.bind(Source::Pad(LeftBumper), none, Action::Dodge);
        let before = p.binds.clone();
        assert!(p.migrate_action());
        assert_eq!(p.binds, before);
        assert_eq!(p.chord_triggers, none);

        // The bumpers are free, but D-pad up has the player's own action.
        let mut p = old_action_pad();
        p.bind(Source::Pad(DPadUp), none, Action::Holster);
        p.migrate_action();
        assert_eq!(
            p.binds.get(&plain(Source::Pad(DPadUp))),
            Some(&Action::Holster)
        );
        assert!(p.chord_triggers.lb && p.chord_triggers.rb);
    }

    #[test]
    fn both_bumpers_open_the_wheel_in_any_order_and_fire_nothing() {
        let (left, right) = (Source::Pad(LeftBumper), Source::Pad(RightBumper));
        for (first, second) in [(&left, &right), (&right, &left)] {
            for up in [&left, &right] {
                let mut m =
                    Mapper::new(vec![Profile::keyboard_action(), Profile::gamepad_action()]);
                m.press(first.clone());
                assert!(m.finish(0.016).pressed.is_empty());
                m.press(second.clone());
                let f = m.finish(0.016);
                assert_eq!(f.pressed, vec![Action::AbilityWheel]);
                assert!(f.held.contains(&Action::AbilityWheel));
                // Either bumper going up ends it, once.
                m.release(up.clone());
                let f = m.finish(0.016);
                assert_eq!(f.released, vec![Action::AbilityWheel]);
                assert!(f.held.is_empty());
                // The same bumper down again opens it again.
                m.press(up.clone());
                assert_eq!(m.finish(0.016).pressed, vec![Action::AbilityWheel]);
                m.release_all();
                let f = m.finish(0.016);
                assert_eq!(f.released, vec![Action::AbilityWheel]);
                assert!(f.held.is_empty());
            }
        }
    }

    #[test]
    fn a_slot_held_before_the_wheel_opens_is_released_as_itself() {
        let slot = Action::Slot { bar: 0, slot: 3 };
        let mut m = Mapper::new(vec![Profile::gamepad_action()]);
        m.press(Source::Pad(RightBumper));
        m.press(Source::Pad(West));
        m.press(Source::Pad(LeftBumper));
        assert_eq!(m.finish(0.016).pressed, vec![slot, Action::AbilityWheel]);
        m.release(Source::Pad(RightBumper));
        let f = m.finish(0.016);
        assert_eq!(f.released, vec![Action::AbilityWheel]);
        assert!(f.held.contains(&slot));
        m.release(Source::Pad(West));
        assert_eq!(m.finish(0.016).released, vec![slot]);
    }

    #[test]
    fn plain_bumpers_are_let_go_one_at_a_time() {
        let mut m = Mapper::new(vec![Profile::gamepad()]);
        m.press(Source::Pad(LeftBumper));
        m.press(Source::Pad(RightBumper));
        m.finish(0.016);
        m.release(Source::Pad(LeftBumper));
        let f = m.finish(0.016);
        assert_eq!(f.released, vec![Action::TargetPrevious]);
        assert!(f.held.contains(&Action::TargetNext));
    }

    #[test]
    fn every_keyboard_opens_the_wheel_with_t() {
        for p in [
            Profile::keyboard_mouse(),
            Profile::keyboard_action(),
            Profile::keyboard_tactical(),
        ] {
            let mut m = Mapper::new(vec![p]);
            m.press(Source::Key("KeyT".into()));
            assert_eq!(m.finish(0.016).pressed, vec![Action::AbilityWheel]);
            m.release(Source::Key("KeyT".into()));
            assert_eq!(m.finish(0.016).released, vec![Action::AbilityWheel]);
        }
    }

    #[test]
    fn a_saved_profile_gets_the_wheels_key_once_and_only_a_free_one() {
        let none = Modifiers::default();
        let t = Source::Key("KeyT".into());
        let old = || {
            let mut p = Profile::keyboard_mouse();
            p.binds.retain(|_, a| *a != Action::AbilityWheel);
            p.wheel_key = false;
            Profile::parse(&p.to_text()).unwrap()
        };
        let mut p = old();
        let before = p.binds.clone();
        assert!(p.add_wheel_key());
        assert_eq!(p.binds.len(), before.len() + 1);
        assert!(before.iter().all(|(b, a)| p.binds.get(b) == Some(a)));
        assert!(p.has_action(Action::AbilityWheel));
        assert!(!p.add_wheel_key());
        // The player removes the key, and it stays removed after a save.
        p.binds.retain(|_, a| *a != Action::AbilityWheel);
        let mut p = Profile::parse(&p.to_text()).unwrap();
        assert!(!p.add_wheel_key());
        assert!(!p.has_action(Action::AbilityWheel));

        // T does something else, so nothing changes until it is free.
        let mut p = old();
        p.bind(t.clone(), none, Action::Holster);
        let before = p.binds.clone();
        assert!(!p.add_wheel_key());
        assert_eq!(p.binds, before);
        p.binds.retain(|b, _| b.source != t);
        assert!(p.add_wheel_key());

        // The player already chose a key.
        let mut p = old();
        p.bind(Source::Key("KeyY".into()), none, Action::AbilityWheel);
        assert!(p.add_wheel_key());
        assert!(!p.binds.contains_key(&Binding {
            source: t,
            when: none
        }));

        // Pads whose bumpers are buttons get nothing.
        for mut p in [Profile::gamepad(), Profile::gamepad_tactical()] {
            let before = p.to_text();
            assert!(!p.add_wheel_key());
            assert_eq!(p.to_text(), before);
        }
    }

    #[test]
    fn the_frame_has_the_right_stick() {
        let mut m = Mapper::new(vec![Profile::gamepad_action()]);
        m.axis(PadAxis::RightX, 1.0);
        let f = m.finish(0.016);
        assert!((f.right_stick.0 - 1.0).abs() < 1e-6 && f.right_stick.1 == 0.0);
        m.axis(PadAxis::RightX, 0.1);
        assert_eq!(m.finish(0.016).right_stick, (0.0, 0.0));
    }

    #[test]
    fn a_new_binding_keeps_only_the_modifiers_its_profile_uses() {
        let all = Modifiers {
            lt: true,
            rt: true,
            lb: true,
            rb: true,
        };
        let pad = Profile::gamepad();
        assert_eq!(
            pad.chord_for(&Source::Pad(South), all),
            Modifiers::triggers(true, true)
        );
        let action = Profile::gamepad_action();
        assert_eq!(
            action.chord_for(&Source::Pad(RightBumper), Modifiers::RB),
            Modifiers::default()
        );
        assert_eq!(
            action.chord_for(&Source::Pad(South), Modifiers::RB),
            Modifiers::RB
        );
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
            Profile::keyboard_tactical(),
            Profile::gamepad(),
            Profile::gamepad_action(),
            Profile::gamepad_tactical(),
        ] {
            let text = p.to_text();
            let back = Profile::parse(&text).unwrap();
            assert_eq!(back.binds, p.binds);
            assert_eq!(back.action_version, p.action_version);
            assert_eq!(back.wheel_key, p.wheel_key);
            assert_eq!(back.chord_triggers, p.chord_triggers);
            assert_eq!(back.to_text(), text);
        }
        for text in [
            "none",
            "lt",
            "rt",
            "both",
            "lb",
            "rb",
            "lt+rb",
            "lt+rt+lb+rb",
        ] {
            assert_eq!(modifiers_text(parse_modifiers(text).unwrap()), text);
        }
        assert_eq!(parse_modifiers("lt+up"), None);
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

    /// What a frame gives with the left stick pushed forward by `raw`.
    fn stick(m: &mut Mapper, raw: f32) -> (f32, bool) {
        m.axis(PadAxis::LeftY, raw);
        let f = m.finish(0.016);
        assert!(f.movement.0.abs() < 1e-6);
        (f.movement.1, f.stick_walk)
    }

    #[test]
    fn a_small_tilt_walks_and_a_larger_one_runs() {
        let mut m = Mapper::new(vec![Profile::gamepad()]);
        // The raw reading that gives a tilt past the dead zone of 0.15.
        let raw = |tilt: f32| 0.15 + tilt * 0.85;
        assert_eq!(stick(&mut m, 0.1), (0.0, false));
        assert_eq!(stick(&mut m, raw(0.05)), (1.0, true));
        // Between the thresholds the character keeps the pace it had.
        let between = raw((STICK_RUN_TILT + STICK_WALK_TILT) / 2.0);
        assert_eq!(stick(&mut m, between), (1.0, true));
        assert_eq!(stick(&mut m, raw(STICK_RUN_TILT + 0.01)), (1.0, false));
        assert_eq!(stick(&mut m, between), (1.0, false));
        assert_eq!(stick(&mut m, raw(STICK_WALK_TILT - 0.01)), (1.0, true));
        // A released stick starts over with a walk.
        assert_eq!(stick(&mut m, 1.0), (1.0, false));
        assert_eq!(stick(&mut m, 0.0), (0.0, false));
        assert_eq!(stick(&mut m, between), (1.0, true));
        // The movement keys run whatever the stick does.
        m.key_movement(0.0, 1.0);
        assert_eq!(stick(&mut m, raw(0.05)), (1.0, false));
        m.key_movement(0.0, 0.0);
        m.release_all();
        assert!(!m.finish(0.016).stick_walk);
    }

    fn key(k: &str) -> Source {
        Source::Key(k.into())
    }

    fn does(p: &Profile, k: &str) -> Option<Action> {
        let when = Modifiers::default();
        let source = key(k);
        p.binds.get(&Binding { source, when }).copied()
    }

    #[test]
    fn the_strafe_and_turn_keys_are_swtors() {
        for p in [Profile::keyboard_mouse(), Profile::keyboard_tactical()] {
            for (k, action) in STRAFE_KEYS.into_iter().chain(TURN_KEYS) {
                assert_eq!(does(&p, k), Some(action), "{k}");
            }
        }
        // The action style blocks with Q and groups abilities with E.
        let p = Profile::keyboard_action();
        for (k, action) in TURN_KEYS {
            assert_eq!(does(&p, k), Some(action), "{k}");
        }
        assert_eq!(does(&p, "KeyQ"), Some(Action::Block));
        assert_eq!(does(&p, "KeyE"), Some(Action::AbilityGroup));
        assert!(!p.has_action(Action::StrafeLeft) && !p.has_action(Action::StrafeRight));
    }

    /// `p` as a version without strafe and turn actions saved it.
    fn saved_before_the_steer_keys(mut p: Profile) -> String {
        let steers = |a: &Action| STRAFE_KEYS.iter().chain(&TURN_KEYS).any(|(_, x)| x == a);
        p.binds.retain(|_, a| !steers(a));
        p.steer_keys = false;
        let text = p.to_text();
        assert!(!text.contains("steer_keys"));
        text
    }

    #[test]
    fn an_old_file_gets_the_strafe_and_turn_keys() {
        for new in [
            Profile::keyboard_mouse(),
            Profile::keyboard_action(),
            Profile::keyboard_tactical(),
        ] {
            let p = Profile::parse(&saved_before_the_steer_keys(new.clone())).unwrap();
            assert_eq!(p.binds, new.binds);
            assert!(p.steer_keys);
        }
        // A pad has no such keys.
        let text = Profile::gamepad().to_text();
        assert!(!Profile::parse(&text).unwrap().steer_keys);

        // The player's own keys stay as they are.
        let mut old = Profile::keyboard_mouse();
        let none = Modifiers::default();
        old.bind(key("KeyD"), none, Action::Holster)
            .bind(key("KeyQ"), none, Action::Sit);
        let p = Profile::parse(&saved_before_the_steer_keys(old)).unwrap();
        assert_eq!(does(&p, "KeyD"), Some(Action::Holster));
        assert_eq!(does(&p, "KeyQ"), Some(Action::Sit));
        assert_eq!(does(&p, "KeyA"), Some(Action::TurnLeft));
        assert_eq!(does(&p, "KeyE"), Some(Action::StrafeRight));
        assert!(!p.has_action(Action::TurnRight) && !p.has_action(Action::StrafeLeft));
    }

    #[test]
    fn a_removed_strafe_or_turn_key_stays_removed() {
        let mut p = Profile::keyboard_mouse();
        p.rebind(Action::TurnLeft, key("KeyJ"), Modifiers::default());
        p.binds.retain(|_, a| *a != Action::StrafeLeft);
        let back = Profile::parse(&p.to_text()).unwrap();
        assert_eq!(back.binds, p.binds);
        assert_eq!(does(&back, "KeyJ"), Some(Action::TurnLeft));
        assert_eq!((does(&back, "KeyA"), does(&back, "KeyQ")), (None, None));
    }

    #[test]
    fn an_action_file_from_before_both_changes_never_strafes() {
        // Q was free in this file, and E was not bound yet.
        let mut old = old_action_keys();
        old.binds.retain(|b, _| b.source != key("KeyQ"));
        let mut p = Profile::parse(&saved_before_the_steer_keys(old)).unwrap();
        assert!(p.migrate_action());
        assert_eq!(does(&p, "KeyQ"), None);
        assert_eq!(does(&p, "KeyE"), Some(Action::AbilityGroup));
        assert_eq!(does(&p, "KeyA"), Some(Action::TurnLeft));
    }

    #[test]
    fn alt_z_hides_the_hud_and_z_still_draws_the_weapon() {
        for p in [
            Profile::keyboard_mouse(),
            Profile::keyboard_action(),
            Profile::keyboard_tactical(),
        ] {
            let mut m = Mapper::new(vec![p]);
            m.press(key("KeyZ"));
            m.release(key("KeyZ"));
            assert_eq!(m.finish(0.016).pressed, vec![Action::Holster]);
            m.press(key("AltLeft"));
            m.press(key("KeyZ"));
            let pressed = m.finish(0.016).pressed;
            assert!(pressed.contains(&Action::ToggleHud));
            assert!(!pressed.contains(&Action::Holster));
        }
    }

    #[test]
    fn an_old_file_gets_the_key_that_hides_the_hud_once() {
        let mut old = Profile::keyboard_action();
        old.binds.retain(|_, a| *a != Action::ToggleHud);
        // The key was removed after it was given: it stays removed.
        let kept = Profile::parse(&old.to_text()).unwrap();
        assert!(!kept.has_action(Action::ToggleHud));

        old.hud_key = false;
        let p = Profile::parse(&old.to_text()).unwrap();
        assert_eq!(does(&p, HUD_KEY), Some(Action::ToggleHud));
        assert!(p.hud_key);

        // A key that has another job keeps it.
        old.bind(key(HUD_KEY), Modifiers::default(), Action::Sit);
        let p = Profile::parse(&old.to_text()).unwrap();
        assert_eq!(does(&p, HUD_KEY), Some(Action::Sit));
        assert!(!p.has_action(Action::ToggleHud));

        let pad = Profile::parse(&Profile::gamepad().to_text()).unwrap();
        assert!(!pad.hud_key && !pad.has_action(Action::ToggleHud));
    }

    #[test]
    fn every_simple_action_has_its_own_name_and_bit() {
        let mut held = HeldActions::default();
        for (n, (action, name)) in SIMPLE_ACTIONS.into_iter().enumerate() {
            assert_eq!(action.to_text(), name);
            assert_eq!(Action::parse(name), Some(action), "{name}");
            assert!(held.insert(action), "{name} shares a bit");
            assert_eq!(held.len(), n + 1);
        }
    }

    #[test]
    fn every_pad_opens_the_inventory_with_select_and_the_left_modifier() {
        let select = |when| Binding {
            source: Source::Pad(Select),
            when,
        };
        let lt = Modifiers::triggers(true, false);
        for (p, when, plain) in [
            (Profile::gamepad(), lt, Action::Map),
            (Profile::gamepad_tactical(), lt, Action::Map),
            (
                Profile::gamepad_action(),
                Modifiers::LB,
                Action::ToggleActionCamera,
            ),
        ] {
            assert_eq!(p.binds.get(&select(when)), Some(&Action::Inventory));
            assert_eq!(p.binds.get(&select(Modifiers::NONE)), Some(&plain));

            // A file from before the chord gets it once.
            let mut old = p.clone();
            old.binds.retain(|_, a| *a != Action::Inventory);
            let kept = Profile::parse(&old.to_text()).unwrap();
            assert!(!kept.has_action(Action::Inventory), "it was removed");
            old.inventory_button = false;
            assert!(!old.to_text().contains("inventory_button"));
            let new = Profile::parse(&old.to_text()).unwrap();
            assert_eq!(new.binds, p.binds);
            assert!(new.inventory_button);

            // A chord with another job keeps it.
            old.bind(Source::Pad(Select), when, Action::Sit);
            let new = Profile::parse(&old.to_text()).unwrap();
            assert_eq!(new.binds.get(&select(when)), Some(&Action::Sit));
            assert!(!new.has_action(Action::Inventory));
        }
        let keys = Profile::parse(&Profile::keyboard_mouse().to_text()).unwrap();
        assert!(!keys.inventory_button);
    }

    #[test]
    fn a_tap_of_the_pads_menu_button_opens_the_menu_and_a_hold_the_ring() {
        let start = Source::Pad(Start);
        for p in [
            Profile::gamepad(),
            Profile::gamepad_tactical(),
            Profile::gamepad_action(),
        ] {
            let mut m = Mapper::new(vec![Profile::keyboard_mouse(), p]);
            let step = |m: &mut Mapper, seconds: f32| {
                m.pass_hold_time(seconds);
                m.finish(0.016).pressed
            };
            // The time before the press does not count, however long it was.
            m.press(start.clone());
            assert!(step(&mut m, 5.0).is_empty());
            assert!(step(&mut m, 0.2).is_empty());
            m.release(start.clone());
            assert_eq!(step(&mut m, 0.2), vec![Action::Menu]);
            assert!(step(&mut m, 0.2).is_empty());

            // A tap inside one frame.
            m.press(start.clone());
            m.release(start.clone());
            assert_eq!(step(&mut m, 0.2), vec![Action::Menu]);

            m.press(start.clone());
            step(&mut m, 0.0);
            assert!(step(&mut m, START_HOLD_SECONDS - 0.01).is_empty());
            assert_eq!(step(&mut m, 0.02), vec![Action::WindowRing]);
            assert!(step(&mut m, 1.0).is_empty(), "the ring opens once");
            m.release(start.clone());
            assert!(step(&mut m, 0.016).is_empty());

            // Something else took the gamepad while the button was down.
            for take in [Mapper::release_pad, Mapper::release_all] {
                m.press(start.clone());
                take(&mut m);
                m.release(start.clone());
                assert!(step(&mut m, 1.0).is_empty());
            }
        }
        let mut m = Mapper::new(vec![Profile::keyboard_mouse(), Profile::gamepad()]);
        m.press(key("Escape"));
        assert_eq!(m.finish(0.016).pressed, vec![Action::Menu]);
    }

    #[test]
    fn the_pad_is_let_go_and_the_keyboard_is_not() {
        let mut m = Mapper::new(vec![Profile::keyboard_action(), Profile::gamepad_action()]);
        m.press(key("KeyA"));
        m.press(Source::Pad(LeftBumper));
        m.axis(PadAxis::RightTrigger, 1.0);
        m.finish(0.016);
        m.release_pad();
        assert_eq!(m.modifiers(), Modifiers::NONE);
        let f = m.finish(0.016);
        assert_eq!(f.released, vec![Action::Attack]);
        assert!(f.held.contains(&Action::TurnLeft));
    }

    #[test]
    fn a_key_that_came_up_unseen_is_let_go() {
        let mut m = Mapper::new(vec![Profile::keyboard_mouse()]);
        m.press(key("KeyA"));
        m.press(key("KeyE"));
        assert_eq!(m.action_of(&key("KeyA")), Some(Action::TurnLeft));
        m.release_missed_keys(|k| k == "KeyE");
        assert!(!m.is_held(Action::TurnLeft) && m.is_held(Action::StrafeRight));
        assert_eq!(m.finish(0.016).released, vec![Action::TurnLeft]);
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
