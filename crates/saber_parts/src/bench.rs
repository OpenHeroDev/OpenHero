//! What the workbench does, without the drawing: which part and materials are
//! picked for each section of the hilt, and what each button changes.

use crate::Kind;
use crate::blade::Colour;
use crate::catalog::{Catalog, Part};
use crate::design::{Hilt, Piece};
use crate::effect::{BLADES, Effect, TUNINGS};
use crate::finish::{self, FINISHES};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tab {
    Parts,
    Materials,
    Blade,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Parts, Tab::Materials, Tab::Blade];
}

/// What of the blade is picked on its tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Look {
    Colour,
    Effect,
    Tuning,
}

impl Look {
    pub const ALL: [Look; 3] = [Look::Colour, Look::Effect, Look::Tuning];
}

/// One thing the player does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Tab(Tab),
    TurnTab(i32),
    /// A section by its kind. `None` is the whole hilt, which only the
    /// materials can be set for.
    Section(Option<Kind>),
    TurnSection(i32),
    /// The next or the previous part of the section.
    TurnPart(i32),
    /// The accents, or the main area.
    Accents(bool),
    Finish(usize),
    TurnFinish(i32),
    Double(bool),
    Blade,
    /// Puts the connector between a double-bladed hilt's two shrouds, or takes
    /// it out so that they join each other.
    Connector,
    /// A blade colour by its place in [`Catalog::colours`]. `None` is the equipped
    /// saber's own.
    Colour(Option<usize>),
    /// What the blade tab picks.
    Look(Look),
    /// The next or the previous colour, effect or tuning.
    TurnLook(i32),
    /// The colour this many places on, in rows of as many. It stays in its
    /// column, and there is nothing past the first and the last row.
    LookRow(i32),
    /// A hilt picked by this seed.
    Random(u64),
}

#[derive(Debug, Clone, PartialEq)]
struct Choice {
    part: String,
    main: &'static str,
    accent: &'static str,
}

/// A hilt on the workbench. Every kind of part keeps its choice while the
/// hilt has no place for it, so nothing is lost by trying a double-bladed one.
#[derive(Debug, Clone, PartialEq)]
pub struct Bench {
    pub tab: Tab,
    pub double: bool,
    pub accents: bool,
    /// Whether a connector joins a double-bladed hilt's two shrouds.
    pub connector: bool,
    pub lit: bool,
    /// The colour picked for the blade: `None` for the equipped saber's own.
    pub colour: Option<&'static Colour>,
    /// The effect picked for the blade: `None` for the equipped saber's own.
    pub effect: Option<&'static Effect>,
    /// The tuning around the blade.
    pub tuning: Option<&'static Effect>,
    pub look: Look,
    size: f32,
    /// By the place of the kind in [`Kind::ALL`].
    choices: [Choice; 4],
    /// The section whose part is picked.
    section: Kind,
    /// The section whose materials are picked: `None` for all of them.
    target: Option<Kind>,
}

fn at(kind: Kind) -> usize {
    Kind::ALL.iter().position(|k| *k == kind).unwrap_or(0)
}

fn finish_id(id: &str) -> &'static str {
    finish::find(id).unwrap_or(&FINISHES[0]).id
}

/// `from` moved by `by` in a ring of `len`.
fn turned(from: usize, by: i32, len: usize) -> usize {
    (from as i64 + i64::from(by)).rem_euclid(len.max(1) as i64) as usize
}

/// The place one row up or down from `from`, in `len` places in rows as long
/// as `by`. The last row can be shorter, and then its last place is taken.
fn in_rows(from: usize, by: i32, len: usize) -> usize {
    let row = by.unsigned_abs().max(1) as usize;
    if by < 0 {
        from.checked_sub(row).unwrap_or(from)
    } else if from + row < len {
        from + row
    } else if from / row < len.saturating_sub(1) / row {
        len - 1
    } else {
        from
    }
}

impl Bench {
    /// A plain steel hilt with gold accents. `None` while there is
    /// no emitter, no shroud or no pommel.
    pub fn new(catalog: &Catalog) -> Option<Bench> {
        let mut choices = Vec::new();
        for kind in Kind::ALL {
            choices.push(Choice {
                part: catalog.of_kind(kind).next()?.id.clone(),
                main: finish_id("steel"),
                accent: finish_id("gold"),
            });
        }
        Some(Bench {
            tab: Tab::Parts,
            double: false,
            accents: false,
            connector: true,
            lit: false,
            colour: None,
            effect: None,
            tuning: None,
            look: Look::Colour,
            size: 1.0,
            choices: choices.try_into().ok()?,
            section: Kind::Emitter,
            target: None,
        })
    }

