//! The options screen's model: rows, the cursor, adjusting values and
//! rebinding by "press the new button". No drawing here, so it is tested
//! without a window; the viewer draws `lines` and feeds `nav` and `capture`.
//!
//! Profiles: index 0 is keyboard and mouse, index 1 the gamepad.

use crate::{Action, Binding, Modifiers, Profile, Source};

pub use crate::graphics::*;

pub const KEYBOARD: usize = 0;
pub const PAD: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Row {
    /// SWTOR's own combat, or the opt-in action style.
    Style,
    /// The player body to show, among the test models the viewer built.
    PlayerModel,
    /// Opens the character creator, where the player makes their own
    /// character's face and body.
    CharacterCreator,
    /// The class whose weapon and abilities the player fights with: one of
    /// [`LOADOUTS`].
    Loadout,
    /// The class's discipline, whose own abilities join the bar: one of
    /// [`DISCIPLINES`] for the chosen loadout.
    Discipline,
    /// Which SWTOR HUD layout XML to apply (`Default`, or a saved profile).
    HudLayout,
    /// GlobalScale applied to the SWTOR HUD (`50%` to `150%`).
    HudScale,
    /// Whether hair, skirts and robes move with physics or hold the pose.
    ClothPhysics,
    /// Simulated population density (`Off`, `Low`, `Medium`, `High`).
    SimPop,
    /// How many placed props an area draws at once ([`PROP_DETAIL`]).
    PropDetail,
    /// Directional and spot shadow preset ([`SHADOW_QUALITY`]).
    ShadowQuality,
    /// Combat FX relevance quality tier (`0` unlimited through `4` very high).
    FxQuality,
    /// Target active combat FX cap (`5` to `50`).
    FxLimit,
    /// Whether Smart Camera swings behind the character while moving.
    SmartCamera,
    /// Ability queue window in milliseconds (`0`, `250`, `500`, `750`, `1000`).
    AbilityQueue,
    /// Whether activating an ability automatically faces the target.
    AutoFaceTarget,
    /// Whether a basic attack's flurry swings come in a random order.
    RandomFlurry,
    /// Whether the tactical style's basic attack goes on by itself.
    TacticalAutoAttack,
    /// Whether the tactical style keeps the first two quickbars up.
    TacticalQuickbars,
    /// Whether the tactical style's lower corners change places.
    TacticalSwapCorners,
    /// Whether activating an offensive ability with no target acquires the nearest hostile.
    AutoTargetClosest,
    /// Whether the player takes no damage in combat.
    GodMode,
    /// Whether a simple AI plays the player's character, so a fight can be
    /// watched without input.
    Autoplay,
    /// Opens the enemy list, where any enemy record can be found by name
    /// and placed in front of the player.
    SpawnEnemy,
    /// Takes every enemy out of the area.
    RemoveEnemies,
    /// Restart in the bounty hunter's ship interior (a test scene).
    TestArea,
    MouseSpeed,
    StickSpeed,
    DeadZone,
    InvertY,
    /// Subtitles above the wheel (or at the bottom of the screen).
    SubtitlesAbove,
    /// Subtitle text size, 0.8 to 1.6 times.
    SubtitleSize,
    /// Opacity of the subtitle backing, 0 to 0.8.
    SubtitleBackground,
    /// One of [`SPEAKER_COLOURS`].
    SpeakerColour,
    /// Skin normal map strength multiplier (`Off`, `2x`, `4x`).
    SkinNormalStrength,
    /// Whether the ability wheel's key opens the wheel.
    AbilityWheel,
    /// Whether the game slows down while the ability wheel is open.
    AbilityWheelSlow,
    /// Which set of extra combat rules the action style uses.
    ActionPreset,
    /// One extra combat rule of the action style.
    ActionRule(ActionRule),
    /// Whether a ground ability in the action style lands on the target.
    ActionGroundOnTarget,
    /// Action camera horizontal shoulder offset in metres (`0.0` to `1.0`).
    ActionShoulderOffset,
    /// Action camera vertical offset above eye height in metres (`-0.5` to `0.5`).
    ActionVerticalOffset,
    /// How far to the side the other styles' camera stands, in metres (`-1.0`
    /// to `1.0`, rightwards).
    CameraSideOffset,
    /// How far over eye height the other styles' camera stands, in metres
    /// (`-0.5` to `0.5`).
    CameraVerticalOffset,
    /// Which shoulder the Action camera sits over (`Right` or `Left`).
    ActionShoulderSide,
    /// Whether Action Sprint and Roll Dodge widen vertical FOV dynamically.
    ActionDynamicFov,
    /// Whether out-of-combat movement turns the character while standing still orbits.
    ActionFreeOrbitOoc,
    /// Ground-targeted ability placement in Action Mode (`Off`, `Automatic`, `On`).
    QuickCastGround,
    /// Whether double-tapping WASD performs Roll Dodge in Action Mode.
    ActionDoubleTapDodge,
    /// Whether the movement keys choose which way a melee swing goes.
    ActionDirectionalSwings,
    /// Whether one press of Attack makes one swing of a melee attack.
    ActionOneSwingPerPress,
    /// Whether one press of Attack fires one shot of a ranged attack.
    ActionOneShotPerPress,
    /// Whether a melee swing hurts every enemy it touches.
    ActionBladeSweep,
    /// Action bar layout (`Full SWTOR Bars` or `ESO Dual 5+1 Bars`).
    ActionBarStyle,
    /// Action Mode center reticle opacity (`10%` to `100%`).
    ActionReticleOpacity,
    /// Whether the action camera shows the crosshair out of combat too.
    ActionCrosshairAlways,
    /// Whether the action camera shows the Interact key over what it would use.
    ActionInteractPrompt,
    /// Whether the Interact key also takes cover in the action camera.
    ActionInteractCovers,
    /// Whether the optional minimal ESO-style Action HUD overlay is shown.
    ActionMinimalHud,
    /// Whether the top-center compass bar is shown in Action Mode.
    ActionTopCompass,
    /// A binding: the action on the keyboard, the action on the pad
    /// (bars are numbered differently on each), and its label.
    Bind(Action, Action, &'static str),
    Reset,
}

pub const ROWS: &[Row] = &[
    Row::Style,
    Row::PlayerModel,
    Row::CharacterCreator,
    Row::Loadout,
    Row::Discipline,
    Row::HudLayout,
    Row::HudScale,
    Row::ClothPhysics,
    Row::SimPop,
    Row::PropDetail,
    Row::ShadowQuality,
    Row::FxQuality,
    Row::FxLimit,
    Row::SmartCamera,
    Row::AbilityQueue,
    Row::AutoFaceTarget,
    Row::RandomFlurry,
    Row::TacticalAutoAttack,
    Row::TacticalQuickbars,
    Row::TacticalSwapCorners,
    Row::AutoTargetClosest,
    Row::GodMode,
    Row::Autoplay,
    Row::SpawnEnemy,
    Row::RemoveEnemies,
    Row::TestArea,
    Row::MouseSpeed,
    Row::StickSpeed,
    Row::DeadZone,
    Row::InvertY,
    Row::SubtitlesAbove,
    Row::SubtitleSize,
    Row::SubtitleBackground,
    Row::SpeakerColour,
    Row::SkinNormalStrength,
    Row::AbilityWheel,
    Row::AbilityWheelSlow,
    Row::ActionPreset,
    Row::ActionRule(ActionRule::Dodge),
    Row::ActionRule(ActionRule::Block),
    Row::ActionRule(ActionRule::LightHeavy),
    Row::ActionRule(ActionRule::Bash),
    Row::ActionRule(ActionRule::BreakFree),
    Row::ActionRule(ActionRule::OffBalance),
    Row::ActionRule(ActionRule::Sprint),
    Row::ActionRule(ActionRule::FreeAim),
    Row::ActionRule(ActionRule::AimBonus),
    Row::ActionRule(ActionRule::Headshots),
    Row::ActionGroundOnTarget,
    Row::ActionShoulderOffset,
    Row::ActionVerticalOffset,
    Row::CameraSideOffset,
    Row::CameraVerticalOffset,
    Row::ActionShoulderSide,
    Row::ActionDynamicFov,
    Row::ActionFreeOrbitOoc,
    Row::QuickCastGround,
    Row::ActionDoubleTapDodge,
    Row::ActionOneSwingPerPress,
    Row::ActionOneShotPerPress,
    Row::ActionDirectionalSwings,
    Row::ActionBladeSweep,
    Row::ActionBarStyle,
    Row::ActionReticleOpacity,
    Row::ActionCrosshairAlways,
    Row::ActionInteractPrompt,
    Row::ActionInteractCovers,
    Row::ActionMinimalHud,
    Row::ActionTopCompass,
    Row::Bind(Action::Attack, Action::Attack, "Attack (hold)"),
    Row::Bind(Action::Block, Action::Block, "Block or aim (hold)"),
    Row::Bind(Action::Dodge, Action::Dodge, "Dodge"),
    Row::Bind(Action::Bash, Action::Bash, "Bash"),
    Row::Bind(Action::BreakFree, Action::BreakFree, "Break free"),
    Row::Bind(Action::SwapShoulder, Action::SwapShoulder, "Swap shoulder"),
    Row::Bind(Action::BarSwap, Action::BarSwap, "Bar swap"),
    Row::Bind(
        Action::TacticalPause,
        Action::TacticalPause,
        "Pause (tactical)",
    ),
    Row::Bind(
        Action::OrderCancel,
        Action::OrderCancel,
        "Cancel last action (tactical)",
    ),
    Row::Bind(
        Action::OrderClear,
        Action::OrderClear,
        "Cancel all actions (tactical)",
    ),
    Row::Bind(
        Action::OrderFirst,
        Action::OrderFirst,
        "Last action first (tactical)",
    ),
    Row::Bind(
        Action::PickPrevious,
        Action::PickPrevious,
        "Selector: previous (tactical)",
    ),
    Row::Bind(
        Action::PickNext,
        Action::PickNext,
        "Selector: next (tactical)",
    ),
    Row::Bind(
        Action::PickLeft,
        Action::PickLeft,
        "Selector: card left (tactical)",
    ),
    Row::Bind(
        Action::PickRight,
        Action::PickRight,
        "Selector: card right (tactical)",
    ),
    Row::Bind(
        Action::PickUse,
        Action::PickUse,
        "Selector: line up (tactical)",
    ),
    Row::Bind(Action::Rotation, Action::Rotation, "One-button rotation"),
    Row::Bind(slot(0, 0), slot(0, 0), "Ability 1"),
    Row::Bind(slot(0, 1), slot(0, 1), "Ability 2"),
    Row::Bind(slot(0, 2), slot(0, 2), "Ability 3"),
    Row::Bind(slot(0, 3), slot(0, 3), "Ability 4"),
    // The keyboard's bar has 12 slots; the pad's bars 4 each.
    Row::Bind(slot(0, 4), slot(1, 0), "Ability 5"),
    Row::Bind(slot(0, 5), slot(1, 1), "Ability 6 (kick)"),
    Row::Bind(
        Action::AbilityGroup,
        Action::AbilityGroup,
        "Abilities 7 to 12 (hold)",
    ),
    Row::Bind(
        Action::AbilityWheel,
        Action::AbilityWheel,
        "Ability wheel (hold)",
    ),
    Row::Bind(Action::TakeCover, Action::TakeCover, "Take cover"),
    Row::Bind(Action::LockTarget, Action::LockTarget, "Lock target"),
    Row::Bind(Action::TargetNext, Action::TargetNext, "Next target"),
    Row::Bind(
        Action::TargetPrevious,
        Action::TargetPrevious,
        "Previous target",
    ),
    Row::Bind(
        Action::ToggleActionCamera,
        Action::ToggleActionCamera,
        "Action camera on/off",
    ),
    Row::Bind(Action::TurnLeft, Action::TurnLeft, "Turn left (hold)"),
    Row::Bind(Action::TurnRight, Action::TurnRight, "Turn right (hold)"),
    Row::Bind(Action::StrafeLeft, Action::StrafeLeft, "Strafe left (hold)"),
    Row::Bind(
        Action::StrafeRight,
        Action::StrafeRight,
        "Strafe right (hold)",
    ),
    Row::Bind(Action::Sprint, Action::Sprint, "Sprint"),
    Row::Bind(Action::Walk, Action::Walk, "Walk"),
    Row::Bind(Action::Holster, Action::Holster, "Draw/put away weapon"),
    Row::Bind(Action::Sit, Action::Sit, "Sit"),
    Row::Bind(
        Action::FreeCursor,
        Action::FreeCursor,
        "Free the cursor (action camera)",
    ),
    Row::Bind(Action::Interact, Action::Interact, "Interact"),
    Row::Bind(Action::ToggleHud, Action::ToggleHud, "Hide or show the HUD"),
    Row::Reset,
];

const fn slot(bar: u8, slot: u8) -> Action {
    Action::Slot { bar, slot }
}

/// The classes the player can fight as: the name the settings file keeps,
/// which is the install's own package name, and the name the options screen
/// shows. Each class's two advanced classes are offered through its
/// disciplines ([`DISCIPLINES`]).
pub const LOADOUTS: [(&str, &str); 8] = [
    ("jedi_knight", "Jedi Knight"),
    ("trooper", "Trooper"),
    ("sith_warrior", "Sith Warrior"),
    ("bounty_hunter", "Bounty Hunter"),
    ("jedi_consular", "Jedi Consular"),
    ("smuggler", "Smuggler"),
    ("sith_inquisitor", "Sith Inquisitor"),
    ("agent", "Imperial Agent"),
];

/// One playable base class and its disciplines, populated from the install's
/// `ClassRoster` once loaded.
#[derive(Debug, Clone)]
pub struct RosterLoadout {
    pub key: &'static str,
    pub name: &'static str,
    pub disciplines: &'static [Discipline],
}

static ROSTER: std::sync::OnceLock<Vec<RosterLoadout>> = std::sync::OnceLock::new();
static ROSTER_LOADOUTS: std::sync::OnceLock<Vec<(&'static str, &'static str)>> =
    std::sync::OnceLock::new();

/// Registers the install's class roster so options, loadout keys, and
/// discipline lists resolve from live `ClassRoster` data.
pub fn set_roster(entries: Vec<RosterLoadout>) {
    if entries.is_empty() {
        return;
    }
    let pairs: Vec<(&'static str, &'static str)> =
        entries.iter().map(|e| (e.key, e.name)).collect();
    let _ = ROSTER_LOADOUTS.set(pairs);
    let _ = ROSTER.set(entries);
}

/// Playable base class loadouts (`(key, display_name)`), backed by the
/// registered `ClassRoster` once loaded.
pub fn loadouts() -> &'static [(&'static str, &'static str)] {
    ROSTER_LOADOUTS.get().map_or(&LOADOUTS, Vec::as_slice)
}

/// The disciplines for loadout index `loadout`, backed by the registered
/// `ClassRoster` once loaded.
pub fn disciplines_for(loadout: usize) -> &'static [Discipline] {
    if let Some(roster) = ROSTER.get()
        && !roster.is_empty()
    {
        return roster[loadout.min(roster.len() - 1)].disciplines;
    }
    DISCIPLINES[loadout.min(DISCIPLINES.len() - 1)]
}

/// A class's disciplines as the options screen offers them, or none for an
/// unknown class. Uses the registered `ClassRoster` once loaded.
pub fn disciplines_of(class: &str) -> &'static [Discipline] {
    loadouts()
        .iter()
        .position(|(k, _)| *k == class)
        .map_or(&[], |i| disciplines_for(i))
}

/// One discipline the options screen offers: the advanced class it belongs
/// to, by its install name and its name on screen, and the discipline, by
/// its install name and its name on screen. The install calls the Vanguard
/// `specialist` and the Operative's Medicine discipline `medic`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Discipline {
    pub advanced: &'static str,
    pub advanced_name: &'static str,
    pub key: &'static str,
    pub name: &'static str,
}

/// Each class's disciplines, in the order the options screen offers them:
/// the three of its first advanced class, then the three of its second. The
/// keys are the names of the advanced classes' discipline packages in the
/// install, which the viewer checks when it reads them, so the screen can
/// list them before the install is read. No class has the same discipline
/// key in both of its advanced classes.
pub const DISCIPLINES: [&[Discipline]; 8] = [
    &[
        Discipline {
            advanced: "guardian",
            advanced_name: "Guardian",
            key: "defense",
            name: "Defense",
        },
        Discipline {
            advanced: "guardian",
            advanced_name: "Guardian",
            key: "focus",
            name: "Focus",
        },
        Discipline {
            advanced: "guardian",
            advanced_name: "Guardian",
            key: "vigilance",
            name: "Vigilance",
        },
        Discipline {
            advanced: "sentinel",
            advanced_name: "Sentinel",
            key: "combat",
            name: "Combat",
        },
        Discipline {
            advanced: "sentinel",
            advanced_name: "Sentinel",
            key: "concentration",
            name: "Concentration",
        },
        Discipline {
            advanced: "sentinel",
            advanced_name: "Sentinel",
            key: "watchman",
            name: "Watchman",
        },
    ],
    &[
        Discipline {
            advanced: "specialist",
            advanced_name: "Vanguard",
            key: "plasmatech",
            name: "Plasmatech",
        },
        Discipline {
            advanced: "specialist",
            advanced_name: "Vanguard",
            key: "shield_specialist",
            name: "Shield Specialist",
        },
        Discipline {
            advanced: "specialist",
            advanced_name: "Vanguard",
            key: "tactics",
            name: "Tactics",
        },
        Discipline {
            advanced: "commando",
            advanced_name: "Commando",
            key: "assault_specialist",
            name: "Assault Specialist",
        },
        Discipline {
            advanced: "commando",
            advanced_name: "Commando",
            key: "combat_medic",
            name: "Combat Medic",
        },
        Discipline {
            advanced: "commando",
            advanced_name: "Commando",
            key: "gunnery",
            name: "Gunnery",
        },
    ],
    &[
        Discipline {
            advanced: "juggernaut",
            advanced_name: "Juggernaut",
            key: "immortal",
            name: "Immortal",
        },
        Discipline {
            advanced: "juggernaut",
            advanced_name: "Juggernaut",
            key: "rage",
            name: "Rage",
        },
        Discipline {
            advanced: "juggernaut",
            advanced_name: "Juggernaut",
            key: "vengeance",
            name: "Vengeance",
        },
        Discipline {
            advanced: "marauder",
            advanced_name: "Marauder",
            key: "annihilation",
            name: "Annihilation",
        },
        Discipline {
            advanced: "marauder",
            advanced_name: "Marauder",
            key: "carnage",
            name: "Carnage",
        },
        Discipline {
            advanced: "marauder",
            advanced_name: "Marauder",
            key: "fury",
            name: "Fury",
        },
    ],
    &[
        Discipline {
            advanced: "powertech",
            advanced_name: "Powertech",
            key: "advanced_prototype",
            name: "Advanced Prototype",
        },
        Discipline {
            advanced: "powertech",
            advanced_name: "Powertech",
            key: "pyrotech",
            name: "Pyrotech",
        },
        Discipline {
            advanced: "powertech",
            advanced_name: "Powertech",
            key: "shield_tech",
            name: "Shield Tech",
        },
        Discipline {
            advanced: "mercenary",
            advanced_name: "Mercenary",
            key: "arsenal",
            name: "Arsenal",
        },
        Discipline {
            advanced: "mercenary",
            advanced_name: "Mercenary",
            key: "bodyguard",
            name: "Bodyguard",
        },
        Discipline {
            advanced: "mercenary",
            advanced_name: "Mercenary",
            key: "innovative_ordnance",
            name: "Innovative Ordnance",
        },
    ],
    &[
        Discipline {
            advanced: "sage",
            advanced_name: "Sage",
            key: "balance",
            name: "Balance",
        },
        Discipline {
            advanced: "sage",
            advanced_name: "Sage",
            key: "seer",
            name: "Seer",
        },
        Discipline {
            advanced: "sage",
            advanced_name: "Sage",
            key: "telekinetics",
            name: "Telekinetics",
        },
        Discipline {
            advanced: "shadow",
            advanced_name: "Shadow",
            key: "combat",
            name: "Kinetic Combat",
        },
        Discipline {
            advanced: "shadow",
            advanced_name: "Shadow",
            key: "infiltration",
            name: "Infiltration",
        },
        Discipline {
            advanced: "shadow",
            advanced_name: "Shadow",
            key: "serenity",
            name: "Serenity",
        },
    ],
    &[
        Discipline {
            advanced: "gunslinger",
            advanced_name: "Gunslinger",
            key: "dirty_fighting",
            name: "Dirty Fighting",
        },
        Discipline {
            advanced: "gunslinger",
            advanced_name: "Gunslinger",
            key: "saboteur",
            name: "Saboteur",
        },
        Discipline {
            advanced: "gunslinger",
            advanced_name: "Gunslinger",
            key: "sharpshooter",
            name: "Sharpshooter",
        },
        Discipline {
            advanced: "scoundrel",
            advanced_name: "Scoundrel",
            key: "ruffian",
            name: "Ruffian",
        },
        Discipline {
            advanced: "scoundrel",
            advanced_name: "Scoundrel",
            key: "sawbones",
            name: "Sawbones",
        },
        Discipline {
            advanced: "scoundrel",
            advanced_name: "Scoundrel",
            key: "scrapper",
            name: "Scrapper",
        },
    ],
    &[
        Discipline {
            advanced: "sorcerer",
            advanced_name: "Sorcerer",
            key: "corruption",
            name: "Corruption",
        },
        Discipline {
            advanced: "sorcerer",
            advanced_name: "Sorcerer",
            key: "lightning",
            name: "Lightning",
        },
        Discipline {
            advanced: "sorcerer",
            advanced_name: "Sorcerer",
            key: "madness",
            name: "Madness",
        },
        Discipline {
            advanced: "assassin",
            advanced_name: "Assassin",
            key: "darkness",
            name: "Darkness",
        },
        Discipline {
            advanced: "assassin",
            advanced_name: "Assassin",
            key: "deception",
            name: "Deception",
        },
        Discipline {
            advanced: "assassin",
            advanced_name: "Assassin",
            key: "hatred",
            name: "Hatred",
        },
    ],
    &[
        Discipline {
            advanced: "operative",
            advanced_name: "Operative",
            key: "concealment",
            name: "Concealment",
        },
        Discipline {
            advanced: "operative",
            advanced_name: "Operative",
            key: "lethality",
            name: "Lethality",
        },
        Discipline {
            advanced: "operative",
            advanced_name: "Operative",
            key: "medic",
            name: "Medicine",
        },
        Discipline {
            advanced: "sniper",
            advanced_name: "Sniper",
            key: "engineering",
            name: "Engineering",
        },
        Discipline {
            advanced: "sniper",
            advanced_name: "Sniper",
            key: "marksmanship",
            name: "Marksmanship",
        },
        Discipline {
            advanced: "sniper",
            advanced_name: "Sniper",
            key: "virulence",
            name: "Virulence",
        },
    ],
];

