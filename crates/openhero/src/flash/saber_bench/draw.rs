//! The workbench window's inside, in plain Bevy UI: the tabs, the hilt's
//! sections, the picture of the hilt, the part or the materials picked, and
//! the hints, which are buttons too. While the equipped lightsaber is shown
//! the window has only its picture and what can be done with it.

use bevy::prelude::*;
use bevy::ui_render::prelude::MaterialNode;
use input::PadButton as P;
use saber_parts::bench::{Act, Bench, Look, Tab};
use saber_parts::finish::{FINISHES, Finish};
use saber_parts::hands::{Hands, Side};

use super::ui_theme::{self as theme, ButtonKind};
use super::{BenchRoot, Press, SaberBench, Viewport};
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

pub(super) fn spawn_root(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            BenchRoot,
            Node {
                position_type: PositionType::Absolute,
                flex_direction: FlexDirection::Column,
                border_radius: theme::radius(theme::RADIUS_SM),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(theme::PANEL_BG),
            theme::panel_gradient(),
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
            column_gap: self.px(8.0),
            width: Val::Percent(100.0),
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

    fn pill(&self, to: &mut Parent, label: &str, press: Press, on: bool, size: f32) {
        let (bg, border, tone) = theme::pill_colors(on);
        let (border, tone) = if on {
            (theme::BORDER_GOLD, theme::TEXT_HEADER_GOLD)
        } else {
            (border, tone)
        };
        to.spawn((
            Button,
            press,
            Node {
                padding: UiRect::axes(self.px(size), self.px(size * 0.4)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: theme::radius(theme::RADIUS_MD),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ))
        .with_children(|b| self.text(b, label, size, tone));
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
            made.insert((Button, press));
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
                self.text(h, label, 13.0, theme::TEXT_COUNT);
            }
        });
    }

    fn key_cap(&self, to: &mut Parent, key: &str) {
        let (bg, border, _) = theme::button_colors(ButtonKind::Secondary, true);
        to.spawn((
            Node {
                padding: UiRect::axes(self.px(6.0), self.px(2.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: theme::radius(theme::RADIUS_SM),
                ..default()
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ))
        .with_children(|k| self.text(k, key, 12.0, theme::TEXT_PRIMARY));
    }

    pub fn draw(&self, root: &mut Parent) {
        root.spawn(Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(self.px(16.0)),
            row_gap: self.px(10.0),
            ..default()
        })
        .with_children(|to| {
            if self.bench().is_none() {
                self.text(
                    to,
                    "There are not enough parts. \
                     A hilt needs an emitter, a shroud and a pommel.",
                    16.0,
                    theme::TEXT_PRIMARY,
                );
                return;
            }
            self.tabs(to);
            if self.state.equipped {
                self.hilt(to);
                self.equipped(to);
            } else {
                self.sections(to);
                self.hilt(to);
                self.picked(to);
            }
            to.spawn(theme::divider_node());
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
            8.0,
            [
                &|left| {
                    for to in Side::ALL {
                        let name = match to {
                            Side::Both => "Both Hands",
                            Side::Main => "Main Hand",
                            Side::Off => "Off Hand",
                        };
                        self.pill(left, name, Press::Hand(to), side == to, 13.0);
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
                        self.pill(mid, name, press, on, 17.0);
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
                    self.hint(end, ("V", &[button(P::Select)]), "", Some(Press::Equipped));
                    self.pill(end, "Equipped", Press::Equipped, equipped, 13.0);
                    // No off hand holds a double-bladed saber.
                    if side == Side::Off || equipped {
                        return;
                    }
                    for (name, double) in [("Single-Bladed", false), ("Double-Bladed", true)] {
                        let press = Press::Bench(Act::Double(double));
                        self.pill(end, name, press, bench.double == double, 13.0);
                    }
                },
            ],
        );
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
            // The hilt stays where it is on a tab without sections.
            min_height: self.px(27.0),
            ..self.row(8.0)
        })
        .with_children(|row| {
            if bench.tab == Tab::Blade {
                for look in Look::ALL {
                    let press = Press::Bench(Act::Look(look));
                    self.pill(row, look_name(look), press, bench.look == look, 13.0);
                }
            }
            for kind in of {
                let name = kind.map_or_else(|| "Whole Hilt".into(), |k| title(k.name()));
                let press = Press::Bench(Act::Section(kind));
                self.pill(row, &name, press, bench.section() == kind, 13.0);
            }
            if bench.tab == Tab::Parts && bench.takes_connector(catalog) {
                let on = bench.connector;
                let name = if on {
                    "Connector: On"
                } else {
                    "Connector: Off"
                };
                self.pill(row, name, Press::Bench(Act::Connector), on, 13.0);
            }
        });
    }

    /// The picture of the hilt, and over it the frame around the part picked
    /// and the arrows to the parts beside it.
    fn hilt(&self, to: &mut Parent) {
        let stage = &self.state.stage;
        to.spawn((
            Viewport,
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_height: Val::Px(0.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: theme::radius(theme::RADIUS_MD),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(theme::PANEL_BG),
            theme::tile_backdrop_gradient(),
            BorderColor::all(theme::BORDER_SUBTLE),
        ))
        .with_children(|v| {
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
                .with_children(|c| self.text(c, why, 18.0, theme::TEXT_PRIMARY));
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
            v.spawn((within(top, bottom), BorderColor::all(theme::BORDER_GOLD)));
            // The parts beside it are buttons, each with an arrow at its
            // outer edge.
            for (by, from, to, align) in [
                (-1, 0.02, top - 0.01, AlignItems::FlexStart),
                (1, bottom + 0.01, 0.98, AlignItems::FlexEnd),
            ] {
                v.spawn((
                    Button,
                    Press::Bench(Act::TurnPart(by)),
                    Node {
                        align_items: align,
                        border: UiRect::ZERO,
                        ..within(from, to)
                    },
                ))
                .with_children(|b| {
                    // A square's corner, turned to point up or down.
                    b.spawn((
                        Node {
                            width: self.px(11.0),
                            height: self.px(11.0),
                            margin: UiRect::all(self.px(3.0)),
                            border: UiRect {
                                left: Val::Px(2.0),
                                top: Val::Px(2.0),
                                ..default()
                            },
                            ..default()
                        },
                        BorderColor::all(theme::TEXT_HEADER_GOLD),
                        UiTransform::from_rotation(Rot2::degrees(if by < 0 {
                            45.0
                        } else {
                            225.0
                        })),
                    ));
                });
            }
        });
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
            min_height: self.px(78.0),
            ..self.row(20.0)
        })
        .with_children(|row| {
            row.spawn(Node {
                flex_direction: FlexDirection::Column,
                ..default()
            })
            .with_children(|c| {
                let hand = if off_hand { "Off Hand" } else { "Main Hand" };
                self.text(c, hand, 14.0, theme::TEXT_COUNT);
                self.text(c, "Equipped Lightsaber", 30.0, theme::TEXT_HEADER_GOLD);
                let under = colour.map_or_else(String::new, |c| format!("Blade Color: {}", c.name));
                self.text(c, under, 12.0, theme::TEXT_MUTED);
            });
            self.blade_button(row, bench.lit);
        });
    }

    fn blade_button(&self, to: &mut Parent, lit: bool) {
        let name = if lit { "Turn Off" } else { "Turn On" };
        self.pill(to, name, Press::Bench(Act::Blade), lit, 15.0);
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
            min_height: self.px(78.0),
            ..self.row(20.0)
        })
        .with_children(|row| {
            row.spawn(Node {
                flex_direction: FlexDirection::Column,
                ..default()
            })
            .with_children(|c| {
                self.text(c, small, 14.0, theme::TEXT_COUNT);
                self.text(c, large, 30.0, theme::TEXT_HEADER_GOLD);
                self.text(c, under, 12.0, theme::TEXT_MUTED);
            });
            match bench.tab {
                Tab::Parts => {}
                Tab::Materials => {
                    row.spawn(self.row(8.0)).with_children(|r| {
                        for (name, accents) in [("Main", false), ("Accents", true)] {
                            let press = Press::Bench(Act::Accents(accents));
                            self.pill(r, name, press, bench.accents == accents, 14.0);
                        }
                    });
                    let of = FINISHES.iter().map(swatch);
                    self.swatches(row, of, bench.finish(catalog), Act::Finish);
                }
                Tab::Blade => {
                    if bench.look != Look::Colour {
                        row.spawn(self.row(8.0)).with_children(|r| {
                            for (name, by) in [("Previous", -1), ("Next", 1)] {
                                let press = Press::Bench(Act::TurnLook(by));
                                self.pill(r, name, press, false, 15.0);
                            }
                        });
                    }
                    self.blade_button(row, bench.lit);
                }
            }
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
        let mut made = to.spawn((
            Button,
            Press::Bench(Act::Colour(place)),
            Node {
                width: self.px(wide),
                height: self.px(tall),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(if on { 2.0 } else { 1.0 })),
                border_radius: theme::radius(theme::RADIUS_SM),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(theme::PANEL_BG),
            BorderColor::all(if on {
                theme::TEXT_HEADER_GOLD
            } else {
                theme::BORDER_PANEL
            }),
        ));
        if on {
            made.insert(theme::gold_glow());
        }
        made.with_children(|b| {
            let colours = &self.state.colours;
            let known = place.and_then(|i| Some((i, *self.state.catalog.colours.get(i)?)));
            let Some((i, colour)) = known else {
                self.text(b, "Own", 13.0, theme::TEXT_PRIMARY);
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
        });
    }

    /// A row of round buttons, each in the colour of its edge and its middle.
    fn swatches(
        &self,
        to: &mut Parent,
        of: impl Iterator<Item = [Color; 2]>,
        picked: Option<usize>,
        act: impl Fn(usize) -> Act,
    ) {
        to.spawn(self.row(9.0)).with_children(|row| {
            for (i, [edge, middle]) in of.enumerate() {
                let on = picked == Some(i);
                let mut made = row.spawn((
                    Button,
                    Press::Bench(act(i)),
                    Node {
                        width: self.px(42.0),
                        height: self.px(42.0),
                        border: UiRect::all(Val::Px(if on { 3.0 } else { 1.0 })),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    BackgroundGradient::from(LinearGradient::to_bottom_right(vec![
                        ColorStop::percent(edge, 15.0),
                        ColorStop::percent(middle, 45.0),
                        ColorStop::percent(edge, 80.0),
                    ])),
                    BorderColor::all(if on {
                        theme::TEXT_HEADER_GOLD
                    } else {
                        theme::BORDER_PANEL
                    }),
                ));
                if on {
                    made.insert(theme::gold_glow());
                }
            }
        });
    }

    /// What the player should know: a problem, whether it is saved, or that
    /// this hilt does not go on what they carry.
    fn note(&self) -> (String, Color) {
        let s = self.state;
        if s.equipped {
            // Its message is in the place of the picture.
            return (String::new(), theme::TEXT_COUNT);
        }
        if let Some(e) = &s.stage.problem {
            return (
                format!("This hilt cannot be shown: {e}"),
                theme::TEXT_DANGER,
            );
        }
        if let Some(Err(e)) = &s.said {
            return (e.clone(), theme::TEXT_DANGER);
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
            return (words, theme::TEXT_SUCCESS);
        }
        if !fits {
            return (format!("This needs {needs}"), theme::TEXT_COUNT);
        }
        let saved = if s.unsaved() {
            "Not saved yet"
        } else {
            "Saved"
        };
        (saved.to_string(), theme::TEXT_COUNT)
    }

    fn hints(&self, to: &mut Parent) {
        let Some(bench) = self.bench() else {
            return;
        };
        let equipped = self.state.equipped;
        self.thirds(
            to,
            14.0,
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
                    self.text(mid, words, 14.0, tone);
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
                        self.pill(right, "Use the Game's Hilt", Press::Restore, false, 12.0);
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