    /// The workbench with `hilt` on it. A part there is no more is left out.
    pub fn with(catalog: &Catalog, hilt: &Hilt) -> Option<Bench> {
        let mut out = Bench::new(catalog)?;
        out.take(catalog, hilt);
        Some(out)
    }

    fn take(&mut self, catalog: &Catalog, hilt: &Hilt) {
        self.size = hilt.size;
        self.colour = hilt.blade;
        (self.effect, self.tuning) = (hilt.effect, hilt.tuning);
        self.double = hilt.is_double();
        let has = |kind| {
            let of = |p: &&Piece| catalog.get(&p.part).is_some_and(|p| p.header.kind == kind);
            hilt.pieces.iter().filter(of).count()
        };
        self.connector = has(Kind::Shroud) < 2 || has(Kind::Connector) > 0;
        // A section the hilt does not have matches it if it is needed later.
        if let Some(last) = hilt.pieces.last() {
            for choice in &mut self.choices {
                choice.main = finish_id(&last.main);
                choice.accent = finish_id(&last.accent);
            }
        }
        for piece in hilt.pieces.iter().filter(|p| !p.turned) {
            if let Some(part) = catalog.get(&piece.part) {
                self.choices[at(part.header.kind)] = Choice {
                    part: part.id.clone(),
                    main: finish_id(&piece.main),
                    accent: finish_id(&piece.accent),
                };
            }
        }
        self.settle(catalog);
    }

    /// Keeps the picked sections among those the hilt has.
    fn settle(&mut self, catalog: &Catalog) {
        if !self.part_sections(catalog).contains(&self.section) {
            self.section = Kind::Emitter;
        }
        if !self
            .target
            .is_none_or(|t| self.sections(catalog).contains(&t))
        {
            self.target = None;
        }
    }

    fn choice(&self, kind: Kind) -> &Choice {
        &self.choices[at(kind)]
    }