/// Prop detail levels: the settings name, the name on screen, and how many
/// placed props an area draws at once (0: every prop in draw distance).
/// Tython's Jedi Temple has about 6,300 props in draw distance.
pub const PROP_DETAIL: [(&str, &str, usize); 4] = [
    ("low", "Low", 3000),
    ("medium", "Medium", 6000),
    ("high", "High", 10000),
    ("ultra", "Ultra", 0),
];
/// [`PROP_DETAIL`]'s default: High.
pub const DEFAULT_PROP_DETAIL: usize = 2;

/// Simulated population density levels: the settings key and display name.
pub const SIM_POP: [(&str, &str); 4] = [
    ("off", "Off"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
];

/// The [`ShadowQualityPreset::lamp_shadows_near`] that means no limit. Every
/// casting lamp then has a shadow while the camera is at most 30 m outside
/// its reach, as in the game.
pub const EVERY_LAMP: usize = usize::MAX;

/// One shadow quality preset tier: its settings key, display name, directional
/// shadow map size in pixels, directional cascade count, and how many lamps
/// cast shadows at once.
///
/// Each casting lamp redraws one layer of the shadow texture every frame. A
/// layer takes 4 MB at 1024 pixels and 16 MB at 2048 pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowQualityPreset {
    pub key: &'static str,
    pub name: &'static str,
    pub shadow_map_size: usize,
    pub cascades: usize,
    /// How many lamps cast shadows at once, or [`EVERY_LAMP`]. The game has no
    /// limit while its shadows are on, and its two lowest graphics qualities
    /// have no lamp shadows.
    pub lamp_shadows_near: usize,
}

/// Shadow quality presets: Low, Medium, and High.
pub const SHADOW_QUALITY: [ShadowQualityPreset; 3] = [
    ShadowQualityPreset {
        key: "low",
        name: "Low",
        shadow_map_size: 1024,
        cascades: 3,
        lamp_shadows_near: 0,
    },
    ShadowQualityPreset {
        key: "medium",
        name: "Medium",
        shadow_map_size: 1024,
        cascades: 4,
        lamp_shadows_near: EVERY_LAMP,
    },
    ShadowQualityPreset {
        key: "high",
        name: "High",
        shadow_map_size: 2048,
        cascades: 4,
        lamp_shadows_near: EVERY_LAMP,
    },
];

/// [`SHADOW_QUALITY`]'s default: Medium.
pub const DEFAULT_SHADOW_QUALITY: usize = 1;

/// The play settings the options screen changes and `gameplay.txt` keeps:
/// the class loadout, its discipline, and whether hair and cloth move with
/// physics.
/// Minimum, maximum, and default directional shadow draw distance in metres.
pub const SHADOW_DISTANCE_MIN: u32 = 40;
pub const SHADOW_DISTANCE_MAX: u32 = 500;
pub const DEFAULT_SHADOW_DISTANCE: u32 = 140;

/// The Ability Tree utility slot that keeps the game's default choice.
pub const UTILITY_DEFAULT: u8 = 255;

/// Ground-targeted ability placement mode in Action Mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuickCastGround {
    /// Classic two-step: press to arm ground reticle, press again or click to cast.
    #[default]
    Off,
    /// Hold to preview ground reticle at camera ray, release to cast.
    Automatic,
    /// Instant cast at the reticle's walkable ground intersection.
    On,
}

impl QuickCastGround {
    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Automatic => "automatic",
            Self::On => "on",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Automatic => "Automatic",
            Self::On => "On",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "off" | "0" | "false" => Some(Self::Off),
            "automatic" | "auto" | "1" => Some(Self::Automatic),
            "on" | "2" | "true" => Some(Self::On),
            _ => None,
        }
    }

    pub fn cycle(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Off, true) | (Self::On, false) => Self::Automatic,
            (Self::Automatic, true) | (Self::Off, false) => Self::On,
            (Self::On, true) | (Self::Automatic, false) => Self::Off,
        }
    }
}

/// Action bar layout preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActionBarStyle {
    /// Classic full SWTOR quickbars.
    #[default]
    FullSwtor,
    /// Elder Scrolls Online inspired Front/Back 5+1 swappable bars.
    EsoDual5Plus1,
}

impl ActionBarStyle {
    pub fn key(self) -> &'static str {
        match self {
            Self::FullSwtor => "full_swtor",
            Self::EsoDual5Plus1 => "eso_dual_5_plus_1",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::FullSwtor => "Full SWTOR Bars",
            Self::EsoDual5Plus1 => "ESO Dual 5+1 Bars",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "full_swtor" | "swtor" | "full" => Some(Self::FullSwtor),
            "eso_dual_5_plus_1" | "eso" | "dual" => Some(Self::EsoDual5Plus1),
            _ => None,
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::FullSwtor => Self::EsoDual5Plus1,
            Self::EsoDual5Plus1 => Self::FullSwtor,
        }
    }
}

/// An extra combat rule of the action style. SWTOR has none of them, and
/// each has its own switch in [`Gameplay`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionRule {
    Dodge,
    Block,
    LightHeavy,
    Bash,
    BreakFree,
    OffBalance,
    Sprint,
    FreeAim,
    AimBonus,
    Headshots,
}

impl ActionRule {
    pub const ALL: [ActionRule; 10] = [
        Self::Dodge,
        Self::Block,
        Self::LightHeavy,
        Self::Bash,
        Self::BreakFree,
        Self::OffBalance,
        Self::Sprint,
        Self::FreeAim,
        Self::AimBonus,
        Self::Headshots,
    ];

    /// The switch's name in `gameplay.txt`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Dodge => "action_dodge",
            Self::Block => "action_block",
            Self::LightHeavy => "action_light_heavy",
            Self::Bash => "action_bash",
            Self::BreakFree => "action_break_free",
            Self::OffBalance => "action_off_balance",
            Self::Sprint => "action_sprint",
            Self::FreeAim => "action_free_aim",
            Self::AimBonus => "action_aim_bonus",
            Self::Headshots => "action_headshots",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.key() == key)
    }

    /// The switch's name on screen.
    pub fn name(self) -> &'static str {
        match self {
            Self::Dodge => "Dodge rolls",
            Self::Block => "Blocking",
            Self::LightHeavy => "Light and heavy attacks",
            Self::Bash => "Bash",
            Self::BreakFree => "Break free",
            Self::OffBalance => "Off balance",
            Self::Sprint => "Combat sprint",
            Self::FreeAim => "Free aim",
            Self::AimBonus => "Aiming bonus",
            Self::Headshots => "Headshots",
        }
    }
}

/// The line in `gameplay.txt` that says which set of action style defaults the
/// file was saved with. A file without it is from before the "Action camera"
/// preset had dodge rolls and free aim.
const ACTION_DEFAULTS_KEY: &str = "action_defaults";
/// The number of the current set of defaults.
const ACTION_DEFAULTS: u32 = 2;

/// Whether the "Action camera" preset had `rule` on before
/// [`ACTION_DEFAULTS_KEY`] existed.
fn old_camera_preset_has(rule: ActionRule) -> bool {
    rule == ActionRule::Block
}

/// A ready-made set of the action style's extra combat rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionPreset {
    /// The action camera with blocking, dodge rolls and free aim, and SWTOR's
    /// own combat otherwise. This is the default.
    Camera,
    /// Every extra rule except headshots.
    AllExtras,
    /// Any other choice of rules.
    Custom,
}

impl ActionPreset {
    pub fn name(self) -> &'static str {
        match self {
            Self::Camera => "Action camera",
            Self::AllExtras => "Action camera with all extras",
            Self::Custom => "Custom",
        }
    }

    /// Whether the preset has `rule` on, or `None` for `Custom`.
    fn has(self, rule: ActionRule) -> Option<bool> {
        match self {
            Self::Camera => Some(matches!(
                rule,
                ActionRule::Block | ActionRule::Dodge | ActionRule::FreeAim
            )),
            Self::AllExtras => Some(rule != ActionRule::Headshots),
            Self::Custom => None,
        }
    }
}

/// The question about the look that [`Gameplay::asks_for_look`] asks. A higher
/// number asks every player once more.
pub const LOOK_CHOICE: u32 = 1;

/// The line in `gameplay.txt` that says which question about the look the
/// player has answered. It is missing until then.
const LOOK_CHOICE_KEY: &str = "look_choice";

/// The two looks that the first visit to character select offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookPreset {
    /// SWTOR's own look, but with round blades and bolts.
    Retail,
    /// All of the optional effects.
    Enhanced,
}

/// The damage sliders' range, step and default, in percent.
pub const DAMAGE_SHARE_MIN: u32 = 20;
pub const DAMAGE_SHARE_MAX: u32 = 500;
pub const DAMAGE_SHARE_STEP: u32 = 5;
pub const DEFAULT_DAMAGE_SHARE: u32 = 100;

/// `percent` as the damage sliders allow it.
pub fn damage_share(percent: f32) -> u32 {
    let step = DAMAGE_SHARE_STEP as f32;
    ((percent / step).round() * step).clamp(DAMAGE_SHARE_MIN as f32, DAMAGE_SHARE_MAX as f32) as u32
}

/// How hard fights are: a ready-made set of the damage sliders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difficulty {
    Story,
    /// SWTOR's own numbers. This is the default.
    Normal,
    Hard,
    Veteran,
    Master,
    /// Any other choice of the sliders.
    Custom,
}

impl Difficulty {
    pub const ALL: [Self; 6] = [
        Self::Story,
        Self::Normal,
        Self::Hard,
        Self::Veteran,
        Self::Master,
        Self::Custom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Story => "Story",
            Self::Normal => "Normal",
            Self::Hard => "Hard",
            Self::Veteran => "Veteran",
            Self::Master => "Master",
            Self::Custom => "Custom",
        }
    }

    /// What it sets the damage of the player's side (the player and their
    /// companions) and of the enemies to, in percent, or `None` for `Custom`.
    /// Less damage from the player's side is the same as more health for the
    /// enemies.
    fn shares(self) -> Option<(u32, u32)> {
        match self {
            Self::Story => Some((150, 50)),
            Self::Normal => Some((DEFAULT_DAMAGE_SHARE, DEFAULT_DAMAGE_SHARE)),
            Self::Hard => Some((75, 200)),
            Self::Veteran => Some((50, 350)),
            Self::Master => Some((35, 500)),
            Self::Custom => None,
        }
    }

    /// What it means in a fight, for the one who has to choose.
    pub fn text(self) -> &'static str {
        match self {
            Self::Story => "You hit half again as hard, and enemies hit half as hard.",
            Self::Normal => "SWTOR's own numbers. Most early enemies fall quickly.",
            Self::Hard => "Enemies last a third longer and hit twice as hard.",
            Self::Veteran => "Enemies last twice as long and hit three and a half times as hard.",
            Self::Master => "Enemies last almost three times as long and hit five times as hard.",
            Self::Custom => "Your own choice of the damage sliders.",
        }
    }
}

/// The settings that belong to a character and not to the player: how hard
/// their fights are, and how they come by their abilities. They are chosen as
/// the character is made, and the options change them for the one being played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    pub weapon_damage: u32,
    pub power_damage: u32,
    pub companion_damage: u32,
    pub enemy_damage: u32,
    pub abilities_by_level: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Gameplay::default().rules()
    }
}

impl Rules {
    pub fn new(difficulty: Difficulty, abilities_by_level: bool) -> Self {
        let mut gameplay = Gameplay {
            abilities_by_level,
            ..Gameplay::default()
        };
        gameplay.set_difficulty(difficulty);
        gameplay.rules()
    }

    /// The four shares of damage and the switch, for a character's file.
    pub fn to_text(self) -> String {
        format!(
            "{} {} {} {} {}",
            self.weapon_damage,
            self.power_damage,
            self.companion_damage,
            self.enemy_damage,
            u8::from(self.abilities_by_level)
        )
    }

    /// `None` for a line that is not whole.
    pub fn from_text(text: &str) -> Option<Self> {
        let numbers: Vec<u32> = text
            .split_whitespace()
            .map(|n| n.parse().ok())
            .collect::<Option<_>>()?;
        let [weapon, power, companion, enemies, by_level] = numbers[..] else {
            return None;
        };
        let share = |percent: u32| damage_share(percent as f32);
        Some(Self {
            weapon_damage: share(weapon),
            power_damage: share(power),
            companion_damage: share(companion),
            enemy_damage: share(enemies),
            abilities_by_level: by_level != 0,
        })
    }
}

/// The lowest and highest value of each number in [`GamepadMenus`].
pub const MENU_REPEAT_DELAY: (f32, f32) = (0.1, 1.0);
pub const MENU_REPEAT_SPEED: (f32, f32) = (2.0, 30.0);
pub const MENU_POINTER_SPEED: (f32, f32) = (0.2, 2.0);
pub const BUTTON_HOLD_TIME: (f32, f32) = (0.15, crate::HOLD_SECONDS);

/// `value` as one of those sliders allows it, with two decimals.
pub fn menu_number(value: f32, (lowest, highest): (f32, f32)) -> f32 {
    (value.clamp(lowest, highest) * 100.0).round() / 100.0
}

/// Whose button symbols the menus show for a gamepad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PadSymbols {
    /// Those of the gamepad in use.
    #[default]
    Automatic,
    Xbox,
    PlayStation,
    Nintendo,
    SteamDeck,
}

impl PadSymbols {
    pub const ALL: [Self; 5] = [
        Self::Automatic,
        Self::Xbox,
        Self::PlayStation,
        Self::Nintendo,
        Self::SteamDeck,
    ];

    /// The name in `gameplay.txt`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Xbox => "xbox",
            Self::PlayStation => "playstation",
            Self::Nintendo => "nintendo",
            Self::SteamDeck => "steam_deck",
        }
    }

    /// The name on screen.
    pub fn name(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Xbox => "Xbox",
            Self::PlayStation => "PlayStation",
            Self::Nintendo => "Nintendo",
            Self::SteamDeck => "Steam Deck",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|s| s.key().eq_ignore_ascii_case(key))
    }
}

/// What the ring of windows does when its button is let go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WindowRingStyle {
    /// Without a choice the ring stays open, and A opens a window.
    #[default]
    StayOpen,
    /// The ring always closes. It opens the window that the player points at,
    /// and none if the player points at the middle.
    HoldAndRelease,
}

impl WindowRingStyle {
    pub const ALL: [Self; 2] = [Self::StayOpen, Self::HoldAndRelease];

    /// The name in `gameplay.txt`.
    pub fn key(self) -> &'static str {
        match self {
            Self::StayOpen => "stay_open",
            Self::HoldAndRelease => "hold_and_release",
        }
    }

    /// The name on screen.
    pub fn name(self) -> &'static str {
        match self {
            Self::StayOpen => "Stay Open",
            Self::HoldAndRelease => "Hold and Release",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|s| s.key().eq_ignore_ascii_case(key))
    }
}

/// The player's choices for menus on a gamepad.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GamepadMenus {
    /// Off leaves the gamepad to the game while windows are open.
    pub enabled: bool,
    /// How long a direction is held before it repeats, in seconds
    /// ([`MENU_REPEAT_DELAY`]).
    pub repeat_delay: f32,
    /// How many moves a held direction makes in a second
    /// ([`MENU_REPEAT_SPEED`]).
    pub repeat_speed: f32,
    /// How far the free pointer goes in a second, as a part of the screen's
    /// height ([`MENU_POINTER_SPEED`]).
    pub free_pointer_speed: f32,
    pub symbols: PadSymbols,
    /// The right face button clicks and the lower one goes back.
    pub swap_a_and_b: bool,
    pub hint_bar: bool,
    /// The hint bar is there in conversations too.
    pub conversation_hints: bool,
    pub window_ring: WindowRingStyle,
    /// How long a button has to be held until it does what its hold is bound
    /// to, in seconds ([`BUTTON_HOLD_TIME`]).
    pub hold_time: f32,
}

impl Default for GamepadMenus {
    fn default() -> Self {
        Self {
            enabled: true,
            repeat_delay: 0.3,
            repeat_speed: 10.0,
            free_pointer_speed: 0.8,
            symbols: PadSymbols::Automatic,
            swap_a_and_b: false,
            hint_bar: true,
            conversation_hints: true,
            window_ring: WindowRingStyle::StayOpen,
            hold_time: crate::HOLD_SECONDS,
        }
    }
}

impl GamepadMenus {
    /// One line per setting, for the `gameplay.txt` file.
    fn to_text(self) -> String {
        format!(
            "gamepad_menu_focus {}\ngamepad_menu_repeat_delay {:.2}\ngamepad_menu_repeat_speed {:.2}\ngamepad_menu_pointer_speed {:.2}\ngamepad_menu_symbols {}\ngamepad_menu_swap_a_b {}\ngamepad_menu_hints {}\ngamepad_menu_conversation_hints {}\ngamepad_menu_ring {}\ngamepad_hold_time {:.2}\n",
            u8::from(self.enabled),
            menu_number(self.repeat_delay, MENU_REPEAT_DELAY),
            menu_number(self.repeat_speed, MENU_REPEAT_SPEED),
            menu_number(self.free_pointer_speed, MENU_POINTER_SPEED),
            self.symbols.key(),
            u8::from(self.swap_a_and_b),
            u8::from(self.hint_bar),
            u8::from(self.conversation_hints),
            self.window_ring.key(),
            menu_number(self.hold_time, BUTTON_HOLD_TIME),
        )
    }

