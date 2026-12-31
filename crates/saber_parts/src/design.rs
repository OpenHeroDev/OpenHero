//! The hilts a character has built, saved as `saber.txt` beside their gear:
//!
//! ```text
//! hand mainhand
//! size 1
//! blade green
//! effect unstable
//! tuning lightning
//! part hex_pommel black brass
//! part hex_shroud black brass
//! part bane_emitter black brass
//! ```
//!
//! Parts are listed from the hilt's lower end up, each with the finish of its
//! main area and of its accents. `turned` after them turns a part over, for
//! the lower half of a double-bladed hilt. `blade` names a colour by its id
//! ([`blade::find`]). Without a `blade` line the blade has the equipped
//! saber's own colour, and without an `effect` line its own effect. Without a
//! `tuning` line there is none. `hand offhand` starts the second hilt of a
//! character who carries two.

use crate::blade;
use crate::effect::{self, Effect};
use crate::finish::FINISHES;

/// How far a hilt may be scaled. At 1 it is as long as the equipped saber's.
pub const SIZES: std::ops::RangeInclusive<f32> = 0.5..=2.0;
/// No hilt needs more parts than this.
const MAX_PIECES: usize = 16;

#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub part: String,
    /// The finish of the main area, by [`crate::finish::Finish::id`].
    pub main: String,
    /// The finish of the accents.
    pub accent: String,
    pub turned: bool,
}

impl Piece {
    pub fn new(part: &str) -> Piece {
        Piece {
            part: part.to_string(),
            main: FINISHES[0].id.to_string(),
            accent: FINISHES[0].id.to_string(),
            turned: false,
        }
    }

    fn turned(part: &str) -> Piece {
        Piece {
            turned: true,
            ..Piece::new(part)
        }
    }
}

/// One hilt, from its lower end up.
#[derive(Debug, Clone, PartialEq)]
pub struct Hilt {
    pub size: f32,
    /// The colour picked for its blade. `None` is the equipped saber's own.
    pub blade: Option<&'static blade::Colour>,
    /// The effect picked for its blade. `None` is the equipped saber's own.
    pub effect: Option<&'static Effect>,
    /// The tuning picked to go around its blade.
    pub tuning: Option<&'static Effect>,
    pub pieces: Vec<Piece>,
}

impl Hilt {
    fn empty() -> Hilt {
        Hilt {
            size: 1.0,
            blade: None,
            effect: None,
            tuning: None,
            pieces: Vec::new(),
        }
    }

    pub fn single(emitter: &str, shroud: &str, pommel: &str) -> Hilt {
        Hilt {
            pieces: [pommel, shroud, emitter].map(Piece::new).to_vec(),
            ..Hilt::empty()
        }
    }

    /// A double-bladed hilt. With a connector it has a shroud on each side of
    /// it; without one, `shroud` must be a part that joins at both ends.
    pub fn double(emitter: &str, shroud: &str, connector: Option<&str>) -> Hilt {
        let mut pieces = vec![Piece::turned(emitter)];
        if let Some(connector) = connector {
            pieces.extend([Piece::turned(shroud), Piece::new(connector)]);
        }
        pieces.extend([shroud, emitter].map(Piece::new));
        Hilt {
            pieces,
            ..Hilt::empty()
        }
    }

    /// Whether it has a lower half, with a blade of its own.
    pub fn is_double(&self) -> bool {
        self.pieces.iter().any(|p| p.turned)
    }

    /// Gives every part the same two finishes.
    pub fn finished(mut self, main: &str, accent: &str) -> Hilt {
        for piece in &mut self.pieces {
            piece.main = main.to_string();
            piece.accent = accent.to_string();
        }
        self
    }
}

/// What a character has built for each hand.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Design {
    pub main_hand: Option<Hilt>,
    pub off_hand: Option<Hilt>,
}

impl Design {
    pub fn hand(&self, off_hand: bool) -> Option<&Hilt> {
        if off_hand {
            self.off_hand.as_ref()
        } else {
            self.main_hand.as_ref()
        }
    }

