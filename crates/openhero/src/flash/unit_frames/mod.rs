//! SWTOR's unit frames, cast bars, effect trays and nameplates, drawn in Bevy
//! instead of by their Flash movies.
//!
//! The artwork is read from the game's own movies as clips (`art`), and the
//! behaviour that SWTOR's scripts add is written here in Rust. See
//! `docs/UNIT-FRAMES-SPEC.md`.
//!
//! - `data` holds what a frame shows about a unit, and where that comes from.
//! - `layout` places each window from the player's interface profile.
//! - `art`, `material`, `bars` and `text` load and draw the clips.
//! - The other modules are one window each.

/// One of SWTOR's windows that is drawn here. The profile keeps each window's
/// options under its [`bucket`](WindowId::bucket) name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum WindowId {
    PlayerPortrait,
    TargetPortrait,
    FocusTarget,
    TargetOfTarget,
    /// A party member's frame, 0 to 2.
    PartyFrame(u8),
    /// The target of a party member, 0 to 2.
    PartyTargetFrame(u8),
    Companion,
    RaidFrames,
    PlayerCastbar,
    TargetCastbar,
    TargetOfTargetCastbar,
    FocusTargetCastbar,
    CompanionCastbar,
    PlayerPositiveEffectTray,
    PlayerNegativeEffectTray,
}

impl WindowId {
    /// Every window, from the back to the front, in the order SWTOR loads
    /// them into its layers.
    pub(crate) const ALL: [WindowId; 19] = [
        WindowId::PlayerPortrait,
        WindowId::PlayerPositiveEffectTray,
        WindowId::PlayerNegativeEffectTray,
        WindowId::CompanionCastbar,
        WindowId::TargetPortrait,
        WindowId::TargetCastbar,
        WindowId::TargetOfTarget,
        WindowId::TargetOfTargetCastbar,
        WindowId::FocusTargetCastbar,
        WindowId::PartyFrame(0),
        WindowId::PartyTargetFrame(0),
        WindowId::PartyFrame(1),
        WindowId::PartyTargetFrame(1),
        WindowId::PartyFrame(2),
        WindowId::PartyTargetFrame(2),
        WindowId::Companion,
        WindowId::FocusTarget,
        WindowId::RaidFrames,
        WindowId::PlayerCastbar,
    ];

    /// The window's name in the interface profile.
    pub(crate) fn bucket(self) -> &'static str {
        match self {
            WindowId::PlayerPortrait => "PlayerPortrait",
            WindowId::TargetPortrait => "TargetPortrait",
            WindowId::FocusTarget => "FocusTarget",
            WindowId::TargetOfTarget => "TargetOfTarget",
            WindowId::PartyFrame(0) => "PartyFrame1",
            WindowId::PartyFrame(1) => "PartyFrame2",
            WindowId::PartyFrame(_) => "PartyFrame3",
            WindowId::PartyTargetFrame(0) => "PartyTargetFrame1",
            WindowId::PartyTargetFrame(1) => "PartyTargetFrame2",
            WindowId::PartyTargetFrame(_) => "PartyTargetFrame3",
            WindowId::Companion => "Companion",
            WindowId::RaidFrames => "RaidFrames",
            WindowId::PlayerCastbar => "PlayerCastbar",
            WindowId::TargetCastbar => "TargetCastbar",
            WindowId::TargetOfTargetCastbar => "TargetOfTargetCastbar",
            WindowId::FocusTargetCastbar => "FocusTargetCastbar",
            WindowId::CompanionCastbar => "CompanionCastbar",
            WindowId::PlayerPositiveEffectTray => "PlayerPositiveEffectTray",
            WindowId::PlayerNegativeEffectTray => "PlayerNegativeEffectTray",
        }
    }

    /// The window's size in SWTOR's interface units. The operations frames
    /// have no fixed size, because their contents decide it.
    pub(crate) fn size(self) -> Option<(f32, f32)> {
        Some(match self {
            WindowId::PlayerPortrait | WindowId::TargetPortrait | WindowId::FocusTarget => {
                (444.0, 136.0)
            }
            WindowId::TargetOfTarget | WindowId::PartyTargetFrame(_) => (218.0, 70.0),
            WindowId::PartyFrame(_) => (260.0, 123.0),
            WindowId::Companion => (395.0, 115.0),
            WindowId::PlayerCastbar
            | WindowId::TargetCastbar
            | WindowId::TargetOfTargetCastbar
            | WindowId::FocusTargetCastbar
            | WindowId::CompanionCastbar => (262.0, 30.0),
            WindowId::PlayerPositiveEffectTray | WindowId::PlayerNegativeEffectTray => {
                (31.0, 31.0)
            }
            WindowId::RaidFrames => return None,
        })
    }

    /// Whether SWTOR keeps the window on the galaxy map.
    pub(crate) fn on_galaxy_map(self) -> bool {
        matches!(
            self,
            WindowId::PlayerCastbar
                | WindowId::TargetCastbar
                | WindowId::TargetOfTargetCastbar
                | WindowId::FocusTargetCastbar
                | WindowId::CompanionCastbar
        )
    }
}