    /// Reads one line of the file. Answers whether the line is one of these
    /// settings. A value that makes no sense changes nothing.
    fn read_line(&mut self, key: &str, value: &str) -> bool {
        let switch = |now: &mut bool| match value.to_ascii_lowercase().as_str() {
            "1" | "true" => *now = true,
            "0" | "false" => *now = false,
            _ => {}
        };
        let number = |now: &mut f32, limits| {
            if let Ok(v) = value.parse::<f32>()
                && v.is_finite()
            {
                *now = menu_number(v, limits);
            }
        };
        match key {
            "gamepad_menu_focus" => switch(&mut self.enabled),
            "gamepad_menu_repeat_delay" => number(&mut self.repeat_delay, MENU_REPEAT_DELAY),
            "gamepad_menu_repeat_speed" => number(&mut self.repeat_speed, MENU_REPEAT_SPEED),
            "gamepad_hold_time" => number(&mut self.hold_time, BUTTON_HOLD_TIME),
            "gamepad_menu_pointer_speed" => {
                number(&mut self.free_pointer_speed, MENU_POINTER_SPEED);
            }
            "gamepad_menu_symbols" => {
                self.symbols = PadSymbols::from_key(value).unwrap_or(self.symbols);
            }
            "gamepad_menu_swap_a_b" => switch(&mut self.swap_a_and_b),
            "gamepad_menu_hints" => switch(&mut self.hint_bar),
            "gamepad_menu_conversation_hints" => switch(&mut self.conversation_hints),
            "gamepad_menu_ring" => {
                self.window_ring = WindowRingStyle::from_key(value).unwrap_or(self.window_ring);
            }
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gameplay {
    /// Index into [`LOADOUTS`].
    pub loadout: usize,
    /// Index into the chosen loadout's [`DISCIPLINES`] list.
    pub discipline: usize,
    /// The Ability Tree's chosen utility per unlock tier, in unlock-level
    /// order: `0` to `2` picks that choice of the three the discipline
    /// offers, and [`UTILITY_DEFAULT`] keeps the game's default choice.
    pub utilities: [u8; 8],
    /// Hair, skirts and robes move with physics when this is on.
    pub cloth_physics: bool,
    /// Simulated population density index into [`SIM_POP`] (`0` = Off).
    pub sim_pop: usize,
    /// Index into [`PROP_DETAIL`].
    pub prop_detail: usize,
    /// Index into [`SHADOW_QUALITY`].
    pub shadow_quality: usize,
    /// Maximum directional shadow draw distance in metres (`40` to `500`).
    pub shadow_distance: u32,
    /// Combat FX relevance tier (`0` = Unlimited, `1` = Very Low, `2` = Low, `3` = High, `4` = Very High).
    pub fx_quality: usize,
    /// Target active combat FX cap (`5` to `50`).
    pub fx_limit: i32,
    /// When true, Smart Camera swings behind the character while moving without a mouse button held.
    pub smart_camera: bool,
    /// Ability queue window in milliseconds (`0`, `250`, `500`, `750`, or `1000`).
    pub ability_queue_ms: u32,
    /// When true, activating an ability automatically turns to face the target.
    pub auto_face_target: bool,
    /// When true, the swings of a flurry (Strike's three) come in a random
    /// order instead of the game's first, second, third.
    pub random_flurry: bool,
    /// When true, a blaster bolt jolts the part of the body it hits.
    pub bolt_jolts: bool,
    /// When true, a body or chest that holds loot shows a beam of light.
    pub loot_beams: bool,
    /// When true, the words of the reply that the player points at in a
    /// conversation are gold.
    pub reply_highlight: bool,
    /// When true, a reply that gives light or dark side points has the sign of
    /// that side.
    pub reply_signs: bool,
    /// When true, a blaster bolt is drawn round and not as a flat strip.
    pub round_bolts: bool,
    /// The damage of the player's weapon attacks, in percent.
    pub weapon_damage: u32,
    /// The damage of the player's Force and tech attacks, in percent.
    pub power_damage: u32,
    /// The damage enemies deal to the player's side, in percent.
    pub enemy_damage: u32,
    /// The damage companions and other allies deal to enemies, in percent.
    pub companion_damage: u32,
    /// When true, a character has the abilities of their level and learns the
    /// rest by levelling, as in SWTOR. When false, they have them all at once.
    pub abilities_by_level: bool,
    /// When true, the tactical style goes on with the basic attack while
    /// nothing is lined up.
    pub tactical_auto_attack: bool,
    /// When true, the tactical style keeps the first two quickbars up.
    pub tactical_quickbars: bool,
    /// When true, the tactical style has the player's frame at the lower
    /// right and the item cards at the lower left, as KOTOR 2 does.
    pub tactical_swap_corners: bool,
    /// When true, activating an offensive ability with no target selects the closest hostile.
    pub auto_target_closest: bool,
    /// When true, the player cannot lose health or die in combat.
    pub god_mode: bool,
    /// When true, a simple AI picks the player's targets, walks the player
    /// into reach and uses the player's rotation.
    pub autoplay: bool,
    /// Every wardrobe appearance can be used, collected or not (a testing
    /// option).
    pub unlock_all_appearances: bool,
    /// When true, holding the ability wheel's key opens a ring of the
    /// hotbar's abilities and the player's usable items.
    pub ability_wheel: bool,
    /// When true, the game runs at a quarter of its speed while the ability
    /// wheel is open.
    pub ability_wheel_slow: bool,
    /// The action style's extra combat rules, one switch each
    /// ([`ActionRule`]). They count only while that style is on.
    pub action_dodge: bool,
    pub action_block: bool,
    pub action_light_heavy: bool,
    pub action_bash: bool,
    pub action_break_free: bool,
    pub action_off_balance: bool,
    pub action_sprint: bool,
    pub action_free_aim: bool,
    pub action_aim_bonus: bool,
    pub action_headshots: bool,
    /// When true, a ground ability in the action style lands on the target
    /// without a placement step. No preset sets it.
    pub action_ground_on_target: bool,
    /// Action camera horizontal shoulder offset in metres (`0.0` to `1.0`).
    pub action_shoulder_offset: f32,
    /// Action camera vertical offset above eye height in metres (`-0.5` to `0.5`).
    pub action_vertical_offset: f32,
    /// How far to the right the Classic and Tactical styles' camera stands, in
    /// metres (`-1.0` to `1.0`).
    pub camera_side_offset: f32,
    /// How far over eye height it stands, in metres (`-0.5` to `0.5`).
    pub camera_vertical_offset: f32,
    /// When true, the Action camera sits over the left shoulder instead of the right.
    pub action_shoulder_left: bool,
    /// When true, Action Sprint and Roll Dodge widen vertical FOV dynamically.
    pub action_dynamic_fov: bool,
    /// When true, out-of-combat movement turns the character while standing still orbits.
    pub action_free_orbit_ooc: bool,
    /// When true, the player looks through the character's eyes.
    pub first_person: bool,
    /// How far the player sees from left to right then, in degrees
    /// ([`FIRST_PERSON_FOV`]).
    pub first_person_fov: f32,
    /// How much of the motion of the character's head the camera takes then: 0
    /// is none, and 1 is all of it ([`FIRST_PERSON_BOB`]).
    pub first_person_bob: f32,
    /// Ground-targeted ability placement mode in Action Mode.
    pub quick_cast_ground: QuickCastGround,
    /// Whether damage and healing show as floating combat text.
    pub flytext: bool,
    /// The size of that text, from 0.5 to 2.
    pub flytext_scale: f32,
    /// When true, double-tapping WASD performs Roll Dodge in Action Mode.
    pub action_double_tap_dodge: bool,
    /// When true, one press of Attack makes one swing of a melee character's
    /// basic attack, and holding Attack makes all of them.
    pub action_one_swing_per_press: bool,
    /// When true, one press of Attack fires one shot of a ranged character's
    /// basic attack, and holding Attack keeps firing.
    pub action_one_shot_per_press: bool,
    /// When true, the movement keys held as a melee swing starts choose which
    /// way it goes.
    pub action_directional_swings: bool,
    /// When true, a melee swing in the action camera hurts every enemy that the
    /// weapon touches, and not only the target.
    pub action_blade_sweep: bool,
    /// Action bar layout preference.
    pub action_bar_style: ActionBarStyle,
    /// Action Mode center reticle opacity (`0.1` to `1.0`).
    pub action_reticle_opacity: f32,
    /// When true, the action camera shows the crosshair out of combat too.
    pub action_crosshair_always: bool,
    /// When true, the action camera shows the Interact key over what it would use.
    pub action_interact_prompt: bool,
    /// When true, the Interact key also takes cover in the action camera.
    pub action_interact_covers: bool,
    /// When true, Action Mode displays the minimal ESO-style Action HUD overlay.
    pub action_minimal_hud: bool,
    /// When true, Action Mode displays the top-center compass bar.
    pub action_top_compass: bool,
    /// Show the player's own nameplate above their head.
    pub nameplate_show_self: bool,
    /// Show nameplates above friendly NPCs.
    pub nameplate_show_friendly_npcs: bool,
    /// Show nameplates above enemy NPCs.
    pub nameplate_show_enemy_npcs: bool,
    /// Show the active companion's nameplate.
    pub nameplate_show_companion: bool,
    /// Always show enabled nameplates rather than only on targets/damaged/combat units.
    pub nameplate_always_show: bool,
    /// Scale nameplates with distance from the camera.
    pub nameplate_scale_with_distance: bool,
    /// Show health bars on friendly NPC, companion, and self nameplates.
    pub nameplate_friendly_health_bar: bool,
    /// Show health bars on enemy NPC nameplates.
    pub nameplate_enemy_health_bar: bool,
    /// Show nameplate health bars only when the unit is below full health.
    pub nameplate_health_only_damaged: bool,
    /// How menus work with a gamepad.
    pub gamepad_menus: GamepadMenus,
    /// The size of the windows (the map, the bag, the mission log), in percent
    /// of their normal size, or 0 to follow the HUD's scale.
    pub menu_scale: u32,
    /// When true, every window except the Options menu shows a size bar beside
    /// its close button.
    pub window_size_bars: bool,
    /// The last question about the look that the player answered, or 0. No
    /// Default button changes it. See [`LOOK_CHOICE`].
    pub look_choice: u32,
    /// The Graphics page's renderer settings.
    pub graphics: Graphics,
}

impl Default for Gameplay {
    fn default() -> Self {
        Self {
            loadout: 0,
            discipline: 0,
            utilities: [UTILITY_DEFAULT; 8],
            cloth_physics: true,
            sim_pop: 0,
            prop_detail: DEFAULT_PROP_DETAIL,
            shadow_quality: DEFAULT_SHADOW_QUALITY,
            shadow_distance: DEFAULT_SHADOW_DISTANCE,
            fx_quality: 4,
            fx_limit: 25,
            smart_camera: true,
            ability_queue_ms: 500,
            auto_face_target: true,
            random_flurry: false,
            bolt_jolts: false,
            loot_beams: true,
            reply_highlight: false,
            reply_signs: true,
            round_bolts: true,
            weapon_damage: DEFAULT_DAMAGE_SHARE,
            power_damage: DEFAULT_DAMAGE_SHARE,
            enemy_damage: DEFAULT_DAMAGE_SHARE,
            companion_damage: DEFAULT_DAMAGE_SHARE,
            abilities_by_level: true,
            tactical_auto_attack: true,
            tactical_quickbars: false,
            tactical_swap_corners: false,
            auto_target_closest: true,
            god_mode: false,
            autoplay: false,
            unlock_all_appearances: false,
            ability_wheel: false,
            ability_wheel_slow: true,
            action_dodge: true,
            action_block: true,
            action_light_heavy: false,
            action_bash: false,
            action_break_free: false,
            action_off_balance: false,
            action_sprint: false,
            action_free_aim: true,
            action_aim_bonus: false,
            action_headshots: false,
            action_ground_on_target: false,
            action_shoulder_offset: 0.55,
            action_vertical_offset: 0.15,
            camera_side_offset: 0.0,
            camera_vertical_offset: 0.0,
            action_shoulder_left: false,
            action_dynamic_fov: true,
            action_free_orbit_ooc: false,
            first_person: false,
            first_person_fov: 90.0,
            first_person_bob: 0.5,
            quick_cast_ground: QuickCastGround::Off,
            flytext: true,
            flytext_scale: 1.0,
            action_double_tap_dodge: true,
            action_one_swing_per_press: true,
            action_one_shot_per_press: false,
            action_directional_swings: false,
            action_blade_sweep: false,
            action_bar_style: ActionBarStyle::FullSwtor,
            action_reticle_opacity: 0.9,
            action_crosshair_always: false,
            action_interact_prompt: true,
            action_interact_covers: false,
            action_minimal_hud: false,
            action_top_compass: true,
            nameplate_show_self: true,
            nameplate_show_friendly_npcs: true,
            nameplate_show_enemy_npcs: true,
            nameplate_show_companion: true,
            nameplate_always_show: true,
            nameplate_scale_with_distance: true,
            nameplate_friendly_health_bar: true,
            nameplate_enemy_health_bar: true,
            nameplate_health_only_damaged: false,
            gamepad_menus: GamepadMenus::default(),
            menu_scale: 0,
            window_size_bars: false,
            look_choice: 0,
            graphics: Graphics::default(),
        }
    }
}

impl Gameplay {
    /// Whether the action style's `rule` is switched on.
    pub fn action_rule(&self, rule: ActionRule) -> bool {
        match rule {
            ActionRule::Dodge => self.action_dodge,
            ActionRule::Block => self.action_block,
            ActionRule::LightHeavy => self.action_light_heavy,
            ActionRule::Bash => self.action_bash,
            ActionRule::BreakFree => self.action_break_free,
            ActionRule::OffBalance => self.action_off_balance,
            ActionRule::Sprint => self.action_sprint,
            ActionRule::FreeAim => self.action_free_aim,
            ActionRule::AimBonus => self.action_aim_bonus,
            ActionRule::Headshots => self.action_headshots,
        }
    }

    /// Switches one of the action style's rules on or off.
    pub fn set_action_rule(&mut self, rule: ActionRule, on: bool) {
        let switch = match rule {
            ActionRule::Dodge => &mut self.action_dodge,
            ActionRule::Block => &mut self.action_block,
            ActionRule::LightHeavy => &mut self.action_light_heavy,
            ActionRule::Bash => &mut self.action_bash,
            ActionRule::BreakFree => &mut self.action_break_free,
            ActionRule::OffBalance => &mut self.action_off_balance,
            ActionRule::Sprint => &mut self.action_sprint,
            ActionRule::FreeAim => &mut self.action_free_aim,
            ActionRule::AimBonus => &mut self.action_aim_bonus,
            ActionRule::Headshots => &mut self.action_headshots,
        };
        *switch = on;
    }

    /// The difficulty the damage sliders are set to.
    pub fn difficulty(&self) -> Difficulty {
        Difficulty::ALL
            .into_iter()
            .find(|d| {
                d.shares().is_some_and(|(own, enemies)| {
                    self.weapon_damage == own
                        && self.power_damage == own
                        && self.companion_damage == own
                        && self.enemy_damage == enemies
                })
            })
            .unwrap_or(Difficulty::Custom)
    }

    /// Sets the damage sliders to `difficulty`. `Custom` leaves them alone.
    pub fn set_difficulty(&mut self, difficulty: Difficulty) {
        if let Some((own, enemies)) = difficulty.shares() {
            self.weapon_damage = own;
            self.power_damage = own;
            self.companion_damage = own;
            self.enemy_damage = enemies;
        }
    }

    /// The settings here that belong to the character being played.
    pub fn rules(&self) -> Rules {
        Rules {
            weapon_damage: self.weapon_damage,
            power_damage: self.power_damage,
            companion_damage: self.companion_damage,
            enemy_damage: self.enemy_damage,
            abilities_by_level: self.abilities_by_level,
        }
    }

    pub fn set_rules(&mut self, rules: Rules) {
        let Rules {
            weapon_damage,
            power_damage,
            companion_damage,
            enemy_damage,
            abilities_by_level,
        } = rules;
        self.weapon_damage = weapon_damage;
        self.power_damage = power_damage;
        self.companion_damage = companion_damage;
        self.enemy_damage = enemy_damage;
        self.abilities_by_level = abilities_by_level;
    }

    /// The preset whose rules are exactly the ones switched on now.
    pub fn action_preset(&self) -> ActionPreset {
        [ActionPreset::Camera, ActionPreset::AllExtras]
            .into_iter()
            .find(|p| {
                ActionRule::ALL
                    .into_iter()
                    .all(|r| p.has(r) == Some(self.action_rule(r)))
            })
            .unwrap_or(ActionPreset::Custom)
    }

    /// Switches the rules to a preset's. `Custom` changes nothing.
    pub fn set_action_preset(&mut self, preset: ActionPreset) {
        for rule in ActionRule::ALL {
            if let Some(on) = preset.has(rule) {
                self.set_action_rule(rule, on);
            }
        }
    }

    /// The settings in `gameplay.txt`, whose text is `None` when there is no
    /// file. A player who used the action style before its rules had
    /// switches keeps all the rules that style had then.
    ///
    /// A file from before [`ACTION_DEFAULTS_KEY`] with exactly the old
    /// "Action camera" preset gets the new one, with the dodge on a double tap.
    /// Every other choice of rules stays. [`Gameplay::to_text`] writes the
    /// line, so this happens only until the settings are saved again.
    pub fn load(text: Option<&str>, style_was_action: bool) -> Gameplay {
        let mut out = text.map_or_else(Self::default, Self::from_text);
        let text = text.unwrap_or("");
        let names = |key: &str| {
            text.lines()
                .any(|l| l.split_whitespace().next() == Some(key))
        };
        let marked = names(ACTION_DEFAULTS_KEY);
        if !ActionRule::ALL.into_iter().any(|r| names(r.key())) {
            if style_was_action {
                out.set_action_preset(ActionPreset::AllExtras);
            } else if !marked {
                // This player never used the rules and gets the new preset,
                // so the saved double tap switch is only the old default.
                out.action_double_tap_dodge = true;
            }
            return out;
        }
        if marked {
            return out;
        }
        // A line that is missing in an older file stands for the old default.
        for rule in ActionRule::ALL {
            if !names(rule.key()) {
                out.set_action_rule(rule, old_camera_preset_has(rule));
            }
        }
        if ActionRule::ALL
            .into_iter()
            .all(|r| out.action_rule(r) == old_camera_preset_has(r))
        {
            out.set_action_preset(ActionPreset::Camera);
            out.action_double_tap_dodge = true;
        } else if !names("action_double_tap_dodge") {
            out.action_double_tap_dodge = false;
        }
        out
    }

    /// Picks a shadow quality preset and sets the shadow map size and
    /// cascade count to that preset's own.
    pub fn set_shadow_quality(&mut self, index: usize) {
        self.shadow_quality = index.min(SHADOW_QUALITY.len() - 1);
        let spec = self.shadow_quality_spec();
        self.graphics.shadow_map_size = spec.shadow_map_size;
        self.graphics.shadow_cascades = spec.cascades;
    }

    /// Applies one of the graphics quality presets ([`PRESET_VALUES`]).
    /// "Custom" changes nothing but the preset's name.
    pub fn apply_graphics_preset(&mut self, index: usize) {
        let index = index.min(PRESET_CUSTOM);
        self.graphics.preset = index;
        let Some(v) = PRESET_VALUES.get(index).copied() else {
            return;
        };
        let g = &mut self.graphics;
        g.anti_aliasing = v.anti_aliasing;
        g.anisotropy = v.anisotropy;
        g.shadows = v.shadows;
        g.shadow_map_size = v.shadow_map_size;
        g.shadow_cascades = v.shadow_cascades;
        g.bloom = v.bloom;
        g.ambient_occlusion = v.ambient_occlusion;
        g.view_distance = v.view_distance;
        g.ground_clutter = v.ground_clutter;
        g.grass_quality = v.grass_quality;
        g.grass_distance = v.grass_distance;
        // Only the Low preset uses the reduced shaders.
        g.minspec_shaders = index == 0;
        self.shadow_quality = v.shadow_quality.min(SHADOW_QUALITY.len() - 1);
        self.shadow_distance = v
            .shadow_distance
            .clamp(SHADOW_DISTANCE_MIN, SHADOW_DISTANCE_MAX);
        self.prop_detail = v.prop_detail.min(PROP_DETAIL.len() - 1);
    }

    /// Sets the twelve optional effects of a look. No other setting changes,
    /// and the graphics quality preset stays as it is.
    pub fn apply_look_preset(&mut self, look: LookPreset) {
        self.round_bolts = true;
        self.graphics.round_sabers = true;
        let extras = look == LookPreset::Enhanced;
        self.bolt_jolts = extras;
        let g = &mut self.graphics;
        g.bending_grass = extras;
        g.cuttable_grass = extras;
        g.shoreline_foam = extras;
        g.more_effect_lights = extras;
        g.bolt_lights = extras;
        g.saber_smear = extras;
        g.saber_marks = extras;
        g.blaster_marks = extras;
        g.dismemberment = extras;
    }

    /// Whether the player still has to be asked which look they want.
    pub fn asks_for_look(&self) -> bool {
        self.look_choice < LOOK_CHOICE
    }

    /// Notes that the player has answered, so that they are not asked again.
    pub fn look_answered(&mut self) {
        self.look_choice = LOOK_CHOICE;
    }

    /// Marks the graphics preset "Custom" after the player changed one of
    /// the options a preset sets.
    pub fn graphics_customised(&mut self) {
        self.graphics.preset = PRESET_CUSTOM;
    }

    /// The loadout's settings name, such as `jedi_knight`.
    pub fn loadout_key(self) -> &'static str {
        let list = loadouts();
        list[self.loadout.min(list.len() - 1)].0
    }

    /// The loadout's name on screen, such as "Jedi Knight".
    pub fn loadout_name(self) -> &'static str {
        let list = loadouts();
        list[self.loadout.min(list.len() - 1)].1
    }

    /// The chosen discipline.
    pub fn chosen(self) -> Discipline {
        let list = disciplines_for(self.loadout);
        list[self.discipline.min(list.len().saturating_sub(1))]
    }

    /// Clears the Ability Tree's utility choices back to the game's defaults.
    pub fn reset_utilities(&mut self) {
        self.utilities = [UTILITY_DEFAULT; 8];
    }

    /// The utility choices as `gameplay.txt` writes them: a slot number or
    /// `d` for the game's default, for each of the eight tiers.
    fn utilities_text(self) -> String {
        self.utilities
            .iter()
            .map(|s| {
                if *s < 3 {
                    s.to_string()
                } else {
                    "d".to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The utility choice picked at unlock tier `tier`, or `None` for the
    /// game's default.
    pub fn utility_slot(&self, tier: usize) -> Option<u8> {
        self.utilities.get(tier).copied().filter(|s| *s < 3)
    }

    /// Picks utility choice `slot` (`0` to `2`) at unlock tier `tier`.
    pub fn set_utility_slot(&mut self, tier: usize, slot: u8) {
        if let Some(u) = self.utilities.get_mut(tier) {
            *u = slot.min(2);
        }
    }

    /// The chosen discipline's settings name, such as `defense`.
    pub fn discipline_key(self) -> &'static str {
        self.chosen().key
    }

    /// The chosen discipline's advanced class, by its install name, such as
    /// `guardian`.
    pub fn advanced_key(self) -> &'static str {
        self.chosen().advanced
    }

    /// The chosen discipline's name on screen, such as "Shield Specialist".
    pub fn discipline_name(self) -> &'static str {
        self.chosen().name
    }

    /// The chosen discipline and its advanced class on screen, such as
    /// "Watchman (Sentinel)".
    pub fn discipline_label(self) -> String {
        let d = self.chosen();
        format!("{} ({})", d.name, d.advanced_name)
    }

    /// The prop detail level's settings name, such as `high`.
    pub fn prop_detail_key(self) -> &'static str {
        PROP_DETAIL[self.prop_detail.min(PROP_DETAIL.len() - 1)].0
    }

    pub fn sim_pop_key(self) -> &'static str {
        SIM_POP[self.sim_pop.min(SIM_POP.len() - 1)].0
    }