    /// The part picked for a section.
    pub fn part<'a>(&self, catalog: &'a Catalog, kind: Kind) -> Option<&'a Part> {
        catalog.get(&self.choice(kind).part)
    }

    /// The hilt's sections from its blade down.
    pub fn sections(&self, catalog: &Catalog) -> Vec<Kind> {
        let mut out = vec![Kind::Emitter, Kind::Shroud];
        if !self.double {
            out.push(Kind::Pommel);
        } else if self.connector && self.takes_connector(catalog) {
            out.push(Kind::Connector);
        }
        out
    }

    /// The sections there is more than one part for.
    pub fn part_sections(&self, catalog: &Catalog) -> Vec<Kind> {
        let mut out = self.sections(catalog);
        out.retain(|k| *k == Kind::Emitter || catalog.of_kind(*k).nth(1).is_some());
        out
    }

    /// Whether the hilt has two shrouds, which a connector can go between.
    pub fn takes_connector(&self, catalog: &Catalog) -> bool {
        self.double && !self.one_shroud(catalog)
    }

    /// Whether the shroud joins at both ends, so a double-bladed hilt has no
    /// connector.
    fn one_shroud(&self, catalog: &Catalog) -> bool {
        self.part(catalog, Kind::Shroud)
            .is_some_and(|p| p.both_ends)
    }

    /// The section picked on this tab: `None` for the whole hilt.
    pub fn section(&self) -> Option<Kind> {
        match self.tab {
            Tab::Parts => Some(self.section),
            Tab::Materials => self.target,
            Tab::Blade => None,
        }
    }

    /// The place of the picked section's part among those of its kind, and
    /// how many there are.
    pub fn place(&self, catalog: &Catalog) -> (usize, usize) {
        let id = &self.choice(self.section).part;
        let of = || catalog.of_kind(self.section);
        (
            of().position(|p| p.id == *id).unwrap_or(0),
            of().count().max(1),
        )
    }

    /// The part `by` places after the picked one.
    fn beside<'a>(&self, catalog: &'a Catalog, by: i32) -> Option<&'a Part> {
        let (now, count) = self.place(catalog);
        catalog.of_kind(self.section).nth(turned(now, by, count))
    }

    /// The material on the picked section and area, by its place in
    /// [`FINISHES`]. `None` when the whole hilt has more than one.
    pub fn finish(&self, catalog: &Catalog) -> Option<usize> {
        let of = |kind| {
            let choice = self.choice(kind);
            if self.accents {
                choice.accent
            } else {
                choice.main
            }
        };
        let targets = self.targets(catalog);
        let first = of(*targets.first()?);
        targets
            .iter()
            .all(|t| of(*t) == first)
            .then(|| FINISHES.iter().position(|f| f.id == first))?
    }

    /// The place of the picked blade colour in [`Catalog::colours`].
    pub fn colour_place(&self, catalog: &Catalog) -> Option<usize> {
        let picked = self.colour?;
        catalog.colours.iter().position(|c| *c == picked)
    }

    /// The place of what is picked for `look` in its list, and how many there
    /// are. The first place, 0, is for none picked.
    pub fn look_place(&self, catalog: &Catalog, look: Look) -> (usize, usize) {
        let of = |list: &[Effect], picked: Option<&Effect>| {
            let at = list.iter().position(|e| Some(e) == picked);
            (at.map_or(0, |i| i + 1), list.len() + 1)
        };
        match look {
            Look::Colour => (
                self.colour_place(catalog).map_or(0, |i| i + 1),
                catalog.colours.len() + 1,
            ),
            Look::Effect => of(BLADES, self.effect),
            Look::Tuning => of(TUNINGS, self.tuning),
        }
    }

    fn targets(&self, catalog: &Catalog) -> Vec<Kind> {
        self.target
            .map_or_else(|| self.sections(catalog), |t| vec![t])
    }

    pub fn act(&mut self, catalog: &Catalog, act: Act) {
        match act {
            Act::Tab(tab) => {
                // The blade is what that tab is for.
                self.lit |= tab == Tab::Blade;
                self.tab = tab;
            }
            Act::TurnTab(by) => {
                let now = Tab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0);
                self.act(catalog, Act::Tab(Tab::ALL[turned(now, by, Tab::ALL.len())]));
            }
            Act::Section(kind) => match (self.tab, kind) {
                (Tab::Parts, Some(kind)) => self.section = kind,
                (Tab::Materials, kind) => self.target = kind,
                _ => {}
            },
            Act::TurnSection(by) => match self.tab {
                Tab::Parts => {
                    let of = self.part_sections(catalog);
                    let now = of.iter().position(|k| *k == self.section).unwrap_or(0);
                    self.section = of[turned(now, by, of.len())];
                }
                Tab::Materials => {
                    let mut of = vec![None];
                    of.extend(self.sections(catalog).into_iter().map(Some));
                    let now = of.iter().position(|k| *k == self.target).unwrap_or(0);
                    self.target = of[turned(now, by, of.len())];
                }
                Tab::Blade => {
                    let now = Look::ALL.iter().position(|l| *l == self.look).unwrap_or(0);
                    self.look = Look::ALL[turned(now, by, Look::ALL.len())];
                }
            },
            Act::TurnPart(by) => {
                if let Some(part) = self.beside(catalog, by) {
                    self.choices[at(self.section)].part = part.id.clone();
                }
            }
            Act::Accents(on) => self.accents = on,
            Act::Finish(i) => {
                let Some(finish) = FINISHES.get(i) else {
                    return;
                };
                for kind in self.targets(catalog) {
                    let choice = &mut self.choices[at(kind)];
                    if self.accents {
                        choice.accent = finish.id;
                    } else {
                        choice.main = finish.id;
                    }
                }
            }
            Act::TurnFinish(by) => {
                // From a mix, the first of the section's own.
                let now = self.finish(catalog).map(|i| turned(i, by, FINISHES.len()));
                self.act(catalog, Act::Finish(now.unwrap_or(0)));
            }
            Act::Double(on) => self.double = on,
            // Its key does nothing on a hilt that has no place for one.
            Act::Connector => self.connector ^= self.takes_connector(catalog),
            Act::Blade => self.lit = !self.lit,
            Act::Colour(i) => {
                self.colour = i.and_then(|i| catalog.colours.get(i).copied());
                self.lit = true;
            }
            Act::Look(look) => self.look = look,
            Act::TurnLook(by) => {
                let (now, count) = self.look_place(catalog, self.look);
                // None picked is the first in the ring.
                let to = turned(now, by, count).checked_sub(1);
                match self.look {
                    Look::Colour => {
                        self.colour = to.and_then(|i| catalog.colours.get(i).copied());
                    }
                    Look::Effect => self.effect = to.and_then(|i| BLADES.get(i)),
                    Look::Tuning => self.tuning = to.and_then(|i| TUNINGS.get(i)),
                }
                self.lit = true;
            }
            Act::LookRow(by) => {
                let (now, count) = self.look_place(catalog, Look::Colour);
                let to = in_rows(now, by, count).checked_sub(1);
                self.colour = to.and_then(|i| catalog.colours.get(i).copied());
                self.lit = true;
            }
            Act::Random(seed) => {
                if let Some(hilt) = catalog.random(seed, self.double) {
                    // Only the parts and their materials are random.
                    let hilt = Hilt {
                        size: self.size,
                        blade: self.colour,
                        effect: self.effect,
                        tuning: self.tuning,
                        ..hilt
                    };
                    let connector = self.connector;
                    self.take(catalog, &hilt);
                    self.connector = connector;
                }
            }
        }
        self.settle(catalog);
    }

    /// The hilt as it is on the workbench.
    pub fn hilt(&self, catalog: &Catalog) -> Hilt {
        let id = |kind| self.choice(kind).part.as_str();
        let (emitter, shroud) = (id(Kind::Emitter), id(Kind::Shroud));
        let mut hilt = if self.double {
            let connector = (!self.one_shroud(catalog)).then(|| id(Kind::Connector));
            Hilt::double(emitter, shroud, connector)
        } else {
            Hilt::single(emitter, shroud, id(Kind::Pommel))
        };
        let sections = self.sections(catalog);
        hilt.pieces.retain(|p| {
            let kind = catalog.get(&p.part).map(|p| p.header.kind);
            kind.is_none_or(|k| sections.contains(&k))
        });
        hilt.size = self.size;
        hilt.blade = self.colour;
        (hilt.effect, hilt.tuning) = (self.effect, self.tuning);
        for piece in &mut hilt.pieces {
            if let Some(part) = catalog.get(&piece.part) {
                let choice = self.choice(part.header.kind);
                piece.main = choice.main.to_string();
                piece.accent = choice.accent.to_string();
            }
        }
        hilt
    }

    /// What the workbench shows on this tab.
    pub fn show(&self, catalog: &Catalog) -> Result<Show, String> {
        let hilt = self.hilt(catalog);
        let layout = catalog.layout(&hilt)?;
        let kind_of = |p: &Piece| catalog.get(&p.part).map(|p| p.header.kind);
        let mut show = Show {
            pieces: hilt
                .pieces
                .iter()
                .zip(&layout.places)
                .map(|(piece, place)| Shown {
                    piece: piece.clone(),
                    height: place.height,
                    lift: 0.0,
                    size: hilt.size,
                })
                .collect(),
            low: 0.0,
            high: layout.length,
            blades: layout.blades.iter().map(|b| (b.height, b.up)).collect(),
            picked: None,
        };
        if self.tab != Tab::Parts {
            return Ok(show);
        }
        // The upper of a double-bladed hilt's two is the one pulled out.
        let Some(i) = hilt
            .pieces
            .iter()
            .rposition(|p| kind_of(p) == Some(self.section))
        else {
            return Ok(show);
        };
        let long = |p: &Part| p.header.length * hilt.size;
        let length = self.part(catalog, self.section).map_or(0.0, long);
        // With nothing below it, it needs no room there.
        let below = if i == 0 { 0.0 } else { GAP };
        let above = if i + 1 == show.pieces.len() { 0.0 } else { GAP };
        let start = show.pieces[i].height + below;
        for (n, shown) in show.pieces.iter_mut().enumerate() {
            if n >= i {
                shown.height += below;
            }
            if n > i {
                shown.height += above;
            }
        }
        show.high += below + above;
        for (height, up) in &mut show.blades {
            if *up {
                *height += below + above;
            }
        }
        show.picked = Some((start, start + length));
        let (_, count) = self.place(catalog);
        // Of two parts the other is shown once.
        let sides: &[(i32, f32)] = match count {
            0 | 1 => &[],
            2 => &[(1, -LIFT)],
            _ => &[(-1, LIFT), (1, -LIFT)],
        };
        for (by, lift) in sides {
            let Some(part) = self.beside(catalog, *by) else {
                continue;
            };
            let mut piece = show.pieces[i].piece.clone();
            piece.part = part.id.clone();
            let size = hilt.size * SMALLER;
            show.pieces.push(Shown {
                piece,
                height: start + (length - long(part) * SMALLER) / 2.0,
                lift: *lift,
                size,
            });
        }
        Ok(show)
    }
}

