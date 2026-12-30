//! The hilts on the workbench: one for both hands, or one for each.

use crate::bench::{Act, Bench};
use crate::catalog::Catalog;
use crate::design::Design;

/// Whose hilt the workbench shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Both,
    Main,
    Off,
}

impl Side {
    pub const ALL: [Side; 3] = [Side::Both, Side::Main, Side::Off];
}

/// The workbench of each hand. Only one is shown at a time.
#[derive(Debug, Clone, PartialEq)]
pub struct Hands {
    bench: Bench,
    /// The hand that is not shown. While both hands are alike it is not used.
    other: Bench,
    side: Side,
    /// Whether the player changed the shown hilt since it was last saved, and
    /// the other hand's.
    changed: bool,
    other_changed: bool,
    /// The two hilts as they were before they were made alike, until the
    /// player changes the hilt they share.
    before: Option<Box<Hands>>,
}

/// `bench` for an off hand, which cannot hold a double-bladed saber.
fn single(catalog: &Catalog, mut bench: Bench) -> Bench {
    bench.act(catalog, Act::Double(false));
    bench
}

impl Hands {
    /// The workbench with a character's saved hilts on it. Without any, there
    /// is a plain one for both hands, double-bladed when `double`. `None`
    /// while there are not enough parts for a hilt.
    pub fn open(catalog: &Catalog, saved: Option<&Design>, double: bool) -> Option<Hands> {
        let main = saved.and_then(|d| d.main_hand.as_ref());
        let off = saved.and_then(|d| d.off_hand.as_ref());
        let bench = match main.or(off) {
            Some(hilt) => Bench::with(catalog, hilt)?,
            None => {
                let mut bench = Bench::new(catalog)?;
                bench.act(catalog, Act::Double(double));
                bench
            }
        };
        let other = match off {
            Some(hilt) => Bench::with(catalog, hilt)?,
            None => bench.clone(),
        };
        let alike = match (main, off) {
            (Some(main), Some(off)) => main == off,
            // A double-bladed saber takes both hands.
            (Some(main), None) => main.is_double(),
            (None, Some(_)) => false,
            (None, None) => true,
        };
        Some(Hands {
            bench,
            other: single(catalog, other),
            side: match (alike, main) {
                (true, _) => Side::Both,
                (false, Some(_)) => Side::Main,
                (false, None) => Side::Off,
            },
            changed: false,
            other_changed: false,
            before: None,
        })
    }

    /// The hilts still on the workbench when it is opened again, with the
    /// parts there are now.
    pub fn again(&self, old: &Catalog, new: &Catalog) -> Option<Hands> {
        Some(Hands {
            bench: Bench::with(new, &self.bench.hilt(old))?,
            other: Bench::with(new, &self.other.hilt(old))?,
            before: None,
            ..self.clone()
        })
    }

    pub fn bench(&self) -> &Bench {
        &self.bench
    }

    pub fn side(&self) -> Side {
        self.side
    }

    /// Whether the player changed a hilt since it was last saved.
    pub fn changed(&self) -> bool {
        self.changed || self.other_changed
    }

    pub fn act(&mut self, catalog: &Catalog, act: Act) {
        if self.side == Side::Off && matches!(act, Act::Double(true)) {
            return;
        }
        let was = self.bench.hilt(catalog);
        self.bench.act(catalog, act);
        if self.bench.hilt(catalog) != was {
            self.changed = true;
            self.before = None;
        }
    }

    /// Shows the hilt of one hand, or gives both hands the hilt that is shown.
    /// Going back to one hand brings the two hilts back as they were, unless
    /// the shared one was changed.
    pub fn pick(&mut self, catalog: &Catalog, side: Side) {
        if side == self.side {
            return;
        }
        let (tab, look, lit) = (self.bench.tab, self.bench.look, self.bench.lit);
        if side == Side::Both {
            self.before = Some(Box::new(self.clone()));
            self.side = side;
            self.changed = true;
        } else {
            if self.side == Side::Both {
                if let Some(before) = self.before.take() {
                    *self = *before;
                } else {
                    self.side = Side::Main;
                    self.other = single(catalog, self.bench.clone());
                    // Both hands were to get what was changed until now.
                    self.other_changed = self.changed && !self.bench.double;
                }
            }
            if self.side != side {
                std::mem::swap(&mut self.bench, &mut self.other);
                std::mem::swap(&mut self.changed, &mut self.other_changed);
                self.side = side;
            }
        }
        (self.bench.tab, self.bench.look, self.bench.lit) = (tab, look, lit);
    }