    pub fn sim_pop_name(self) -> &'static str {
        SIM_POP[self.sim_pop.min(SIM_POP.len() - 1)].1
    }

    /// The prop detail level's name on screen, such as "High".
    pub fn prop_detail_name(self) -> &'static str {
        PROP_DETAIL[self.prop_detail.min(PROP_DETAIL.len() - 1)].1
    }

    /// The chosen shadow quality preset.
    /// How many lamps cast shadows at once. The Low and Medium graphics presets
    /// have no lamp shadows, as in the game. Elsewhere the shadow quality
    /// decides.
    pub fn lamp_shadows(self) -> usize {
        if self.graphics.preset < FIRST_PRESET_WITH_LAMP_SHADOWS {
            0
        } else {
            self.shadow_quality_spec().lamp_shadows_near
        }
    }

    pub fn shadow_quality_spec(self) -> ShadowQualityPreset {
        SHADOW_QUALITY[self.shadow_quality.min(SHADOW_QUALITY.len() - 1)]
    }

    /// The shadow quality preset's settings key, such as `medium`.
    pub fn shadow_quality_key(self) -> &'static str {
        self.shadow_quality_spec().key
    }

    /// The shadow quality preset's name on screen, such as "Medium".
    pub fn shadow_quality_name(self) -> &'static str {
        self.shadow_quality_spec().name
    }

    /// The combat FX quality tier's label on screen.
    pub fn fx_quality_name(self) -> &'static str {
        match self.fx_quality.min(4) {
            0 => "Unlimited",
            1 => "Very Low",
            2 => "Low",
            3 => "High",
            _ => "Very High",
        }
    }

    /// How many props the prop detail level draws at once (0: no cap).
    pub fn prop_budget(self) -> usize {
        PROP_DETAIL[self.prop_detail.min(PROP_DETAIL.len() - 1)].2
    }

    /// One line per setting, for the `gameplay.txt` file.
    pub fn to_text(self) -> String {
        let mut rules: String = ActionRule::ALL
            .into_iter()
            .map(|r| format!("{} {}\n", r.key(), u8::from(self.action_rule(r))))
            .collect();
        rules.push_str(&format!(
            "{ACTION_DEFAULTS_KEY} {ACTION_DEFAULTS}\nbolt_jolts {}\nloot_beams {}\nreply_highlight {}\nreply_signs {}\nround_bolts {}\nweapon_damage {}\npower_damage {}\nenemy_damage {}\ncompanion_damage {}\nabilities_by_level {}\naction_ground_on_target {}\nability_wheel {}\nability_wheel_slow {}\naction_interact_covers {}\n",
            u8::from(self.bolt_jolts),
            u8::from(self.loot_beams),
            u8::from(self.reply_highlight),
            u8::from(self.reply_signs),
            u8::from(self.round_bolts),
            damage_share(self.weapon_damage as f32),
            damage_share(self.power_damage as f32),
            damage_share(self.enemy_damage as f32),
            damage_share(self.companion_damage as f32),
            u8::from(self.abilities_by_level),
            u8::from(self.action_ground_on_target),
            u8::from(self.ability_wheel),
            u8::from(self.ability_wheel_slow),
            u8::from(self.action_interact_covers),
        ));
        if self.menu_scale > 0 {
            rules.push_str(&format!(
                "menu_scale {}\n",
                menu_scale(self.menu_scale as f32)
            ));
        }
        rules.push_str(&format!(
            "flytext {}\nflytext_scale {:.2}\n",
            u8::from(self.flytext),
            self.flytext_scale.clamp(0.5, 2.0)
        ));
        rules.push_str(&format!(
            "window_size_bars {}\n",
            u8::from(self.window_size_bars)
        ));
        rules.push_str(&format!(
            "first_person {}\nfirst_person_fov {}\nfirst_person_bob {:.2}\n",
            u8::from(self.first_person),
            first_person_fov(self.first_person_fov),
            menu_number(self.first_person_bob, FIRST_PERSON_BOB)
        ));
        if self.look_choice > 0 {
            rules.push_str(&format!("{LOOK_CHOICE_KEY} {}\n", self.look_choice));
        }
        format!(
            "loadout {}\ndiscipline {}\nutilities {}\ncloth_physics {}\nsim_pop {}\nprop_detail {}\nshadow_quality {}\nshadow_distance {}\nfx_quality {}\nfx_limit {}\nsmart_camera {}\nability_queue_ms {}\nauto_face_target {}\nauto_target_closest {}\ngod_mode {}\nautoplay {}\nrandom_flurry {}\ntactical_auto_attack {}\ntactical_quickbars {}\ntactical_swap_corners {}\nunlock_all_appearances {}\naction_shoulder_offset {:.2}\naction_vertical_offset {:.2}\ncamera_side_offset {:.2}\ncamera_vertical_offset {:.2}\naction_shoulder_left {}\naction_dynamic_fov {}\naction_free_orbit_ooc {}\nquick_cast_ground {}\naction_double_tap_dodge {}\naction_one_swing_per_press {}\naction_one_shot_per_press {}\naction_directional_swings {}\naction_blade_sweep {}\naction_bar_style {}\naction_reticle_opacity {:.2}\naction_crosshair_always {}\naction_interact_prompt {}\naction_minimal_hud {}\naction_top_compass {}\nnameplate_show_self {}\nnameplate_show_friendly_npcs {}\nnameplate_show_enemy_npcs {}\nnameplate_show_companion {}\nnameplate_always_show {}\nnameplate_scale_with_distance {}\nnameplate_friendly_health_bar {}\nnameplate_enemy_health_bar {}\nnameplate_health_only_damaged {}\n",
            self.loadout_key(),
            self.discipline_key(),
            self.utilities_text(),
            u8::from(self.cloth_physics),
            self.sim_pop_key(),
            self.prop_detail_key(),
            self.shadow_quality_key(),
            self.shadow_distance
                .clamp(SHADOW_DISTANCE_MIN, SHADOW_DISTANCE_MAX),
            self.fx_quality.min(4),
            self.fx_limit.clamp(5, 50),
            u8::from(self.smart_camera),
            self.ability_queue_ms.min(1000),
            u8::from(self.auto_face_target),
            u8::from(self.auto_target_closest),
            u8::from(self.god_mode),
            u8::from(self.autoplay),
            u8::from(self.random_flurry),
            u8::from(self.tactical_auto_attack),
            u8::from(self.tactical_quickbars),
            u8::from(self.tactical_swap_corners),
            u8::from(self.unlock_all_appearances),
            self.action_shoulder_offset.clamp(0.0, 1.0),
            self.action_vertical_offset.clamp(-0.5, 0.5),
            self.camera_side_offset.clamp(-1.0, 1.0),
            self.camera_vertical_offset.clamp(-0.5, 0.5),
            u8::from(self.action_shoulder_left),
            u8::from(self.action_dynamic_fov),
            u8::from(self.action_free_orbit_ooc),
            self.quick_cast_ground.key(),
            u8::from(self.action_double_tap_dodge),
            u8::from(self.action_one_swing_per_press),
            u8::from(self.action_one_shot_per_press),
            u8::from(self.action_directional_swings),
            u8::from(self.action_blade_sweep),
            self.action_bar_style.key(),
            self.action_reticle_opacity.clamp(0.1, 1.0),
            u8::from(self.action_crosshair_always),
            u8::from(self.action_interact_prompt),
            u8::from(self.action_minimal_hud),
            u8::from(self.action_top_compass),
            u8::from(self.nameplate_show_self),
            u8::from(self.nameplate_show_friendly_npcs),
            u8::from(self.nameplate_show_enemy_npcs),
            u8::from(self.nameplate_show_companion),
            u8::from(self.nameplate_always_show),
            u8::from(self.nameplate_scale_with_distance),
            u8::from(self.nameplate_friendly_health_bar),
            u8::from(self.nameplate_enemy_health_bar),
            u8::from(self.nameplate_health_only_damaged),
        ) + &rules
            + &self.gamepad_menus.to_text()
            + &self.graphics.to_text()
    }

    /// Reads what [`Gameplay::to_text`] writes. A missing or unknown value
    /// keeps the default.
    pub fn from_text(text: &str) -> Self {
        let mut out = Self::default();
        let mut discipline = None;
        let mut shadow_maps_saved = false;
        let mut preset_saved = false;
        let mut occlusion_saved = false;
        let mut light_heavy_off = false;
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let (Some(key), Some(value)) = (words.next(), words.next()) else {
                continue;
            };
            if out.graphics.read_line(key, value) {
                shadow_maps_saved |= key == "shadow_map_size" || key == "shadow_cascades";
                preset_saved |= key == "graphics_preset";
                occlusion_saved |= key == "ambient_occlusion";
                continue;
            }
            if out.gamepad_menus.read_line(key, value) {
                continue;
            }
            if let Some(rule) = ActionRule::from_key(key) {
                out.set_action_rule(rule, value == "1" || value == "true");
                continue;
            }
            match key {
                "menu_scale" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.menu_scale = menu_scale(v);
                    }
                }
                "window_size_bars" => {
                    out.window_size_bars = value == "1" || value == "true";
                }
                LOOK_CHOICE_KEY => {
                    if let Ok(v) = value.parse::<u32>() {
                        out.look_choice = v;
                    }
                }
                "bolt_jolts" => out.bolt_jolts = value == "1" || value == "true",
                "loot_beams" => out.loot_beams = value == "1" || value == "true",
                "reply_highlight" => out.reply_highlight = value == "1" || value == "true",
                "reply_signs" => out.reply_signs = value == "1" || value == "true",
                "round_bolts" => out.round_bolts = value == "1" || value == "true",
                "weapon_damage" | "power_damage" | "enemy_damage" | "companion_damage" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        let share = damage_share(v);
                        match key {
                            "weapon_damage" => out.weapon_damage = share,
                            "power_damage" => out.power_damage = share,
                            "companion_damage" => out.companion_damage = share,
                            _ => out.enemy_damage = share,
                        }
                    }
                }
                "abilities_by_level" => {
                    out.abilities_by_level = value == "1" || value == "true";
                }
                "ability_wheel" => out.ability_wheel = value == "1" || value == "true",
                "ability_wheel_slow" => {
                    out.ability_wheel_slow = value == "1" || value == "true";
                }
                "action_ground_on_target" => {
                    out.action_ground_on_target = value == "1" || value == "true";
                }
                "loadout" => {
                    if let Some(i) = loadouts().iter().position(|(k, _)| *k == value) {
                        out.loadout = i;
                    }
                }
                "discipline" => discipline = Some(value.to_string()),
                "utilities" => {
                    for (tier, word) in value.split(',').enumerate().take(8) {
                        out.utilities[tier] = match word {
                            "d" | "default" | "" => UTILITY_DEFAULT,
                            other => other
                                .parse::<u8>()
                                .ok()
                                .filter(|s| *s < 3)
                                .unwrap_or(UTILITY_DEFAULT),
                        };
                    }
                }
                "cloth_physics" => out.cloth_physics = value == "1" || value == "true",
                "sim_pop" => {
                    out.sim_pop = match value.to_ascii_lowercase().as_str() {
                        "0" | "off" | "false" => 0,
                        "low" => 1,
                        "1" | "true" | "med" | "medium" => 2,
                        "high" => 3,
                        _ => out.sim_pop,
                    };
                }
                "prop_detail" => {
                    if let Some(i) = PROP_DETAIL.iter().position(|(k, _, _)| *k == value) {
                        out.prop_detail = i;
                    }
                }
                "shadow_quality" => {
                    if let Some(i) = SHADOW_QUALITY.iter().position(|p| {
                        p.key.eq_ignore_ascii_case(value) || p.name.eq_ignore_ascii_case(value)
                    }) {
                        out.shadow_quality = i;
                    }
                }
                "shadow_distance" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.shadow_distance =
                            (v.round() as u32).clamp(SHADOW_DISTANCE_MIN, SHADOW_DISTANCE_MAX);
                    }
                }
                "fx_quality" => {
                    if let Ok(v) = value.parse::<usize>() {
                        out.fx_quality = v.min(4);
                    }
                }
                "fx_limit" => {
                    if let Ok(v) = value.parse::<i32>() {
                        out.fx_limit = v.clamp(5, 50);
                    }
                }
                "smart_camera" => out.smart_camera = value == "1" || value == "true",
                "ability_queue_ms" => {
                    if let Ok(v) = value.parse::<u32>() {
                        out.ability_queue_ms = ((v + 125) / 250 * 250).min(1000);
                    }
                }
                "auto_face_target" => out.auto_face_target = value == "1" || value == "true",
                "auto_target_closest" => out.auto_target_closest = value == "1" || value == "true",
                "god_mode" => out.god_mode = value == "1" || value == "true",
                "autoplay" => out.autoplay = value == "1" || value == "true",
                "unlock_all_appearances" => {
                    out.unlock_all_appearances = value == "1" || value == "true";
                }
                "random_flurry" => out.random_flurry = value == "1" || value == "true",
                "tactical_auto_attack" => {
                    out.tactical_auto_attack = value == "1" || value == "true";
                }
                "tactical_quickbars" => {
                    out.tactical_quickbars = value == "1" || value == "true";
                }
                "tactical_swap_corners" => {
                    out.tactical_swap_corners = value == "1" || value == "true";
                }
                "action_shoulder_offset" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.action_shoulder_offset = (v.clamp(0.0, 1.0) * 100.0).round() / 100.0;
                    }
                }
                "action_vertical_offset" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.action_vertical_offset = (v.clamp(-0.5, 0.5) * 100.0).round() / 100.0;
                    }
                }
                "camera_side_offset" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.camera_side_offset = (v.clamp(-1.0, 1.0) * 100.0).round() / 100.0;
                    }
                }
                "camera_vertical_offset" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.camera_vertical_offset = (v.clamp(-0.5, 0.5) * 100.0).round() / 100.0;
                    }
                }
                "action_shoulder_left" => {
                    out.action_shoulder_left = value == "1" || value == "true";
                }
                "action_dynamic_fov" => {
                    out.action_dynamic_fov = value == "1" || value == "true";
                }
                "action_free_orbit_ooc" => {
                    out.action_free_orbit_ooc = value == "1" || value == "true";
                }
                "first_person" => out.first_person = value == "1" || value == "true",
                "first_person_fov" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.first_person_fov = first_person_fov(v);
                    }
                }
                "first_person_bob" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.first_person_bob = menu_number(v, FIRST_PERSON_BOB);
                    }
                }
                "quick_cast_ground" => {
                    if let Some(q) = QuickCastGround::from_key(value) {
                        out.quick_cast_ground = q;
                    }
                }
                "action_double_tap_dodge" => {
                    out.action_double_tap_dodge = value == "1" || value == "true";
                }
                "action_directional_swings" => {
                    out.action_directional_swings = value == "1" || value == "true";
                }
                "action_blade_sweep" => {
                    out.action_blade_sweep = value == "1" || value == "true";
                }
                "action_one_swing_per_press" => {
                    out.action_one_swing_per_press = value == "1" || value == "true";
                }
                "action_one_shot_per_press" => {
                    out.action_one_shot_per_press = value == "1" || value == "true";
                }
                "action_crosshair_always" => {
                    out.action_crosshair_always = value == "1" || value == "true";
                }
                // An option of older versions. It made Light and heavy attacks do
                // nothing.
                "action_hold_repeat_light" => light_heavy_off = value == "1" || value == "true",
                "flytext" => out.flytext = value == "1" || value == "true",
                "flytext_scale" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.flytext_scale = v.clamp(0.5, 2.0);
                    }
                }
                "action_bar_style" => {
                    if let Some(s) = ActionBarStyle::from_key(value) {
                        out.action_bar_style = s;
                    }
                }
                "action_reticle_opacity" => {
                    if let Ok(v) = value.parse::<f32>()
                        && v.is_finite()
                    {
                        out.action_reticle_opacity = (v.clamp(0.1, 1.0) * 100.0).round() / 100.0;
                    }
                }
                "action_interact_prompt" => {
                    out.action_interact_prompt = value == "1" || value == "true";
                }
                "action_interact_covers" => {
                    out.action_interact_covers = value == "1" || value == "true";
                }
                "action_minimal_hud" => {
                    out.action_minimal_hud = value == "1" || value == "true";
                }
                "action_top_compass" => {
                    out.action_top_compass = value == "1" || value == "true";
                }
                "nameplate_show_self" => {
                    out.nameplate_show_self = value == "1" || value == "true";
                }
                "nameplate_show_friendly_npcs" => {
                    out.nameplate_show_friendly_npcs = value == "1" || value == "true";
                }
                "nameplate_show_enemy_npcs" => {
                    out.nameplate_show_enemy_npcs = value == "1" || value == "true";
                }
                "nameplate_show_companion" => {
                    out.nameplate_show_companion = value == "1" || value == "true";
                }
                "nameplate_always_show" => {
                    out.nameplate_always_show = value == "1" || value == "true";
                }
                "nameplate_scale_with_distance" => {
                    out.nameplate_scale_with_distance = value == "1" || value == "true";
                }
                "nameplate_friendly_health_bar" => {
                    out.nameplate_friendly_health_bar = value == "1" || value == "true";
                }
                "nameplate_enemy_health_bar" => {
                    out.nameplate_enemy_health_bar = value == "1" || value == "true";
                }
                "nameplate_health_only_damaged" => {
                    out.nameplate_health_only_damaged = value == "1" || value == "true";
                }
                _ => {}
            }
        }
        if light_heavy_off {
            out.action_light_heavy = false;
        }
        // A file from before the shadow map options keeps the map size and
        // cascades its shadow quality preset gave.
        if !shadow_maps_saved {
            let spec = out.shadow_quality_spec();
            out.graphics.shadow_map_size = spec.shadow_map_size;
            out.graphics.shadow_cascades = spec.cascades;
        }
        // A file from before ambient occlusion takes what its preset sets.
        if !occlusion_saved && let Some(v) = PRESET_VALUES.get(out.graphics.preset) {
            out.graphics.ambient_occlusion = v.ambient_occlusion;
        }
        // A file from before the quality preset shows "Custom" unless its
        // values are exactly the default preset's.
        if !preset_saved {
            let mut preset = out;
            preset.apply_graphics_preset(out.graphics.preset);
            if preset != out {
                out.graphics.preset = PRESET_CUSTOM;
            }
        }
        // The Low preset always draws with the reduced shaders, so the switch
        // shows them on for a file saved before the preset set it.
        if out.graphics.preset == 0 {
            out.graphics.minspec_shaders = true;
        }
        if let Some(key) = discipline {
            let list = disciplines_for(out.loadout);
            if let Some(i) = list.iter().position(|d| d.key == key) {
                out.discipline = i;
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    Select,
    Back,
}

/// Presets for the speaker's name; a colour picker would be a separate
/// screen, and these cover the readable choices.
pub const SPEAKER_COLOURS: [(&str, [f32; 3]); 4] = [
    ("gold", [0.95, 0.80, 0.35]),
    ("white", [0.93, 0.95, 0.98]),
    ("cyan", [0.55, 0.85, 1.00]),
    ("amber", [1.00, 0.62, 0.30]),
];

/// How conversation subtitles are drawn, saved beside the controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubtitleStyle {
    /// Above the reply wheel; false keeps them at the bottom.
    pub above: bool,
    /// Text size multiplier.
    pub scale: f32,
    /// Opacity of the dark backing behind the text.
    pub background: f32,
    /// Index into [`SPEAKER_COLOURS`].
    pub speaker: usize,
    /// Index into [`SKIN_NORMAL_STRENGTH`].
    pub skin_normal_strength: usize,
}

/// Skin normal map strength multipliers: `("Off", 1.0)`, `("2x", 2.0)`, `("4x", 4.0)`.
pub const SKIN_NORMAL_STRENGTH: [(&str, f32); 3] = [("Off", 1.0), ("2x", 2.0), ("4x", 4.0)];

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            above: true,
            scale: 1.0,
            background: 0.0,
            speaker: 0,
            skin_normal_strength: 0,
        }
    }
}

impl SubtitleStyle {
    pub fn speaker_name(self) -> &'static str {
        SPEAKER_COLOURS[self.speaker.min(SPEAKER_COLOURS.len() - 1)].0
    }

    pub fn speaker_rgb(self) -> [f32; 3] {
        SPEAKER_COLOURS[self.speaker.min(SPEAKER_COLOURS.len() - 1)].1
    }

    pub fn skin_normal_strength_name(self) -> &'static str {
        SKIN_NORMAL_STRENGTH[self
            .skin_normal_strength
            .min(SKIN_NORMAL_STRENGTH.len() - 1)]
        .0
    }

    pub fn skin_normal_strength_value(self) -> f32 {
        SKIN_NORMAL_STRENGTH[self
            .skin_normal_strength
            .min(SKIN_NORMAL_STRENGTH.len() - 1)]
        .1
    }

    /// One line per setting, for the `subtitles.txt` file.
    pub fn to_text(self) -> String {
        format!(
            "above {}\nscale {:.2}\nbackground {:.2}\nspeaker {}\nskin_normal_strength {}\n",
            u8::from(self.above),
            self.scale,
            self.background,
            self.speaker,
            self.skin_normal_strength,
        )
    }

    /// Reads what [`SubtitleStyle::to_text`] writes; anything missing or
    /// out of range keeps the default.
    pub fn from_text(text: &str) -> Self {
        let mut out = Self::default();
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let (Some(key), Some(value)) = (words.next(), words.next()) else {
                continue;
            };
            match key {
                "above" => out.above = value == "1" || value == "true",
                "scale" => {
                    if let Ok(v) = value.parse::<f32>() {
                        out.scale = (v.clamp(0.8, 1.6) * 10.0).round() / 10.0;
                    }
                }
                "background" => {
                    if let Ok(v) = value.parse::<f32>() {
                        out.background = (v.clamp(0.0, 0.8) * 100.0).round() / 100.0;
                    }
                }
                "speaker" => {
                    if let Ok(v) = value.parse::<usize>() {
                        out.speaker = v.min(SPEAKER_COLOURS.len() - 1);
                    }
                }
                "skin_normal_strength" => {
                    if let Ok(v) = value.parse::<usize>() {
                        out.skin_normal_strength = v.min(SKIN_NORMAL_STRENGTH.len() - 1);
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// How the player fights. Only the first is SWTOR's own; the others are
/// OpenHero's, and each keeps its own controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CombatStyle {
    #[default]
    Classic,
    /// The action camera, aiming, block and dodge.
    Action,
    /// Classic combat with a pause and a line of actions.
    Tactical,
}

impl CombatStyle {
    pub const ALL: [CombatStyle; 3] = [Self::Classic, Self::Action, Self::Tactical];

    /// The name the options show.
    pub fn name(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::Action => "Action",
            Self::Tactical => "Tactical",
        }
    }

    /// The word for the style in the file of the interface presets.
    pub fn key(self) -> String {
        self.name().to_ascii_lowercase()
    }

    /// The style of that name in any case, as `style.txt` and the options
    /// keep it; SWTOR's own for anything else.
    pub fn from_name(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|s| s.name().eq_ignore_ascii_case(name.trim()))
            .unwrap_or_default()
    }

    /// The style saved in the settings folder.
    pub fn saved() -> Self {
        crate::settings_dir()
            .and_then(|d| std::fs::read_to_string(d.join("style.txt")).ok())
            .map_or(Self::Classic, |s| Self::from_name(&s))
    }

    /// The control files' names in the settings folder: keyboard and mouse,
    /// then gamepad.
    pub fn profile_files(self) -> [&'static str; 2] {
        match self {
            Self::Classic => ["keyboard_mouse.txt", "gamepad.txt"],
            Self::Action => ["keyboard_action.txt", "gamepad_action.txt"],
            Self::Tactical => ["keyboard_tactical.txt", "gamepad_tactical.txt"],
        }
    }
}

/// The lowest and the highest field of view of the first person view, from left
/// to right in degrees.
pub const FIRST_PERSON_FOV: (f32, f32) = (60.0, 110.0);

/// The lowest and the highest head bob of the first person view.
pub const FIRST_PERSON_BOB: (f32, f32) = (0.0, 2.0);

/// `degrees` as that slider allows it, in whole degrees.
pub fn first_person_fov(degrees: f32) -> f32 {
    let (lowest, highest) = FIRST_PERSON_FOV;
    degrees.round().clamp(lowest, highest)
}

/// The window scale's range, in percent.
pub const MENU_SCALE_MIN: u32 = 50;
pub const MENU_SCALE_MAX: u32 = 200;

/// `percent` as the window scale allows it. 0 follows the HUD's scale.
pub fn menu_scale(percent: f32) -> u32 {
    if percent < 1.0 {
        return 0;
    }
    percent
        .round()
        .clamp(MENU_SCALE_MIN as f32, MENU_SCALE_MAX as f32) as u32
}

/// The size the player wants for a window, `1.0` for its normal one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WantedSize {
    pub now: f32,
    /// The size all windows have. The window has it too, unless the player gave
    /// it one of its own.
    pub usual: f32,
}

impl From<f32> for WantedSize {
    /// The size all windows have, for a window without one of its own.
    fn from(usual: f32) -> Self {
        Self { now: usual, usual }
    }
}

