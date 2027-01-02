//! The workbench window's inside. The three tabs stand on a panel with the
//! hilt's sections and the picture of the hilt. Below the panel are the part or
//! the materials picked, and the hints, which are buttons too. While the
//! equipped lightsaber is shown the window has only its picture and what can be
//! done with it.

use bevy::prelude::*;
use bevy::ui_render::prelude::MaterialNode;
use input::PadButton as P;
use saber_parts::bench::{Act, Bench, Look, Tab};
use saber_parts::finish::{FINISHES, Finish};
use saber_parts::hands::{Hands, Side};

use super::ui_theme as theme;
use super::{BenchRoot, Page, Press, SaberBench, Viewport};
use crate::flash::retail_ui::{
    self, CAN_PAY, CANNOT_PAY, HEADING, Part, RetailControl, RetailFollows, RetailPart, SIZE_BODY,
    TEXT, widgets,
};
use crate::flash::wardrobe_ui::{colour_button, picked_glow};
use crate::menu_focus::Axis;
use crate::menu_focus::symbols::{self, Family, Symbol};

type Parent<'a> = ChildSpawnerCommands<'a>;

const fn button(button: P) -> Symbol {
    Symbol::Button(button)
}

const TRIGGERS: [Symbol; 2] = [button(P::LeftTrigger), button(P::RightTrigger)];

/// How many blade colours a row has. The one of the saber's own crystal is
/// the first of them all.
pub(super) const IN_ROW: usize = 27;
/// The size of a colour's button and the space between two, in the units the
/// inside is laid out in. A row is then 1,156 of the 1,192 there are.
pub(super) const COLOUR: [f32; 2] = [38.0, 40.0];
pub(super) const COLOUR_GAP: f32 = 5.0;

/// The space between the window's edge and what is in it, on every side.
pub(super) const MARGIN: f32 = 16.0;
/// The space between the window's rows.
const ROW_GAP: f32 = 12.0;
/// The space between two things of one group, such as the buttons of a choice.
const GAP: f32 = 8.0;
/// The space between two groups in one row.
const GROUP_GAP: f32 = 16.0;
/// The height of the tabs, and the size of their text.
const TAB: [f32; 2] = [36.0, 17.0];
/// The height of the row of hints. It is that of the button that is there at
/// times, so nothing moves when the button comes and goes.
const FOOTER: f32 = 24.0;
/// The size of the text of the small choices. Their buttons are twice as high.
const CHOICE: f32 = 12.0;

pub(super) fn spawn_root(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            BenchRoot,
            Node {
                position_type: PositionType::Absolute,
                flex_direction: FlexDirection::Column,
                // Room for the edge of the panel inside.
                padding: UiRect::all(Val::Px(2.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            GlobalZIndex(20),
            Visibility::Hidden,
        ))
        .id()
}

/// A material's colour as its swatch shows it: the middle of a metal's
/// swatch is its highlight.
fn swatch(finish: &Finish) -> [Color; 2] {
    let [r, g, b] = finish.colour;
    let light = |c: f32| {
        if finish.metal {
            c * 2.6 + 0.10
        } else {
            c * 1.25
        }
    };
    [
        Color::linear_rgb(r, g, b),
        Color::linear_rgb(light(r).min(1.0), light(g).min(1.0), light(b).min(1.0)),
    ]
}

fn title(word: &str) -> String {
    let mut letters = word.chars();
    letters
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(letters).collect())
}

fn look_name(look: Look) -> &'static str {
    match look {
        Look::Colour => "Color",
        Look::Effect => "Effect",
        Look::Tuning => "Tuning",
    }
}

/// Everything one drawing of the window shows.
pub(super) struct View<'a> {
    pub state: &'a SaberBench,
    /// Whose buttons the hints show.
    pub family: Family,
    pub scale: f32,
    pub font: Option<Handle<Font>>,
    pub bold: Option<Handle<Font>>,
}

