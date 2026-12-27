//! The blade colours a player picks from at the workbench.

/// A blade colour.
#[derive(Debug, PartialEq)]
pub struct Colour {
    /// Its name in a design file.
    pub id: &'static str,
    /// The name a player reads.
    pub name: &'static str,
    /// The game's own colour gradient that is drawn, by its name in the
    /// install's effect colour table.
    pub hue: &'static str,
    /// About how its glow looks, for the workbench.
    pub glow: [f32; 3],
    /// Whether the middle of the blade is black in place of white.
    pub dark: bool,
}

const fn colour(
    id: &'static str,
    name: &'static str,
    hue: &'static str,
    glow: [f32; 3],
    dark: bool,
) -> Colour {
    Colour {
        id,
        name,
        hue,
        glow,
        dark,
    }
}

/// Every colour is one of the game's own color crystals'.
pub const COLOURS: [Colour; 12] = [
    colour("red", "Red", "RED", [1.0, 0.15, 0.12], false),
    colour("orange", "Orange", "ORANGE", [1.0, 0.5, 0.12], false),
    colour("yellow", "Yellow", "YELLOW", [1.0, 0.85, 0.2], false),
    colour("green", "Green", "GREEN", [0.2, 0.9, 0.3], false),
    colour("mint", "Mint Green", "MINT_GREEN", [0.1, 0.9, 0.5], false),
    colour("cyan", "Cyan", "LTBLUE", [0.25, 0.85, 1.0], false),
    colour("blue", "Blue", "BLUE", [0.25, 0.45, 1.0], false),
    colour("purple", "Purple", "PURPLE", [0.65, 0.3, 1.0], false),
    colour("magenta", "Magenta", "MAGENTA", [1.0, 0.25, 0.75], false),
    colour("white", "White", "WHITE", [0.95, 0.97, 1.0], false),
    colour("black-red", "Black-Red", "BLK_RED", [1.0, 0.1, 0.1], true),
    colour(
        "black-blue",
        "Black-Blue",
        "BLK_BLUE",
        [0.15, 0.4, 1.0],
        true,
    ),
];

/// The colour that is drawn with the game's gradient called `hue`.
pub fn of_hue(hue: &str) -> Option<&'static Colour> {
    COLOURS.iter().find(|c| c.hue.eq_ignore_ascii_case(hue))
}

pub fn find(id: &str) -> Option<&'static Colour> {
    COLOURS.iter().find(|c| c.id.eq_ignore_ascii_case(id))
}