#[derive(Debug, Default)]
pub struct Menu {
    pub open: bool,
    pub cursor: usize,
    /// Waiting for a key or button for the binding on this row.
    pub awaiting: Option<usize>,
    /// A line to show under the rows (what last changed, or a problem).
    pub note: String,
    /// Something changed since the menu opened: save on close.
    pub dirty: bool,
    /// The combat style chosen (the viewer keeps this in step).
    pub style: CombatStyle,
    /// The player models the viewer built, and the one shown. Empty when no
    /// area with test models is loaded.
    pub players: Vec<String>,
    /// Index into [`Menu::players`].
    pub player: usize,
    /// Subtitle placement, size, backing and speaker colour.
    pub subtitle: SubtitleStyle,
    /// The class loadout and the cloth physics setting.
    pub gameplay: Gameplay,
    /// Discovered SWTOR HUD layout names (`Default` is always first when empty).
    pub hud_profiles: Vec<String>,
    /// Index into [`Menu::hud_profiles`].
    pub hud_profile: usize,
    /// The one that the combat styles without a layout of their own use. It is
    /// an index into [`Menu::hud_profiles`] too.
    pub hud_shared_profile: usize,
    /// The layouts that the player chose for single combat styles, by
    /// [`CombatStyle::key`]. One of them can be missing from
    /// [`Menu::hud_profiles`].
    pub hud_style_profiles: std::collections::BTreeMap<String, String>,
    /// GlobalScale for the SWTOR HUD (`0.0` means `1.0` default).
    pub hud_scale: f32,
    /// The windows that have a size of their own.
    pub window_sizes: crate::window_sizes::WindowSizes,
}

/// What a navigation did, for the viewer.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Stay,
    Closed,
    /// The combat style was switched: the viewer swaps rules, camera and
    /// controls (each style keeps its own saved controls).
    StyleChanged,
    /// The chosen player model changed: the viewer shows that body.
    PlayerChanged,
    /// The test area was chosen: the viewer restarts in it.
    AreaChanged,
    /// The character creator was chosen: the viewer closes this screen
    /// and opens the creator.
    OpenCreator,
    /// The class loadout changed: the viewer gives the player that class's
    /// weapon and abilities.
    LoadoutChanged,
    /// Hair and cloth physics was turned on or off.
    ClothChanged,
    /// Simulated population density changed.
    SimPopChanged,
    /// The prop detail level changed.
    PropDetailChanged,
    /// The shadow quality preset changed.
    ShadowQualityChanged,
    /// The action style's extra combat rules changed: the viewer gives the
    /// sim the new ones.
    ActionRulesChanged,
    /// Player god mode was turned on or off.
    GodModeChanged,
    /// The player's autoplay was turned on or off.
    AutoplayChanged,
    /// The enemy list was chosen: the viewer closes this screen and opens
    /// it.
    OpenSpawner,
    /// Every enemy is to leave the area.
    RemoveEnemies,
    /// The SWTOR HUD layout XML was switched.
    HudLayoutChanged,
    /// The SWTOR HUD global scale changed.
    HudScaleChanged,
}

fn step(v: &mut f32, by: f32, lo: f32, hi: f32) {
    *v = ((*v + by).clamp(lo, hi) * 100.0).round() / 100.0;
}

impl Menu {
    pub fn hud_layout_name(&self) -> &str {
        self.hud_profiles
            .get(self.hud_profile)
            .map(String::as_str)
            .unwrap_or("Default")
    }

    pub fn hud_scale_value(&self) -> f32 {
        if self.hud_scale <= 0.0 {
            1.0
        } else {
            self.hud_scale
        }
    }

    /// The size the player wants for `window`, `1.0` for its normal one: its
    /// own, or the one all windows have.
    pub fn window_size(&self, window: &str) -> WantedSize {
        let usual = self.menu_scale_value();
        WantedSize {
            now: self.window_sizes.get(window).unwrap_or(usual),
            usual,
        }
    }

    /// The scale of the windows, `1.0` for their normal size.
    pub fn menu_scale_value(&self) -> f32 {
        match self.gameplay.menu_scale {
            0 => self.hud_scale_value(),
            percent => menu_scale(percent as f32) as f32 / 100.0,
        }
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
        self.awaiting = None;
        self.note.clear();
    }

