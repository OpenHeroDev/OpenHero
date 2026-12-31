//! Where each part of a hilt sits, and where its blades start.
//!
//! A hilt is a list of parts from its lower end to its upper one. Each part
//! starts where the one below it ends. A part that is turned over (the lower
//! half of a double-bladed hilt) is turned half a circle about the axis that
//! points out of its front, so its front still faces the same way.

use crate::Kind;
use crate::design::Hilt;

/// Where one part goes, in metres from the hilt's lower end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// The height of the part's own origin.
    pub height: f32,
    pub turned: bool,
}

/// Where a blade leaves the hilt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blade {
    pub height: f32,
    /// Whether it points up the hilt, or down.
    pub up: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub length: f32,
    /// One for each of the hilt's pieces.
    pub places: Vec<Place>,
    /// The upper blade first.
    pub blades: Vec<Blade>,
}

/// What a part's place on a hilt depends on, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measures {
    pub kind: Kind,
    /// How far the next part is from this one's own origin.
    pub length: f32,
    /// How far a blade's start is from it. Only an emitter's is used. It is
    /// less than the length when prongs reach past the opening.
    pub blade: f32,
}

/// Lays out `hilt`. `part` measures a part.
pub fn layout(hilt: &Hilt, part: impl Fn(&str) -> Option<Measures>) -> Result<Layout, String> {
    let last = hilt.pieces.len().checked_sub(1).ok_or("it has no parts")?;
    let mut length = 0.0;
    let mut places = Vec::new();
    let mut blades = Vec::new();
    for (i, piece) in hilt.pieces.iter().enumerate() {
        let part = part(&piece.part).ok_or_else(|| format!("no part is called {}", piece.part))?;
        let (long, blade) = (part.length * hilt.size, part.blade * hilt.size);
        // An end part closes the hilt, so it must be at the end it faces.
        let end = if piece.turned { 0 } else { last };
        match part.kind {
            Kind::Emitter if i == end => blades.push(Blade {
                // A turned part's origin is its upper joint.
                height: if piece.turned {
                    length + long - blade
                } else {
                    length + blade
                },
                up: !piece.turned,
            }),
            Kind::Emitter => return Err(format!("{} would shine into the hilt", piece.part)),
            Kind::Pommel if i != last - end => {
                return Err(format!("{} is not at the hilt's end", piece.part));
            }
            _ => {}
        }
        places.push(Place {
            height: if piece.turned { length + long } else { length },
            turned: piece.turned,
        });
        length += long;
    }
    if blades.is_empty() {
        return Err("it has no emitter at an end".into());
    }
    blades.sort_by_key(|b| !b.up);
    Ok(Layout {
        length,
        places,
        blades,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::Piece;

    fn part(id: &str) -> Option<Measures> {
        let (kind, length, blade) = match id {
            "e" => (Kind::Emitter, 0.10, 0.10),
            // Its prongs reach 4 cm past its opening.
            "pronged" => (Kind::Emitter, 0.10, 0.06),
            "s" => (Kind::Shroud, 0.13, 0.13),
            "p" => (Kind::Pommel, 0.04, 0.04),
            "j" => (Kind::Connector, 0.05, 0.05),
            _ => return None,
        };
        Some(Measures {
            kind,
            length,
            blade,
        })
    }

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-6, "{a} is not {b}");
    }

    #[test]
    fn parts_stand_on_each_other_and_the_blade_starts_at_the_top() {
        let l = layout(&Hilt::single("e", "s", "p"), part).unwrap();
        for (place, height) in l.places.iter().zip([0.0, 0.04, 0.17]) {
            near(place.height, height);
            assert!(!place.turned);
        }
        near(l.length, 0.27);
        assert_eq!(l.blades.len(), 1);
        near(l.blades[0].height, 0.27);
        assert!(l.blades[0].up);
    }

    #[test]
    fn a_double_bladed_hilt_is_the_same_from_both_ends() {
        for hilt in [
            Hilt::double("e", "s", None),
            Hilt::double("e", "s", Some("j")),
        ] {
            let l = layout(&hilt, part).unwrap();
            assert_eq!(l.blades.len(), 2);
            assert!(l.blades[0].up && !l.blades[1].up);
            near(l.blades[0].height, l.length);
            near(l.blades[1].height, 0.0);
            // A turned part's origin is its upper joint, so the first and
            // last parts mirror each other about the middle.
            let (low, high) = (l.places[0], l.places[l.places.len() - 1]);
            assert!(low.turned && !high.turned);
            near(low.height, l.length - high.height);
        }
    }

    #[test]
    fn a_blade_starts_in_the_opening_below_the_prongs_at_both_ends() {
        for size in [1.0, 1.5] {
            let mut single = Hilt::single("pronged", "s", "p");
            single.size = size;
            let l = layout(&single, part).unwrap();
            near(l.length, 0.27 * size);
            near(l.blades[0].height, 0.23 * size);
            let mut double = Hilt::double("pronged", "s", Some("j"));
            double.size = size;
            let l = layout(&double, part).unwrap();
            near(l.length, 0.51 * size);
            near(l.blades[0].height, 0.47 * size);
            near(l.blades[1].height, 0.04 * size);
        }
    }

    #[test]
    fn size_scales_the_whole_hilt() {
        let mut hilt = Hilt::single("e", "s", "p");
        hilt.size = 1.5;
        near(layout(&hilt, part).unwrap().length, 0.405);
    }

    #[test]
    fn a_hilt_that_cannot_be_built_says_why() {
        let with = |pieces: &[(&str, bool)]| {
            let hilt = Hilt {
                size: 1.0,
                blade: None,
                effect: None,
                tuning: None,
                pieces: pieces
                    .iter()
                    .map(|(id, turned)| Piece {
                        turned: *turned,
                        ..Piece::new(id)
                    })
                    .collect(),
            };
            layout(&hilt, part).unwrap_err()
        };
        assert_eq!(with(&[]), "it has no parts");
        assert_eq!(
            with(&[("p", false), ("s", false)]),
            "it has no emitter at an end"
        );
        assert_eq!(with(&[("gone", false)]), "no part is called gone");
        assert_eq!(
            with(&[("e", false), ("s", false)]),
            "e would shine into the hilt"
        );
        assert_eq!(
            with(&[("s", false), ("p", false), ("e", false)]),
            "p is not at the hilt's end"
        );
    }
}
