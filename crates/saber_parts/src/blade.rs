//! The blade colours a player picks from at the workbench.
//!
//! [`COLOURS`] are always there, and their ids are the ones older `saber.txt`
//! files have. The workbench reads the others from the install's color
//! crystals and adds them with [`offer`]. The id of such a colour is made of
//! the name of its gradient (`hue-teal_black`), so a file that has it can be
//! read before the workbench was ever open.

use std::sync::Mutex;

/// A blade colour. Two are the same when they are drawn with the same
/// gradient.
#[derive(Debug, Clone)]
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

impl PartialEq for Colour {
    fn eq(&self, other: &Colour) -> bool {
        self.hue.eq_ignore_ascii_case(other.hue)
    }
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

/// The colours there are without an install to read more from. Each is that of
/// one of the game's own color crystals.
pub const COLOURS: [Colour; 12] = [
    colour("red", "Red", "RED", [1.0, 0.15, 0.12], false),
    colour("orange", "Orange", "ORANGE", [1.0, 0.5, 0.12], false),
    colour("yellow", "Yellow", "YELLOW", [1.0, 0.85, 0.2], false),
    colour("green", "Green", "GREEN", [0.2, 0.9, 0.3], false),
    colour("mint", "Mint Green", "MINT_GREEN", [0.1, 0.9, 0.5], false),
    colour("cyan", "Cyan", "LTBLUE", [0.25, 0.85, 1.0], false),
    colour("blue", "Blue", "BLUE", [0.25, 0.45, 1.0], false),
    colour("purple", "Purple", "PURPLE", [0.65, 0.3, 1.0], false),
    colour(
        "magenta",
        "Magenta-White",
        "MAGENTA",
        [1.0, 0.25, 0.75],
        false,
    ),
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

/// What the id of a colour that is not one of [`COLOURS`] starts with.
const HUE: &str = "hue-";

/// The colours met so far that are not in [`COLOURS`]. An entry is never taken
/// away, because designs point to it.
static MORE: Mutex<Vec<&'static Colour>> = Mutex::new(Vec::new());

fn built_in(hue: &str) -> Option<&'static Colour> {
    COLOURS.iter().find(|c| c.hue.eq_ignore_ascii_case(hue))
}

/// The colour drawn with the gradient called `hue`, as a crystal of the
/// install shows it. One of [`COLOURS`] stays as it is.
pub fn offer(hue: &str, name: &str, glow: [f32; 3], dark: bool) -> &'static Colour {
    if let Some(colour) = built_in(hue) {
        return colour;
    }
    let mut more = MORE.lock().unwrap_or_else(|e| e.into_inner());
    let at = more.iter().position(|c| c.hue.eq_ignore_ascii_case(hue));
    if let Some(i) = at
        && (more[i].name, more[i].glow, more[i].dark) == (name, glow, dark)
    {
        return more[i];
    }
    // There are as many of these as the install has colours.
    let leak = |text: String| -> &'static str { Box::leak(text.into_boxed_str()) };
    let made: &'static Colour = Box::leak(Box::new(Colour {
        id: leak(format!("{HUE}{}", hue.to_ascii_lowercase())),
        name: leak(name.to_string()),
        hue: leak(hue.to_ascii_uppercase()),
        glow,
        dark,
    }));
    match at {
        Some(i) => more[i] = made,
        None => more.push(made),
    }
    made
}

/// `TEAL_BLACK` as "Teal Black".
pub fn readable(hue: &str) -> String {
    crate::catalog::title(&hue.to_ascii_lowercase())
}

/// The colour with this id in a design file.
pub fn find(id: &str) -> Option<&'static Colour> {
    if let Some(colour) = COLOURS.iter().find(|c| c.id.eq_ignore_ascii_case(id)) {
        return Some(colour);
    }
    let hue = id
        .get(..HUE.len())
        .filter(|start| start.eq_ignore_ascii_case(HUE))
        .map(|_| &id[HUE.len()..])?;
    let sound = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if hue.is_empty() || hue.len() > 48 || !hue.chars().all(sound) {
        return None;
    }
    {
        let more = MORE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(known) = more.iter().find(|c| c.hue.eq_ignore_ascii_case(hue)) {
            return Some(known);
        }
    }
    // How it glows is known when the workbench reads the install's crystals.
    Some(offer(hue, &readable(hue), [0.8, 0.8, 0.8], false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_is_found_by_its_id() {
        for colour in &COLOURS {
            assert_eq!(find(colour.id).unwrap().id, colour.id);
        }
        // The ids the first version of the workbench wrote.
        for id in [
            "red",
            "orange",
            "yellow",
            "green",
            "mint",
            "cyan",
            "blue",
            "purple",
            "magenta",
            "white",
            "black-red",
            "black-blue",
        ] {
            assert!(COLOURS.iter().any(|c| c.id == id), "{id}");
        }
        assert!(find("plaid").is_none());
        for bad in ["hue-", "hue-a b", "hue-../x", "hue-é"] {
            assert!(find(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_colour_of_a_crystal_keeps_its_id() {
        // Read from a design before the install's crystals are known.
        let early = find("hue-test_glare").unwrap();
        assert_eq!((early.hue, early.name), ("TEST_GLARE", "Test Glare"));
        let made = offer("TEST_GLARE", "Menacing Glare", [1.0, 0.5, 0.0], true);
        assert_eq!((made.id, made.name), ("hue-test_glare", "Menacing Glare"));
        assert_eq!(made, early);
        let again = offer("test_glare", "Menacing Glare", [1.0, 0.5, 0.0], true);
        assert!(std::ptr::eq(made, again));
        assert!(std::ptr::eq(find("HUE-TEST_GLARE").unwrap(), made));
        // One of the first twelve has one id only.
        assert_eq!(find("hue-blk_red").unwrap().id, "black-red");
        assert_eq!(offer("RED", "Something", [0.0; 3], true).name, "Red");
    }
}