impl View<'_> {
    pub fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let s = self.state;
        if let Some(b) = self.bench() {
            s.hands.as_ref().map(Hands::side).hash(&mut h);
            (b.look, Look::ALL.map(|l| b.look_place(&s.catalog, l))).hash(&mut h);
            (b.tab, b.double, b.accents, b.lit, b.section()).hash(&mut h);
            (b.colour_place(&s.catalog), b.connector).hash(&mut h);
            b.colour.map(|c| c.name).hash(&mut h);
            (b.place(&s.catalog), b.finish(&s.catalog)).hash(&mut h);
            b.sections(&s.catalog).hash(&mut h);
        }
        (s.pad, self.family, s.carried).hash(&mut h);
        (&s.said, &s.stage.problem).hash(&mut h);
        (s.equipped, s.worn().is_ok(), s.catalog.colours.len()).hash(&mut h);
        s.colours.known().is_some().hash(&mut h);
        (self.can_restore(), s.unsaved()).hash(&mut h);
        s.stage.picture.as_ref().map(Handle::id).hash(&mut h);
        s.grid.image().map(Handle::id).hash(&mut h);
        s.stage.frame().map(|f| f.map(f32::to_bits)).hash(&mut h);
        let fonts = (self.font.is_some(), self.bold.is_some());
        (self.scale.to_bits(), fonts).hash(&mut h);
        h.finish().max(1)
    }

    /// The hilt that is shown.
    fn bench(&self) -> Option<&Bench> {
        self.state.hands.as_ref().map(Hands::bench)
    }

    fn can_restore(&self) -> bool {
        let s = self.state;
        let hands = s.hands.as_ref();
        hands.is_some_and(|h| h.can_restore(s.saved.as_ref()))
    }

    fn px(&self, n: f32) -> Val {
        Val::Px(n * self.scale)
    }

    fn text(&self, to: &mut Parent, text: impl Into<String>, size: f32, tone: Color) {
        to.spawn((
            Text::new(text),
            theme::text_font(self.font.as_ref(), size * self.scale),
            TextColor(tone),
        ));
    }

    /// A text that matters less.
    fn aside(&self, to: &mut Parent, text: impl Into<String>, size: f32) {
        self.text(to, text, size, TEXT.with_alpha(0.6));
    }

    /// SWTOR's controls with their text in this size. Their art shrinks and
    /// grows with the text.
    fn style(&self, size: f32) -> retail_ui::Style {
        let scale = self.scale * size / SIZE_BODY;
        retail_ui::Style::new(scale, self.font.clone(), self.bold.clone())
    }

    fn row(&self, gap: f32) -> Node {
        Node {
            align_items: AlignItems::Center,
            column_gap: self.px(gap),
            flex_shrink: 0.0,
            ..default()
        }
    }

    /// A row that keeps its middle in the middle, with two equal sides. A side
    /// that needs more room than that takes it, so nothing covers anything else.
    /// The groups have the same space between them as the things in them.
    fn thirds(&self, to: &mut Parent, gap: f32, parts: [&dyn Fn(&mut Parent); 3]) {
        let side = || {
            GridTrack::minmax(
                MinTrackSizingFunction::MaxContent,
                MaxTrackSizingFunction::Fraction(1.0),
            )
        };
        let middle = GridTrack::minmax(
            MinTrackSizingFunction::MinContent,
            MaxTrackSizingFunction::MaxContent,
        );
        to.spawn(Node {
            display: Display::Grid,
            grid_template_columns: vec![side(), middle, side()],
            column_gap: self.px(gap),
            width: Val::Percent(100.0),
            min_height: self.px(FOOTER),
            align_items: AlignItems::Center,
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|row| {
            let sides = [
                JustifyContent::FlexStart,
                JustifyContent::Center,
                JustifyContent::FlexEnd,
            ];
            for (part, justify_content) in parts.into_iter().zip(sides) {
                row.spawn(Node {
                    justify_content,
                    ..self.row(gap)
                })
                .with_children(|c| part(c));
            }
        });
    }

    /// The tab of one of the three pages. It has no lower edge of its own, so
    /// it has to stand on the panel of the page.
    fn tab(&self, to: &mut Parent, label: &str, press: Press, on: bool) {
        let [tall, size] = TAB;
        let node = Node {
            height: self.px(tall),
            ..self.fitted(size)
        };
        let state = RetailControl::selected(on);
        widgets::tab(to, &self.style(size), node, Part::TabTop, label, state).insert(press);
    }

    /// One of several choices that change no page. The chosen one has a gold
    /// rim, like the part that is picked.
    fn choice(&self, to: &mut Parent, label: &str, press: Press, on: bool) {
        let (style, node) = (self.style(CHOICE), self.fitted(CHOICE));
        let state = RetailControl::selected(on);
        widgets::button(to, &style, node, Part::ButtonPlain, label, state).insert(press);
    }

    /// Things that belong together, at the same distance from each other.
    fn group(&self, to: &mut Parent, inside: impl FnOnce(&mut Parent)) {
        to.spawn(self.row(GAP)).with_children(inside);
    }

    /// Something that is on or off.
    fn toggle(&self, to: &mut Parent, label: &str, press: Press, on: bool) {
        let node = Node {
            padding: UiRect::ZERO,
            ..self.fitted(13.0)
        };
        let state = RetailControl::selected(on);
        widgets::checkbox(to, &self.style(13.0), node, label, state).insert(press);
    }

    fn button(&self, to: &mut Parent, label: &str, press: Press, on: bool, size: f32) {
        let state = RetailControl::selected(on);
        let part = Part::ButtonNotched;
        widgets::button(to, &self.style(size), self.fitted(size), part, label, state).insert(press);
    }

    /// The place of a control that is as wide as its text.
    fn fitted(&self, size: f32) -> Node {
        Node {
            height: self.px(size * 2.0),
            padding: UiRect::horizontal(self.px(size)),
            flex_shrink: 0.0,
            ..default()
        }
    }

    /// A key, or the buttons of the gamepad, beside what they do.
    fn hint(
        &self,
        to: &mut Parent,
        (key, pad): (&str, &[Symbol]),
        label: &str,
        press: Option<Press>,
    ) {
        let mut made = to.spawn(self.row(6.0));
        if let Some(press) = press {
            // The key beside the words lights up under the pointer.
            made.insert((Button, press, RetailControl::default()));
        }
        made.with_children(|h| {
            if self.state.pad {
                let font = self.bold.as_ref().or(self.font.as_ref());
                for symbol in pad {
                    symbols::draw(h, self.family, *symbol, 20.0 * self.scale, font);
                }
            } else {
                self.key_cap(h, key);
            }
            if !label.is_empty() {
                self.text(h, label, 13.0, TEXT);
            }
        });
    }

    /// A key in the rim of SWTOR's small square button.
    fn key_cap(&self, to: &mut Parent, key: &str) {
        const TALL: f32 = 20.0;
        let scale = self.scale * TALL / Part::ButtonIcon.natural_size().y;
        to.spawn((
            Node {
                height: self.px(TALL),
                min_width: self.px(TALL),
                padding: UiRect::horizontal(self.px(6.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            RetailPart::new(Part::ButtonIcon, scale),
            RetailControl::default(),
            RetailFollows,
            BackgroundColor(theme::PILL_BG),
        ))
        .with_children(|k| self.text(k, key, 12.0, TEXT));
    }

    pub fn draw(&self, root: &mut Parent) {
        root.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(self.px(MARGIN)),
                row_gap: self.px(ROW_GAP),
                ..default()
            },
            RetailPart::new(Part::ContentFrame, self.scale),
            BackgroundColor(theme::PANEL_BG),
        ))
        .with_children(|to| {
            if self.bench().is_none() {
                self.text(
                    to,
                    "There are not enough parts. \
                     A hilt needs an emitter, a shroud and a pommel.",
                    16.0,
                    TEXT,
                );
                return;
            }
            // The tabs and the panel under them have no space between them.
            to.spawn(Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                ..default()
            })
            .with_children(|to| {
                self.tabs(to);
                self.page(to);
            });
            if self.state.equipped {
                self.equipped(to);
            } else {
                self.picked(to);
            }
            self.line(to);
            self.hints(to);
        });
    }

    fn tabs(&self, to: &mut Parent) {
        let Some(bench) = self.bench() else {
            return;
        };
        let side = self.state.hands.as_ref().map_or(Side::Both, Hands::side);
        self.thirds(
            to,
            GAP,
            [
                &|left| {
                    for to in Side::ALL {
                        let name = match to {
                            Side::Both => "Both Hands",
                            Side::Main => "Main Hand",
                            Side::Off => "Off Hand",
                        };
                        self.choice(left, name, Press::Hand(to), side == to);
                    }
                    self.hint(
                        left,
                        ("H", &[button(P::RightStick)]),
                        "",
                        Some(Press::TurnHand(1)),
                    );
                },
                &|mid| {
                    self.hint(
                        mid,
                        ("Q", &[button(P::LeftBumper)]),
                        "",
                        Some(Press::Bench(Act::TurnTab(-1))),
                    );
                    for tab in Tab::ALL {
                        let name = match tab {
                            Tab::Parts => "PARTS",
                            Tab::Materials => "MATERIALS",
                            Tab::Blade => "BLADE",
                        };
                        let press = Press::Bench(Act::Tab(tab));
                        let on = bench.tab == tab && !self.state.equipped;
                        self.tab(mid, name, press, on);
                    }
                    self.hint(
                        mid,
                        ("E", &[button(P::RightBumper)]),
                        "",
                        Some(Press::Bench(Act::TurnTab(1))),
                    );
                },
                &|end| {
                    let equipped = self.state.equipped;
                    end.spawn(self.row(GROUP_GAP)).with_children(|end| {
                        self.group(end, |own| {
                            self.hint(own, ("V", &[button(P::Select)]), "", Some(Press::Equipped));
                            self.toggle(own, "Equipped", Press::Equipped, equipped);
                        });
                        // No off hand holds a double-bladed saber.
                        if side == Side::Off || equipped {
                            return;
                        }
                        self.group(end, |blades| {
                            for (name, double) in
                                [("Single-Bladed", false), ("Double-Bladed", true)]
                            {
                                let press = Press::Bench(Act::Double(double));
                                self.choice(blades, name, press, bench.double == double);
                            }
                        });
                    });
                },
            ],
        );
    }

    /// The panel of the page that is open. The tabs stand on its upper edge. The
    /// hilt's sections are at its top, and the picture of the hilt is below
    /// them. Its frame is a node of its own around the picture, so that nothing
    /// of it lies over the hilt.
    fn page(&self, to: &mut Parent) {
        to.spawn((
            Page,
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(self.px(3.0)),
                ..default()
            },
            RetailPart::new(Part::ContentFrame, self.scale),
            BackgroundColor(theme::INPUT_BG),
        ))
        .with_children(|page| {
            if !self.state.equipped {
                self.sections(page);
                self.line(page);
            }
            self.hilt(page);
        });
    }

    /// A thin line from one side to the other.
    fn line(&self, to: &mut Parent) {
        let node = Node {
            width: Val::Percent(100.0),
            height: self.px(1.0),
            flex_shrink: 0.0,
            ..default()
        };
        widgets::divider(to, &self.style(SIZE_BODY), node, Part::DividerFade);
    }

    fn sections(&self, to: &mut Parent) {
        let Some(bench) = self.bench() else {
            return;
        };
        let catalog = &self.state.catalog;
        let mut of = Vec::new();
        match bench.tab {
            Tab::Parts => of.extend(bench.part_sections(catalog).into_iter().map(Some)),
            Tab::Materials => {
                of.push(None);
                of.extend(bench.sections(catalog).into_iter().map(Some));
            }
            Tab::Blade => {}
        }
        to.spawn(Node {
            justify_content: JustifyContent::Center,
            padding: UiRect::vertical(self.px(GAP)),
            ..self.row(GROUP_GAP)
        })
        .with_children(|row| {
            self.group(row, |row| {
                if bench.tab == Tab::Blade {
                    for look in Look::ALL {
                        let press = Press::Bench(Act::Look(look));
                        self.choice(row, look_name(look), press, bench.look == look);
                    }
                }
                for kind in of {
                    let name = kind.map_or_else(|| "Whole Hilt".into(), |k| title(k.name()));
                    let press = Press::Bench(Act::Section(kind));
                    self.choice(row, &name, press, bench.section() == kind);
                }
            });
            if bench.tab == Tab::Parts && bench.takes_connector(catalog) {
                let press = Press::Bench(Act::Connector);
                self.toggle(row, "Connector", press, bench.connector);
            }
        });
    }

    /// The picture of the hilt, and over it the frame around the part picked
    /// and the arrows to the parts beside it.
    fn hilt(&self, to: &mut Parent) {
        let inside = Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_height: Val::Px(0.0),
            overflow: Overflow::clip(),
            ..default()
        };
        to.spawn((Viewport, inside)).with_children(|v| {
            self.grid(v);
            self.hilt_picture(v);
        });
    }

    /// The grid. It is the first thing in the display area, so that the hilt,
    /// the gold frame and the arrows lie over it. The picture of the hilt is
    /// clear around the hilt, and the grid shows there.
    fn grid(&self, v: &mut Parent) {
        let Some(image) = self.state.grid.image() else {
            return;
        };
        v.spawn((
            ImageNode::new(image.clone()).with_mode(NodeImageMode::Stretch),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
        ));
    }

    fn hilt_picture(&self, v: &mut Parent) {
        let stage = &self.state.stage;
        if self.state.equipped
            && let Err(why) = self.state.worn()
        {
            v.spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            })
            .with_children(|c| self.text(c, why, 18.0, TEXT));
            return;
        }
        let Some(picture) = &stage.picture else {
            return;
        };
        v.spawn((
            MaterialNode(picture.clone()),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
        ));
        let Some([left, top, right, bottom]) = stage.frame() else {
            return;
        };
        let within = |top: f32, bottom: f32| Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(left * 100.0),
            width: Val::Percent((right - left) * 100.0),
            top: Val::Percent(top * 100.0),
            height: Val::Percent((bottom - top) * 100.0),
            justify_content: JustifyContent::Center,
            border: UiRect::all(Val::Px(2.0)),
            border_radius: theme::radius(theme::RADIUS_LG),
            ..default()
        };
        // SWTOR has no gold frame that stretches, so this is a plain line.
        v.spawn((within(top, bottom), BorderColor::all(HEADING)));
        // The parts beside it are buttons, each with an arrow at its
        // outer edge.
        for (by, from, to, align) in [
            (-1, 0.02, top - 0.01, AlignItems::FlexStart),
            (1, bottom + 0.01, 0.98, AlignItems::FlexEnd),
        ] {
            v.spawn((
                Button,
                Press::Bench(Act::TurnPart(by)),
                RetailControl::default(),
                Node {
                    align_items: align,
                    border: UiRect::ZERO,
                    ..within(from, to)
                },
            ))
            .with_children(|b| {
                // The arrow lights up with the whole place under the pointer.
                const SIDE: f32 = 22.0;
                let glyph = Part::Glyph(if by < 0 { "arrow_up" } else { "arrow_down" });
                let scale = self.scale * SIDE / Part::ButtonIcon.natural_size().x;
                b.spawn((
                    Node {
                        width: self.px(SIDE),
                        height: self.px(SIDE),
                        margin: UiRect::all(self.px(5.0)),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        flex_shrink: 0.0,
                        ..default()
                    },
                    RetailPart::new(Part::ButtonIcon, scale),
                    RetailControl::default(),
                    RetailFollows,
                    BackgroundColor(theme::PILL_BG),
                ))
                .with_child((
                    Node {
                        width: Val::Px(glyph.natural_size().x * scale),
                        height: Val::Px(glyph.natural_size().y * scale),
                        ..default()
                    },
                    RetailPart::new(glyph, scale),
                ));
            });
        }
    }

    /// The equipped lightsaber's own colour, and the button that turns it on.
    fn equipped(&self, to: &mut Parent) {
        let (Some(bench), Ok(saber)) = (self.bench(), self.state.worn()) else {
            return;
        };
        let hue = saber.blade().and_then(|fx| fx.hue_name.as_deref());
        let colours = &self.state.catalog.colours;
        let colour = colours
            .iter()
            .find(|c| hue.is_some_and(|hue| c.hue.eq_ignore_ascii_case(hue)));
        let off_hand = self.state.off_hand();
        to.spawn(Node {
            justify_content: JustifyContent::SpaceBetween,
            min_height: self.px(68.0),
            ..self.row(GROUP_GAP)
        })
        .with_children(|row| {
            row.spawn(Node {
                flex_direction: FlexDirection::Column,
                // The name stays where it is without a line under it.
                align_self: AlignSelf::FlexStart,
                ..default()
            })
            .with_children(|c| {
                let hand = if off_hand { "Off Hand" } else { "Main Hand" };
                self.text(c, hand, 14.0, TEXT);
                self.text(c, "Equipped Lightsaber", 30.0, HEADING);
                let under = colour.map_or_else(String::new, |c| format!("Blade Color: {}", c.name));
                self.aside(c, under, 12.0);
            });
            self.blade_button(row, bench.lit);
        });
    }

    fn blade_button(&self, to: &mut Parent, lit: bool) {
        let name = if lit { "Turn Off" } else { "Turn On" };
        self.button(to, name, Press::Bench(Act::Blade), lit, 15.0);
    }

    /// What is picked, by name, and for the materials the row to pick from.
    fn picked(&self, to: &mut Parent) {
        let Some(bench) = self.bench() else {
            return;
        };
        let catalog = &self.state.catalog;
        let (small, large, under) = match bench.tab {
            Tab::Parts => {
                let kind = bench.section().unwrap_or(saber_parts::Kind::Emitter);
                let (at, count) = bench.place(catalog);
                let part = bench.part(catalog, kind);
                (
                    format!("{} {} of {count}", title(kind.name()), at + 1),
                    part.map_or_else(String::new, |p| p.name.clone()),
                    part.and_then(|p| p.credit.author.as_ref())
                        .map_or_else(String::new, |by| format!("Made by {by}")),
                )
            }
            Tab::Materials => (
                if bench.accents { "Accents" } else { "Main" }.to_string(),
                bench
                    .finish(catalog)
                    .map_or("Mixed", |i| FINISHES[i].name)
                    .to_string(),
                String::new(),
            ),
            Tab::Blade if bench.look != Look::Colour => {
                let (at, count) = bench.look_place(catalog, bench.look);
                let effect = bench.look == Look::Effect;
                let (picked, none, about) = if effect {
                    let none = "The blade of the lightsaber you carry";
                    (bench.effect, "From Lightsaber", none)
                } else {
                    (bench.tuning, "None", "Nothing around the blade")
                };
                (
                    format!("{} {} of {count}", look_name(bench.look), at + 1),
                    picked.map_or(none, |e| e.name).to_string(),
                    picked.map_or(about, |_| "").to_string(),
                )
            }
            Tab::Blade => (
                "Blade Color".to_string(),
                bench.colour.map_or("From Crystal", |c| c.name).to_string(),
                if bench.colour.is_none() {
                    "The color of the crystal in your lightsaber"
                } else {
                    ""
                }
                .to_string(),
            ),
        };
        to.spawn(Node {
            justify_content: JustifyContent::SpaceBetween,
            min_height: self.px(68.0),
            ..self.row(GROUP_GAP)
        })
        .with_children(|row| {
            row.spawn(Node {
                flex_direction: FlexDirection::Column,
                // The name stays where it is without a line under it.
                align_self: AlignSelf::FlexStart,
                ..default()
            })
            .with_children(|c| {
                self.text(c, small, 14.0, TEXT);
                self.text(c, large, 30.0, HEADING);
                self.aside(c, under, 12.0);
            });
            // What changes the pick is together at the right.
            row.spawn(self.row(GROUP_GAP))
                .with_children(|row| match bench.tab {
                    Tab::Parts => {}
                    Tab::Materials => {
                        self.group(row, |r| {
                            for (name, accents) in [("Main", false), ("Accents", true)] {
                                let press = Press::Bench(Act::Accents(accents));
                                self.choice(r, name, press, bench.accents == accents);
                            }
                        });
                        let of = FINISHES.iter().map(swatch);
                        self.swatches(row, of, bench.finish(catalog), Act::Finish);
                    }
                    Tab::Blade => {
                        if bench.look != Look::Colour {
                            self.group(row, |r| {
                                for (name, by) in [("Previous", -1), ("Next", 1)] {
                                    let press = Press::Bench(Act::TurnLook(by));
                                    self.button(r, name, press, false, 15.0);
                                }
                            });
                        }
                        self.blade_button(row, bench.lit);
                    }
                });
        });
        if bench.tab == Tab::Blade && bench.look == Look::Colour {
            self.colours(to, bench);
        }
    }

    /// The blade's colours in rows, after the one of the saber's own crystal.
    /// Each has a crystal's icon, and under it how its blade looks from the
    /// edge of the glow to the middle, because many colours share an icon.
    fn colours(&self, to: &mut Parent, bench: &Bench) {
        let state = self.state;
        let own = bench.colour.is_none();
        let picked = bench.colour_place(&state.catalog);
        let places: Vec<Option<usize>> = std::iter::once(None)
            .chain((0..state.catalog.colours.len()).map(Some))
            .collect();
        to.spawn(Node {
            flex_direction: FlexDirection::Column,
            align_self: AlignSelf::Center,
            row_gap: self.px(COLOUR_GAP),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|rows| {
            for of_row in places.chunks(IN_ROW) {
                rows.spawn(self.row(COLOUR_GAP)).with_children(|row| {
                    for place in of_row {
                        let on = place.map_or(own, |i| picked == Some(i));
                        self.colour(row, *place, on);
                    }
                });
            }
        });
    }

    /// The button of one blade colour, or of the crystal in the saber.
    fn colour(&self, to: &mut Parent, place: Option<usize>, on: bool) {
        let [wide, tall] = COLOUR;
        to.spawn((
            colour_button(wide * self.scale, on),
            Press::Bench(Act::Colour(place)),
            Node {
                width: self.px(wide),
                height: self.px(tall),
                padding: UiRect::all(self.px(4.0)),
                ..default()
            },
        ))
        .with_children(|b| {
            // The colour is cut off inside the rim.
            b.spawn(Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(self.px(3.0)),
                overflow: Overflow::clip(),
                ..default()
            })
            .with_children(|b| self.crystal(b, place));
            if on {
                b.spawn(picked_glow(wide * self.scale));
            }
        });
    }

    /// The crystal's icon and its blade, or the word for the saber's own.
    fn crystal(&self, b: &mut Parent, place: Option<usize>) {
        let colours = &self.state.colours;
        let known = place.and_then(|i| Some((i, *self.state.catalog.colours.get(i)?)));
        let Some((i, colour)) = known else {
            self.text(b, "Own", 13.0, TEXT);
            return;
        };
        let part = |height: f32| Node {
            width: Val::Percent(100.0),
            height: Val::Percent(height),
            ..default()
        };
        let blade = colours
            .strip(i, colour)
            .map(|[r, g, b]| Color::linear_rgb(r, g, b));
        let strip = LinearGradient::to_right(
            blade
                .into_iter()
                .chain(blade.into_iter().rev())
                .map(ColorStop::auto)
                .collect(),
        );
        match colours.icon(i) {
            Some(icon) => {
                let square = Node {
                    height: Val::Percent(80.0),
                    aspect_ratio: Some(1.0),
                    ..default()
                };
                b.spawn((ImageNode::new(icon.clone()), square));
                b.spawn((part(20.0), BackgroundGradient::from(strip)));
            }
            None => {
                b.spawn((part(100.0), BackgroundGradient::from(strip)));
            }
        }
    }

    /// A row of square buttons, each in the colour of its edge and its middle.
    fn swatches(
        &self,
        to: &mut Parent,
        of: impl Iterator<Item = [Color; 2]>,
        picked: Option<usize>,
        act: impl Fn(usize) -> Act,
    ) {
        to.spawn(self.row(GAP)).with_children(|row| {
            for (i, [edge, middle]) in of.enumerate() {
                let on = picked == Some(i);
                row.spawn((
                    colour_button(42.0 * self.scale, on),
                    Press::Bench(act(i)),
                    Node {
                        width: self.px(42.0),
                        height: self.px(42.0),
                        padding: UiRect::all(self.px(4.0)),
                        ..default()
                    },
                ))
                .with_children(|b| {
                    b.spawn((
                        Node {
                            flex_grow: 1.0,
                            border_radius: BorderRadius::all(self.px(5.0)),
                            ..default()
                        },
                        BackgroundGradient::from(LinearGradient::to_bottom_right(vec![
                            ColorStop::percent(edge, 15.0),
                            ColorStop::percent(middle, 45.0),
                            ColorStop::percent(edge, 80.0),
                        ])),
                    ));
                    if on {
                        b.spawn(picked_glow(42.0 * self.scale));
                    }
                });
            }
        });
    }

    /// What the player should know: a problem, whether it is saved, or that
    /// this hilt does not go on what they carry.
    fn note(&self) -> (String, Color) {
        let s = self.state;
        if s.equipped {
            // Its message is in the place of the picture.
            return (String::new(), TEXT);
        }
        if let Some(e) = &s.stage.problem {
            return (format!("This hilt cannot be shown: {e}"), CANNOT_PAY);
        }
        if let Some(Err(e)) = &s.said {
            return (e.clone(), CANNOT_PAY);
        }
        let double = self.bench().is_some_and(|b| b.double);
        let off = s.hands.as_ref().is_some_and(|h| h.side() == Side::Off);
        let (needs, fits) = if off {
            ("a saber in your off hand", s.carried.off == 1)
        } else if double {
            ("a double-bladed saber", s.carried.main == 2)
        } else {
            ("a single-bladed saber", s.carried.main == 1)
        };
        if let Some(Ok(done)) = s.said {
            // The hilt is saved either way, but only seen on what it fits.
            let words = if fits || !self.can_restore() {
                done.to_string()
            } else {
                format!("{done}. You need {needs} equipped to see it")
            };
            return (words, CAN_PAY);
        }
        if !fits {
            return (format!("This needs {needs}"), TEXT);
        }
        let saved = if s.unsaved() {
            "Not saved yet"
        } else {
            "Saved"
        };
        (saved.to_string(), TEXT)
    }

    fn hints(&self, to: &mut Parent) {
        let Some(bench) = self.bench() else {
            return;
        };
        let equipped = self.state.equipped;
        self.thirds(
            to,
            GROUP_GAP,
            [
                &|left| match bench.tab {
                    _ if equipped => {
                        if self.state.worn().is_ok() {
                            self.hint(left, ("Drag", &[Symbol::RightStick]), "Turn", None);
                        }
                    }
                    Tab::Parts => {
                        self.hint(
                            left,
                            ("Up/Down", &[Symbol::DPad(Some(Axis::Down))]),
                            "Part",
                            None,
                        );
                        self.hint(left, ("Left/Right", &TRIGGERS), "Section", None);
                        let state = &self.state;
                        if bench.takes_connector(&state.catalog) {
                            let press = Press::Bench(Act::Connector);
                            self.hint(
                                left,
                                ("C", &[button(P::LeftStick)]),
                                "Connector",
                                Some(press),
                            );
                        }
                    }
                    Tab::Materials => {
                        self.hint(
                            left,
                            ("Left/Right", &[Symbol::DPad(Some(Axis::Across))]),
                            "Material",
                            None,
                        );
                        self.hint(left, ("Z/X", &TRIGGERS), "Section", None);
                    }
                    Tab::Blade => {
                        let (keys, along) = if bench.look == Look::Colour {
                            ("Arrows", None)
                        } else {
                            ("Left/Right", Some(Axis::Across))
                        };
                        let keys = (keys, &[Symbol::DPad(along)][..]);
                        self.hint(left, keys, look_name(bench.look), None);
                        self.hint(left, ("Z/X", &TRIGGERS), "Section", None);
                        self.hint(left, ("Drag", &[Symbol::RightStick]), "Turn", None);
                    }
                },
                &|mid| {
                    let (words, tone) = self.note();
                    self.text(mid, words, 13.0, tone);
                },
                &|right| {
                    if equipped {
                        self.hint(
                            right,
                            ("V", &[button(P::Select)]),
                            "Your Hilt",
                            Some(Press::Equipped),
                        );
                        if self.state.worn().is_ok() {
                            let blade = Press::Bench(Act::Blade);
                            self.hint(right, ("B", &[button(P::North)]), "Blade", Some(blade));
                        }
                        self.hint(
                            right,
                            ("Esc", &[button(P::East)]),
                            "Close",
                            Some(Press::Close),
                        );
                        return;
                    }
                    if self.can_restore() {
                        self.button(
                            right,
                            "Use the Game's Hilt",
                            Press::Restore,
                            false,
                            FOOTER / 2.0,
                        );
                    }
                    self.hint(
                        right,
                        ("B", &[button(P::North)]),
                        "Blade",
                        Some(Press::Bench(Act::Blade)),
                    );
                    self.hint(
                        right,
                        ("R", &[button(P::West)]),
                        "Random",
                        Some(Press::Random),
                    );
                    self.hint(right, ("F", &[button(P::South)]), "Save", Some(Press::Save));
                    self.hint(
                        right,
                        ("Esc", &[button(P::East)]),
                        "Close",
                        Some(Press::Close),
                    );
                },
            ],
        );
    }
}
