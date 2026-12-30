//! SWTOR's cast bars and nameplates, drawn in Bevy instead of by their Flash
//! movies. This is a test: the unit frames and effect trays stay in Flash.
//!
//! The artwork is read from the game's own movies as clips (`art`), and the
//! behaviour that SWTOR's scripts add is written here in Rust. See
//! `docs/UNIT-FRAMES-SPEC.md`, and `docs/UNIT-FRAMES-TABLED.md` for the frames
//! that were left out.

/// One of SWTOR's windows that is drawn here. The profile keeps each window's
/// options under its [`bucket`](WindowId::bucket) name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum WindowId {
    PlayerCastbar,
    TargetCastbar,
    TargetOfTargetCastbar,
    FocusTargetCastbar,
    CompanionCastbar,
}

impl WindowId {
    /// Every window, from the back to the front, in the order SWTOR loads
    /// them into its layers.
    pub(crate) const ALL: [WindowId; 5] = [
        WindowId::CompanionCastbar,
        WindowId::TargetCastbar,
        WindowId::TargetOfTargetCastbar,
        WindowId::FocusTargetCastbar,
        WindowId::PlayerCastbar,
    ];

    /// The window's name in the interface profile.
    pub(crate) fn bucket(self) -> &'static str {
        match self {
            WindowId::PlayerCastbar => "PlayerCastbar",
            WindowId::TargetCastbar => "TargetCastbar",
            WindowId::TargetOfTargetCastbar => "TargetOfTargetCastbar",
            WindowId::FocusTargetCastbar => "FocusTargetCastbar",
            WindowId::CompanionCastbar => "CompanionCastbar",
        }
    }

    /// The window's size in SWTOR's interface units.
    pub(crate) const SIZE: (f32, f32) = (262.0, 30.0);
}
