//! Draws the character sheet and the inventory window with the shared theme.
//! Every place is in design units ([`super::layout`]); only small icons are
//! SWTOR's own art.

use bevy::prelude::*;
use bevy::text::LetterSpacing;
use bevy::ui::widget::ImageNode;
use flash_hud::ext::companion::CompanionHudState;
use flash_hud::panels::ItemEntry;

use super::super::Slot;
use super::super::alignment::Standing;
use super::super::inventory_ui::PlayerInventory;
use super::super::kit::{Left, Middle, Paint, Parent, Right, Tip};
use super::super::outfitter::{OUTFIT_TO_GEAR, Outfits};
use super::super::ui_theme::{self, ButtonKind};
use super::data::{self, Detail};
use super::focus;
use super::layout as at;
use super::{Action, Edge, Floating, List, SheetRoot, SheetState, Side, Tab, Typing, Wheel};
use crate::charselect::{LoadoutState, MAX_LOADOUT_SLOTS, OPEN_LOADOUT_SLOTS};
use crate::menu_focus::symbols::{self, Role};
use crate::menu_focus::{Axis, MenuList, MenuTarget, TargetId};
use crate::portrait::VirtualRoomState;
use crate::taxi::credits_text;

const WELL: Color = Color::srgba(0.004, 0.012, 0.026, 0.92);
const SLOT_EDGE: Color = Color::srgba(0.12, 0.38, 0.50, 0.55);
const FAINT: Color = Color::srgba(0.42, 0.62, 0.74, 0.30);
const GREEN: Color = Color::srgb(0.28, 0.92, 0.36);
const LIGHT_SIDE: Color = Color::srgb(0.15, 0.50, 0.95);
const DARK_SIDE: Color = Color::srgb(0.88, 0.16, 0.18);
const DIM: f32 = 0.45;

/// Everything one drawing of the window shows.
pub(super) struct View<'a> {
    pub state: &'a mut SheetState,
    /// The numbers on the left, and what they were worked out from.
    pub sheet: &'a flash_hud::panels::CharacterSheetInfo,
    pub inputs: Option<&'a super::super::char_stats::Inputs>,
    pub money: &'a [flash_hud::panels::CurrencyEntry],
    pub mission_items: &'a [ItemEntry],
    pub inventory: &'a PlayerInventory,
    pub outfits: &'a Outfits,
    pub bar: &'a [Slot],
    pub room: Option<&'a VirtualRoomState>,
    pub credits: i64,
    pub cost: i64,
    pub level: u32,
    pub name: &'a str,
    pub style: &'static str,
    pub discipline: &'static str,
    pub class: &'static str,
    /// The character uses the Force, not weapons and tech.
    pub force: bool,
    pub empire: bool,
    pub standing: Option<(Standing, i64, i64)>,
    pub loadouts: LoadoutState,
    pub companion: CompanionHudState,
    /// A vendor is open, so a right click sells what is in the bag.
    pub vendor: bool,
    /// The gamepad has the pointer, so a tooltip names no mouse button.
    pub pad: bool,
    pub paint: Paint,
}

impl std::ops::Deref for View<'_> {
    type Target = Paint;

    fn deref(&self) -> &Paint {
        &self.paint
    }
}

pub(super) fn spawn_root(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            SheetRoot,
            // Between the parts too, a click stays in the window.
            Action::Block,
            Node {
                position_type: PositionType::Absolute,
                overflow: Overflow::clip(),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                ..default()
            },
            // No fill: the frame's blue shows between the tabs and the cards.
            GlobalZIndex(20),
            Visibility::Hidden,
        ))
        .id()
}

pub(super) fn place_ghost(node: &mut Node, mouse: Vec2, scale: f32) {
    let half = at::SLOT * scale * 0.5;
    (node.left, node.top) = (Val::Px(mouse.x - half), Val::Px(mouse.y - half));
}

/// The picture of an empty equipment slot.
fn empty_slot(slot: u8) -> &'static str {
    match slot {
        1 => "slot_ear",
        2 | 3 => "slot_implant",
        4 => "slot_wrists",
        5 | 6 => "slot_relic",
        9 => "slot_feet",
        10 => "slot_legs",
        11 => "slot_waist",
        12 => "slot_hands",
        13 => "slot_chest",
        14 => "slot_head",
        15 => "slot_tactical",
        _ => "",
    }
}

fn role_sprite(role: i64) -> &'static str {
    match role {
        2 => "role.heal",
        3 => "role.tank",
        _ => "role.damage",
    }
}

/// Feeds what is written to a hasher.
struct Hashed(std::collections::hash_map::DefaultHasher);

impl std::fmt::Write for Hashed {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        std::hash::Hasher::write(&mut self.0, s.as_bytes());
        Ok(())
    }
}

