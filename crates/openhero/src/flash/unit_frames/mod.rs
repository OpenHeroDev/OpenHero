//! SWTOR's cast bars and nameplates, drawn in Bevy instead of by their Flash
//! movies. This is a test: the unit frames and effect trays stay in Flash.
//!
//! The artwork is read from the game's own movies as clips (`art`), and the
//! behaviour that SWTOR's scripts add is written here in Rust. See
//! `docs/UNIT-FRAMES-SPEC.md`, and `docs/UNIT-FRAMES-TABLED.md` for the frames
//! that were left out.

pub(crate) mod art;
pub(crate) mod bars;
pub(crate) mod cast_bar;
pub(crate) mod clips;
pub(crate) mod data;
pub(crate) mod layout;
pub(crate) mod material;
pub(crate) mod nameplates;
pub(crate) mod text;
pub(crate) mod trace;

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
}
