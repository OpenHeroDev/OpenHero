//! Player-built lightsaber hilts, without the engine.
//!
//! - [`catalog`]: the parts found in addons' `saber-parts/` folders.
//! - [`design`]: the hilts a character has built (`saber.txt`).
//! - [`hilt`]: where each part of a design sits and where its blades start.
//! - [`glb`]: reads the models `scripts/convert-saber-part.py` writes.
//! - [`finish`]: the materials a player picks from, and painting a part.
//!
//! OpenHero ships no parts. Without an addon that has some, or without a
//! saved design, every saber keeps the look the game gives it.

pub mod bench;
pub mod catalog;
pub mod design;
pub mod finish;
pub mod glb;
pub mod hilt;

/// What a part is on a hilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// The end a blade comes out of.
    Emitter,
    /// The grip.
    Shroud,
    /// The section between two parts that holds them together.
    Core,
    /// The closed end.
    Pommel,
    /// What joins the two halves of a double-bladed hilt.
    Connector,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Emitter,
        Kind::Shroud,
        Kind::Core,
        Kind::Pommel,
        Kind::Connector,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Emitter => "emitter",
            Kind::Shroud => "shroud",
            Kind::Core => "core",
            Kind::Pommel => "pommel",
            Kind::Connector => "connector",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(name))
    }
}