impl View<'_> {
    /// A number that changes with anything the window draws.
    pub(super) fn fingerprint(&self) -> u64 {
        use std::fmt::Write;
        let mut h = Hashed(Default::default());
        let s = &*self.state;
        let mut first: Vec<_> = s
            .first
            .iter()
            .map(|(l, n)| (format!("{l:?}"), *n))
            .collect();
        first.sort();
        let _ = write!(
            h,
            "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{}{}{}",
            s.which,
            s.tab,
            s.side,
            s.ability_list,
            s.sort_menu,
            s.details,
            s.typing,
            s.text,
            s.search,
            s.loadout
        );
        let _ = write!(h, "{first:?}{:?}", s.styles.as_ref().map(|x| &x.0));
        let i = self.inventory;
        let _ = write!(
            h,
            "{:?}{:?}{}{}{}{}",
            i.equipped,
            i.bag,
            i.bag_capacity,
            i.hide_helmet,
            i.unify_colors,
            i.dark_side_corruption
        );
        let o = self.outfits;
        let _ = write!(h, "{}{}{:?}{:?}", o.unlocked, o.active, o.list, o.pending);
        let _ = write!(
            h,
            "{:?}{:?}{:?}{:?}",
            self.sheet, self.inputs, self.money, self.mission_items
        );
        if s.tab == Tab::Styles {
            for slot in self.bar {
                let _ = write!(h, "{}{}", slot.id, slot.ability.level);
            }
        }
        let _ = write!(
            h,
            "{} {} {} {}{}{}{:?}{:?}{:?}",
            self.credits,
            self.cost,
            self.level,
            self.name,
            self.style,
            self.discipline,
            self.standing,
            self.loadouts,
            self.companion
        );
        // The names of what the gamepad's buttons do are part of the drawing.
        let _ = write!(h, "{}{}", s.land_side, self.vendor);
        let _ = write!(
            h,
            "{:?}{:?}{}{}",
            self.room.and_then(|r| r.picture.as_ref()).map(Handle::id),
            self.room.map(|r| (r.weapon_drawn, r.width, r.height)),
            self.scale,
            self.font.is_some() && self.bold.is_some()
        );
        std::hash::Hasher::finish(&h.0).max(1)
    }

    /// The icon files the window shows.
    pub(super) fn icons(&self) -> Vec<String> {
        let mut out: Vec<String> = (1..=15).map(|s| empty_slot(s).to_string()).collect();
        let items = self
            .inventory
            .equipped
            .iter()
            .chain(&self.inventory.bag)
            .flatten()
            .chain(self.mission_items);
        out.extend(items.map(|i| i.icon.clone()));
        out.extend(self.money.iter().map(|c| c.icon.clone()));
        if let Some(stamps) = self.outfits.shown_stamps() {
            out.extend(stamps.iter().flatten().map(|s| s.icon.clone()));
        }
        if self.state.tab == Tab::Styles {
            out.extend(self.bar.iter().map(|s| s.ability.icon.clone()));
            if let Some(styles) = self.state.styles() {
                out.extend(styles.abilities.values().map(|a| a.icon.clone()));
            }
        }
        out
    }

    // --- Pieces -------------------------------------------------------------

    /// A heading in spaced capitals over its rule.
    fn heading(&self, to: &mut Parent, x: f32, y: f32, text: &str) {
        to.spawn(Node {
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..self.place(x - 150.0, y - 20.0, 300.0, 40.0)
        })
        .with_children(|b| {
            b.spawn((
                Text::new(text),
                ui_theme::text_font(self.font.as_ref(), 15.0 * self.scale),
                TextColor(ui_theme::TEXT_PRIMARY),
                TextLayout::no_wrap(),
                LetterSpacing::Px(1.4 * self.scale),
            ));
        });
        self.rule(to, x, y + 20.0, 212.0);
    }

    /// One of SWTOR's small pictures, or nothing when the install lacks it.
    fn sprite(&self, to: &mut Parent, name: &str, (x, y, w, h): (f32, f32, f32, f32), alpha: f32) {
        let Some(picture) = self.state.sprites.as_ref().and_then(|s| s.get(name)) else {
            return;
        };
        to.spawn((
            ImageNode::new(picture.clone()).with_color(Color::srgba(1.0, 1.0, 1.0, alpha)),
            self.place(x - w * 0.5, y - h * 0.5, w, h),
        ));
    }

    /// Makes a part that is already there a target of the menu focus.
    fn aim(&self, to: &mut Parent, part: Entity, target: Option<MenuTarget>) {
        if let Some(target) = target {
            to.commands_mut().entity(part).insert(target);
        }
    }

    /// A small square button with a picture, its middle at `x`, `y`.
    fn icon_button(
        &self,
        to: &mut Parent,
        (x, y, side): (f32, f32, f32),
        sprite: &str,
        label: &str,
        action: Action,
        on: bool,
    ) {
        let missing = matches!(action, Action::Missing(_));
        let edge = if on {
            ui_theme::BORDER_ACCENT
        } else if missing {
            ui_theme::BORDER_SUBTLE
        } else {
            ui_theme::BORDER_PANEL
        };
        let mut made = to.spawn((
            action,
            Edge(edge),
            Node {
                border: UiRect::all(Val::Px(1.5)),
                border_radius: ui_theme::radius(4.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..self.place(x - side * 0.5, y - side * 0.5, side, side)
            },
            BackgroundColor(if on { ui_theme::PILL_ACTIVE_BG } else { WELL }),
            BorderColor::all(edge),
        ));
        if let Some(target) = self.icon_target(action) {
            made.insert(target);
        }
        made.with_children(|b| {
            if !label.is_empty() {
                b.spawn((
                    Text::new(label),
                    ui_theme::text_font(self.bold.as_ref(), side * 0.55 * self.scale),
                    TextColor(ui_theme::TEXT_HEADER_CYAN.with_alpha(if missing {
                        DIM
                    } else {
                        1.0
                    })),
                ));
            }
        });
        if !sprite.is_empty() {
            // The eye is wider than high.
            let (w, h) = match sprite {
                "eye" => (side * 0.8, side * 0.5),
                _ => (side * 0.72, side * 0.72),
            };
            self.sprite(to, sprite, (x, y, w, h), if missing { DIM } else { 1.0 });
        }
    }

    fn button(
        &self,
        to: &mut Parent,
        (x, y, w, h): (f32, f32, f32, f32),
        label: &str,
        action: Action,
        kind: ButtonKind,
        on: bool,
    ) {
        let (bg, border, tone) = ui_theme::button_colors(kind, on);
        let mut made = to.spawn((
            if on { action } else { Action::Block },
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(4.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..self.place(x, y, w, h)
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ));
        if on {
            made.insert((Edge(border), ui_theme::button_gradient(kind)));
            if let Some(target) = self.button_target(action) {
                made.insert(target);
            }
        }
        made.with_children(|b| {
            b.spawn((
                Text::new(label),
                ui_theme::text_font(self.font.as_ref(), 14.0 * self.scale),
                TextColor(tone),
                TextLayout::no_wrap(),
                LetterSpacing::Px(0.8 * self.scale),
            ));
        });
    }

    /// A box with a border; what lies under it does not get the mouse.
    fn panel(&self, to: &mut Parent, (x, y, w, h): (f32, f32, f32, f32), action: Action) {
        to.spawn((
            action,
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                ..self.place(x, y, w, h)
            },
            BackgroundColor(ui_theme::CARD_BG),
            ui_theme::card_gradient(),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
    }

    /// A slot with its picture. `ring` is the border's colour, `count` the
    /// number in the corner.
    fn slot(
        &self,
        to: &mut Parent,
        (x, y): (f32, f32),
        icon: &str,
        ring: Color,
        alpha: f32,
        count: Option<u32>,
        action: Action,
    ) -> Entity {
        let mut made = to.spawn((
            action,
            Edge(ring),
            Node {
                border: UiRect::all(self.px(1.6)),
                border_radius: ui_theme::radius(2.0),
                ..self.place(x, y, at::SLOT, at::SLOT)
            },
            BackgroundColor(WELL),
            BorderColor::all(ring),
        ));
        if let Some(target) = self.slot_target(action) {
            made.insert(target);
        }
        made.with_children(|s| {
            if let Some(Some(picture)) = self.state.icons.get(icon) {
                s.spawn((
                    ImageNode::new(picture.clone()).with_color(Color::srgba(1.0, 1.0, 1.0, alpha)),
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                ));
            }
            if let Some(count) = count {
                s.spawn((
                    Text::new(count.to_string()),
                    ui_theme::text_font(self.font.as_ref(), 13.0 * self.scale),
                    TextColor(ui_theme::TEXT_PRIMARY),
                    TextShadow {
                        offset: Vec2::ONE,
                        color: Color::BLACK,
                    },
                    Node {
                        position_type: PositionType::Absolute,
                        right: self.px(3.0),
                        bottom: self.px(1.0),
                        ..default()
                    },
                ));
            }
        });
        made.id()
    }

    fn item_slot(&self, to: &mut Parent, place: (f32, f32), item: &ItemEntry, action: Action) {
        let count = (item.is_consumable || item.stack_count > 1).then_some(item.stack_count.max(1));
        // Red around what the character cannot equip.
        let ring = if self.inventory.unmet(item).is_empty() {
            data::quality_colour(item.quality)
        } else {
            ui_theme::TEXT_DANGER
        };
        self.slot(to, place, &item.icon, ring, 1.0, count, action);
    }

    /// The bar beside a list of `len` rows that shows `rows` of them, and the
    /// part of the window where the wheel turns it.
    fn scroll(
        &self,
        to: &mut Parent,
        list: List,
        (x, y, h): (f32, f32, f32),
        area: (f32, f32, f32, f32),
        len: usize,
        rows: usize,
    ) {
        let last = len.saturating_sub(rows);
        let first = self.state.first(list).min(last);
        to.spawn((
            Wheel(list, last),
            MenuList {
                window: self.window().into(),
                list: list.name().into(),
                axis: Axis::Down,
                before: first > 0,
                after: first < last,
            },
            self.place(area.0, area.1, area.2, area.3),
        ));
        if last == 0 {
            return;
        }
        to.spawn((
            Action::Track(list),
            // The D-pad and the right stick already scroll the list.
            MenuTarget::new(self.window(), TargetId::of("track", list.name())).ignored(),
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::MAX,
                ..self.place(x, y, 12.0, h)
            },
            BackgroundColor(WELL),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ))
        .with_children(|t| {
            let size = rows as f32 / len as f32;
            let first = first as f32 / last as f32;
            t.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: self.px(2.0),
                    width: self.px(6.0),
                    top: Val::Percent(first * (1.0 - size) * 100.0),
                    height: Val::Percent(size * 100.0),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(ui_theme::TEXT_HEADER_CYAN),
            ));
        });
    }

    /// The first row shown of a list of `len` that shows `rows`.
    fn first(&self, list: List, len: usize, rows: usize) -> usize {
        self.state.first(list).min(len.saturating_sub(rows))
    }

    fn input(
        &self,
        to: &mut Parent,
        (x, y, w): (f32, f32, f32),
        text: &str,
        on: bool,
        action: Action,
    ) {
        let (bg, border) = ui_theme::input_colors(on);
        let mut made = to.spawn((
            action,
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                ..self.place(x, y - 12.5, w, 25.0)
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ));
        if let Some(target) = self.target(action) {
            made.insert(target);
        }
        let shown = if on {
            format!("{text}|")
        } else {
            text.to_string()
        };
        self.write(
            to,
            (x + 8.0, y, w - 12.0),
            Left,
            shown,
            13.0,
            ui_theme::TEXT_PRIMARY,
            false,
        );
    }

    fn check(&self, to: &mut Parent, y: f32, lines: &[&str], on: bool, action: Action) {
        let missing = matches!(action, Action::Missing(_));
        let mut made = to.spawn((
            action,
            Edge(ui_theme::BORDER_PANEL),
            Node {
                border: UiRect::all(Val::Px(1.5)),
                border_radius: ui_theme::radius(3.0),
                ..self.place(761.0, y - 10.0, 20.0, 20.0)
            },
            BackgroundColor(WELL),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
        if let Some(target) = self.target(action) {
            made.insert(target);
        }
        made.with_children(|c| {
            if on {
                c.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: self.px(3.5),
                        top: self.px(3.5),
                        width: self.px(10.0),
                        height: self.px(10.0),
                        border_radius: ui_theme::radius(2.0),
                        ..default()
                    },
                    BackgroundColor(ui_theme::TEXT_HEADER_GOLD),
                ));
            }
        });
        let tone = ui_theme::TEXT_PRIMARY.with_alpha(if missing { DIM } else { 1.0 });
        for (i, line) in lines.iter().enumerate() {
            self.text(to, 789.0, y + 19.0 * i as f32, *line, 14.0, tone);
        }
    }

    fn radio(&self, to: &mut Parent, x: f32, y: f32, on: bool, action: Action) {
        to.spawn((
            action,
            Edge(ui_theme::BORDER_ACCENT),
            Node {
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::MAX,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..self.place(x - 10.5, y - 10.5, 21.0, 21.0)
            },
            BackgroundColor(WELL),
            BorderColor::all(ui_theme::BORDER_ACCENT),
        ))
        .with_children(|r| {
            if on {
                r.spawn((
                    Node {
                        width: self.px(10.0),
                        height: self.px(10.0),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                    BackgroundColor(ui_theme::TEXT_COUNT),
                ));
            }
        });
    }

    // --- The windows ----------------------------------------------------------

    pub(super) fn draw(&self, root: &mut Parent) {
        if self.state.which == super::Which::Character {
            self.tabs(root);
            self.card(root, (0.0, 0.0), at::SIDE_LEFT - 10.0);
            match self.state.tab {
                Tab::Gear => self.gear(root),
                Tab::Outfitter => self.outfitter(root),
                Tab::Styles => self.styles(root),
                Tab::Loadouts => self.loadouts(root),
                Tab::Companion => self.companion(root),
            }
        }
        let styles = self.state.which == super::Which::Character && self.state.tab == Tab::Styles;
        // The bag's tabs stand over its card, not on it.
        let top = if styles { 0.0 } else { at::SIDE_TABS };
        self.card(root, (at::SIDE_LEFT, top), at::SIDE_WIDTH);
        if styles {
            self.style_side(root);
        } else {
            self.side(root);
        }
        if self.shows_details() {
            self.details(root);
        }
    }

    fn card(&self, to: &mut Parent, (x, y): (f32, f32), w: f32) {
        to.spawn((
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                ..self.place(x, y, w, at::BODY.y - y)
            },
            BackgroundColor(ui_theme::CARD_BG),
            ui_theme::card_gradient(),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
    }

    fn tab(
        &self,
        to: &mut Parent,
        (x, y, w, h): (f32, f32, f32, f32),
        label: &str,
        action: Action,
        active: bool,
        big: bool,
    ) {
        let (bg, border, tone) = ui_theme::pill_colors(active);
        let off = action == Action::Block;
        let mut made = to.spawn((
            action,
            Interaction::default(),
            bevy::ui::FocusPolicy::Block,
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: if big {
                    BorderRadius::all(Val::Px(ui_theme::RADIUS_MD))
                } else {
                    BorderRadius::top(Val::Px(ui_theme::RADIUS_MD))
                },
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..self.place(x, y, w, h)
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ));
        if active {
            made.insert(ui_theme::pill_active_gradient());
        } else if !off {
            made.insert(Edge(border));
        }
        if let Some(target) = self.target(action) {
            made.insert(target);
        }
        made.with_children(|b| {
            let (font, size) = if big {
                (&self.bold, 18.0)
            } else {
                (&self.font, 14.5)
            };
            b.spawn((
                Text::new(label),
                ui_theme::text_font(font.as_ref().or(self.font.as_ref()), size * self.scale),
                TextColor(if off {
                    tone.with_alpha(DIM * 0.7)
                } else {
                    tone
                }),
                TextLayout::no_wrap(),
                LetterSpacing::Px(if big { 0.0 } else { self.scale }),
            ));
        });
    }

    fn tabs(&self, to: &mut Parent) {
        let has_companion = self.companion.active;
        for (tab, label, x, w) in [
            (Tab::Gear, "GEAR", 8.0, 140.0),
            (Tab::Outfitter, "OUTFITTER", 155.0, 169.0),
            (Tab::Styles, "COMBAT STYLE", 332.0, 215.0),
            (Tab::Loadouts, "LOADOUTS", 554.0, 170.0),
            (Tab::Companion, "COMPANION", 731.0, 190.0),
        ] {
            let action = if tab == Tab::Companion && !has_companion {
                Action::Block
            } else {
                Action::Tab(tab)
            };
            let place = (x, -self.top, w, self.top * at::TAB / at::STRIP);
            self.tab(to, place, label, action, self.state.tab == tab, true);
        }
    }

    /// The emblem, the loadout, the name and the line under it.
    fn header(&self, to: &mut Parent, line: &str) {
        let emblem = if self.empire {
            "emblem.empire"
        } else {
            "emblem.republic"
        };
        self.sprite(to, emblem, (73.0, 80.0, 94.0, 94.0), 0.45);
        let mut x = 138.0;
        if self.state.tab == Tab::Gear {
            self.icon_button(
                to,
                (x, 27.0, 25.0),
                "",
                "T",
                Action::Missing("Titles"),
                false,
            );
            x += 29.0;
        }
        self.icon_button(
            to,
            (x, 27.0, 25.0),
            "loadout",
            "",
            Action::Tab(Tab::Loadouts),
            false,
        );
        let loadout = format!("LOADOUT: {}", self.loadouts.active_loadout);
        self.text(to, x + 18.0, 27.0, loadout, 14.5, ui_theme::TEXT_PRIMARY);
        self.line(to, 110.0, 44.0, 290.0);
        let name = self.name.to_uppercase();
        self.write(
            to,
            (130.0, 69.0, 620.0),
            Left,
            name,
            29.0,
            ui_theme::TEXT_PRIMARY,
            true,
        );
        self.text(to, 131.0, 97.0, line, 14.5, ui_theme::TEXT_COUNT);
        self.line(to, 110.0, 115.0, 290.0);
    }

    fn preview(&self, to: &mut Parent) {
        let [x, y, w, h] = at::PREVIEW;
        let target = MenuTarget::new(self.window(), "preview").no_click();
        to.spawn((
            Action::Preview,
            // The Details list lies over its middle.
            if self.shows_details() {
                target.ignored()
            } else {
                target
            },
            Node {
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                overflow: Overflow::clip(),
                ..self.place(x, y, w, h)
            },
        ))
        .with_children(|v| {
            if let Some(room) = self.room
                && let Some(picture) = &room.picture
            {
                v.spawn((
                    MaterialNode(picture.clone()),
                    Node {
                        height: Val::Percent(100.0),
                        flex_shrink: 0.0,
                        aspect_ratio: Some(room.width as f32 / room.height.max(1) as f32),
                        ..default()
                    },
                ));
            }
        });
    }

    fn preview_buttons(&self, to: &mut Parent) {
        self.panel(to, (350.0, 727.0, 331.0, 62.0), Action::Block);
        let drawn = self.room.is_some_and(|r| r.weapon_drawn);
        for (x, side, sprite, label, action, on) in [
            (381.0, 35.0, "", "P", Action::Missing("Portrait"), false),
            (436.0, 25.0, "minus", "", Action::Zoom(-0.5), false),
            (463.0, 25.0, "plus", "", Action::Zoom(0.5), false),
            (500.0, 25.0, "turn.left", "", Action::Turn(-0.3), false),
            (527.0, 25.0, "turn.right", "", Action::Turn(0.3), false),
            (563.0, 25.0, "weapon", "", Action::Weapon, drawn),
            (589.0, 25.0, "", ">", Action::Missing("Animation"), false),
            (645.0, 35.0, "reset", "", Action::ResetView, false),
        ] {
            self.icon_button(to, (x, 760.0, side), sprite, label, action, on);
        }
    }

    fn numbers(&self, to: &mut Parent, values: [&str; 3]) {
        let x = at::STATS_MIDDLE;
        for y in [206.0, 306.0, 403.0, 503.0] {
            self.rule(to, x, y, 174.0);
        }
        for (i, (label, y)) in [
            ("DAMAGE", 246.0),
            ("SURVIVABILITY", 344.0),
            ("SUPPORT", 441.0),
        ]
        .into_iter()
        .enumerate()
        {
            to.spawn((
                Action::Number(i as u8),
                self.number_target(i as u8),
                self.place(x - 85.0, y - 14.0, 170.0, 50.0),
            ));
            self.write(
                to,
                (x, y, 200.0),
                Middle,
                label,
                14.5,
                ui_theme::TEXT_COUNT,
                false,
            );
            self.write(
                to,
                (x, y + 19.5, 200.0),
                Middle,
                values[i],
                15.0,
                ui_theme::TEXT_COUNT,
                false,
            );
        }
    }

    /// The force alignment ring: five marks for each side, and the points.
    fn alignment(&self, to: &mut Parent) {
        let Some((standing, light, dark)) = &self.standing else {
            return;
        };
        let centre = Vec2::new(at::STATS_MIDDLE, 682.0);
        to.spawn((
            Action::Alignment,
            MenuTarget::new(self.window(), "alignment").no_click(),
            self.place(centre.x - 66.0, 616.0, 132.0, 156.0),
        ));
        let tier = standing.tier_id;
        for (mirror, colour, reached) in [
            (-1.0, LIGHT_SIDE, tier.max(0)),
            (1.0, DARK_SIDE, (-tier).max(0)),
        ] {
            for (i, angle) in [160.0f32, 130.0, 100.0, 69.0, 43.0].into_iter().enumerate() {
                let turn = (mirror * angle).to_radians();
                let middle = centre + 60.0 * Vec2::new(turn.sin(), -turn.cos());
                to.spawn((
                    Node {
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: ui_theme::radius(3.0),
                        ..self.place(middle.x - 13.0, middle.y - 5.0, 26.0, 10.0)
                    },
                    UiTransform::from_rotation(Rot2::radians(turn)),
                    BackgroundColor(if (i as i64) < reached { colour } else { WELL }),
                    BorderColor::all(colour),
                ));
            }
        }
        let rank = tier.abs().to_string();
        self.write(
            to,
            (centre.x, 690.0, 100.0),
            Middle,
            rank,
            44.0,
            ui_theme::TEXT_PRIMARY,
            true,
        );
        self.write(
            to,
            (centre.x - 8.0, 760.0, 110.0),
            Right,
            credits_text(*light),
            12.5,
            LIGHT_SIDE,
            false,
        );
        self.write(
            to,
            (centre.x + 8.0, 760.0, 110.0),
            Left,
            credits_text(*dark),
            12.5,
            DARK_SIDE,
            false,
        );
    }

    fn gear_slot(&self, to: &mut Parent, (slot, x, y): (u8, f32, f32)) {
        match &self.inventory.equipped[usize::from(slot) - 1] {
            Some(item) => self.item_slot(to, (x, y), item, Action::Gear(slot)),
            None => {
                self.slot(
                    to,
                    (x, y),
                    empty_slot(slot),
                    SLOT_EDGE,
                    0.8,
                    None,
                    Action::Gear(slot),
                );
            }
        }
    }

    fn gear(&self, to: &mut Parent) {
        self.preview(to);
        self.header(to, &self.style.to_uppercase());
        self.era(to);
        let stats = self.sheet;
        self.numbers(
            to,
            [
                &stats.damage_stat,
                &stats.survivability_stat,
                &stats.support_stat,
            ],
        );
        self.button(
            to,
            (69.0, 537.0, 157.0, 29.0),
            "DETAILS",
            Action::Details,
            ButtonKind::Primary,
            true,
        );
        self.alignment(to);
        self.gear_column(to);
        self.eye(to, 260.5);
        self.preview_buttons(to);
    }

    fn era(&self, to: &mut Parent) {
        self.icon_button(
            to,
            (148.0, 135.0, 25.0),
            "",
            "E",
            Action::Missing("Era"),
            false,
        );
        self.text(
            to,
            166.0,
            135.0,
            "ERA",
            14.5,
            ui_theme::TEXT_PRIMARY.with_alpha(DIM),
        );
    }

    /// The weapons, the armour, the accessories and the item rating.
    fn gear_column(&self, to: &mut Parent) {
        let x = at::GEAR_MIDDLE;
        self.heading(to, x, 75.0, "WEAPONS");
        self.heading(to, x, 195.0, "ARMOR");
        self.heading(to, x, 435.0, "ACCESSORIES");
        for slot in at::GEAR {
            self.gear_slot(to, slot);
        }
        self.item_rating(to, &self.sheet.item_rating_stat);
    }

    fn item_rating(&self, to: &mut Parent, rating: &str) {
        let x = at::GEAR_MIDDLE;
        to.spawn((
            Action::Number(3),
            self.number_target(3),
            Node {
                border: UiRect::vertical(Val::Px(1.0)),
                border_radius: BorderRadius::MAX,
                ..self.place(x - 62.0, 612.0, 124.0, 124.0)
            },
            BorderColor::all(FAINT),
        ));
        self.write(
            to,
            (x, 663.0, 200.0),
            Middle,
            "ITEM RATING",
            14.5,
            ui_theme::TEXT_PRIMARY,
            false,
        );
        self.write(
            to,
            (x, 689.0, 200.0),
            Middle,
            rating,
            26.0,
            ui_theme::TEXT_HEADER_GOLD,
            true,
        );
    }

    /// The button that hides the head slot.
    fn eye(&self, to: &mut Parent, y: f32) {
        let hidden = self.inventory.hide_helmet;
        self.icon_button(to, (903.0, y, 27.0), "eye", "", Action::Helmet, hidden);
    }

    fn outfitter(&self, to: &mut Parent) {
        self.preview(to);
        self.header(to, "");
        self.era(to);
        self.outfits(to);
        let x = at::GEAR_MIDDLE;
        self.heading(to, x, 75.0, "WEAPONS");
        self.icon_button(
            to,
            (773.0, 191.0, 25.0),
            "weapon",
            "",
            Action::Missing("Weapon Mods"),
            false,
        );
        let dim = ui_theme::TEXT_PRIMARY.with_alpha(DIM);
        self.text(to, 792.0, 191.0, "WEAPON MODS", 14.5, dim);
        self.heading(to, x, 235.0, "ARMOR");
        let look = self.outfits.shown_look();
        for (slot, x, y) in at::OUTFIT {
            let place = usize::from(slot) - 1;
            let gear = OUTFIT_TO_GEAR[place];
            let action = Action::OutfitSlot(slot);
            let stamp = look.as_ref().and_then(|l| l.stamps[place].as_ref());
            let worn = self.inventory.equipped[usize::from(gear) - 1].as_ref();
            match (stamp, worn) {
                (Some(s), _) => {
                    let locked = look.as_ref().is_some_and(|l| l.locked[place]);
                    let ring = if locked {
                        ui_theme::BORDER_DANGER
                    } else {
                        data::quality_colour(s.quality)
                    };
                    self.slot(to, (x, y), &s.icon, ring, 1.0, None, action);
                }
                // The gear shows through an empty slot of the outfit.
                (None, Some(i)) => {
                    self.slot(to, (x, y), &i.icon, SLOT_EDGE, DIM, None, action);
                }
                (None, None) => {
                    self.slot(to, (x, y), empty_slot(gear), SLOT_EDGE, 0.8, None, action);
                }
            }
        }
        self.eye(to, 300.5);
        self.icon_button(
            to,
            (773.0, 479.0, 25.0),
            "copy",
            "",
            Action::Missing("Dyes"),
            false,
        );
        self.text(to, 792.0, 479.0, "DYES", 14.5, dim);
        let unify = self.inventory.unify_colors;
        self.icon_button(to, (773.0, 519.0, 25.0), "unify", "", Action::Unify, unify);
        self.text(
            to,
            792.0,
            519.0,
            "UNIFY COLORS",
            14.5,
            ui_theme::TEXT_PRIMARY,
        );
        self.line(to, 740.0, 557.0, 270.0);
        self.check(
            to,
            590.0,
            &["SHOW GEAR AS OUTFIT"],
            self.outfits.active == 0,
            Action::ShowGear,
        );
        self.check(
            to,
            638.0,
            &["SHOW DARK", "SIDE CORRUPTION"],
            self.inventory.dark_side_corruption,
            Action::Corruption,
        );
        self.check(
            to,
            686.0,
            &["ENABLE DYNAMIC", "MOUNT COLORS"],
            false,
            Action::Missing("Dynamic Mount Colors"),
        );
        if self.outfits.pending.is_some() {
            let locked = self.outfits.pending_locked();
            let (line, tone) = if locked {
                (
                    "A style shown is not collected".to_string(),
                    ui_theme::TEXT_DANGER,
                )
            } else {
                let tone = if self.cost > self.credits {
                    ui_theme::TEXT_DANGER
                } else {
                    GREEN
                };
                (
                    format!("OUTFIT BUILD COST  {}", credits_text(self.cost)),
                    tone,
                )
            };
            self.write(to, (516.0, 668.0, 330.0), Middle, line, 13.5, tone, false);
            let ready = !locked && self.cost <= self.credits;
            self.button(
                to,
                (349.0, 684.0, 160.0, 29.0),
                "APPLY",
                Action::Apply,
                ButtonKind::Gold,
                ready,
            );
            self.button(
                to,
                (521.0, 684.0, 160.0, 29.0),
                "DISCARD",
                Action::Discard,
                ButtonKind::Secondary,
                true,
            );
        }
        self.preview_buttons(to);
    }

    fn outfits(&self, to: &mut Parent) {
        self.heading(to, at::STATS_MIDDLE, 194.0, "OUTFITS");
        let outfits = self.outfits;
        let len = outfits.max() as usize;
        let first = self.first(List::Outfits, len, at::OUTFIT_ROWS);
        let area = (15.0, 233.0, 295.0, 450.0);
        self.scroll(
            to,
            List::Outfits,
            (292.0, 235.0, 436.0),
            area,
            len,
            at::OUTFIT_ROWS,
        );
        for (row, place) in (first..len).take(at::OUTFIT_ROWS).enumerate() {
            let y = 250.5 + 32.0 * row as f32;
            let id = place as u32 + 1;
            let active = outfits.active == id;
            let locked = id > outfits.unlocked;
            let typing = self.state.typing == Typing::Outfit(id);
            let row = to.spawn((
                if locked {
                    Action::AddOutfit
                } else {
                    Action::Outfit(id)
                },
                Node {
                    border: UiRect::bottom(Val::Px(1.0)),
                    ..self.place(17.0, y - 15.0, 269.0, 30.0)
                },
                BackgroundColor(if active {
                    ui_theme::ROW_SELECTED_BG
                } else {
                    Color::NONE
                }),
                BorderColor::all(ui_theme::BORDER_SUBTLE),
            ));
            let row = row.id();
            // The text box covers the row's middle and stands for it.
            if !typing {
                self.aim(to, row, Some(self.outfit_target(id, locked)));
            }
            if locked {
                self.write(
                    to,
                    (35.0, y, 24.0),
                    Middle,
                    "+",
                    17.0,
                    ui_theme::TEXT_MUTED,
                    false,
                );
                self.text(to, 52.0, y, "ADD OUTFIT", 14.0, ui_theme::TEXT_MUTED);
                continue;
            }
            let outfit = &outfits.list[place];
            let star = if outfit.favorite { "star.on" } else { "star" };
            to.spawn((
                Action::OutfitStar(id),
                self.button_in("outfit_star", id, "Favorite")
                    .in_list("outfit_stars"),
                self.place(24.0, y - 11.0, 22.0, 22.0),
            ));
            self.sprite(to, star, (35.0, y, 18.0, 18.0), 1.0);
            if typing {
                self.input(
                    to,
                    (50.0, y, 186.0),
                    &self.state.text,
                    true,
                    Action::OutfitName(id),
                );
            } else {
                let name = match outfit.name.trim() {
                    "" => format!("OUTFIT {id}"),
                    name => name.to_uppercase(),
                };
                let tone = if active {
                    ui_theme::TEXT_HEADER_GOLD
                } else {
                    ui_theme::TEXT_PRIMARY
                };
                self.write(to, (52.0, y, 186.0), Left, name, 14.0, tone, false);
            }
            if active {
                let pencil = to.spawn((
                    Action::OutfitName(id),
                    self.place(241.0, y - 11.0, 20.0, 22.0),
                ));
                let pencil = pencil.id();
                if !typing {
                    self.aim(to, pencil, self.target(Action::OutfitName(id)));
                }
                self.sprite(to, "pencil", (251.0, y, 17.0, 17.0), 1.0);
                to.spawn((
                    Action::OutfitCopy(id),
                    self.button_in("outfit_copy", id, "Copy look here"),
                    self.place(263.0, y - 11.0, 21.0, 22.0),
                ));
                self.sprite(to, "copy", (274.0, y, 15.0, 15.0), 1.0);
            }
        }
    }

    // --- Combat style ---------------------------------------------------------

    fn styles(&self, to: &mut Parent) {
        self.preview(to);
        self.header(
            to,
            &format!("LEVEL {} {}", self.level, self.class.to_uppercase()),
        );
        self.era(to);
        self.alignment(to);
        self.heading(to, 857.0, 75.0, "COMBAT STYLES");
        self.heading(to, at::GEAR_MIDDLE, 361.5, "DISCIPLINES");
        self.preview_buttons(to);
        let Some(styles) = self.state.styles() else {
            self.text(to, 755.0, 135.0, "Reading...", 14.0, ui_theme::TEXT_MUTED);
            return;
        };
        let sheet = &styles.sheet;
        let mut y = 135.0;
        for style in &sheet.styles {
            let action = if style.active {
                Action::Block
            } else {
                Action::Style(style.id)
            };
            self.radio(to, 755.0, y, style.active, action);
            to.spawn((
                action,
                self.style_target(style.id, style.active),
                self.place(775.0, y - 17.0, 230.0, 34.0),
            ));
            let name = style.name.to_uppercase();
            self.text(to, 785.0, y, name, 15.5, ui_theme::TEXT_PRIMARY);
            y += 46.0;
        }
        // A second style can be picked while there is none.
        if !sheet.offered.is_empty() {
            self.text(
                to,
                747.0,
                y,
                "+  CHOOSE A SECOND STYLE",
                13.5,
                ui_theme::TEXT_HEADER_GOLD,
            );
            for (i, style) in sheet.offered.iter().take(6).enumerate() {
                let (column, row) = ((i % 2) as f32, (i / 2) as f32);
                self.button(
                    to,
                    (742.0 + 138.0 * column, y + 18.0 + 33.0 * row, 132.0, 28.0),
                    &style.name.to_uppercase(),
                    Action::Style(style.id),
                    ButtonKind::Secondary,
                    true,
                );
            }
        }
        self.panel(to, (724.0, 412.0, 62.0, 62.0), Action::Block);
        self.sprite(to, "loadout", (755.0, 443.0, 42.0, 42.0), 0.9);
        self.text(
            to,
            796.0,
            423.0,
            "FIELD RESPECIALIZATION",
            13.0,
            ui_theme::TEXT_HEADER_GOLD,
        );
        self.text(
            to,
            796.0,
            441.0,
            "Freely switch Disciplines",
            12.5,
            ui_theme::TEXT_PRIMARY,
        );
        self.text(
            to,
            796.0,
            458.0,
            "anywhere in the world.",
            12.5,
            ui_theme::TEXT_PRIMARY,
        );
        for (i, d) in sheet.disciplines.iter().take(3).enumerate() {
            let y = 528.0 + 70.0 * i as f32;
            let alpha = if d.active { 1.0 } else { 0.5 };
            let action = if d.active {
                Action::Block
            } else {
                Action::Discipline(d.id)
            };
            to.spawn((
                action,
                self.discipline_target(d.id, d.active),
                self.place(775.0, y - 32.0, 235.0, 64.0),
            ));
            self.radio(to, 755.0, y, d.active, action);
            self.sprite(to, role_sprite(d.role), (791.0, y, 36.0, 36.0), alpha);
            let tone = ui_theme::TEXT_PRIMARY.with_alpha(alpha);
            self.text(to, 817.0, y - 16.0, d.name.to_uppercase(), 14.5, tone);
            for (n, line) in d.line.split(" + ").take(2).enumerate() {
                self.text(to, 817.0, y + 16.0 * n as f32, line, 14.0, tone);
            }
        }
    }

    fn style_side(&self, to: &mut Parent) {
        let list = self.state.ability_list;
        let x = at::SIDE_LEFT;
        self.tab(
            to,
            (x, 0.0, 251.0, 29.0),
            "ABILITY TREE",
            Action::AbilityList(false),
            !list,
            false,
        );
        self.tab(
            to,
            (x + 256.0, 0.0, 254.0, 29.0),
            "ABILITIES",
            Action::AbilityList(true),
            list,
            false,
        );
        if list {
            self.abilities(to);
        } else {
            self.tree(to);
        }
    }

    fn tree_slot(
        &self,
        to: &mut Parent,
        x: f32,
        y: f32,
        id: u64,
        action: Action,
        picked: bool,
        reached: bool,
        target: MenuTarget,
    ) {
        let icon = self
            .state
            .styles()
            .and_then(|s| s.abilities.get(&id))
            .map_or("", |a| a.icon.as_str());
        let ring = if picked && reached {
            ui_theme::BORDER_GOLD
        } else {
            ui_theme::BORDER_PANEL
        };
        let alpha = match (reached, picked) {
            (false, _) => 0.35,
            (true, false) => 0.55,
            (true, true) => 1.0,
        };
        let place = (x, y - at::SLOT * 0.5);
        let slot = self.slot(to, place, icon, ring, alpha, None, action);
        self.aim(to, slot, Some(target));
    }

    fn tree(&self, to: &mut Parent) {
        let Some(styles) = self.state.styles() else {
            return;
        };
        let rows = &styles.sheet.tree;
        let pitch = at::tree_pitch(rows.len());
        let middle = |row: usize| at::TREE_TOP + pitch * row as f32;
        let all: Vec<data::TreePlaces> = (0..rows.len())
            .map(|n| data::tree_places(styles, n))
            .collect();
        for (n, row) in rows.iter().enumerate() {
            let y = middle(n);
            let reached = i64::from(self.level) >= row.level;
            let tone = if reached {
                ui_theme::TEXT_PRIMARY
            } else {
                ui_theme::TEXT_MUTED
            };
            self.write(
                to,
                (1067.0, y, 40.0),
                Middle,
                row.level.to_string(),
                17.0,
                tone,
                false,
            );
            to.spawn((
                Node {
                    border: UiRect::right(Val::Px(1.0)),
                    border_radius: BorderRadius::MAX,
                    ..self.place(1058.0, y - 17.0, 34.0, 34.0)
                },
                BorderColor::all(FAINT),
            ));
            let places = all[n];
            // A choice changes the ability its row is tied to, under it.
            if let Some(tied) = tied_to(styles, n) {
                let (x, column) = (1380.5, tied.1);
                let from = at::TREE_CHOICES[column] + at::SLOT;
                let below = middle(tied.0);
                for (left, top, w, h) in [
                    (at::TREE_CHOICES[0], y, x + 26.0 - at::TREE_CHOICES[0], 1.5),
                    (from, below, x + 26.0 - from, 1.5),
                    (x + 26.0, y, 1.5, below - y + 1.5),
                ] {
                    to.spawn((
                        self.place(left, top, w, h),
                        BackgroundColor(ui_theme::BORDER_ACCENT),
                    ));
                }
            }
            for (column, id) in places.columns.iter().enumerate() {
                let Some(id) = *id else { continue };
                let x = at::TREE_CHOICES[column];
                let target = |choice| self.tree_target(&all, (n, column), choice);
                if row.choices.is_empty() {
                    let action = Action::TreeAbility(id);
                    self.tree_slot(to, x, y, id, action, true, reached, target(false));
                } else {
                    let action = if reached {
                        Action::Choice {
                            id,
                            level: row.level,
                        }
                    } else {
                        Action::TreeAbility(id)
                    };
                    let picked = row.picked == column;
                    self.tree_slot(to, x, y, id, action, picked, reached, target(reached));
                }
            }
            if let Some(id) = places.right {
                self.line(to, 1410.0, y, 62.0);
                self.tree_slot(
                    to,
                    at::TREE_RIGHT,
                    y,
                    id,
                    Action::TreeAbility(id),
                    true,
                    reached,
                    self.tree_target(&all, (n, focus::TREE_RIGHT), false),
                );
            }
        }
        // SWTOR's first row is free for the name. Where it is not, the name
        // goes over the rows.
        let free = !rows.is_empty() && data::tree_places(styles, 0).columns == [None; 3];
        let name = self.discipline.to_uppercase();
        let y = if free { at::TREE_TOP } else { 39.0 };
        self.write(
            to,
            (1295.0, y, 240.0),
            Middle,
            name,
            17.0,
            ui_theme::TEXT_HEADER_CYAN,
            false,
        );
    }

    /// The player's abilities the search finds, highest level first.
    fn found(&self) -> Vec<&Slot> {
        let search = self.state.search.trim().to_lowercase();
        let mut out: Vec<&Slot> = self
            .bar
            .iter()
            .filter(|s| s.id != 0 && !s.ability.name.is_empty())
            .filter(|s| s.ability.name.to_lowercase().contains(&search))
            .collect();
        let mut seen = std::collections::HashSet::new();
        out.retain(|s| seen.insert(s.id));
        out.sort_by_key(|s| std::cmp::Reverse(s.ability.level));
        out
    }

    fn abilities(&self, to: &mut Parent) {
        let on = self.state.typing == Typing::Search;
        self.input(
            to,
            (1062.0, 74.0, 196.0),
            &self.state.search,
            on,
            Action::Search,
        );
        if self.state.search.is_empty() && !on {
            self.text(to, 1070.0, 74.0, "Search", 13.0, ui_theme::TEXT_MUTED);
        }
        self.write(
            to,
            (1520.0, 74.0, 220.0),
            Right,
            self.style,
            14.0,
            ui_theme::TEXT_HEADER_CYAN,
            false,
        );
        let found = self.found();
        let first = self.first(List::Abilities, found.len(), at::ABILITY_ROWS);
        let area = (1050.0, 110.0, 490.0, 620.0);
        let bar = (1525.0, 118.0, 600.0);
        self.scroll(
            to,
            List::Abilities,
            bar,
            area,
            found.len(),
            at::ABILITY_ROWS,
        );
        for (n, slot) in found.iter().skip(first).take(at::ABILITY_ROWS).enumerate() {
            let y = 122.0 + 60.0 * n as f32;
            let a = &slot.ability;
            let action = Action::Ability(slot.id);
            to.spawn((
                action,
                self.ability_target(slot, n == 0),
                self.place(1062.0, y, 450.0, at::SLOT),
            ));
            self.slot(
                to,
                (1062.0, y),
                &a.icon,
                ui_theme::BORDER_PANEL,
                1.0,
                None,
                action,
            );
            let name = a.name.to_uppercase();
            self.write(
                to,
                (1120.0, y + 13.0, 340.0),
                Left,
                name,
                14.5,
                ui_theme::TEXT_PRIMARY,
                false,
            );
            let kind = if a.is_passive { "PASSIVE" } else { "ACTIVE" };
            self.text(to, 1120.0, y + 31.0, kind, 13.0, ui_theme::TEXT_COUNT);
            if a.level > 0 {
                let level = a.level.to_string();
                self.write(
                    to,
                    (1505.0, y + 25.0, 60.0),
                    Right,
                    level,
                    19.0,
                    ui_theme::TEXT_PRIMARY,
                    false,
                );
            }
            self.line(to, 1120.0, y + 55.0, 390.0);
        }
    }

    // --- Loadouts and companion -----------------------------------------------

    fn loadouts(&self, to: &mut Parent) {
        let x = at::STATS_MIDDLE + 40.0;
        self.header(
            to,
            &format!("LEVEL {} {}", self.level, self.class.to_uppercase()),
        );
        self.heading(to, x, 190.0, "COMBAT STYLE");
        let mid = |to: &mut Parent, y, text: String| {
            self.write(
                to,
                (x, y, 300.0),
                Middle,
                text,
                16.0,
                ui_theme::TEXT_PRIMARY,
                false,
            );
        };
        mid(to, 240.0, self.style.to_uppercase());
        self.heading(to, x, 300.0, "DISCIPLINE");
        mid(to, 350.0, self.discipline.to_uppercase());
        self.heading(to, x, 410.0, "ABILITIES");
        if let Some(styles) = self.state.styles() {
            let picks = styles
                .sheet
                .tree
                .iter()
                .rev()
                .filter_map(|r| Some((r.level, *r.choices.get(r.picked)?)));
            for (n, (level, id)) in picks.take(8).enumerate() {
                let place = Vec2::new((n % 4) as f32, (n / 4) as f32) * at::PITCH;
                let reached = i64::from(self.level) >= level;
                let action = Action::TreeAbility(id);
                self.tree_slot(
                    to,
                    x - 116.0 + place.x,
                    470.0 + place.y,
                    id,
                    action,
                    true,
                    reached,
                    MenuTarget::new(self.window(), TargetId::of("pick", n))
                        .in_list("picks")
                        .no_click(),
                );
            }
        }
        let gear_shift = at::GEAR_MIDDLE - 480.0;
        // The gear the active loadout wears, read only.
        self.heading(to, 480.0, 195.0, "EQUIPMENT");
        for (slot, gx, gy) in at::GEAR {
            let y = if gy < 200.0 { gy + 120.0 } else { gy + 60.0 };
            if let Some(item) = &self.inventory.equipped[usize::from(slot) - 1] {
                self.item_slot(to, (gx - gear_shift, y), item, Action::Gear(slot));
            } else {
                let place = (gx - gear_shift, y);
                self.slot(
                    to,
                    place,
                    empty_slot(slot),
                    SLOT_EDGE,
                    0.6,
                    None,
                    Action::Gear(slot),
                );
            }
        }
        self.heading(to, 850.0, 40.0, "LOADOUTS");
        for n in 1..=MAX_LOADOUT_SLOTS {
            let y = 96.0 + 58.0 * f32::from(n - 1);
            let saved = self.loadouts.slots.iter().find(|s| s.slot == n);
            let active = self.loadouts.active_loadout == n;
            let open = n <= OPEN_LOADOUT_SLOTS || saved.is_some();
            let edge = if active {
                ui_theme::BORDER_GOLD
            } else if self.state.loadout == n {
                ui_theme::BORDER_ACCENT
            } else {
                ui_theme::BORDER_SUBTLE
            };
            let typing = self.state.typing == Typing::Loadout(n);
            let row = to.spawn((
                match (saved, open) {
                    (Some(_), _) => Action::Loadout(n),
                    (None, true) => Action::NewLoadout,
                    (None, false) => Action::Missing("More loadouts"),
                },
                Edge(edge),
                Node {
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    ..self.place(700.0, y - 25.0, 315.0, 50.0)
                },
                BackgroundColor(if self.state.loadout == n {
                    ui_theme::ROW_SELECTED_BG
                } else {
                    ui_theme::ROW_BG
                }),
                BorderColor::all(edge),
            ));
            let row = row.id();
            if !typing {
                self.aim(to, row, Some(self.loadout_target(n, saved.is_some(), open)));
            }
            let Some(saved) = saved else {
                let (text, tone) = if open {
                    ("+  NEW LOADOUT", ui_theme::TEXT_COUNT)
                } else {
                    ("LOCKED", ui_theme::TEXT_MUTED)
                };
                self.text(to, 720.0, y, text, 14.0, tone);
                continue;
            };
            if typing {
                self.input(
                    to,
                    (712.0, y - 9.0, 230.0),
                    &self.state.text,
                    true,
                    Action::LoadoutName(n),
                );
            } else {
                let tone = if active {
                    ui_theme::TEXT_HEADER_GOLD
                } else {
                    ui_theme::TEXT_PRIMARY
                };
                let name = saved.name.to_uppercase();
                self.write(to, (718.0, y - 9.0, 230.0), Left, name, 14.5, tone, false);
            }
            let (li, di) =
                crate::charselect::indices_for_keys(&saved.loadout_key, &saved.discipline_key);
            let kit = input::options::disciplines_for(li)
                .get(di)
                .map(|d| format!("{} | {}", d.advanced_name, d.name).to_uppercase())
                .unwrap_or_default();
            self.write(
                to,
                (718.0, y + 11.0, 250.0),
                Left,
                kit,
                12.0,
                ui_theme::TEXT_COUNT,
                false,
            );
            let pencil = to.spawn((
                Action::LoadoutName(n),
                self.place(955.0, y - 12.0, 24.0, 24.0),
            ));
            let pencil = pencil.id();
            if !typing {
                self.aim(to, pencil, self.target(Action::LoadoutName(n)));
            }
            self.sprite(to, "pencil", (967.0, y, 18.0, 18.0), 1.0);
            if !active {
                to.spawn((
                    Action::LoadoutCopy(n),
                    self.button_in("loadout_copy", n, "Copy active loadout here"),
                    self.place(983.0, y - 12.0, 24.0, 24.0),
                ));
                self.sprite(to, "copy", (995.0, y, 16.0, 16.0), 1.0);
            }
        }
        let picked = self.state.loadout;
        let ready = picked != self.loadouts.active_loadout
            && self.loadouts.slots.iter().any(|s| s.slot == picked);
        self.button(
            to,
            (778.0, 712.0, 160.0, 30.0),
            "ACTIVATE",
            Action::Loadout(picked),
            ButtonKind::Primary,
            ready,
        );
    }

    fn companion(&self, to: &mut Parent) {
        let c = &self.companion;
        self.write(
            to,
            (40.0, 69.0, 620.0),
            Left,
            c.name.to_uppercase(),
            29.0,
            ui_theme::TEXT_PRIMARY,
            true,
        );
        let line = format!("LEVEL {}  INFLUENCE {}", c.level, c.influence_level);
        self.text(to, 41.0, 97.0, line, 14.5, ui_theme::TEXT_COUNT);
        self.line(to, 20.0, 115.0, 380.0);
        self.numbers(to, [&c.damage_stat, &c.survivability_stat, &c.support_stat]);
        self.write(
            to,
            (520.0, 380.0, 400.0),
            Middle,
            "The companion has no preview yet.",
            14.0,
            ui_theme::TEXT_MUTED,
            false,
        );
        let x = at::GEAR_MIDDLE;
        self.heading(to, x, 75.0, "WEAPONS");
        self.heading(to, x, 195.0, "ARMOR");
        for (slot, x, y) in at::GEAR
            .into_iter()
            .filter(|g| (7..=14).contains(&g.0) || g.0 == 4)
        {
            let item = c
                .equip_slots
                .iter()
                .find(|(s, _)| *s == slot)
                .map(|(_, i)| i);
            let (icon, ring) = item.map_or((empty_slot(slot), SLOT_EDGE), |i| {
                (i.icon.as_str(), data::quality_colour(i.quality))
            });
            let action = Action::Missing("Companion gear");
            let part = self.slot(to, (x, y), icon, ring, 0.8, None, action);
            let target = MenuTarget::new(self.window(), TargetId::of("companion_gear", slot))
                .in_list(focus::gear_list(slot))
                .no_click();
            self.aim(to, part, Some(target));
        }
        self.heading(to, x, 500.0, "ROLE");
        for (role, label, x) in [(2, "HEAL", 725.0), (3, "TANK", 807.0), (4, "DAMAGE", 889.0)] {
            let on = c.role == role;
            let kind = if on {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            };
            self.sprite(
                to,
                role_sprite(i64::from(role)),
                (x + 38.0, 562.0, 40.0, 40.0),
                if on { 1.0 } else { DIM },
            );
            self.button(
                to,
                (x, 591.0, 76.0, 29.0),
                label,
                Action::Role(role),
                kind,
                true,
            );
        }
    }

    // --- The panel on the right -------------------------------------------------

    fn side(&self, to: &mut Parent) {
        let side = self.state.side;
        for (this, label, x, w) in [
            (Side::Bag, "INVENTORY", 1040.0, 161.0),
            (Side::Missions, "MISSION ITEMS", 1211.0, 164.0),
            (Side::Currency, "CURRENCY", 1385.0, 164.0),
        ] {
            self.tab(
                to,
                (x, 0.0, w, at::SIDE_TABS),
                label,
                Action::Side(this),
                side == this,
                false,
            );
        }
        match side {
            Side::Bag => self.bag(to),
            Side::Missions => self.missions(to),
            Side::Currency => self.currencies(to),
        }
        let pill = |to: &mut Parent, x: f32, text: String, tone| {
            to.spawn((
                Node {
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::MAX,
                    ..self.place(x, 736.0, 231.0, 30.0)
                },
                BackgroundColor(WELL),
                BorderColor::all(ui_theme::BORDER_PANEL),
            ));
            self.write(
                to,
                (x + 220.0, 751.0, 200.0),
                Right,
                text,
                15.0,
                tone,
                false,
            );
        };
        if side == Side::Bag {
            let i = self.inventory;
            let held = format!("{}/{}", i.bag_used(), i.bag_capacity);
            pill(to, 1055.0, held, ui_theme::TEXT_PRIMARY);
        }
        pill(to, 1299.0, credits_text(self.credits), GREEN);
        self.sprite(to, "credits", (1318.0, 751.0, 20.0, 20.0), 1.0);
    }

    fn grid(
        &self,
        to: &mut Parent,
        list: List,
        len: usize,
        cell: impl Fn(&mut Parent, usize, Vec2),
    ) {
        let rows = len.div_ceil(at::BAG_COLUMNS);
        let first = self.first(list, rows, at::BAG_ROWS);
        let area = (1050.0, 110.0, 495.0, 610.0);
        self.scroll(to, list, (1534.0, 117.0, 590.0), area, rows, at::BAG_ROWS);
        for shown in 0..at::BAG_COLUMNS * at::BAG_ROWS {
            let place = shown + first * at::BAG_COLUMNS;
            if place < len {
                cell(to, place, at::bag_cell(shown));
            }
        }
    }

    fn bag(&self, to: &mut Parent) {
        let bag = self.inventory;
        self.grid(
            to,
            List::Bag,
            bag.bag_capacity.min(bag.bag.len()),
            |to, place, p| {
                let action = Action::Bag(place as u32 + 1);
                match &bag.bag[place] {
                    Some(item) => self.item_slot(to, (p.x, p.y), item, action),
                    None => {
                        self.slot(
                            to,
                            (p.x, p.y),
                            "",
                            SLOT_EDGE.with_alpha(0.4),
                            1.0,
                            None,
                            action,
                        );
                    }
                }
            },
        );
        let rows = bag.bag_capacity.div_ceil(at::BAG_COLUMNS);
        if rows < at::BAG_ROWS {
            let y = at::bag_cell(rows * at::BAG_COLUMNS).y + 14.0;
            self.icon_button(
                to,
                (1072.0, y, 25.0),
                "",
                "+",
                Action::Missing("Expand Inventory"),
                false,
            );
            let tone = ui_theme::TEXT_PRIMARY.with_alpha(DIM);
            self.text(to, 1093.0, y, "Expand Inventory Module", 14.5, tone);
        }
        for (sprite, label, x) in [
            ("bag.move", "Move crafting materials", 1072.0),
            ("bag.disassemble", "Disassemble", 1105.0),
            ("bag.crafting", "Crafting materials", 1144.0),
            ("bag.collections", "Collections", 1183.0),
            ("bag.packs", "Packs", 1224.0),
        ] {
            let action = Action::Missing(label);
            to.spawn((
                action,
                self.missing_target(label),
                self.place(x - 15.0, 57.0, 30.0, 30.0),
            ));
            self.sprite(to, sprite, (x, 72.0, 27.0, 27.0), DIM);
        }
        self.sort(to);
    }

    /// The Sort By box and, while it is open, its list over the bag.
    fn sort(&self, to: &mut Parent) {
        let open = self.state.sort_menu;
        to.spawn((
            Action::SortMenu,
            MenuTarget::new(self.window(), "sort_by").click("Sort"),
            Edge(ui_theme::BORDER_PANEL),
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                ..self.place(1361.0, 60.0, 164.0, 25.0)
            },
            BackgroundColor(ui_theme::PILL_BG),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
        self.text(
            to,
            1370.0,
            72.0,
            "Sort By..",
            14.0,
            ui_theme::TEXT_HEADER_CYAN,
        );
        self.write(
            to,
            (1512.0, 72.0, 20.0),
            Middle,
            "v",
            13.0,
            ui_theme::TEXT_HEADER_CYAN,
            true,
        );
        if !open {
            return;
        }
        let choices = [
            (0, "Compact"),
            (1, "Quality (high first)"),
            (2, "Quality (low first)"),
            (3, "Value (high first)"),
            (4, "Value (low first)"),
            (5, "Quantity (high first)"),
            (6, "Quantity (low first)"),
        ];
        let h = 27.0;
        to.spawn((
            Action::Block,
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                ..self.place(1361.0, 87.0, 164.0, h * choices.len() as f32 + 2.0)
            },
            BackgroundColor(ui_theme::INPUT_BG.with_alpha(1.0)),
            BorderColor::all(ui_theme::BORDER_ACCENT),
        ));
        for (n, (order, label)) in choices.into_iter().enumerate() {
            let y = 88.0 + h * n as f32;
            to.spawn((
                Action::Sort(order),
                focus::sort_target(order),
                Edge(ui_theme::BORDER_SUBTLE),
                Node {
                    border: UiRect::bottom(Val::Px(1.0)),
                    ..self.place(1363.0, y, 160.0, h)
                },
                BorderColor::all(ui_theme::BORDER_SUBTLE),
            ));
            self.text(
                to,
                1370.0,
                y + h * 0.5,
                label,
                13.0,
                ui_theme::TEXT_HEADER_CYAN,
            );
        }
    }

    fn missions(&self, to: &mut Parent) {
        let items = self.mission_items;
        if items.is_empty() {
            let line = "There are no mission items.";
            self.write(
                to,
                (1295.0, 140.0, 420.0),
                Middle,
                line,
                14.0,
                ui_theme::TEXT_MUTED,
                false,
            );
        }
        self.grid(to, List::Missions, items.len(), |to, place, p| {
            let item = &items[place];
            self.item_slot(to, (p.x, p.y), item, Action::Mission(item.id));
        });
    }

    fn currencies(&self, to: &mut Parent) {
        let mut list: Vec<_> = self.money.iter().collect();
        list.sort_by_key(|c| (c.category_order, c.order));
        if list.is_empty() {
            self.write(
                to,
                (1295.0, 140.0, 420.0),
                Middle,
                "You have no currencies besides credits.",
                14.0,
                ui_theme::TEXT_MUTED,
                false,
            );
        }
        let first = self.first(List::Currency, list.len(), at::CURRENCY_ROWS);
        let area = (1050.0, 40.0, 490.0, 680.0);
        let bar = (1530.0, 60.0, 640.0);
        self.scroll(to, List::Currency, bar, area, list.len(), at::CURRENCY_ROWS);
        for (n, c) in list.iter().skip(first).take(at::CURRENCY_ROWS).enumerate() {
            let y = 60.0 + 72.0 * n as f32;
            to.spawn((
                self.row_target("currency", c.id, n == 0),
                self.place(1062.0, y, 456.0, 61.0),
            ));
            self.slot(
                to,
                (1062.0, y),
                &c.icon,
                SLOT_EDGE,
                1.0,
                None,
                Action::Block,
            );
            self.write(
                to,
                (1122.0, y + 13.0, 250.0),
                Left,
                c.name.as_str(),
                14.5,
                ui_theme::TEXT_PRIMARY,
                false,
            );
            let count = |now: u32, most: u32| match most {
                0 => credits_text(i64::from(now)),
                most => format!(
                    "{}/{}",
                    credits_text(i64::from(now)),
                    credits_text(i64::from(most))
                ),
            };
            let held = count(c.amount, c.max_allowed);
            self.write(
                to,
                (1518.0, y + 13.0, 160.0),
                Right,
                held,
                14.5,
                ui_theme::TEXT_PRIMARY,
                false,
            );
            if c.max_weekly > 0 {
                self.text(
                    to,
                    1122.0,
                    y + 33.0,
                    "Weekly Progress",
                    12.5,
                    ui_theme::TEXT_MUTED,
                );
                let week = count(c.current_weekly, c.max_weekly);
                self.write(
                    to,
                    (1518.0, y + 33.0, 160.0),
                    Right,
                    week,
                    12.5,
                    ui_theme::TEXT_MUTED,
                    false,
                );
            }
            self.line(to, 1062.0, y + 61.0, 456.0);
        }
    }

    /// The Details list, beside its button.
    fn details(&self, to: &mut Parent) {
        let Some(inputs) = self.inputs else {
            return;
        };
        let rows = data::details(inputs, self.force);
        let (x, y, w) = (315.0, 144.0, 330.0);
        self.panel(
            to,
            (x, y, w, 30.0 * at::DETAIL_ROWS as f32 + 52.0),
            Action::Block,
        );
        self.write(
            to,
            (x + w * 0.5, y + 20.0, 200.0),
            Middle,
            "DETAILS",
            15.0,
            ui_theme::TEXT_PRIMARY,
            false,
        );
        self.icon_button(
            to,
            (x + w - 18.0, y + 19.0, 22.0),
            "",
            "x",
            Action::Details,
            false,
        );
        let first = self.first(List::Details, rows.len(), at::DETAIL_ROWS);
        let area = (x, y, w, 30.0 * at::DETAIL_ROWS as f32 + 52.0);
        let bar = (x + w - 20.0, y + 42.0, 30.0 * at::DETAIL_ROWS as f32);
        self.scroll(to, List::Details, bar, area, rows.len(), at::DETAIL_ROWS);
        for (n, row) in rows.iter().skip(first).take(at::DETAIL_ROWS).enumerate() {
            let y = y + 57.0 + 30.0 * n as f32;
            to.spawn((
                self.detail_target(first + n),
                self.place(x + 10.0, y - 14.0, w - 40.0, 28.0),
            ));
            match row {
                Detail::Heading(name) => {
                    self.text(to, x + 14.0, y, *name, 14.5, ui_theme::TEXT_HEADER_GOLD);
                    self.line(to, x + 10.0, y + 13.0, w - 40.0);
                }
                Detail::Row(name, value) => {
                    self.text(to, x + 22.0, y, *name, 14.0, ui_theme::TEXT_COUNT);
                    let at = (x + w - 30.0, y, 130.0);
                    self.write(
                        to,
                        at,
                        Right,
                        value.as_str(),
                        14.0,
                        ui_theme::TEXT_PRIMARY,
                        false,
                    );
                }
            }
        }
    }

    // --- Over the window ----------------------------------------------------------

    /// What the mouse's place, or the gamepad's focus, says about itself.
    pub(super) fn tip(&self, action: Action) -> Option<Tip> {
        let mut tip = self.tip_text(action)?;
        if self.pad {
            let lines = self.pad_lines(action).into_iter();
            tip.lines
                .extend(lines.map(|line| (line, ui_theme::TEXT_HEADER_CYAN)));
        }
        Some(tip)
    }

    /// What the gamepad's buttons do here. These lines stand in for the mouse
    /// hints, which [`View::mouse_hint`] leaves out.
    fn pad_lines(&self, action: Action) -> Vec<String> {
        let target = match action {
            Action::Bag(_) | Action::Gear(_) | Action::Mission(_) => self.slot_target(action),
            Action::Ability(id) => self
                .bar
                .iter()
                .find(|s| s.id == id)
                .map(|slot| self.ability_target(slot, false)),
            Action::OutfitSlot(_) => {
                let worn = self.slot_target(action);
                return match worn.and_then(|t| t.actions.second) {
                    Some(_) => vec![symbols::press_to(Role::Second, "remove this look")],
                    None => Vec::new(),
                };
            }
            Action::Choice { .. } => return vec![symbols::press_to(Role::Accept, "choose")],
            _ => None,
        };
        target.map_or_else(Vec::new, |t| symbols::tip_lines(&t.actions))
    }

    fn tip_text(&self, action: Action) -> Option<Tip> {
        let stats = self.sheet;
        let companion = self.state.tab == Tab::Companion;
        let c = &self.companion;
        Some(match action {
            Action::Bag(slot) => {
                let item = super::bag_item(self.inventory, slot)?;
                let hint = match (item.equip_slot, item.is_consumable) {
                    (Some(_), _) => "Right-click to equip",
                    (None, true) => "Right-click to use",
                    _ => "",
                };
                let mut tip = data::item_tip(item, self.inventory, self.mouse_hint(hint));
                if self.state.compare == Some(item.id) {
                    tip.lines.extend(focus::worn_lines(item, self.inventory));
                }
                tip
            }
            Action::Gear(slot) => match &self.inventory.equipped[usize::from(slot) - 1] {
                Some(item) => {
                    let hint = self.mouse_hint("Right-click to unequip");
                    data::item_tip(item, self.inventory, hint)
                }
                None => Tip::plain(flash_hud::ext::gets_item::slot_display_name(slot), ""),
            },
            Action::Mission(id) => {
                let item = self.mission_items.iter().find(|i| i.id == id)?;
                Tip::plain(item.name.as_str(), "Mission item")
            }
            Action::OutfitSlot(slot) => {
                let place = usize::from(slot) - 1;
                let gear = OUTFIT_TO_GEAR[place];
                let name = flash_hud::ext::gets_item::slot_display_name(gear);
                match self
                    .outfits
                    .shown_look()
                    .and_then(|l| l.stamps[place].clone())
                {
                    Some(s) => Tip {
                        colour: data::quality_colour(s.quality),
                        ..Tip::plain(
                            s.name,
                            format!(
                                "{name}. {}",
                                self.mouse_hint("Right-click to remove this look.")
                            )
                            .trim_end(),
                        )
                    },
                    None => Tip::plain(name, "Drag an item here to wear its look."),
                }
            }
            Action::Number(n) => {
                let (title, text) = match (n, companion) {
                    (0, false) => ("Damage", &stats.damage_tooltip),
                    (1, false) => ("Survivability", &stats.survivability_tooltip),
                    (2, false) => ("Support", &stats.support_tooltip),
                    (0, true) => ("Damage", &c.damage_tooltip),
                    (1, true) => ("Survivability", &c.survivability_tooltip),
                    (2, true) => ("Support", &c.support_tooltip),
                    _ => ("Item Rating", &stats.item_rating_tooltip),
                };
                Tip::plain(title, text.as_str())
            }
            Action::Alignment => {
                let (standing, light, dark) = self.standing.as_ref()?;
                Tip::plain(
                    standing.tier.as_str(),
                    format!(
                        "Light side points: {}\nDark side points: {}",
                        credits_text(*light),
                        credits_text(*dark)
                    ),
                )
            }
            Action::Choice { id, .. } | Action::TreeAbility(id) => {
                let a = self.state.styles()?.abilities.get(&id)?;
                let hint = match action {
                    Action::Choice { .. } => "Click to choose",
                    _ => "",
                };
                let cooldown = f64::from(a.cooldown);
                let hint = self.mouse_hint(hint);
                data::ability_tip(&a.name, &a.description, a.passive, cooldown, hint)
            }
            Action::Ability(id) => {
                let a = &self.bar.iter().find(|s| s.id == id)?.ability;
                let hint = if a.is_passive {
                    ""
                } else {
                    "Drag to a quickbar"
                };
                let hint = self.mouse_hint(hint);
                data::ability_tip(&a.name, &a.description, a.is_passive, a.cooldown, hint)
            }
            Action::AddOutfit => {
                let next = self.outfits.unlocked as usize;
                let cost = self.outfits.expansion_costs.get(next).copied().unwrap_or(0);
                Tip::plain(
                    "Add Outfit",
                    format!("Cost: {} credits", credits_text(cost)),
                )
            }
            Action::OutfitCopy(_) => Tip::plain("Copy the look shown into this outfit", ""),
            Action::OutfitName(_) | Action::LoadoutName(_) => {
                Tip::plain("Rename", "Enter keeps the new name.")
            }
            Action::LoadoutCopy(_) => Tip::plain("Copy the active loadout here", ""),
            Action::Helmet => Tip::plain(
                if self.inventory.hide_helmet {
                    "Show Head Slot"
                } else {
                    "Hide Head Slot"
                },
                "",
            ),
            Action::Weapon => Tip::plain("Draw or put away the weapon", ""),
            Action::ResetView => Tip::plain("Reset the view", ""),
            Action::Missing(what) => Tip::plain(what, "OpenHero does not have this yet."),
            _ => return None,
        })
    }

    /// The icon a drag carries inside the window. Outside it, the HUD draws
    /// its own under this one.
    pub(super) fn spawn_ghost(&self, commands: &mut Commands, icon: &str, mouse: Vec2) -> Entity {
        let mut node = Node {
            position_type: PositionType::Absolute,
            width: self.px(at::SLOT),
            height: self.px(at::SLOT),
            ..default()
        };
        place_ghost(&mut node, mouse, self.scale);
        let mut ghost = commands.spawn((Floating, node, GlobalZIndex(30)));
        if let Some(Some(picture)) = self.state.icons.get(icon) {
            ghost.insert(
                ImageNode::new(picture.clone()).with_color(Color::srgba(1.0, 1.0, 1.0, 0.85)),
            );
        }
        ghost.id()
    }
}

/// The row and the column of the ability the choices of row `n` change.
/// SWTOR ties the choices at levels 39 and 23 to the new ability of the row
/// under them.
fn tied_to(styles: &data::Styles, n: usize) -> Option<(usize, usize)> {
    let row = styles.sheet.tree.get(n)?;
    if !matches!(row.level, 23 | 39) || row.choices.is_empty() {
        return None;
    }
    let column = data::tree_places(styles, n + 1)
        .columns
        .iter()
        .rposition(Option::is_some)?;
    Some((n + 1, column))
}