    pub fn nav(&mut self, n: Nav, profiles: &mut [Profile]) -> Outcome {
        if self.awaiting.is_some() {
            if n == Nav::Back {
                self.awaiting = None;
                self.note = "Rebinding cancelled.".into();
            }
            return Outcome::Stay;
        }
        let sign = match n {
            Nav::Left => -1.0,
            Nav::Right => 1.0,
            _ => 0.0,
        };
        match n {
            Nav::Up => self.cursor = (self.cursor + ROWS.len() - 1) % ROWS.len(),
            Nav::Down => self.cursor = (self.cursor + 1) % ROWS.len(),
            Nav::Back => {
                self.open = false;
                return Outcome::Closed;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::Style => {
                let n = CombatStyle::ALL.len() as isize;
                self.style =
                    CombatStyle::ALL[(self.style as isize + sign as isize).rem_euclid(n) as usize];
                self.note = match self.style {
                    CombatStyle::Classic => "SWTOR style: the original's combat.",
                    CombatStyle::Action => {
                        "Action style: action camera, aiming and blocking. Not in the original."
                    }
                    CombatStyle::Tactical => {
                        "Tactical style: pause and line up actions. Not in the original."
                    }
                }
                .into();
                return Outcome::StyleChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::Loadout => {
                let n = loadouts().len();
                self.gameplay.loadout = (self.gameplay.loadout as isize + sign as isize)
                    .rem_euclid(n as isize) as usize;
                let disciplines = disciplines_for(self.gameplay.loadout).len();
                self.gameplay.discipline =
                    self.gameplay.discipline.min(disciplines.saturating_sub(1));
                self.gameplay.reset_utilities();
                self.dirty = true;
                self.note = format!(
                    "Loadout: {}. The player gets this class's weapon and abilities.",
                    self.gameplay.loadout_name()
                );
                return Outcome::LoadoutChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::Discipline => {
                let n = disciplines_for(self.gameplay.loadout).len();
                self.gameplay.discipline = (self.gameplay.discipline as isize + sign as isize)
                    .rem_euclid(n as isize) as usize;
                self.gameplay.reset_utilities();
                self.dirty = true;
                self.note = format!(
                    "Discipline: {}. Its abilities and its advanced class's abilities make up the bar.",
                    self.gameplay.discipline_label()
                );
                return Outcome::LoadoutChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::ActionPreset => {
                // Custom is what other choices of rules make, so the row
                // only goes between the two real presets.
                let next = match (self.gameplay.action_preset(), sign > 0.0) {
                    (ActionPreset::Camera, _) | (ActionPreset::Custom, false) => {
                        ActionPreset::AllExtras
                    }
                    (ActionPreset::AllExtras, _) | (ActionPreset::Custom, true) => {
                        ActionPreset::Camera
                    }
                };
                self.gameplay.set_action_preset(next);
                self.dirty = true;
                self.note = format!("Action rules: {}.", next.name());
                return Outcome::ActionRulesChanged;
            }
            Nav::Left | Nav::Right if matches!(ROWS[self.cursor], Row::ActionRule(_)) => {
                if let Row::ActionRule(rule) = ROWS[self.cursor] {
                    let on = !self.gameplay.action_rule(rule);
                    self.gameplay.set_action_rule(rule, on);
                    self.dirty = true;
                    self.note = format!("{}: {}.", rule.name(), if on { "On" } else { "Off" });
                }
                return Outcome::ActionRulesChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::HudLayout => {
                let n = self.hud_profiles.len().max(1);
                self.hud_profile =
                    (self.hud_profile as isize + sign as isize).rem_euclid(n as isize) as usize;
                self.note = format!("HUD layout: {}.", self.hud_layout_name());
                return Outcome::HudLayoutChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::HudScale => {
                let cur = self.hud_scale_value();
                self.hud_scale = (cur + sign * 0.05).clamp(0.5, 1.5);
                self.note = format!("HUD scale: {:.0}%.", self.hud_scale * 100.0);
                return Outcome::HudScaleChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::ClothPhysics => {
                self.gameplay.cloth_physics = !self.gameplay.cloth_physics;
                self.dirty = true;
                self.note = if self.gameplay.cloth_physics {
                    "Hair and cloth move with physics.".into()
                } else {
                    "Hair and cloth hold the pose, without physics.".into()
                };
                return Outcome::ClothChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::SimPop => {
                let n = SIM_POP.len();
                let cur = self.gameplay.sim_pop.min(n - 1);
                self.gameplay.sim_pop = if sign > 0.0 {
                    (cur + 1) % n
                } else {
                    (cur + n - 1) % n
                };
                self.dirty = true;
                self.note = format!("Simulated population: {}.", self.gameplay.sim_pop_name());
                return Outcome::SimPopChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::PropDetail => {
                let n = PROP_DETAIL.len();
                let cur = self.gameplay.prop_detail.min(n - 1);
                self.gameplay.prop_detail = if sign > 0.0 {
                    (cur + 1) % n
                } else {
                    (cur + n - 1) % n
                };
                self.dirty = true;
                self.gameplay.graphics_customised();
                self.note = format!("Prop detail: {}.", self.gameplay.prop_detail_name());
                return Outcome::PropDetailChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::ShadowQuality => {
                let n = SHADOW_QUALITY.len();
                let cur = self.gameplay.shadow_quality.min(n - 1);
                let next = if sign > 0.0 {
                    (cur + 1) % n
                } else {
                    (cur + n - 1) % n
                };
                self.gameplay.set_shadow_quality(next);
                self.gameplay.graphics_customised();
                self.dirty = true;
                self.note = format!("Shadow quality: {}.", self.gameplay.shadow_quality_name());
                return Outcome::ShadowQualityChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::FxQuality => {
                let cur = self.gameplay.fx_quality.min(4);
                self.gameplay.fx_quality = if sign > 0.0 {
                    (cur + 1) % 5
                } else {
                    (cur + 4) % 5
                };
                self.dirty = true;
                self.note = format!("Combat FX quality: {}.", self.gameplay.fx_quality_name());
                return Outcome::Stay;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::FxLimit => {
                let step = if sign > 0.0 { 5 } else { -5 };
                self.gameplay.fx_limit = (self.gameplay.fx_limit + step).clamp(5, 50);
                self.dirty = true;
                self.note = format!("Combat FX limit: {}.", self.gameplay.fx_limit);
                return Outcome::Stay;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::SmartCamera => {
                self.gameplay.smart_camera = !self.gameplay.smart_camera;
                self.dirty = true;
                self.note = if self.gameplay.smart_camera {
                    "Smart Camera swings behind the character while moving.".into()
                } else {
                    "Smart Camera off: camera stays where you point it.".into()
                };
                return Outcome::Stay;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::AbilityQueue => {
                let cur = self.gameplay.ability_queue_ms as i32;
                let next = (cur + if sign > 0.0 { 250 } else { -250 }).clamp(0, 1000) as u32;
                self.gameplay.ability_queue_ms = next;
                self.dirty = true;
                self.note = format!("Ability action queue window: {next} ms.");
                return Outcome::Stay;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::AutoFaceTarget => {
                self.gameplay.auto_face_target = !self.gameplay.auto_face_target;
                self.dirty = true;
                self.note = format!(
                    "Auto-face target: {}.",
                    if self.gameplay.auto_face_target {
                        "On"
                    } else {
                        "Off"
                    }
                );
                return Outcome::Stay;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::RandomFlurry => {
                self.gameplay.random_flurry = !self.gameplay.random_flurry;
                self.dirty = true;
                self.note = if self.gameplay.random_flurry {
                    "A basic attack's swings come in a random order.".into()
                } else {
                    "A basic attack's swings come in the game's order.".into()
                };
                return Outcome::Stay;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::TacticalAutoAttack => {
                self.gameplay.tactical_auto_attack = !self.gameplay.tactical_auto_attack;
                self.dirty = true;
                self.note = if self.gameplay.tactical_auto_attack {
                    "Tactical style: basic attacks go on while nothing is lined up.".into()
                } else {
                    "Tactical style: your character waits for the next action.".into()
                };
                return Outcome::Stay;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::TacticalQuickbars => {
                self.gameplay.tactical_quickbars = !self.gameplay.tactical_quickbars;
                self.dirty = true;
                self.note = if self.gameplay.tactical_quickbars {
                    "Tactical style: the first two quickbars stay up.".into()
                } else {
                    "Tactical style: the first two quickbars are away.".into()
                };
                return Outcome::Stay;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::TacticalSwapCorners => {
                self.gameplay.tactical_swap_corners = !self.gameplay.tactical_swap_corners;
                self.dirty = true;
                self.note = if self.gameplay.tactical_swap_corners {
                    "Tactical style: your frame is on the right, and the item cards on the left."
                        .into()
                } else {
                    "Tactical style: your frame is on the left, and the item cards on the right."
                        .into()
                };
                return Outcome::Stay;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::AutoTargetClosest => {
                self.gameplay.auto_target_closest = !self.gameplay.auto_target_closest;
                self.dirty = true;
                self.note = format!(
                    "Auto-target closest enemy: {}.",
                    if self.gameplay.auto_target_closest {
                        "On"
                    } else {
                        "Off"
                    }
                );
                return Outcome::Stay;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::GodMode => {
                self.gameplay.god_mode = !self.gameplay.god_mode;
                self.dirty = true;
                self.note = if self.gameplay.god_mode {
                    "God mode on: the player takes no damage.".into()
                } else {
                    "God mode off: the player takes normal damage.".into()
                };
                return Outcome::GodModeChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::Autoplay => {
                self.gameplay.autoplay = !self.gameplay.autoplay;
                self.dirty = true;
                self.note = if self.gameplay.autoplay {
                    "Autoplay on: the player's character fights on its own.".into()
                } else {
                    "Autoplay off: you control the player's character.".into()
                };
                return Outcome::AutoplayChanged;
            }
            Nav::Left | Nav::Right if ROWS[self.cursor] == Row::PlayerModel => {
                if self.players.is_empty() {
                    self.note = "No test player models are loaded (they need an area).".into();
                    return Outcome::Stay;
                }
                let n = self.players.len();
                self.player =
                    (self.player as isize + sign as isize).rem_euclid(n as isize) as usize;
                self.note = format!("Player model: {}.", self.players[self.player]);
                return Outcome::PlayerChanged;
            }
            Nav::Left | Nav::Right => {
                match ROWS[self.cursor] {
                    Row::MouseSpeed => {
                        step(&mut profiles[KEYBOARD].mouse_speed, 0.1 * sign, 0.1, 5.0)
                    }
                    Row::StickSpeed => step(&mut profiles[PAD].look_speed, 0.25 * sign, 0.5, 8.0),
                    Row::DeadZone => step(&mut profiles[PAD].dead_zone, 0.01 * sign, 0.0, 0.5),
                    Row::InvertY => {
                        let v = !profiles[KEYBOARD].invert_y;
                        profiles.iter_mut().for_each(|p| p.invert_y = v);
                    }
                    Row::SubtitlesAbove => self.subtitle.above = !self.subtitle.above,
                    Row::SubtitleSize => {
                        step(&mut self.subtitle.scale, 0.1 * sign, 0.8, 1.6);
                    }
                    Row::SubtitleBackground => {
                        step(&mut self.subtitle.background, 0.05 * sign, 0.0, 0.8);
                    }
                    Row::SpeakerColour => {
                        let n = SPEAKER_COLOURS.len();
                        self.subtitle.speaker = (self.subtitle.speaker as isize + sign as isize)
                            .rem_euclid(n as isize)
                            as usize;
                    }
                    Row::SkinNormalStrength => {
                        let n = SKIN_NORMAL_STRENGTH.len();
                        self.subtitle.skin_normal_strength =
                            (self.subtitle.skin_normal_strength as isize + sign as isize)
                                .rem_euclid(n as isize) as usize;
                        self.note = format!(
                            "Skin normal strength: {}.",
                            self.subtitle.skin_normal_strength_name()
                        );
                    }
                    Row::ActionShoulderOffset => {
                        step(
                            &mut self.gameplay.action_shoulder_offset,
                            0.05 * sign,
                            0.0,
                            1.0,
                        );
                        self.note = format!(
                            "Action shoulder offset: {:.2} m.",
                            self.gameplay.action_shoulder_offset
                        );
                    }
                    Row::ActionVerticalOffset => {
                        step(
                            &mut self.gameplay.action_vertical_offset,
                            0.05 * sign,
                            -0.5,
                            0.5,
                        );
                        self.note = format!(
                            "Action vertical offset: {:.2} m.",
                            self.gameplay.action_vertical_offset
                        );
                    }
                    Row::CameraSideOffset => {
                        step(
                            &mut self.gameplay.camera_side_offset,
                            0.05 * sign,
                            -1.0,
                            1.0,
                        );
                        self.note = format!(
                            "Camera side offset: {:.2} m.",
                            self.gameplay.camera_side_offset
                        );
                    }
                    Row::CameraVerticalOffset => {
                        step(
                            &mut self.gameplay.camera_vertical_offset,
                            0.05 * sign,
                            -0.5,
                            0.5,
                        );
                        self.note = format!(
                            "Camera vertical offset: {:.2} m.",
                            self.gameplay.camera_vertical_offset
                        );
                    }
                    Row::ActionShoulderSide => {
                        self.gameplay.action_shoulder_left = !self.gameplay.action_shoulder_left;
                        self.note = format!(
                            "Action camera shoulder: {}.",
                            if self.gameplay.action_shoulder_left {
                                "Left"
                            } else {
                                "Right"
                            }
                        );
                    }
                    Row::ActionDynamicFov => {
                        self.gameplay.action_dynamic_fov = !self.gameplay.action_dynamic_fov;
                        self.note = format!(
                            "Action dynamic FOV: {}.",
                            if self.gameplay.action_dynamic_fov {
                                "On"
                            } else {
                                "Off"
                            }
                        );
                    }
                    Row::ActionFreeOrbitOoc => {
                        self.gameplay.action_free_orbit_ooc = !self.gameplay.action_free_orbit_ooc;
                        self.note = format!(
                            "Action out-of-combat free orbit: {}.",
                            if self.gameplay.action_free_orbit_ooc {
                                "On"
                            } else {
                                "Off"
                            }
                        );
                    }
                    Row::QuickCastGround => {
                        self.gameplay.quick_cast_ground =
                            self.gameplay.quick_cast_ground.cycle(sign > 0.0);
                        self.note = format!(
                            "Quick cast ground abilities: {}.",
                            self.gameplay.quick_cast_ground.name()
                        );
                    }
                    Row::AbilityWheel => {
                        self.gameplay.ability_wheel = !self.gameplay.ability_wheel;
                        self.note = if !self.gameplay.ability_wheel {
                            "Ability wheel: Off.".into()
                        } else {
                            for p in profiles.iter_mut() {
                                p.add_wheel_key();
                            }
                            if profiles[KEYBOARD].has_action(Action::AbilityWheel) {
                                format!(
                                    "Ability wheel: On. Hold {} to open it.",
                                    bound(&profiles[KEYBOARD], Action::AbilityWheel)
                                )
                            } else {
                                "Ability wheel: On. T is in use, so choose a key for the wheel."
                                    .into()
                            }
                        };
                    }
                    Row::AbilityWheelSlow => {
                        self.gameplay.ability_wheel_slow = !self.gameplay.ability_wheel_slow;
                        self.note = format!(
                            "The ability wheel slows the game: {}.",
                            if self.gameplay.ability_wheel_slow {
                                "On"
                            } else {
                                "Off"
                            }
                        );
                    }
                    Row::ActionGroundOnTarget => {
                        self.gameplay.action_ground_on_target =
                            !self.gameplay.action_ground_on_target;
                        self.note = format!(
                            "Ground abilities land on the target: {}.",
                            if self.gameplay.action_ground_on_target {
                                "On"
                            } else {
                                "Off"
                            }
                        );
                    }
                    Row::ActionDoubleTapDodge => {
                        self.gameplay.action_double_tap_dodge =
                            !self.gameplay.action_double_tap_dodge;
                        self.note = format!(
                            "Double-tap to dodge: {}.",
                            if self.gameplay.action_double_tap_dodge {
                                "On"
                            } else {
                                "Off"
                            }
                        );
                    }
                    Row::ActionDirectionalSwings => {
                        self.gameplay.action_directional_swings =
                            !self.gameplay.action_directional_swings;
                        self.note = if self.gameplay.action_directional_swings {
                            "The movement keys choose which way a melee swing goes."
                        } else {
                            "Melee swings come in SWTOR's own order."
                        }
                        .into();
                    }
                    Row::ActionBladeSweep => {
                        self.gameplay.action_blade_sweep = !self.gameplay.action_blade_sweep;
                        self.note = if self.gameplay.action_blade_sweep {
                            "A melee swing hurts every enemy that the weapon touches."
                        } else {
                            "A melee swing hurts its target."
                        }
                        .into();
                    }
                    Row::ActionOneSwingPerPress => {
                        self.gameplay.action_one_swing_per_press =
                            !self.gameplay.action_one_swing_per_press;
                        self.note = if self.gameplay.action_one_swing_per_press {
                            "Each click makes one melee swing. Hold the button for all of them."
                        } else {
                            "Each click makes every swing of a melee attack."
                        }
                        .into();
                    }
                    Row::ActionOneShotPerPress => {
                        self.gameplay.action_one_shot_per_press =
                            !self.gameplay.action_one_shot_per_press;
                        self.note = if self.gameplay.action_one_shot_per_press {
                            "Each click fires one shot. Hold the button to keep firing."
                        } else {
                            "Each click fires every shot of a ranged attack."
                        }
                        .into();
                    }
                    Row::ActionCrosshairAlways => {
                        self.gameplay.action_crosshair_always =
                            !self.gameplay.action_crosshair_always;
                        self.note = if self.gameplay.action_crosshair_always {
                            "The crosshair also shows outside of combat."
                        } else {
                            "The crosshair shows only in combat."
                        }
                        .into();
                    }
                    Row::ActionBarStyle => {
                        self.gameplay.action_bar_style = self.gameplay.action_bar_style.toggle();
                        self.note = format!(
                            "Action bar style: {}.",
                            self.gameplay.action_bar_style.name()
                        );
                    }
                    Row::ActionReticleOpacity => {
                        step(
                            &mut self.gameplay.action_reticle_opacity,
                            0.1 * sign,
                            0.1,
                            1.0,
                        );
                        self.note = format!(
                            "Reticle opacity: {:.0}%.",
                            self.gameplay.action_reticle_opacity * 100.0
                        );
                    }
                    Row::ActionInteractPrompt => {
                        self.gameplay.action_interact_prompt =
                            !self.gameplay.action_interact_prompt;
                        self.note = format!(
                            "Key over what you can use: {}.",
                            if self.gameplay.action_interact_prompt {
                                "On"
                            } else {
                                "Off"
                            }
                        );
                    }
                    Row::ActionInteractCovers => {
                        self.gameplay.action_interact_covers =
                            !self.gameplay.action_interact_covers;
                        self.note = format!(
                            "Interact key also takes cover: {}.",
                            if self.gameplay.action_interact_covers {
                                "On"
                            } else {
                                "Off"
                            }
                        );
                    }
                    Row::ActionMinimalHud => {
                        self.gameplay.action_minimal_hud = !self.gameplay.action_minimal_hud;
                        self.note = format!(
                            "Minimal Action HUD: {}.",
                            if self.gameplay.action_minimal_hud {
                                "On"
                            } else {
                                "Off"
                            }
                        );
                    }
                    Row::ActionTopCompass => {
                        self.gameplay.action_top_compass = !self.gameplay.action_top_compass;
                        self.note = format!(
                            "Top compass bar: {}.",
                            if self.gameplay.action_top_compass {
                                "On"
                            } else {
                                "Off"
                            }
                        );
                    }
                    _ => return Outcome::Stay,
                }
                self.dirty = true;
            }
            Nav::Select => match ROWS[self.cursor] {
                Row::Bind(_, _, label) => {
                    self.awaiting = Some(self.cursor);
                    self.note =
                        format!("Press a key or pad button for {label} (Esc / Start cancels).");
                }
                Row::InvertY
                | Row::Style
                | Row::SubtitlesAbove
                | Row::SpeakerColour
                | Row::Loadout
                | Row::ClothPhysics
                | Row::PropDetail
                | Row::ShadowQuality
                | Row::FxQuality
                | Row::FxLimit
                | Row::SmartCamera
                | Row::AbilityQueue
                | Row::AutoFaceTarget
                | Row::RandomFlurry
                | Row::TacticalAutoAttack
                | Row::TacticalQuickbars
                | Row::TacticalSwapCorners
                | Row::AutoTargetClosest
                | Row::GodMode
                | Row::Autoplay
                | Row::SkinNormalStrength
                | Row::AbilityWheel
                | Row::AbilityWheelSlow
                | Row::ActionPreset
                | Row::ActionRule(_)
                | Row::ActionGroundOnTarget
                | Row::ActionShoulderSide
                | Row::ActionDynamicFov
                | Row::ActionFreeOrbitOoc
                | Row::QuickCastGround
                | Row::ActionDoubleTapDodge
                | Row::ActionOneSwingPerPress
                | Row::ActionOneShotPerPress
                | Row::ActionCrosshairAlways
                | Row::ActionDirectionalSwings
                | Row::ActionBladeSweep
                | Row::ActionBarStyle
                | Row::ActionInteractPrompt
                | Row::ActionInteractCovers
                | Row::ActionMinimalHud
                | Row::ActionTopCompass => {
                    return self.nav(Nav::Right, profiles);
                }
                Row::PlayerModel if !self.players.is_empty() => {
                    return Outcome::PlayerChanged;
                }
                Row::PlayerModel => {
                    self.note = "No test player models are loaded (they need an area).".into();
                }
                Row::TestArea => return Outcome::AreaChanged,
                Row::CharacterCreator => {
                    self.open = false;
                    return Outcome::OpenCreator;
                }
                Row::SpawnEnemy => {
                    self.open = false;
                    return Outcome::OpenSpawner;
                }
                Row::RemoveEnemies => {
                    self.note = "Every enemy has left the area.".into();
                    return Outcome::RemoveEnemies;
                }
                Row::Reset => {
                    let (keys, pad) = defaults(self.style);
                    profiles[KEYBOARD] = keys;
                    profiles[PAD] = pad;
                    self.dirty = true;
                    self.note = "Controls reset to the defaults.".into();
                }
                _ => {}
            },
        }
        Outcome::Stay
    }

    /// The key or button pressed while awaiting one. Keyboard and mouse
    /// rebind the keyboard scheme, pad buttons the pad scheme (with any bar
    /// modifier held that the scheme uses). Returns true if it was taken.
    pub fn capture(&mut self, source: Source, held: Modifiers, profiles: &mut [Profile]) -> bool {
        let Some(row) = self.awaiting.take() else {
            return false;
        };
        let Row::Bind(keys, pad, _) = ROWS[row] else {
            return false;
        };
        let (i, when, action) = match source {
            Source::Pad(_) | Source::PadHold(_) => (
                PAD,
                profiles[PAD].chord_for(&source, held),
                self.pad_action(keys, pad),
            ),
            _ => (KEYBOARD, Modifiers::default(), keys),
        };
        let replaced = profiles[i].rebind(action, source.clone(), when);
        self.dirty = true;
        self.note = match replaced {
            Some(old) if old != action => format!(
                "{} is now {}; it was {} (now unbound).",
                source_name(&source),
                action.to_text(),
                old.to_text()
            ),
            _ => format!("{} is now {}.", source_name(&source), action.to_text()),
        };
        true
    }

    /// A binding row's action on the pad. The action style's pad reaches the
    /// main bar's 12 slots as the keyboard does, and the other styles' pads
    /// have bars of 4.
    fn pad_action(&self, keys: Action, pad: Action) -> Action {
        if self.style == CombatStyle::Action {
            keys
        } else {
            pad
        }
    }

    /// One row as the window draws it: the label on the left and the value
    /// to its right, without the marks the text panel adds. [`Menu::lines`]
    /// pads the label to 22 columns and wraps the value, so the two cannot
    /// disagree about what a row says.
    ///
    /// # Panics
    ///
    /// Past the end of [`ROWS`], which only a bad cursor can be.
    pub fn row_text(&self, row: usize, profiles: &[Profile]) -> (String, String) {
        let on_off = |on: bool| if on { "on" } else { "off" };
        match &ROWS[row] {
            Row::Style => (
                "Combat style".into(),
                match self.style {
                    CombatStyle::Classic => "SWTOR (original)",
                    CombatStyle::Action => "Action (opt-in)",
                    CombatStyle::Tactical => "Tactical (opt-in)",
                }
                .into(),
            ),
            Row::PlayerModel => (
                "Player model".into(),
                self.players
                    .get(self.player)
                    .map_or("(none loaded)", String::as_str)
                    .into(),
            ),
            Row::CharacterCreator => ("Character creator".into(), "Enter opens it".into()),
            Row::SpawnEnemy => ("Spawn an enemy".into(), "Enter opens the list".into()),
            Row::RemoveEnemies => ("Remove all enemies".into(), "Enter".into()),
            Row::Loadout => ("Loadout".into(), self.gameplay.loadout_name().into()),
            Row::Discipline => ("Discipline".into(), self.gameplay.discipline_label()),
            Row::ClothPhysics => (
                "Hair and cloth physics".into(),
                on_off(self.gameplay.cloth_physics).into(),
            ),
            Row::SimPop => (
                "Simulated population".into(),
                self.gameplay.sim_pop_name().into(),
            ),
            Row::PropDetail => (
                "Prop detail".into(),
                self.gameplay.prop_detail_name().into(),
            ),
            Row::ShadowQuality => (
                "Shadow quality".into(),
                self.gameplay.shadow_quality_name().into(),
            ),
            Row::FxQuality => (
                "Combat FX quality".into(),
                self.gameplay.fx_quality_name().into(),
            ),
            Row::FxLimit => (
                "Combat FX limit".into(),
                format!("{}", self.gameplay.fx_limit.clamp(5, 50)),
            ),
            Row::SmartCamera => (
                "Smart camera".into(),
                on_off(self.gameplay.smart_camera).into(),
            ),
            Row::AbilityQueue => (
                "Ability queue window".into(),
                format!("{} ms", self.gameplay.ability_queue_ms.min(1000)),
            ),
            Row::AutoFaceTarget => (
                "Auto-face target".into(),
                on_off(self.gameplay.auto_face_target).into(),
            ),
            Row::RandomFlurry => (
                "Random basic attack swings".into(),
                on_off(self.gameplay.random_flurry).into(),
            ),
            Row::TacticalAutoAttack => (
                "Autoattack (tactical)".into(),
                on_off(self.gameplay.tactical_auto_attack).into(),
            ),
            Row::TacticalQuickbars => (
                "Quickbars 1 and 2 (tactical)".into(),
                on_off(self.gameplay.tactical_quickbars).into(),
            ),
            Row::TacticalSwapCorners => (
                "Swap lower corners (tactical)".into(),
                on_off(self.gameplay.tactical_swap_corners).into(),
            ),
            Row::AutoTargetClosest => (
                "Auto-target closest".into(),
                on_off(self.gameplay.auto_target_closest).into(),
            ),
            Row::GodMode => (
                "God mode (player)".into(),
                on_off(self.gameplay.god_mode).into(),
            ),
            Row::Autoplay => (
                "Autoplay (player)".into(),
                on_off(self.gameplay.autoplay).into(),
            ),
            Row::TestArea => ("Test area".into(), "Bounty Hunter ship (restart)".into()),
            Row::MouseSpeed => (
                "Mouse sensitivity".into(),
                format!("{:.1}", profiles[KEYBOARD].mouse_speed),
            ),
            Row::StickSpeed => (
                "Stick look speed".into(),
                format!("{:.2}", profiles[PAD].look_speed),
            ),
            Row::DeadZone => (
                "Stick dead zone".into(),
                format!("{:.2}", profiles[PAD].dead_zone),
            ),
            Row::InvertY => (
                "Invert look up/down".into(),
                on_off(profiles[KEYBOARD].invert_y).into(),
            ),
            Row::SubtitlesAbove => (
                "Subtitles".into(),
                if self.subtitle.above {
                    "above wheel"
                } else {
                    "bottom"
                }
                .into(),
            ),
            Row::SubtitleSize => (
                "Subtitle size".into(),
                format!("{:.1}x", self.subtitle.scale),
            ),
            Row::SubtitleBackground => (
                "Subtitle background".into(),
                format!("{:.0}%", self.subtitle.background * 100.0),
            ),
            Row::SpeakerColour => ("Speaker colour".into(), self.subtitle.speaker_name().into()),
            Row::SkinNormalStrength => (
                "Skin normal strength".into(),
                self.subtitle.skin_normal_strength_name().into(),
            ),
            Row::AbilityWheel => (
                "Ability wheel".into(),
                on_off(self.gameplay.ability_wheel).into(),
            ),
            Row::AbilityWheelSlow => (
                "Slow time in the ability wheel".into(),
                on_off(self.gameplay.ability_wheel_slow).into(),
            ),
            Row::ActionPreset => (
                "Action rules".into(),
                self.gameplay.action_preset().name().into(),
            ),
            Row::ActionRule(rule) => (
                format!("{} (action)", rule.name()),
                on_off(self.gameplay.action_rule(*rule)).into(),
            ),
            Row::ActionGroundOnTarget => (
                "Ground abilities on target (action)".into(),
                on_off(self.gameplay.action_ground_on_target).into(),
            ),
            Row::ActionShoulderOffset => (
                "Action shoulder offset".into(),
                format!("{:.2} m", self.gameplay.action_shoulder_offset),
            ),
            Row::CameraSideOffset => (
                "Camera side offset".into(),
                format!("{:.2} m", self.gameplay.camera_side_offset),
            ),
            Row::CameraVerticalOffset => (
                "Camera vertical offset".into(),
                format!("{:.2} m", self.gameplay.camera_vertical_offset),
            ),
            Row::ActionVerticalOffset => (
                "Action vertical offset".into(),
                format!("{:.2} m", self.gameplay.action_vertical_offset),
            ),
            Row::ActionShoulderSide => (
                "Action shoulder side".into(),
                if self.gameplay.action_shoulder_left {
                    "Left"
                } else {
                    "Right"
                }
                .into(),
            ),
            Row::ActionDynamicFov => (
                "Action dynamic FOV".into(),
                on_off(self.gameplay.action_dynamic_fov).into(),
            ),
            Row::ActionFreeOrbitOoc => (
                "Action OOC free orbit".into(),
                on_off(self.gameplay.action_free_orbit_ooc).into(),
            ),
            Row::QuickCastGround => (
                "Quick cast ground".into(),
                self.gameplay.quick_cast_ground.name().into(),
            ),
            Row::ActionDoubleTapDodge => (
                "Double-tap to dodge".into(),
                on_off(self.gameplay.action_double_tap_dodge).into(),
            ),
            Row::ActionDirectionalSwings => (
                "Directional melee swings".into(),
                on_off(self.gameplay.action_directional_swings).into(),
            ),
            Row::ActionBladeSweep => (
                "Swings hit every enemy".into(),
                on_off(self.gameplay.action_blade_sweep).into(),
            ),
            Row::ActionOneSwingPerPress => (
                "One melee swing per click".into(),
                on_off(self.gameplay.action_one_swing_per_press).into(),
            ),
            Row::ActionOneShotPerPress => (
                "One shot per click".into(),
                on_off(self.gameplay.action_one_shot_per_press).into(),
            ),
            Row::ActionCrosshairAlways => (
                "Always show the crosshair".into(),
                on_off(self.gameplay.action_crosshair_always).into(),
            ),
            Row::ActionBarStyle => (
                "Action bar style".into(),
                self.gameplay.action_bar_style.name().into(),
            ),
            Row::ActionReticleOpacity => (
                "Reticle opacity".into(),
                format!("{:.0}%", self.gameplay.action_reticle_opacity * 100.0),
            ),
            Row::ActionInteractPrompt => (
                "Key over what you can use".into(),
                on_off(self.gameplay.action_interact_prompt).into(),
            ),
            Row::ActionInteractCovers => (
                "Interact key also takes cover".into(),
                on_off(self.gameplay.action_interact_covers).into(),
            ),
            Row::ActionMinimalHud => (
                "Minimal Action HUD".into(),
                on_off(self.gameplay.action_minimal_hud).into(),
            ),
            Row::ActionTopCompass => (
                "Top compass bar".into(),
                on_off(self.gameplay.action_top_compass).into(),
            ),
            Row::HudLayout => ("HUD layout".into(), self.hud_layout_name().into()),
            Row::HudScale => (
                "HUD scale".into(),
                format!("{:.0}%", self.hud_scale_value() * 100.0),
            ),
            Row::Bind(keys, pad, label) => (
                label.to_string(),
                format!(
                    "keys: {:<22} pad: {}",
                    bound(&profiles[KEYBOARD], *keys),
                    bound(&profiles[PAD], self.pad_action(*keys, *pad))
                ),
            ),
            Row::Reset => ("Reset controls to defaults".into(), String::new()),
        }
    }

    /// The screen as text lines, the cursor marked.
    pub fn lines(&self, profiles: &[Profile]) -> Vec<String> {
        let mut out = vec![
            "OPTIONS   (arrows / D-pad move, left-right change, Enter / A choose or rebind, Esc / B close)"
                .into(),
            String::new(),
        ];
        for (i, row) in ROWS.iter().enumerate() {
            let mark = if i == self.cursor { ">" } else { " " };
            let (label, value) = self.row_text(i, profiles);
            let text = match row {
                Row::Reset => label,
                Row::CharacterCreator | Row::SpawnEnemy | Row::RemoveEnemies => {
                    format!("{label:<22} ({value})")
                }
                Row::Bind(..) => format!("{label:<22} {value}"),
                _ => format!("{label:<22} < {value} >"),
            };
            out.push(format!("{mark} {text}"));
        }
        out.push(String::new());
        out.push(self.note.clone());
        out
    }
}

/// A style's default controls: (keyboard and mouse, pad).
pub fn defaults(style: CombatStyle) -> (Profile, Profile) {
    match style {
        CombatStyle::Classic => (Profile::keyboard_mouse(), Profile::gamepad()),
        CombatStyle::Action => (Profile::keyboard_action(), Profile::gamepad_action()),
        CombatStyle::Tactical => (Profile::keyboard_tactical(), Profile::gamepad_tactical()),
    }
}

/// A key or button as a player would name it: `Q`, `1`, `Left Shift`,
/// `Right mouse`, `LB`, `A`.
pub fn source_name(s: &Source) -> String {
    use crate::PadButton as P;
    match s {
        Source::Key(k) => {
            if let Some(rest) = k.strip_prefix("Key").or_else(|| k.strip_prefix("Digit")) {
                return rest.to_string();
            }
            for side in ["Left", "Right"] {
                if let Some(base) = k.strip_suffix(side) {
                    return format!("{side} {base}");
                }
            }
            if let Some(rest) = k.strip_prefix("Arrow") {
                return format!("{rest} arrow");
            }
            k.clone()
        }
        Source::Mouse(0) => "Left mouse".into(),
        Source::Mouse(1) => "Right mouse".into(),
        Source::Mouse(2) => "Middle mouse".into(),
        Source::Mouse(n) => format!("Mouse {n}"),
        // Xbox names; other pads' face buttons by the same positions.
        Source::Pad(b) => match b {
            P::South => "A",
            P::East => "B",
            P::West => "X",
            P::North => "Y",
            P::LeftBumper => "LB",
            P::RightBumper => "RB",
            P::LeftTrigger => "LT",
            P::RightTrigger => "RT",
            P::Select => "View",
            P::Start => "Menu",
            P::LeftStick => "L stick click",
            P::RightStick => "R stick click",
            P::DPadUp => "D-pad up",
            P::DPadDown => "D-pad down",
            P::DPadLeft => "D-pad left",
            P::DPadRight => "D-pad right",
        }
        .into(),
        Source::PadHold(b) => format!("{} held", source_name(&Source::Pad(*b))),
    }
}

/// What an action is bound to in a profile, short.
pub fn bound(p: &Profile, a: Action) -> String {
    let names = bound_as(p, a, source_name);
    if names.is_empty() {
        "-".into()
    } else {
        names.join(", ")
    }
}

/// The keys and buttons of an action, as `name` calls them. Their order is the
/// one of [`bound`] whatever the names are.
pub fn bound_as(p: &Profile, a: Action, name: impl Fn(&Source) -> String) -> Vec<String> {
    let mut binds: Vec<&Binding> = p
        .binds
        .iter()
        .filter(|(_, x)| **x == a)
        .map(|(b, _)| b)
        .collect();
    binds.sort_by_cached_key(|b| binding_name(b, source_name));
    binds.iter().map(|b| binding_name(b, &name)).collect()
}

/// A key or button with the ones that have to be held for it, such as `LT+A`.
fn binding_name(b: &Binding, name: impl Fn(&Source) -> String) -> String {
    use crate::PadButton as P;
    let held = [
        (b.when.lt, P::LeftTrigger),
        (b.when.rt, P::RightTrigger),
        (b.when.lb, P::LeftBumper),
        (b.when.rb, P::RightBumper),
    ];
    let mut out = String::new();
    for (_, button) in held.into_iter().filter(|(held, _)| *held) {
        out += &name(&Source::Pad(button));
        out.push('+');
    }
    out + &name(&b.source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PadButton;

    /// The action style's controls (block and the LT bar live there).
    fn profiles() -> Vec<Profile> {
        let (k, p) = defaults(CombatStyle::Action);
        vec![k, p]
    }

    /// The row that rebinds `action` on the keyboard.
    fn bind_row(action: Action) -> usize {
        ROWS.iter()
            .position(|r| matches!(r, Row::Bind(keys, _, _) if *keys == action))
            .expect("an action row")
    }

    #[test]
    fn lamp_shadows_follow_the_graphics_preset() {
        let mut play = Gameplay::default();
        let lamps = [0, 0, EVERY_LAMP, EVERY_LAMP, EVERY_LAMP];
        let lit = [20, 28, 35, 40, 45];
        for index in 0..PRESET_CUSTOM {
            play.apply_graphics_preset(index);
            assert_eq!(play.lamp_shadows(), lamps[index], "{index}");
            assert_eq!(play.graphics.lit_lamps(), lit[index], "{index}");
        }
        // With custom settings the shadow quality decides.
        play.graphics.preset = PRESET_CUSTOM;
        play.shadow_quality = 0;
        assert_eq!(play.lamp_shadows(), 0);
        play.shadow_quality = 1;
        assert_eq!(play.lamp_shadows(), EVERY_LAMP);
        assert_eq!(play.graphics.lit_lamps(), 45);
    }

    #[test]
    fn a_difficulty_sets_the_damage_sliders_and_is_read_back_from_them() {
        let mut g = Gameplay::default();
        assert_eq!(g.difficulty(), Difficulty::Normal);
        for d in Difficulty::ALL {
            g.set_difficulty(d);
            let now = if d == Difficulty::Custom {
                Difficulty::Master
            } else {
                d
            };
            assert_eq!(g.difficulty(), now, "{}", d.name());
            // The sliders allow every one of them, and the file keeps it.
            assert_eq!(Gameplay::from_text(&g.to_text()).difficulty(), now);
        }
        g.enemy_damage = 180;
        assert_eq!(g.difficulty(), Difficulty::Custom);
        // Each one is harder than the one before.
        let shares: Vec<_> = Difficulty::ALL.iter().filter_map(|d| d.shares()).collect();
        assert!(
            shares
                .windows(2)
                .all(|w| w[0].0 > w[1].0 && w[0].1 < w[1].1)
        );
    }

    #[test]
    fn the_play_settings_round_trip_and_the_rows_change_them() {
        let saved = Gameplay {
            loadout: 1,
            discipline: 2,
            cloth_physics: false,
            sim_pop: 2,
            prop_detail: 0,
            shadow_distance: 180,
            god_mode: true,
            autoplay: true,
            unlock_all_appearances: true,
            random_flurry: true,
            bolt_jolts: true,
            loot_beams: false,
            reply_highlight: true,
            reply_signs: false,
            round_bolts: false,
            weapon_damage: 500,
            power_damage: 50,
            enemy_damage: 155,
            companion_damage: 70,
            abilities_by_level: false,
            tactical_auto_attack: false,
            tactical_quickbars: true,
            tactical_swap_corners: true,
            ..Gameplay::default()
        };
        assert_eq!(Gameplay::from_text(&saved.to_text()), saved);
        assert_eq!(saved.loadout_key(), "trooper");
        assert_eq!(saved.discipline_key(), "tactics");
        assert_eq!(Gameplay::from_text(&saved.to_text()), saved);
        assert_eq!(Gameplay::from_text("loadout nobody\n"), Gameplay::default());
        let odd = Gameplay::from_text("weapon_damage 9000\npower_damage 1\nenemy_damage NaN\n");
        assert_eq!(
            (odd.weapon_damage, odd.power_damage, odd.enemy_damage),
            (500, DAMAGE_SHARE_MIN, 100)
        );
        assert_eq!(
            Gameplay::from_text("loadout trooper\ndiscipline tactics\n").discipline_key(),
            "tactics"
        );
        let mut p = profiles();
        let mut menu = Menu {
            cursor: ROWS.iter().position(|r| *r == Row::Loadout).unwrap(),
            ..Menu::default()
        };
        assert_eq!(menu.nav(Nav::Right, &mut p), Outcome::LoadoutChanged);
        assert_eq!(menu.gameplay.loadout_name(), "Trooper");
        assert_eq!(menu.nav(Nav::Left, &mut p), Outcome::LoadoutChanged);
        assert_eq!(menu.gameplay.loadout_name(), "Jedi Knight");
        assert_eq!(menu.nav(Nav::Left, &mut p), Outcome::LoadoutChanged);
        assert_eq!(menu.gameplay.loadout_name(), "Imperial Agent");
        assert_eq!(menu.nav(Nav::Right, &mut p), Outcome::LoadoutChanged);
        assert_eq!(menu.gameplay.loadout_name(), "Jedi Knight");
        menu.cursor = ROWS.iter().position(|r| *r == Row::Discipline).unwrap();
        assert_eq!(menu.nav(Nav::Right, &mut p), Outcome::LoadoutChanged);
        assert_eq!(menu.gameplay.discipline_name(), "Focus");
        assert_eq!(menu.gameplay.discipline_label(), "Focus (Guardian)");
        assert_eq!(menu.gameplay.advanced_key(), "guardian");
        // Shadow's tank discipline is Kinetic Combat, not Combat.
        let shadow = disciplines_of("jedi_consular")
            .iter()
            .find(|d| d.advanced == "shadow" && d.key == "combat")
            .copied()
            .expect("shadow tank");
        assert_eq!(shadow.name, "Kinetic Combat");

        // The Ability Tree's utility choices survive a save and load.
        let mut g = Gameplay::default();
        g.set_utility_slot(4, 1);
        let loaded = Gameplay::from_text(&g.to_text());
        assert_eq!(loaded.utility_slot(4), Some(1));
        assert_eq!(loaded.utility_slot(0), None);
        assert_eq!(loaded.utilities, g.utilities);

        // The second advanced class's disciplines follow the first's.
        for _ in 0..4 {
            menu.nav(Nav::Right, &mut p);
        }
        assert_eq!(menu.gameplay.discipline_label(), "Watchman (Sentinel)");
        assert_eq!(menu.gameplay.advanced_key(), "sentinel");
        // Six steps go round the list, back to Focus.
        for _ in 0..2 {
            menu.nav(Nav::Right, &mut p);
        }
        menu.cursor = ROWS.iter().position(|r| *r == Row::ClothPhysics).unwrap();
        assert_eq!(menu.nav(Nav::Select, &mut p), Outcome::ClothChanged);
        assert!(!menu.gameplay.cloth_physics);
        menu.cursor = ROWS.iter().position(|r| *r == Row::GodMode).unwrap();
        assert_eq!(menu.nav(Nav::Select, &mut p), Outcome::GodModeChanged);
        assert!(menu.gameplay.god_mode);
        menu.cursor = ROWS.iter().position(|r| *r == Row::Autoplay).unwrap();
        assert_eq!(menu.nav(Nav::Select, &mut p), Outcome::AutoplayChanged);
        assert!(menu.gameplay.autoplay);
        assert!(menu.dirty);
    }

    /// The twelve effects of a look: the two that both looks have, and the
    /// ten that only Enhanced has.
    fn look_of(g: &Gameplay) -> ([bool; 2], [bool; 10]) {
        let gr = &g.graphics;
        (
            [gr.round_sabers, g.round_bolts],
            [
                gr.bending_grass,
                gr.cuttable_grass,
                gr.shoreline_foam,
                gr.more_effect_lights,
                gr.bolt_lights,
                gr.saber_smear,
                gr.saber_marks,
                gr.blaster_marks,
                g.bolt_jolts,
                gr.dismemberment,
            ],
        )
    }

    #[test]
    fn a_look_sets_its_twelve_effects_and_nothing_else() {
        // None of these values is a default.
        let mut own = Gameplay {
            cloth_physics: false,
            loot_beams: false,
            weapon_damage: 200,
            ..Gameplay::default()
        };
        own.apply_graphics_preset(0);
        own.graphics.smooth_shadows = false;
        own.graphics.hide_open_phase_walls = true;
        own.graphics.decapitation = false;
        own.graphics.animated_deaths = false;
        own.graphics.dismemberment_rate = 80;
        own.graphics.upscaler = UPSCALER_FSR;
        own.graphics.round_sabers = false;
        own.round_bolts = false;

        let mut enhanced = own;
        enhanced.apply_look_preset(LookPreset::Enhanced);
        assert_eq!(look_of(&enhanced), ([true; 2], [true; 10]));
        let mut retail = enhanced;
        retail.apply_look_preset(LookPreset::Retail);
        assert_eq!(look_of(&retail), ([true; 2], [false; 10]));

        // With the twelve put back, everything is as it was.
        for mut now in [enhanced, retail] {
            now.round_bolts = own.round_bolts;
            now.bolt_jolts = own.bolt_jolts;
            let (g, was) = (&mut now.graphics, &own.graphics);
            g.round_sabers = was.round_sabers;
            g.bending_grass = was.bending_grass;
            g.cuttable_grass = was.cuttable_grass;
            g.shoreline_foam = was.shoreline_foam;
            g.more_effect_lights = was.more_effect_lights;
            g.bolt_lights = was.bolt_lights;
            g.saber_smear = was.saber_smear;
            g.saber_marks = was.saber_marks;
            g.blaster_marks = was.blaster_marks;
            g.dismemberment = was.dismemberment;
            assert_eq!(now, own);
        }
    }

    #[test]
    fn the_windows_follow_the_hud_until_they_have_a_scale_of_their_own() {
        let mut menu = Menu {
            hud_scale: 1.25,
            ..Menu::default()
        };
        assert_eq!(menu.menu_scale_value(), 1.25);
        menu.gameplay.menu_scale = 90;
        assert_eq!(menu.menu_scale_value(), 0.9);
        assert_eq!(menu.hud_scale_value(), 1.25);
        assert_eq!(Gameplay::from_text(&menu.gameplay.to_text()), menu.gameplay);
        for (written, kept) in [("0", 0), ("20", 50), ("900", 200), ("NaN", 0), ("85", 85)] {
            let g = Gameplay::from_text(&format!("menu_scale {written}\n"));
            assert_eq!(g.menu_scale, kept, "{written}");
        }
    }

    #[test]
    fn the_per_window_size_bars_are_off_by_default() {
        let mut g = Gameplay::default();
        assert!(!g.window_size_bars);
        g.window_size_bars = true;
        assert_eq!(Gameplay::from_text(&g.to_text()), g);
        assert!(Gameplay::from_text("window_size_bars true\n").window_size_bars);
        assert!(!Gameplay::from_text("window_size_bars 0\n").window_size_bars);
    }

    #[test]
    fn the_look_is_asked_for_until_it_is_answered() {
        // A new player has no file, and a tester's file has no line.
        assert!(Gameplay::load(None, false).asks_for_look());
        let mut g = Gameplay::default();
        let old = g.to_text();
        assert!(!old.contains(LOOK_CHOICE_KEY));
        assert!(Gameplay::load(Some(&old), false).asks_for_look());
        // A look alone is no answer.
        g.apply_look_preset(LookPreset::Enhanced);
        assert!(g.asks_for_look());

        g.look_answered();
        assert!(!g.asks_for_look());
        assert!(g.to_text().contains("look_choice 1\n"));
        let back = Gameplay::load(Some(&g.to_text()), false);
        assert_eq!(back, g);
        assert!(!back.asks_for_look());
        // The answer to a later question also stays.
        assert_eq!(Gameplay::from_text("look_choice 7\n").look_choice, 7);
        assert!(Gameplay::from_text("look_choice yes\n").asks_for_look());
    }

    #[test]
    fn round_blades_and_bolts_start_on_and_a_saved_choice_stays() {
        assert_eq!(look_of(&Gameplay::default()).0, [true; 2]);
        let off = Gameplay::from_text("round_sabers 0\nround_bolts 0\n");
        assert_eq!(look_of(&off).0, [false; 2]);
        assert_eq!(look_of(&Gameplay::from_text(&off.to_text())).0, [false; 2]);
    }

    #[test]
    fn the_options_for_gamepad_menus_are_saved_and_read() {
        let mut g = Gameplay::default();
        assert_eq!(Gameplay::from_text(&g.to_text()), g);
        for symbols in PadSymbols::ALL {
            // None of the other values is a default.
            g.gamepad_menus = GamepadMenus {
                enabled: false,
                repeat_delay: 0.45,
                hold_time: 0.2,
                repeat_speed: 17.0,
                free_pointer_speed: 1.3,
                symbols,
                swap_a_and_b: true,
                hint_bar: false,
                conversation_hints: false,
                window_ring: WindowRingStyle::HoldAndRelease,
            };
            assert_eq!(Gameplay::load(Some(&g.to_text()), false), g);
        }
        // A file from before these options has the defaults.
        let old = Gameplay::from_text("smart_camera 0\n");
        assert_eq!(old.gamepad_menus, GamepadMenus::default());
    }

    #[test]
    fn odd_values_for_gamepad_menus_stay_within_the_limits() {
        let read = |text: &str| Gameplay::from_text(text).gamepad_menus;
        let low = read(
            "gamepad_menu_repeat_delay -4\ngamepad_menu_repeat_speed 0\ngamepad_menu_pointer_speed 0\ngamepad_hold_time 0\n",
        );
        let high = read(
            "gamepad_menu_repeat_delay 90\ngamepad_menu_repeat_speed 900\ngamepad_menu_pointer_speed 55\ngamepad_hold_time 2\n",
        );
        let numbers = |m: GamepadMenus| (m.repeat_delay, m.repeat_speed, m.free_pointer_speed);
        assert_eq!(numbers(low), (0.1, 2.0, 0.2));
        assert_eq!(numbers(high), (1.0, 30.0, 2.0));
        let nonsense = read(
            "gamepad_menu_focus maybe\ngamepad_menu_repeat_delay NaN\ngamepad_menu_repeat_speed inf\ngamepad_menu_pointer_speed fast\ngamepad_menu_symbols atari\ngamepad_menu_swap_a_b 7\ngamepad_menu_ring round\ngamepad_menu_hints\ngamepad_hold_time soon\n",
        );
        assert_eq!(nonsense, GamepadMenus::default());
        assert_eq!(
            read("gamepad_menu_symbols Steam_Deck\n").symbols,
            PadSymbols::SteamDeck
        );
        // A value out of range is not written either.
        let mut g = Gameplay::default();
        g.gamepad_menus.repeat_delay = 40.0;
        assert_eq!(read(&g.to_text()).repeat_delay, 1.0);
    }

    #[test]
    fn every_row_shows_its_label_and_its_value() {
        let profiles = profiles();
        let mut changed = Menu {
            style: CombatStyle::Action,
            players: vec!["Doc".into()],
            note: "God mode on.".into(),
            awaiting: Some(0),
            ..Menu::default()
        };
        changed.subtitle.above = false;
        changed.subtitle.scale = 1.4;
        changed.gameplay.cloth_physics = true;
        for menu in [Menu::default(), changed] {
            let lines = menu.lines(&profiles);
            assert_eq!(
                lines.len(),
                2 + ROWS.len() + 2,
                "a row per line, then the note"
            );
            for (i, row) in ROWS.iter().enumerate() {
                let (label, value) = menu.row_text(i, &profiles);
                let line = &lines[2 + i];
                assert!(
                    line.contains(&label),
                    "{row:?}: {line:?} does not show the label {label:?}"
                );
                if !value.is_empty() {
                    assert!(
                        line.contains(&value),
                        "{row:?}: {line:?} does not show the value {value:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn adjusts_values_within_limits() {
        let mut p = profiles();
        let mouse = ROWS
            .iter()
            .position(|row| *row == Row::MouseSpeed)
            .expect("the mouse row");
        let mut m = Menu {
            open: true,
            cursor: mouse,
            ..Default::default()
        };
        for _ in 0..100 {
            m.nav(Nav::Right, &mut p);
        }
        assert_eq!(p[KEYBOARD].mouse_speed, 5.0);
        m.nav(Nav::Down, &mut p);
        m.nav(Nav::Down, &mut p);
        m.nav(Nav::Left, &mut p);
        assert!((p[PAD].dead_zone - 0.14).abs() < 1e-6);
        m.nav(Nav::Down, &mut p);
        m.nav(Nav::Select, &mut p);
        assert!(p[KEYBOARD].invert_y && p[PAD].invert_y);
        assert!(m.dirty);
    }

    #[test]
    fn rebinds_by_pressing() {
        let mut p = profiles();
        let block = bind_row(Action::Block);
        let mut m = Menu {
            open: true,
            cursor: block,
            ..Default::default()
        };
        m.nav(Nav::Select, &mut p);
        assert_eq!(m.awaiting, Some(block));
        assert!(m.capture(Source::Key("KeyE".into()), Modifiers::default(), &mut p));
        assert_eq!(bound(&p[KEYBOARD], Action::Block), "E");
        // A pad button replaces what it was bound to.
        m.nav(Nav::Select, &mut p);
        m.capture(Source::Pad(PadButton::North), Modifiers::default(), &mut p);
        assert_eq!(bound(&p[PAD], Action::Block), "Y");
        // Y was ability 2 (slot 0 1): it is now unbound, and the note says so.
        assert!(m.note.contains("unbound"));
    }

    #[test]
    fn back_cancels_a_rebind_before_closing() {
        let mut p = profiles();
        let mut m = Menu {
            open: true,
            cursor: bind_row(Action::Attack),
            ..Default::default()
        };
        m.nav(Nav::Select, &mut p);
        assert_eq!(m.nav(Nav::Back, &mut p), Outcome::Stay);
        assert_eq!(m.awaiting, None);
        assert_eq!(m.nav(Nav::Back, &mut p), Outcome::Closed);
    }

    /// Ability 5 is bar 0 slot 4 on the keyboard but bar 1 slot 0 on the classic pad.
    #[test]
    fn rows_know_each_devices_action() {
        let (k, pad) = defaults(CombatStyle::Classic);
        let mut p = vec![k, pad];
        let cursor = bind_row(Action::Slot { bar: 0, slot: 4 });
        let mut m = Menu {
            open: true,
            cursor,
            ..Default::default()
        };
        let line = m.lines(&p)[2 + cursor].clone();
        assert!(
            line.contains("keys: 5") && line.contains("pad: LT+A"),
            "{line}"
        );
        m.nav(Nav::Select, &mut p);
        m.capture(Source::Key("KeyZ".into()), Modifiers::default(), &mut p);
        assert_eq!(bound(&p[KEYBOARD], Action::Slot { bar: 0, slot: 4 }), "Z");
        assert_eq!(
            bound(&p[PAD], Action::Slot { bar: 1, slot: 0 }),
            "LT+A",
            "the pad is untouched"
        );
    }

    #[test]
    fn a_binding_takes_the_names_of_another_gamepad() {
        let mut pad = defaults(CombatStyle::Classic).1;
        let slot = Action::Slot { bar: 1, slot: 0 };
        let name = |source: &Source| match source {
            Source::Pad(PadButton::South) => "Cross".into(),
            Source::Pad(PadButton::LeftTrigger) => "L2".into(),
            other => source_name(other),
        };
        assert_eq!(bound_as(&pad, slot, name), ["L2+Cross"]);
        // The first one stays the first one.
        pad.bind(Source::Pad(PadButton::North), Modifiers::NONE, slot);
        assert_eq!(bound(&pad, slot), "LT+A, Y");
        assert_eq!(bound_as(&pad, slot, name), ["L2+Cross", "Y"]);
        assert!(bound_as(&pad, Action::AbilityWheel, name).is_empty());
    }

    #[test]
    fn subtitle_settings_round_trip_and_change() {
        let style = SubtitleStyle {
            above: false,
            scale: 1.3,
            background: 0.25,
            speaker: 2,
            skin_normal_strength: 2,
        };
        assert_eq!(SubtitleStyle::from_text(&style.to_text()), style);
        let repaired = SubtitleStyle::from_text("scale nope\nspeaker 99");
        assert_eq!(repaired.scale, 1.0);
        assert_eq!(repaired.speaker, SPEAKER_COLOURS.len() - 1);

        let mut p = profiles();
        let mut m = Menu {
            cursor: ROWS.iter().position(|r| *r == Row::SubtitlesAbove).unwrap(),
            ..Menu::default()
        };
        m.nav(Nav::Right, &mut p);
        assert!(!m.subtitle.above);
        m.nav(Nav::Down, &mut p);
        m.nav(Nav::Right, &mut p);
        assert!((m.subtitle.scale - 1.1).abs() < 1e-6);
        assert!(m.dirty);
    }

    #[test]
    fn names() {
        assert_eq!(source_name(&Source::Key("ShiftLeft".into())), "Left Shift");
        assert_eq!(source_name(&Source::Key("Digit1".into())), "1");
        assert_eq!(source_name(&Source::Mouse(1)), "Right mouse");
        assert_eq!(source_name(&Source::Pad(PadButton::LeftBumper)), "LB");
    }

    #[test]
    fn style_switch_and_its_defaults() {
        let mut p = profiles();
        let mut m = Menu {
            open: true,
            ..Default::default()
        };
        assert_eq!(m.nav(Nav::Select, &mut p), Outcome::StyleChanged);
        assert_eq!(m.style, CombatStyle::Action);
        m.nav(Nav::Right, &mut p);
        assert_eq!(m.style, CombatStyle::Tactical);
        m.nav(Nav::Right, &mut p);
        assert_eq!(m.style, CombatStyle::Classic);
        m.nav(Nav::Left, &mut p);
        assert_eq!(m.style, CombatStyle::Tactical);
        for s in CombatStyle::ALL {
            assert_eq!(CombatStyle::from_name(&s.name().to_lowercase()), s);
        }
        assert_eq!(CombatStyle::from_name("???"), CombatStyle::Classic);
        let (keys, _) = defaults(CombatStyle::Classic);
        assert!(
            !keys.binds.values().any(|a| *a == Action::Block),
            "SWTOR has no block"
        );
    }

    #[test]
    fn the_model_row_cycles_the_loaded_bodies() {
        let mut p = profiles();
        let cursor = ROWS.iter().position(|r| *r == Row::PlayerModel).unwrap();
        let mut m = Menu {
            open: true,
            cursor,
            players: vec!["Kira Carsen".into(), "Vette".into(), "Doc".into()],
            ..Default::default()
        };
        assert_eq!(m.nav(Nav::Right, &mut p), Outcome::PlayerChanged);
        assert_eq!(m.player, 1);
        assert_eq!(m.nav(Nav::Left, &mut p), Outcome::PlayerChanged);
        assert_eq!(m.player, 0);
        assert_eq!(m.nav(Nav::Left, &mut p), Outcome::PlayerChanged);
        assert_eq!(m.player, 2, "left wraps to the last model");
        assert!(m.lines(&p)[2 + cursor].contains("Doc"));
        // Enter takes the model on show, so a body that is not active yet
        // (the area's placeholder) can be replaced by the first one.
        assert_eq!(m.nav(Nav::Select, &mut p), Outcome::PlayerChanged);
        assert_eq!(m.player, 2);
    }

    #[test]
    fn choosing_the_character_creator_closes_the_menu_and_asks_for_it() {
        let mut menu = Menu {
            open: true,
            ..Menu::default()
        };
        menu.cursor = ROWS
            .iter()
            .position(|r| *r == Row::CharacterCreator)
            .unwrap();
        let mut profiles = profiles();
        assert_eq!(menu.nav(Nav::Left, &mut profiles), Outcome::Stay);
        assert_eq!(menu.nav(Nav::Select, &mut profiles), Outcome::OpenCreator);
        assert!(!menu.open);
    }

    #[test]
    fn the_area_row_asks_to_restart() {
        let mut p = profiles();
        let cursor = ROWS.iter().position(|r| *r == Row::TestArea).unwrap();
        let mut m = Menu {
            open: true,
            cursor,
            ..Default::default()
        };
        assert_eq!(m.nav(Nav::Select, &mut p), Outcome::AreaChanged);
        assert_eq!(m.nav(Nav::Left, &mut p), Outcome::Stay);
    }

    #[test]
    fn the_model_row_says_when_nothing_is_loaded() {
        let mut p = profiles();
        let cursor = ROWS.iter().position(|r| *r == Row::PlayerModel).unwrap();
        let mut m = Menu {
            open: true,
            cursor,
            ..Default::default()
        };
        assert_eq!(m.nav(Nav::Right, &mut p), Outcome::Stay);
        assert!(m.note.contains("No test player models"));
        assert!(m.lines(&p)[2 + cursor].contains("none loaded"));
    }

    #[test]
    fn shadow_quality_presets_match_expected_tiers() {
        assert_eq!(DEFAULT_SHADOW_QUALITY, 1);
        assert_eq!(SHADOW_QUALITY.len(), 3);
        assert_eq!(
            SHADOW_QUALITY[0],
            ShadowQualityPreset {
                key: "low",
                name: "Low",
                shadow_map_size: 1024,
                cascades: 3,
                lamp_shadows_near: 0,
            }
        );
        assert_eq!(
            SHADOW_QUALITY[1],
            ShadowQualityPreset {
                key: "medium",
                name: "Medium",
                shadow_map_size: 1024,
                cascades: 4,
                lamp_shadows_near: EVERY_LAMP,
            }
        );
        assert_eq!(
            SHADOW_QUALITY[2],
            ShadowQualityPreset {
                key: "high",
                name: "High",
                shadow_map_size: 2048,
                cascades: 4,
                lamp_shadows_near: EVERY_LAMP,
            }
        );
        let d = Gameplay::default();
        assert_eq!(d.shadow_quality, DEFAULT_SHADOW_QUALITY);
        assert_eq!(d.shadow_quality_key(), "medium");
        assert_eq!(d.shadow_quality_name(), "Medium");
        assert_eq!(d.shadow_quality_spec(), SHADOW_QUALITY[1]);
    }

    #[test]
    fn shadow_quality_round_trips_and_handles_legacy_or_unknown_text() {
        for (idx, key, name) in [
            (0, "low", "Low"),
            (1, "medium", "Medium"),
            (2, "high", "High"),
        ] {
            let g = Gameplay {
                shadow_quality: idx,
                ..Gameplay::default()
            };
            let text = g.to_text();
            assert!(text.contains(&format!("shadow_quality {key}\n")));
            assert_eq!(Gameplay::from_text(&text), g);
            assert_eq!(
                Gameplay::from_text(&format!("shadow_quality {}\n", name.to_uppercase()))
                    .shadow_quality,
                idx
            );
        }
        // Legacy gameplay.txt without shadow_quality keeps DEFAULT_SHADOW_QUALITY.
        let legacy = Gameplay::from_text("loadout trooper\ndiscipline tactics\n");
        assert_eq!(legacy.shadow_quality, DEFAULT_SHADOW_QUALITY);
        // Unknown shadow_quality value preserves DEFAULT_SHADOW_QUALITY.
        let unknown = Gameplay::from_text("shadow_quality ultra\n");
        assert_eq!(unknown.shadow_quality, DEFAULT_SHADOW_QUALITY);
    }

    #[test]
    fn a_file_without_a_graphics_preset_reads_custom_when_it_differs() {
        assert_eq!(
            Gameplay::from_text("loadout trooper\n")
                .graphics
                .preset_name(),
            "High"
        );
        assert_eq!(
            Gameplay::from_text("shadow_quality high\n")
                .graphics
                .preset_name(),
            "Custom"
        );
        let mut ultra = Gameplay::default();
        ultra.apply_graphics_preset(4);
        assert_eq!(Gameplay::from_text(&ultra.to_text()), ultra);
    }

    #[test]
    fn dynamic_resolution_saves_loads_and_stays_out_of_the_presets() {
        // A file from before the two settings loads with the defaults, and
        // its preset does not change.
        let new_text = Gameplay::default().to_text();
        let old_text: String = new_text
            .lines()
            .filter(|line| !line.starts_with("dynamic_resolution"))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(new_text.lines().count(), old_text.lines().count() + 2);
        let old = Gameplay::from_text(&old_text);
        assert_eq!(old, Gameplay::default());
        assert!(!old.graphics.dynamic_resolution);
        assert_eq!(old.graphics.dynamic_resolution_fps, 0);

        let mut gp = Gameplay::default();
        gp.graphics.upscaler = UPSCALER_FSR;
        gp.graphics.dynamic_resolution = true;
        gp.graphics.dynamic_resolution_fps = 90;
        assert_eq!(Gameplay::from_text(&gp.to_text()), gp);
        for index in 0..=PRESET_CUSTOM {
            gp.apply_graphics_preset(index);
            assert!(gp.graphics.dynamic_resolution, "preset {index}");
            assert_eq!(gp.graphics.dynamic_resolution_fps, 90, "preset {index}");
        }

        // The two settings do not make a file without a preset read Custom,
        // and a bad value does not stop the lines after it from loading.
        let bad = Gameplay::from_text(
            "dynamic_resolution 1\ndynamic_resolution_fps fast\nupscaler fsr_1.0\n",
        );
        assert!(bad.graphics.dynamic_resolution_active());
        assert_eq!(bad.graphics.dynamic_resolution_fps(), None);
        assert_eq!(bad.graphics.preset_name(), "High");
    }

    #[test]
    fn only_the_low_preset_uses_the_reduced_shaders() {
        let mut gp = Gameplay::default();
        gp.graphics.minspec_shaders = true;
        gp.graphics_customised();
        for index in 0..PRESET_CUSTOM {
            gp.apply_graphics_preset(index);
            assert_eq!(gp.graphics.minspec_shaders, index == 0, "preset {index}");
        }
        // Ambient occlusion starts at High, and never runs with the reduced
        // shaders.
        for index in 0..PRESET_CUSTOM {
            gp.apply_graphics_preset(index);
            assert_eq!(gp.graphics.ambient_occlusion, index >= 2, "preset {index}");
        }
        assert!(gp.graphics.ambient_occlusion_active());
        gp.graphics.minspec_shaders = true;
        assert!(!gp.graphics.ambient_occlusion_active());
        // A file from before the option takes the value of its preset.
        for (preset, on) in [("medium", false), ("ultra", true), ("custom", true)] {
            let old = Gameplay::from_text(&format!("graphics_preset {preset}\n"));
            assert_eq!(old.graphics.ambient_occlusion, on, "{preset}");
        }
        // The cloth switches are not part of a preset.
        gp.graphics.npc_cloth_simulation = false;
        gp.apply_graphics_preset(2);
        assert!(!gp.graphics.npc_cloth_simulation);

        let low = Gameplay::from_text("graphics_preset low\nminspec_shaders 0\n");
        assert_eq!(low.graphics.preset, 0);
        assert!(low.graphics.minspec_shaders);
    }

    #[test]
    fn shadow_quality_row_cycles_presets_in_menu() {
        let mut p = profiles();
        let prop_idx = ROWS.iter().position(|r| *r == Row::PropDetail).unwrap();
        let shadow_idx = ROWS.iter().position(|r| *r == Row::ShadowQuality).unwrap();
        assert_eq!(shadow_idx, prop_idx + 1);

        let mut m = Menu {
            open: true,
            cursor: shadow_idx,
            ..Default::default()
        };
        assert_eq!(m.gameplay.shadow_quality_name(), "Medium");
        assert_eq!(
            m.row_text(shadow_idx, &p),
            ("Shadow quality".into(), "Medium".into())
        );

        assert_eq!(m.nav(Nav::Right, &mut p), Outcome::ShadowQualityChanged);
        assert_eq!(m.gameplay.shadow_quality, 2);
        assert_eq!(m.gameplay.shadow_quality_name(), "High");
        assert!(m.dirty);

        assert_eq!(m.nav(Nav::Select, &mut p), Outcome::ShadowQualityChanged);
        assert_eq!(m.gameplay.shadow_quality, 0);
        assert_eq!(m.gameplay.shadow_quality_name(), "Low");

        assert_eq!(m.nav(Nav::Left, &mut p), Outcome::ShadowQualityChanged);
        assert_eq!(m.gameplay.shadow_quality, 2);
        assert_eq!(m.gameplay.shadow_quality_name(), "High");

        assert_eq!(m.nav(Nav::Left, &mut p), Outcome::ShadowQualityChanged);
        assert_eq!(m.gameplay.shadow_quality, 1);
        assert_eq!(m.gameplay.shadow_quality_name(), "Medium");
    }

    #[test]
    fn action_mode_preferences_round_trip_and_cycle_in_menu() {
        let g = Gameplay {
            action_shoulder_offset: 0.75,
            action_vertical_offset: -0.1,
            camera_side_offset: -0.35,
            camera_vertical_offset: 0.2,
            action_shoulder_left: true,
            action_dynamic_fov: false,
            action_free_orbit_ooc: true,
            first_person: true,
            first_person_fov: 75.0,
            first_person_bob: 1.3,
            quick_cast_ground: QuickCastGround::Automatic,
            flytext: false,
            flytext_scale: 1.35,
            action_double_tap_dodge: false,
            action_one_swing_per_press: false,
            action_one_shot_per_press: true,
            action_directional_swings: true,
            action_blade_sweep: true,
            action_bar_style: ActionBarStyle::EsoDual5Plus1,
            action_reticle_opacity: 0.6,
            action_crosshair_always: true,
            action_interact_prompt: false,
            action_interact_covers: true,
            action_minimal_hud: true,
            action_top_compass: false,
            ..Gameplay::default()
        };
        assert_eq!(Gameplay::from_text(&g.to_text()), g);

        // The option that made light and heavy attacks do nothing is gone. Who had
        // it on goes on without them.
        let old = "action_hold_repeat_light 1\naction_light_heavy 1\n";
        assert!(!Gameplay::from_text(old).action_light_heavy);
        assert!(Gameplay::from_text("action_light_heavy 1\n").action_light_heavy);

        let mut p = profiles();
        let qc_idx = ROWS
            .iter()
            .position(|r| *r == Row::QuickCastGround)
            .unwrap();
        let mut m = Menu {
            open: true,
            cursor: qc_idx,
            ..Default::default()
        };
        assert_eq!(m.gameplay.quick_cast_ground, QuickCastGround::Off);
        m.nav(Nav::Right, &mut p);
        assert_eq!(m.gameplay.quick_cast_ground, QuickCastGround::Automatic);
        m.nav(Nav::Right, &mut p);
        assert_eq!(m.gameplay.quick_cast_ground, QuickCastGround::On);
        m.nav(Nav::Right, &mut p);
        assert_eq!(m.gameplay.quick_cast_ground, QuickCastGround::Off);

        let bar_idx = ROWS.iter().position(|r| *r == Row::ActionBarStyle).unwrap();
        m.cursor = bar_idx;
        assert_eq!(m.gameplay.action_bar_style, ActionBarStyle::FullSwtor);
        m.nav(Nav::Select, &mut p);
        assert_eq!(m.gameplay.action_bar_style, ActionBarStyle::EsoDual5Plus1);
    }

    #[test]
    fn one_swing_per_click_starts_on_and_a_saved_choice_stays() {
        let new = Gameplay::default();
        assert!(new.action_one_swing_per_press);
        assert!(!new.action_one_shot_per_press && !new.action_crosshair_always);
        // A file that has the option off keeps it off.
        let off = "action_one_swing_per_press 0\n";
        assert!(!Gameplay::from_text(off).action_one_swing_per_press);
        assert!(!Gameplay::load(Some(off), true).action_one_swing_per_press);
        // A file from before the option gets the new default.
        assert!(Gameplay::from_text("action_dodge 1\n").action_one_swing_per_press);

        let mut p = profiles();
        let mut m = Menu {
            open: true,
            ..Default::default()
        };
        for row in [
            Row::ActionOneSwingPerPress,
            Row::ActionOneShotPerPress,
            Row::ActionCrosshairAlways,
        ] {
            m.cursor = ROWS.iter().position(|r| *r == row).unwrap();
            m.nav(Nav::Select, &mut p);
        }
        assert!(!m.gameplay.action_one_swing_per_press);
        assert!(m.gameplay.action_one_shot_per_press);
        assert!(m.gameplay.action_crosshair_always);
    }

    /// The settings with the rules of `preset`.
    fn with_preset(preset: ActionPreset) -> Gameplay {
        let mut g = Gameplay::default();
        g.set_action_preset(preset);
        g
    }

    /// `text` without the lines a file from before the rule switches lacks.
    fn before_the_rules(text: &str) -> String {
        text.lines()
            .filter(|l| {
                let key = l.split_whitespace().next().unwrap_or("");
                ActionRule::from_key(key).is_none() && key != "action_ground_on_target"
            })
            .map(|l| format!("{l}\n"))
            .collect()
    }

    #[test]
    fn action_presets_set_exactly_their_rules() {
        let default = Gameplay::default();
        assert_eq!(default.action_preset(), ActionPreset::Camera);
        assert!(!default.action_ground_on_target);
        assert_eq!(default.action_bar_style, ActionBarStyle::FullSwtor);
        for r in ActionRule::ALL {
            let on = matches!(
                r,
                ActionRule::Block | ActionRule::Dodge | ActionRule::FreeAim
            );
            assert_eq!(default.action_rule(r), on, "{r:?}");
        }
        assert!(default.action_double_tap_dodge);
        let mut g = with_preset(ActionPreset::AllExtras);
        assert_eq!(g.action_preset(), ActionPreset::AllExtras);
        for r in ActionRule::ALL {
            assert_eq!(g.action_rule(r), r != ActionRule::Headshots, "{r:?}");
        }
        g.action_headshots = true;
        assert_eq!(g.action_preset(), ActionPreset::Custom);
        let before = g;
        g.set_action_preset(ActionPreset::Custom);
        assert_eq!(g, before);
        // The ground option is not part of a preset.
        g.action_ground_on_target = true;
        g.set_action_preset(ActionPreset::Camera);
        assert_eq!(g.action_preset(), ActionPreset::Camera);
        assert!(g.action_ground_on_target);
    }

    #[test]
    fn each_action_rule_round_trips_under_its_own_name() {
        for r in ActionRule::ALL {
            assert_eq!(ActionRule::from_key(r.key()), Some(r));
            let mut g = Gameplay::default();
            g.set_action_rule(r, !g.action_rule(r));
            let text = g.to_text();
            assert_eq!(Gameplay::from_text(&text), g, "{r:?}");
            assert_eq!(Gameplay::load(Some(&text), true), g, "{r:?}");
            assert_eq!(Gameplay::load(Some(&text), false), g, "{r:?}");
        }
        let g = Gameplay {
            action_ground_on_target: true,
            ..Gameplay::default()
        };
        assert_eq!(Gameplay::from_text(&g.to_text()), g);
    }

    #[test]
    fn an_old_action_player_keeps_every_rule_and_setting() {
        let saved = Gameplay {
            loadout: 1,
            action_bar_style: ActionBarStyle::EsoDual5Plus1,
            action_reticle_opacity: 0.6,
            action_shoulder_left: true,
            ..Gameplay::default()
        };
        let old = before_the_rules(&saved.to_text());
        let mut extras = saved;
        extras.set_action_preset(ActionPreset::AllExtras);
        assert_eq!(Gameplay::load(Some(&old), true), extras);
        assert_eq!(Gameplay::load(Some(&old), false), saved);
        // With no file, only the saved style decides.
        assert_eq!(
            Gameplay::load(None, true),
            with_preset(ActionPreset::AllExtras)
        );
        assert_eq!(Gameplay::load(None, false), Gameplay::default());
        // A file with a rule in it is a newer one, so its choices stay. The
        // lines it lacks stand for the defaults of that time.
        assert_eq!(
            Gameplay::load(Some("action_block 0\n"), true),
            Gameplay {
                action_dodge: false,
                action_block: false,
                action_free_aim: false,
                action_double_tap_dodge: false,
                ..Gameplay::default()
            }
        );
    }

    /// `text` as the game wrote it before the line with the defaults' number.
    fn before_the_new_defaults(text: &str) -> String {
        text.lines()
            .filter(|l| !l.starts_with(ACTION_DEFAULTS_KEY))
            .map(|l| format!("{l}\n"))
            .collect()
    }

    /// The settings with the "Action camera" preset as it was before.
    fn old_camera_preset(double_tap: bool) -> Gameplay {
        let mut g = Gameplay {
            loadout: 1,
            action_shoulder_left: true,
            action_double_tap_dodge: double_tap,
            ..Gameplay::default()
        };
        for r in ActionRule::ALL {
            g.set_action_rule(r, r == ActionRule::Block);
        }
        g
    }

    #[test]
    fn the_old_default_preset_becomes_the_new_one_once() {
        for double_tap in [false, true] {
            for style_was_action in [false, true] {
                let old = old_camera_preset(double_tap);
                let text = before_the_new_defaults(&old.to_text());
                assert!(text.contains("action_block 1\n") && text.contains("action_dodge 0\n"));
                let now = Gameplay::load(Some(&text), style_was_action);
                let mut want = old;
                want.set_action_preset(ActionPreset::Camera);
                want.action_double_tap_dodge = true;
                assert_eq!(now, want);
                assert!(now.action_dodge && now.action_free_aim && now.action_block);
                // A second start before anything was saved gives the same.
                assert_eq!(Gameplay::load(Some(&text), style_was_action), now);
                assert_eq!(Gameplay::load(Some(&now.to_text()), style_was_action), now);
            }
        }
    }

    #[test]
    fn a_player_who_turns_the_new_defaults_off_keeps_that() {
        // These are exactly the old defaults, saved by this version.
        for double_tap in [false, true] {
            let choice = old_camera_preset(double_tap);
            let text = choice.to_text();
            assert!(text.contains("action_defaults 2\n"));
            assert_eq!(Gameplay::load(Some(&text), true), choice);
            assert_eq!(Gameplay::load(Some(&text), false), choice);
        }
    }

    #[test]
    fn an_older_file_with_other_rules_keeps_them() {
        for rule in ActionRule::ALL {
            let mut g = old_camera_preset(false);
            g.set_action_rule(rule, !g.action_rule(rule));
            let text = before_the_new_defaults(&g.to_text());
            assert_eq!(Gameplay::load(Some(&text), true), g, "{rule:?}");
            assert_eq!(Gameplay::load(Some(&text), false), g, "{rule:?}");
        }
        let mut extras = old_camera_preset(false);
        extras.set_action_preset(ActionPreset::AllExtras);
        let text = before_the_new_defaults(&extras.to_text());
        assert_eq!(Gameplay::load(Some(&text), true), extras);
    }

    #[test]
    fn a_player_from_before_the_rules_gets_the_new_defaults_in_another_style() {
        let saved = Gameplay {
            action_double_tap_dodge: false,
            ..Gameplay::default()
        };
        let old = before_the_new_defaults(&before_the_rules(&saved.to_text()));
        assert_eq!(Gameplay::load(Some(&old), false), Gameplay::default());
        // The action style's old player keeps the double tap choice.
        let kept = Gameplay::load(Some(&old), true);
        assert_eq!(kept.action_preset(), ActionPreset::AllExtras);
        assert!(!kept.action_double_tap_dodge);
    }

    #[test]
    fn a_line_with_an_unknown_name_changes_nothing() {
        let g = old_camera_preset(true);
        let text = format!("{}some_later_line 7\naction_defaults\n", g.to_text());
        assert_eq!(Gameplay::from_text(&text), g);
        assert_eq!(
            Gameplay::from_text("action_defaults 2\n"),
            Gameplay::default()
        );
    }

    #[test]
    fn the_action_rule_rows_change_the_rules() {
        let mut p = profiles();
        let mut m = Menu {
            cursor: ROWS.iter().position(|r| *r == Row::ActionPreset).unwrap(),
            ..Menu::default()
        };
        assert_eq!(m.nav(Nav::Right, &mut p), Outcome::ActionRulesChanged);
        assert_eq!(m.gameplay.action_preset(), ActionPreset::AllExtras);
        for rule in ActionRule::ALL {
            m.cursor = ROWS
                .iter()
                .position(|r| *r == Row::ActionRule(rule))
                .expect("a row for every rule");
            let was = m.gameplay.action_rule(rule);
            assert_eq!(m.nav(Nav::Select, &mut p), Outcome::ActionRulesChanged);
            assert_eq!(m.gameplay.action_rule(rule), !was);
        }
        assert_eq!(m.gameplay.action_preset(), ActionPreset::Custom);
        m.cursor = ROWS.iter().position(|r| *r == Row::ActionPreset).unwrap();
        m.nav(Nav::Right, &mut p);
        assert_eq!(m.gameplay.action_preset(), ActionPreset::Camera);
        m.cursor = ROWS
            .iter()
            .position(|r| *r == Row::ActionGroundOnTarget)
            .unwrap();
        m.nav(Nav::Select, &mut p);
        assert!(m.gameplay.action_ground_on_target);
        assert!(m.dirty);
    }

    #[test]
    fn the_action_pads_ability_rows_show_and_take_bumper_chords() {
        let mut p = profiles();
        let cursor = bind_row(slot(0, 4));
        let mut m = Menu {
            style: CombatStyle::Action,
            cursor,
            ..Menu::default()
        };
        assert!(m.row_text(cursor, &p).1.contains("pad: RB+Y"));
        m.nav(Nav::Select, &mut p);
        assert!(m.capture(Source::Pad(PadButton::DPadLeft), Modifiers::LB, &mut p));
        assert_eq!(bound(&p[PAD], slot(0, 4)), "LB+D-pad left");
        assert_eq!(
            bound(&p[PAD], Action::BarSwap),
            "D-pad left",
            "the plain button is untouched"
        );
    }

    #[test]
    fn the_ability_wheel_settings_round_trip_and_have_rows() {
        let default = Gameplay::default();
        assert!(!default.ability_wheel && default.ability_wheel_slow);
        assert!(!Gameplay::from_text("loadout trooper\n").ability_wheel);
        assert!(Gameplay::from_text("ability_wheel 1\n").ability_wheel_slow);
        for (ability_wheel, ability_wheel_slow) in [(true, false), (true, true), (false, false)] {
            let g = Gameplay {
                ability_wheel,
                ability_wheel_slow,
                ..Gameplay::default()
            };
            assert_eq!(Gameplay::from_text(&g.to_text()), g);
        }

        // A keyboard saved before the wheel gets T when the option goes on.
        let mut p = profiles();
        let unbind = |p: &mut Profile| {
            p.binds.retain(|_, a| *a != Action::AbilityWheel);
            p.wheel_key = false;
        };
        unbind(&mut p[KEYBOARD]);
        let mut m = Menu {
            cursor: ROWS.iter().position(|r| *r == Row::AbilityWheel).unwrap(),
            ..Menu::default()
        };
        assert_eq!(m.nav(Nav::Right, &mut p), Outcome::Stay);
        assert!(m.gameplay.ability_wheel && m.dirty);
        assert_eq!(bound(&p[KEYBOARD], Action::AbilityWheel), "T");
        assert_eq!(bound(&p[PAD], Action::AbilityWheel), "LB+RB");
        assert!(m.note.contains("Hold T"));
        m.nav(Nav::Select, &mut p);
        assert!(!m.gameplay.ability_wheel);
        // With T in use, the note asks for a key.
        unbind(&mut p[KEYBOARD]);
        p[KEYBOARD].bind(
            Source::Key("KeyT".into()),
            Modifiers::default(),
            Action::Holster,
        );
        m.nav(Nav::Right, &mut p);
        assert_eq!(bound(&p[KEYBOARD], Action::AbilityWheel), "-");
        assert!(m.note.contains("choose a key"));

        m.nav(Nav::Down, &mut p);
        m.nav(Nav::Select, &mut p);
        assert!(!m.gameplay.ability_wheel_slow);
    }

    #[test]
    fn roster_loadouts_preserve_lookup() {
        let entries: Vec<RosterLoadout> = LOADOUTS
            .iter()
            .enumerate()
            .map(|(i, &(key, name))| RosterLoadout {
                key,
                name,
                disciplines: DISCIPLINES[i],
            })
            .collect();
        set_roster(entries);
        assert_eq!(loadouts().len(), 8);
        assert_eq!(loadouts()[0].0, "jedi_knight");
        assert_eq!(disciplines_for(1).len(), 6);
        let shadow = disciplines_of("jedi_consular")
            .iter()
            .find(|d| d.advanced == "shadow" && d.key == "combat")
            .expect("shadow tank discipline");
        assert_eq!(shadow.name, "Kinetic Combat");
    }
}