    /// The next of both hands, the main hand and the off hand.
    pub fn turn(&mut self, catalog: &Catalog, by: i32) {
        let now = Side::ALL.iter().position(|s| *s == self.side).unwrap_or(0);
        let to = (now as i32 + by).rem_euclid(Side::ALL.len() as i32);
        self.pick(catalog, Side::ALL[to as usize]);
    }

    /// What to save: the hilt that is shown, and the other hand's if it was
    /// changed. A hand whose hilt was not changed keeps what it has.
    pub fn design(&self, catalog: &Catalog, saved: Option<&Design>) -> Design {
        let shown = self.bench.hilt(catalog);
        let mut out = saved.cloned().unwrap_or_default();
        match self.side {
            Side::Both => {
                if !self.bench.double {
                    out.off_hand = Some(shown.clone());
                } else if out.off_hand == out.main_hand {
                    // The off hand has none of its own to keep.
                    out.off_hand = None;
                }
                out.main_hand = Some(shown);
            }
            side => {
                let other = self.other_changed.then(|| self.other.hilt(catalog));
                let (main, off) = if side == Side::Main {
                    (Some(shown), other)
                } else {
                    (other, Some(shown))
                };
                out.main_hand = main.or(out.main_hand);
                out.off_hand = off.or(out.off_hand);
            }
        }
        out
    }

    /// What is left when the shown hand gets the game's own hilt back: `None`
    /// when no hand has a built one.
    pub fn without(&self, saved: Option<&Design>) -> Option<Design> {
        let mut out = saved.cloned().unwrap_or_default();
        if self.side != Side::Off {
            out.main_hand = None;
        }
        if self.side != Side::Main {
            out.off_hand = None;
        }
        (out != Design::default()).then_some(out)
    }

    /// Whether the shown hand has a built hilt to take away.
    pub fn can_restore(&self, saved: Option<&Design>) -> bool {
        self.without(saved).as_ref() != saved
    }

    /// Whether the workbench differs from what is saved.
    pub fn unsaved(&self, catalog: &Catalog, saved: Option<&Design>) -> bool {
        saved != Some(&self.design(catalog, saved))
    }

    /// Takes note that everything changed was saved.
    pub fn mark_saved(&mut self) {
        self.changed = false;
        self.other_changed = false;
        self.before = None;
    }