    /// Reads a saved design. A line that makes no sense is an error with its
    /// number: half a hilt is not drawn.
    pub fn parse(text: &str) -> Result<Design, String> {
        let mut out = Design::default();
        let mut hand: Option<&mut Hilt> = None;
        for (at, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or_default();
            let mut words = line.split_whitespace();
            let Some(key) = words.next() else { continue };
            let rest: Vec<&str> = words.collect();
            let wrong = || format!("line {}: cannot read \"{}\"", at + 1, line.trim());
            match (key, rest.as_slice(), &mut hand) {
                ("hand", [name], _) => {
                    let slot = match *name {
                        "mainhand" => &mut out.main_hand,
                        "offhand" => &mut out.off_hand,
                        _ => return Err(wrong()),
                    };
                    hand = Some(slot.insert(Hilt::empty()));
                }
                ("size", [size], Some(hilt)) => {
                    hilt.size = size
                        .parse()
                        .ok()
                        .filter(|s| SIZES.contains(s))
                        .ok_or_else(wrong)?;
                }
                ("blade", [colour], Some(hilt)) => {
                    hilt.blade = Some(blade::find(colour).ok_or_else(wrong)?);
                }
                ("effect", [id], Some(hilt)) => {
                    hilt.effect = Some(effect::find(effect::BLADES, id).ok_or_else(wrong)?);
                }
                ("tuning", [id], Some(hilt)) => {
                    hilt.tuning = Some(effect::find(effect::TUNINGS, id).ok_or_else(wrong)?);
                }
                // Hilts were once saved with a plain section below each emitter.
                ("part", ["plain_core", ..], Some(_)) => {}
                ("part", [part, main, accent, turned @ ..], Some(hilt))
                    if matches!(turned, [] | ["turned"]) && hilt.pieces.len() < MAX_PIECES =>
                {
                    hilt.pieces.push(Piece {
                        part: part.to_ascii_lowercase(),
                        main: main.to_string(),
                        accent: accent.to_string(),
                        turned: !turned.is_empty(),
                    });
                }
                _ => return Err(wrong()),
            }
        }
        Ok(out)
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("# The lightsaber this character built. See docs/SABERS.md.\n");
        for (name, hilt) in [("mainhand", &self.main_hand), ("offhand", &self.off_hand)] {
            let Some(hilt) = hilt else { continue };
            out += &format!("hand {name}\nsize {}\n", hilt.size);
            if let Some(colour) = hilt.blade {
                out += &format!("blade {}\n", colour.id);
            }
            if let Some(effect) = hilt.effect {
                out += &format!("effect {}\n", effect.id);
            }
            if let Some(tuning) = hilt.tuning {
                out += &format!("tuning {}\n", tuning.id);
            }
            for p in &hilt.pieces {
                let turned = if p.turned { " turned" } else { "" };
                out += &format!("part {} {} {}{turned}\n", p.part, p.main, p.accent);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_design_reads_back_the_same() {
        let mut design = Design {
            main_hand: Some(Hilt::double("e", "s", Some("j")).finished("black", "brass")),
            off_hand: Some(Hilt::single("e", "s", "p")),
        };
        let main = design.main_hand.as_mut().unwrap();
        main.size = 1.25;
        main.blade = blade::find("black-red");
        main.effect = effect::find(effect::BLADES, "unstable");
        main.tuning = effect::find(effect::TUNINGS, "lightning");
        assert!(main.blade.is_some() && main.effect.is_some() && main.tuning.is_some());
        assert_eq!(Design::parse(&design.to_text()), Ok(design));
        assert_eq!(Design::parse("# nothing yet\n"), Ok(Design::default()));
    }

    #[test]
    fn every_colour_a_design_can_have_reads_back() {
        for id in ["cyan", "magenta", "black-blue", "hue-teal_black"] {
            let text = format!("hand mainhand\nsize 1\nblade {id}\npart e steel gold\n");
            let design = Design::parse(&text).unwrap();
            let colour = design.main_hand.as_ref().unwrap().blade.unwrap();
            assert_eq!(colour.id, id);
            assert_eq!(Design::parse(&design.to_text()), Ok(design));
        }
    }

    #[test]
    fn a_hilt_saved_with_cores_loses_them() {
        let old = "hand mainhand\npart e steel gold turned\npart plain_core steel gold turned\npart s steel gold\npart plain_core steel gold\npart e steel gold\n";
        let hilt = Design::parse(old).unwrap().main_hand.unwrap();
        assert_eq!(hilt, Hilt::double("e", "s", None).finished("steel", "gold"));
    }

    #[test]
    fn a_broken_line_is_named() {
        for (text, line) in [
            ("part a steel steel", 1),
            ("hand mainhand\nsize 9", 2),
            ("hand mainhand\nsize NaN", 2),
            ("hand mainhand\nblade plaid", 2),
            ("hand mainhand\neffect lightning", 2),
            ("hand mainhand\ntuning unstable", 2),
            ("hand foot", 1),
            ("hand mainhand\n\npart a steel", 3),
            ("hand mainhand\npart a steel steel upside", 2),
        ] {
            let said = Design::parse(text).unwrap_err();
            assert!(said.starts_with(&format!("line {line}:")), "{said}");
        }
    }
}