/// How far the picked part stands from the rest of the hilt, and how far
/// above and below it the parts on either side of it in the list are.
const GAP: f32 = 0.03;
pub const LIFT: f32 = 0.062;
/// Those two are drawn a little smaller.
const SMALLER: f32 = 0.75;

/// One part on show, in metres.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub piece: Piece,
    /// Its own origin's height up the hilt.
    pub height: f32,
    /// How far it is above the hilt's line on the screen.
    pub lift: f32,
    pub size: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Show {
    pub pieces: Vec<Shown>,
    /// From where to where the hilt reaches.
    pub low: f32,
    pub high: f32,
    /// Where each blade starts, and whether it points up.
    pub blades: Vec<(f32, bool)>,
    /// From where to where the picked part reaches.
    pub picked: Option<(f32, f32)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blade::COLOURS;
    use crate::glb::sample;

    fn catalog(name: &str) -> (std::path::PathBuf, Catalog) {
        let dir = std::env::temp_dir().join(format!("saber_bench_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (id, kind, length) in [
            ("a_emitter", Kind::Emitter, 0.08),
            ("b_emitter", Kind::Emitter, 0.09),
            ("c_emitter", Kind::Emitter, 0.10),
            ("a_shroud", Kind::Shroud, 0.12),
            ("b_shroud", Kind::Shroud, 0.13),
            ("a_pommel", Kind::Pommel, 0.03),
            ("b_pommel", Kind::Pommel, 0.04),
        ] {
            std::fs::write(dir.join(format!("{id}.glb")), sample(kind.name(), length)).unwrap();
        }
        std::fs::write(dir.join("parts.txt"), "both-ends b_shroud\n").unwrap();
        let catalog = Catalog::read([&dir]);
        assert_eq!(catalog.problems, Vec::<String>::new());
        (dir, catalog)
    }

    #[test]
    fn parts_turn_in_a_ring_and_sections_with_one_part_are_passed_over() {
        let (dir, c) = catalog("ring");
        let mut b = Bench::new(&c).unwrap();
        assert_eq!(
            b.part_sections(&c),
            [Kind::Emitter, Kind::Shroud, Kind::Pommel]
        );
        assert_eq!(b.place(&c), (0, 3));
        b.act(&c, Act::TurnPart(-1));
        assert_eq!(b.part(&c, Kind::Emitter).unwrap().id, "c_emitter");
        b.act(&c, Act::TurnPart(1));
        assert_eq!(b.place(&c), (0, 3));
        b.act(&c, Act::TurnSection(1));
        assert_eq!(b.section(), Some(Kind::Shroud));
        b.act(&c, Act::TurnSection(-2));
        assert_eq!(b.section(), Some(Kind::Pommel));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_hilt_goes_on_the_bench_and_comes_off_the_same() {
        let (dir, c) = catalog("same");
        for seed in 0..200 {
            for double in [false, true] {
                let mut hilt = c.random(seed, double).unwrap();
                hilt.size = 1.25;
                hilt.blade = COLOURS.get(seed as usize % 13);
                hilt.effect = BLADES.get(seed as usize % (BLADES.len() + 1));
                hilt.tuning = TUNINGS.get(seed as usize % (TUNINGS.len() + 1));
                let b = Bench::with(&c, &hilt).unwrap();
                assert_eq!(b.hilt(&c), hilt, "seed {seed}");
                assert!(c.layout(&b.hilt(&c)).is_ok());
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_part_or_no_parts_at_all() {
        let (dir, c) = catalog("missing");
        let hilt = Hilt::single("gone", "b_shroud", "b_pommel");
        let b = Bench::with(&c, &hilt).unwrap();
        assert_eq!(b.part(&c, Kind::Emitter).unwrap().id, "a_emitter");
        assert_eq!(b.part(&c, Kind::Pommel).unwrap().id, "b_pommel");
        // A connector it did not have gets the hilt's materials.
        let mut b = Bench::with(&c, &hilt.finished("black", "brass")).unwrap();
        b.act(&c, Act::Double(true));
        assert!(b.hilt(&c).pieces.iter().all(|p| p.main == "black"));
        assert!(Bench::new(&Catalog::read::<&str>([])).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn materials_go_on_one_section_or_on_all() {
        let (dir, c) = catalog("materials");
        let mut b = Bench::new(&c).unwrap();
        b.act(&c, Act::Tab(Tab::Materials));
        b.act(&c, Act::Finish(3));
        assert!(b.hilt(&c).pieces.iter().all(|p| p.main == "black"));
        assert!(b.hilt(&c).pieces.iter().all(|p| p.accent == "gold"));
        b.act(&c, Act::TurnSection(1));
        assert_eq!(b.section(), Some(Kind::Emitter));
        b.act(&c, Act::Accents(true));
        b.act(&c, Act::TurnFinish(1));
        assert_eq!(b.finish(&c), Some(6));
        b.act(&c, Act::Section(None));
        assert_eq!(b.finish(&c), None, "the accents are mixed");
        b.act(&c, Act::Accents(false));
        assert_eq!(b.finish(&c), Some(3));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn blade_colours_turn_in_a_ring_with_the_sabers_own() {
        let (dir, c) = catalog("colours");
        let mut b = Bench::new(&c).unwrap();
        assert_eq!(b.hilt(&c).blade, None);
        b.act(&c, Act::TurnLook(-1));
        assert_eq!(b.colour_place(&c), Some(COLOURS.len() - 1));
        assert!(b.lit, "a picked colour is shown");
        b.act(&c, Act::TurnLook(1));
        assert_eq!(b.colour_place(&c), None);
        b.act(&c, Act::TurnLook(1));
        b.act(&c, Act::Random(4));
        assert_eq!(b.hilt(&c).blade, COLOURS.first());
        b.act(&c, Act::Colour(None));
        assert_eq!(b.hilt(&c).blade, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_colours_of_the_installs_crystals_are_picked_from() {
        let (dir, mut c) = catalog("crystals");
        let old = Hilt {
            blade: crate::blade::find("green"),
            ..c.random(3, false).unwrap()
        };
        let mut b = Bench::with(&c, &old).unwrap();
        let red = crate::blade::offer("RED", "Red", [1.0, 0.0, 0.0], false);
        let glare = crate::blade::offer("BENCH_GLARE", "Glare", [1.0, 0.5, 0.0], true);
        let green = crate::blade::find("green").unwrap();
        c.colours = vec![red, glare, green].into();
        // What is on the bench stays when the list grows.
        assert_eq!(b.colour_place(&c), Some(2));
        assert_eq!(b.look_place(&c, Look::Colour), (3, 4));
        b.act(&c, Act::TurnLook(-1));
        assert_eq!(b.hilt(&c).blade, Some(glare));
        assert_eq!(b.hilt(&c).blade.unwrap().id, "hue-bench_glare");
        // A picked colour the list does not have counts as none in it, and
        // stays on the hilt.
        c.colours = vec![red].into();
        assert_eq!(b.colour_place(&c), None);
        assert_eq!(b.hilt(&c).blade, Some(glare));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn up_and_down_stay_in_the_column_of_a_colour() {
        // Three rows of four places, the last with two.
        assert_eq!(in_rows(1, 4, 10), 5);
        assert_eq!(in_rows(5, 4, 10), 9);
        assert_eq!(in_rows(7, 4, 10), 9);
        assert_eq!(in_rows(9, 4, 10), 9);
        assert_eq!(in_rows(9, -4, 10), 5);
        assert_eq!(in_rows(2, -4, 10), 2);
        assert_eq!(in_rows(0, 4, 1), 0);
    }

    #[test]
    fn effects_and_tunings_turn_in_rings_of_their_own() {
        let (dir, c) = catalog("effects");
        let mut b = Bench::new(&c).unwrap();
        b.act(&c, Act::Tab(Tab::Blade));
        b.act(&c, Act::TurnSection(1));
        assert_eq!(b.look, Look::Effect);
        assert_eq!(b.look_place(&c, b.look), (0, BLADES.len() + 1));
        b.act(&c, Act::TurnLook(2));
        b.act(&c, Act::Look(Look::Tuning));
        b.act(&c, Act::TurnLook(-1));
        // Another hilt keeps the blade as it is.
        b.act(&c, Act::Random(4));
        let hilt = b.hilt(&c);
        assert_eq!(hilt.effect, BLADES.get(1));
        assert_eq!(hilt.tuning, TUNINGS.last());
        assert_eq!(hilt.blade, None);
        b.act(&c, Act::TurnLook(1));
        assert_eq!(b.hilt(&c).tuning, None);
        b.act(&c, Act::TurnSection(1));
        assert_eq!(b.look, Look::Colour);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn two_shrouds_join_without_a_connector() {
        let (dir, c) = catalog("direct");
        let mut b = Bench::new(&c).unwrap();
        assert!(!b.takes_connector(&c), "a single-bladed hilt has none");
        b.act(&c, Act::Connector);
        assert!(b.connector, "its key does nothing there");
        b.act(&c, Act::Double(true));
        let with = c.layout(&b.hilt(&c)).unwrap();
        b.act(&c, Act::Tab(Tab::Materials));
        b.act(&c, Act::Section(Some(Kind::Connector)));
        b.act(&c, Act::Connector);
        assert_eq!(b.section(), None, "the picked section is gone");
        let hilt = b.hilt(&c);
        let parts: Vec<_> = hilt.pieces.iter().map(|p| (&*p.part, p.turned)).collect();
        let (e, s) = ("a_emitter", "a_shroud");
        assert_eq!(parts, [(e, true), (s, true), (s, false), (e, false)]);
        let without = c.layout(&hilt).unwrap();
        assert_eq!(without.blades.len(), 2);
        assert!((with.length - without.length - 0.0406).abs() < 1e-6);
        // It stays out on a saved hilt and on a random one.
        let mut b = Bench::with(&c, &hilt).unwrap();
        assert_eq!(b.hilt(&c), hilt);
        for seed in 0..20 {
            b.act(&c, Act::Random(seed));
            assert!(!b.connector && !b.sections(&c).contains(&Kind::Connector));
        }
        b.act(&c, Act::Connector);
        assert!(b.connector);
        // A shroud that joins at both ends has no place for one.
        b.act(&c, Act::Tab(Tab::Parts));
        b.act(&c, Act::Section(Some(Kind::Shroud)));
        while b.part(&c, Kind::Shroud).unwrap().id != "b_shroud" {
            b.act(&c, Act::TurnPart(1));
        }
        assert!(!b.takes_connector(&c));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_double_bladed_hilt_and_back_keeps_the_pommel() {
        let (dir, c) = catalog("double");
        let mut b = Bench::new(&c).unwrap();
        b.act(&c, Act::Section(Some(Kind::Pommel)));
        b.act(&c, Act::TurnPart(1));
        let single = b.hilt(&c);
        b.act(&c, Act::Double(true));
        assert_eq!(b.section(), Some(Kind::Emitter), "it has no pommel");
        assert!(b.sections(&c).contains(&Kind::Connector));
        assert_eq!(b.show(&c).unwrap().blades.len(), 2);
        // The second shroud joins at both ends.
        b.act(&c, Act::Section(Some(Kind::Shroud)));
        b.act(&c, Act::TurnPart(1));
        assert!(!b.sections(&c).contains(&Kind::Connector));
        b.act(&c, Act::TurnPart(1));
        b.act(&c, Act::Double(false));
        assert_eq!(b.hilt(&c), single);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_picked_part_is_pulled_out_between_its_neighbours() {
        let (dir, c) = catalog("show");
        let mut b = Bench::new(&c).unwrap();
        let whole = c.layout(&b.hilt(&c)).unwrap().length;
        let show = b.show(&c).unwrap();
        // Three parts, and the emitters before and after.
        assert_eq!(show.pieces.len(), 5);
        assert!((show.high - whole - GAP).abs() < 1e-6);
        let (low, high) = show.picked.unwrap();
        assert!((high - show.high).abs() < 1e-6 && (high - low - 0.08).abs() < 1e-6);
        assert_eq!(show.blades, [(show.high, true)]);
        assert!(show.pieces[3].lift > 0.0 && show.pieces[4].lift < 0.0);
        // A middle part has room on both sides, and of two parts only the
        // other one is beside it.
        b.act(&c, Act::Section(Some(Kind::Shroud)));
        let show = b.show(&c).unwrap();
        assert_eq!(show.pieces.len(), 4);
        assert!((show.high - whole - 2.0 * GAP).abs() < 1e-6);
        b.act(&c, Act::Tab(Tab::Materials));
        let show = b.show(&c).unwrap();
        assert_eq!((show.pieces.len(), show.picked), (3, None));
        assert!(!b.lit);
        b.act(&c, Act::TurnTab(1));
        assert!(b.lit, "the blade tab lights it");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