    /// Takes note that the shown hand has the game's own hilt again.
    pub fn mark_restored(&mut self) {
        self.changed = false;
        self.other_changed &= self.side != Side::Both;
        self.before = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blade;
    use crate::design::Hilt;
    use crate::glb::sample;

    fn catalog(name: &str) -> (std::path::PathBuf, Catalog) {
        let dir = std::env::temp_dir().join(format!("saber_hands_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for id in ["a_emitter", "b_emitter", "a_shroud", "a_pommel"] {
            let kind = id.split('_').nth(1).unwrap();
            std::fs::write(dir.join(format!("{id}.glb")), sample(kind, 0.1)).unwrap();
        }
        let catalog = Catalog::read([&dir]);
        (dir, catalog)
    }

    fn hilt(emitter: &str) -> Hilt {
        Hilt::single(emitter, "a_shroud", "a_pommel").finished("steel", "gold")
    }

    #[test]
    fn a_first_hilt_goes_in_both_hands_unless_one_is_picked() {
        let (dir, c) = catalog("first");
        let mut h = Hands::open(&c, None, false).unwrap();
        assert_eq!(h.side(), Side::Both);
        let both = h.design(&c, None);
        assert_eq!(both.main_hand, Some(hilt("a_emitter")));
        assert_eq!(both.off_hand, both.main_hand);
        // Only the main hand: the off hand keeps the game's own hilt.
        h.pick(&c, Side::Main);
        h.act(&c, Act::TurnPart(1));
        let main = h.design(&c, None);
        assert_eq!(main.main_hand, Some(hilt("b_emitter")));
        assert_eq!(main.off_hand, None);
        let h = Hands::open(&c, Some(&main), false).unwrap();
        assert_eq!(h.side(), Side::Main);
        assert!(!h.unsaved(&c, Some(&main)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn each_hand_keeps_its_own_hilt() {
        let (dir, c) = catalog("each");
        let saved = Design {
            main_hand: Some(hilt("a_emitter")),
            off_hand: Some(hilt("a_emitter")),
        };
        let mut h = Hands::open(&c, Some(&saved), false).unwrap();
        assert_eq!(h.side(), Side::Both);
        h.pick(&c, Side::Off);
        h.act(&c, Act::Colour(Some(0)));
        h.act(&c, Act::TurnPart(1));
        h.pick(&c, Side::Main);
        assert_eq!(h.bench().hilt(&c), hilt("a_emitter"));
        h.act(&c, Act::Colour(Some(3)));
        // Both were changed, so saving keeps both.
        let new = h.design(&c, Some(&saved));
        let (main, off) = (
            new.main_hand.clone().unwrap(),
            new.off_hand.clone().unwrap(),
        );
        assert_eq!(main.blade, blade::find("green"));
        assert_eq!(off.blade, blade::find("red"));
        assert_eq!(off.pieces, hilt("b_emitter").pieces);
        assert!(h.unsaved(&c, Some(&saved)) && h.changed());
        h.mark_saved();
        assert!(!h.unsaved(&c, Some(&new)) && !h.changed());
        // The game's own hilt comes back to one hand only.
        h.pick(&c, Side::Off);
        let left = h.without(Some(&new)).unwrap();
        assert_eq!((left.main_hand, left.off_hand), (new.main_hand, None));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_look_at_both_hands_loses_nothing() {
        let (dir, c) = catalog("look");
        let saved = Design {
            main_hand: Some(hilt("a_emitter")),
            off_hand: Some(hilt("b_emitter")),
        };
        let mut h = Hands::open(&c, Some(&saved), false).unwrap();
        for _ in 0..4 {
            h.turn(&c, 1);
        }
        assert_eq!(h.side(), Side::Off);
        assert_eq!(h.design(&c, Some(&saved)), saved);
        // The shown hilt goes in both hands, and stays there once changed.
        h.pick(&c, Side::Both);
        let both = h.design(&c, Some(&saved));
        assert_eq!(both.main_hand, Some(hilt("b_emitter")));
        assert_eq!(both.off_hand, both.main_hand);
        h.act(&c, Act::Colour(Some(0)));
        h.pick(&c, Side::Main);
        let split = h.design(&c, Some(&saved));
        assert_eq!(split.main_hand, split.off_hand);
        assert_eq!(split.main_hand.unwrap().blade, blade::find("red"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_double_bladed_hilt_is_for_the_main_hand() {
        let (dir, c) = catalog("double");
        let mut h = Hands::open(&c, None, true).unwrap();
        let made = h.design(&c, None);
        assert!(made.main_hand.as_ref().unwrap().is_double());
        assert_eq!(made.off_hand, None);
        assert_eq!(
            Hands::open(&c, Some(&made), true).unwrap().side(),
            Side::Both
        );
        // An off hand's own hilt is kept for when it is needed.
        let own = Design {
            off_hand: Some(hilt("b_emitter")),
            ..made.clone()
        };
        assert_eq!(h.design(&c, Some(&own)).off_hand, own.off_hand);
        h.pick(&c, Side::Off);
        h.act(&c, Act::Double(true));
        assert!(!h.bench().double);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
