//! Draws the Escape menu, the Abilities window and the vendor window with the
//! shared theme. Every place is in design units ([`super::layout`]).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};

use bevy::prelude::*;
use bevy::text::LetterSpacing;
use bevy::ui::widget::ImageNode;

use super::super::Slot;
use super::super::currencies::prices_text;
use super::super::inventory_ui::PlayerInventory;
use super::super::kit::{Left, Paint, Parent, Right, Tip};
use super::super::sheet_ui::data::{ability_tip, item_tip_with, quality_colour, with_unmet};
use super::super::ui_theme::{self, ButtonKind};
use super::super::vendor::VendorSession;
use super::{
    Act, Entry, FILTERS, Loose, MENU, OTHER_GROUPS, Page, Part, Pull, Rim, Root, Row, SORTS, Win,
    WindowsState, layout as at, targets,
};
use crate::menu_focus::{Actions, Axis, MenuList, MenuTarget, symbols};
use crate::taxi::credits_text;

const WELL: Color = Color::srgba(0.004, 0.012, 0.026, 0.92);
const GREEN: Color = Color::srgb(0.41, 0.85, 0.56);
const DIM: f32 = 0.45;
const ICON: f32 = 50.0;

pub(super) struct View<'a> {
    pub state: &'a WindowsState,
    /// The abilities listed, and the seconds left of those on cooldown.
    pub abilities: &'a [&'a Slot],
    pub waits: &'a HashMap<u32, i64>,
    /// The combat style's name.
    pub style: &'a str,
    pub rows: &'a [Row],
    pub vendor: &'a VendorSession,
    pub inventory: &'a PlayerInventory,
    pub credits: i64,
    pub paint: Paint,
}

impl std::ops::Deref for View<'_> {
    type Target = Paint;

    fn deref(&self) -> &Paint {
        &self.paint
    }
}

pub(super) fn spawn_root(commands: &mut Commands, win: Win) -> Entity {
    commands
        .spawn((
            Root,
            // Between the parts too, a click stays in the window.
            Part(win, Act::Block),
            Node {
                position_type: PositionType::Absolute,
                overflow: Overflow::clip(),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                ..default()
            },
            GlobalZIndex(20),
            Visibility::Hidden,
        ))
        .id()
}

pub(super) fn place_ghost(node: &mut Node, mouse: Vec2) {
    (node.left, node.top) = (Val::Px(mouse.x - ICON * 0.5), Val::Px(mouse.y - ICON * 0.5));
}

/// The icon a drag carries over the Bevy windows. Elsewhere the HUD draws its
/// own under this one.
pub(super) fn spawn_ghost(
    commands: &mut Commands,
    picture: Option<Handle<Image>>,
    mouse: Vec2,
) -> Entity {
    let mut node = Node {
        position_type: PositionType::Absolute,
        width: Val::Px(ICON),
        height: Val::Px(ICON),
        ..default()
    };
    place_ghost(&mut node, mouse);
    let mut ghost = commands.spawn((Loose, node, GlobalZIndex(30)));
    if let Some(picture) = picture {
        ghost.insert(ImageNode::new(picture).with_color(Color::srgba(1.0, 1.0, 1.0, 0.85)));
    }
    ghost.id()
}

/// Lets a gamepad reach a part.
fn reach(part: &mut EntityCommands, target: Option<MenuTarget>) {
    if let Some(target) = target {
        part.insert(target);
    }
}

fn has_junk(inventory: &PlayerInventory) -> bool {
    super::super::vendor::has_junk(inventory)
}

/// The tooltip of a part. While the gamepad is in use, it names the gamepad's
/// buttons in place of the mouse's.
pub(super) fn tip(
    act: Act,
    abilities: &[&Slot],
    vendor: &VendorSession,
    inventory: &PlayerInventory,
) -> Option<Tip> {
    let pad = symbols::pad_in_use();
    let mut tip = tip_text(act, abilities, vendor, inventory, pad)?;
    if pad {
        let lines = pad_lines(act, abilities).into_iter();
        tip.lines
            .extend(lines.map(|line| (line, ui_theme::TEXT_HEADER_CYAN)));
    }
    Some(tip)
}

/// What the gamepad's buttons do on a row.
fn pad_lines(act: Act, abilities: &[&Slot]) -> Vec<String> {
    let trade = |label: &'static str, drag: bool| Actions {
        second: Some(label.into()),
        options: Some("Options".into()),
        drag,
        ..default()
    };
    let actions = match act {
        Act::Ability(id) => match abilities.iter().find(|s| s.id == id) {
            Some(slot) => targets::ability(slot, false).actions,
            None => return Vec::new(),
        },
        Act::Offer(_) => trade("Buy", true),
        Act::Buyback(_) => trade("Buy back", true),
        Act::Repair(_) => trade("Repair", false),
        _ => return Vec::new(),
    };
    symbols::tip_lines(&actions)
}

fn tip_text(
    act: Act,
    abilities: &[&Slot],
    vendor: &VendorSession,
    inventory: &PlayerInventory,
    pad: bool,
) -> Option<Tip> {
    let mouse = |hint: &'static str| if pad { "" } else { hint };
    Some(match act {
        Act::Ability(id) => {
            let a = &abilities.iter().find(|s| s.id == id)?.ability;
            let hint = if a.is_passive {
                ""
            } else {
                "Click to use. Drag to a quickbar."
            };
            let hint = mouse(hint);
            ability_tip(&a.name, &a.description, a.is_passive, a.cooldown, hint)
        }
        Act::Offer(id) => {
            let x = vendor.find_offer(id)?;
            let price = ("Price", i64::from(x.buy_price));
            let hint = mouse("Right-click to buy");
            let tip = item_tip_with(&x.item, &x.armor_type, None, price, hint);
            let mut tip = with_unmet(tip, &inventory.unmet_record(&x.fqn));
            if !x.currency_prices.is_empty() {
                let line = format!("Also costs {}", prices_text(&x.currency_prices));
                tip.lines.push((line, ui_theme::TEXT_MUTED));
            }
            tip
        }
        Act::Buyback(id) => {
            let n = (id & !super::super::vendor::VENDOR_BUYBACK_ID_BASE) as usize;
            let x = vendor.buyback.get(n)?;
            let price = ("Buyback Price", i64::from(x.price));
            let hint = mouse("Right-click to buy back");
            item_tip_with(&x.item, &x.armor_type, None, price, hint)
        }
        Act::Repair(id) => {
            let damaged = inventory.damaged_equipped_items();
            let (item, cost, now, most) = damaged.iter().find(|x| x.0.id == id)?;
            let armour = inventory
                .item_armor_types
                .get(&id)
                .map_or("", String::as_str);
            let price = ("Repair Cost", i64::from(*cost));
            item_tip_with(
                item,
                armour,
                Some((*now, *most)),
                price,
                mouse("Right-click to repair"),
            )
        }
        Act::RepairAll => Tip::plain(
            "Repair All",
            format!(
                "Cost: {} credits",
                credits_text(i64::from(inventory.total_repair_cost()))
            ),
        ),
        Act::SellJunk => Tip::plain("Sell Junk", "Sells every item of the lowest quality."),
        Act::Missing(what) => Tip::plain(what, "OpenHero does not have this yet."),
        _ => return None,
    })
}

/// A hasher that text is written into.
struct Print(std::collections::hash_map::DefaultHasher);

impl std::fmt::Write for Print {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        s.hash(&mut self.0);
        Ok(())
    }
}

impl View<'_> {
    /// Changes when something the window shows does.
    pub(super) fn fingerprint(&self, win: Win) -> u64 {
        let mut h = Print(Default::default());
        let s = self.state;
        let fonts = self.font.is_some() && self.bold.is_some();
        let _ = write!(h, "{win:?}{}{fonts}", self.scale);
        match win {
            Win::Escape => {}
            Win::Abilities => {
                let _ = write!(
                    h,
                    "{:?}{:?}{}{}{}",
                    s.first.get(&win),
                    s.pull,
                    s.typing,
                    s.search,
                    self.style
                );
                for x in self.abilities {
                    let wait = self.waits.get(&x.id);
                    let _ = write!(
                        h,
                        "{} {} {} {} {wait:?}",
                        x.id, x.ability.level, x.in_range, x.is_in_use
                    );
                }
            }
            Win::Vendor => {
                let _ = write!(
                    h,
                    "{:?}{:?}{:?}{}{}{:?}{}{}{}{}",
                    s.first.get(&win),
                    s.pull,
                    s.page,
                    s.filter,
                    s.sort,
                    self.rows,
                    self.credits,
                    self.vendor.can_repair,
                    self.inventory.total_repair_cost(),
                    has_junk(self.inventory)
                );
            }
        }
        h.0.finish().max(1)
    }

    pub(super) fn draw(&self, win: Win, root: &mut Parent) {
        match win {
            Win::Escape => self.menu(root),
            Win::Abilities => self.ability_window(root),
            Win::Vendor => self.vendor_window(root),
        }
    }

    // --- Pieces ---------------------------------------------------------------

    /// A dark card behind a group of parts.
    fn card(&self, to: &mut Parent, (x, y, w, h): (f32, f32, f32, f32)) {
        to.spawn((
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                ..self.place(x, y, w, h)
            },
            BackgroundColor(ui_theme::PANEL_BG),
            ui_theme::panel_gradient(),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
    }

    fn button(
        &self,
        to: &mut Parent,
        (x, y, w, h): (f32, f32, f32, f32),
        label: &str,
        part: Part,
        on: bool,
    ) {
        let (bg, border, tone) = ui_theme::button_colors(ButtonKind::Secondary, on);
        let mut made = to.spawn((
            part,
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..self.place(x, y, w, h)
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ));
        if on {
            made.insert((
                Rim(border),
                ui_theme::button_gradient(ButtonKind::Secondary),
            ));
        }
        reach(&mut made, targets::part(part));
        made.with_children(|b| {
            b.spawn((
                Text::new(label),
                ui_theme::text_font(self.font.as_ref(), 14.0 * self.scale),
                TextColor(tone),
                TextLayout::no_wrap(),
                LetterSpacing::Px(1.0 * self.scale),
            ));
        });
    }

    /// A pulldown, closed. [`Self::pulled`] draws the list of the open one.
    fn pulldown(&self, to: &mut Parent, (x, y, w): (f32, f32, f32), label: &str, part: Part) {
        let on = !matches!(part.1, Act::Missing(_));
        let (bg, border) = ui_theme::input_colors(false);
        let mut made = to.spawn((
            part,
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                ..self.place(x, y, w, 28.0)
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ));
        if on {
            made.insert(Rim(border));
        }
        reach(&mut made, targets::part(part));
        let tone = ui_theme::TEXT_HEADER_CYAN.with_alpha(if on { 1.0 } else { DIM });
        let mid = y + 14.0;
        self.write(
            to,
            (x + 10.0, mid, w - 34.0),
            Left,
            label,
            14.0,
            tone,
            false,
        );
        // The arrow: three lines, each shorter than the one over it.
        for n in 0..3 {
            let wide = 10.0 - 4.0 * n as f32;
            to.spawn((
                self.place(
                    x + w - 16.0 - wide * 0.5,
                    mid - 3.0 + 2.0 * n as f32,
                    wide,
                    2.0,
                ),
                BackgroundColor(tone),
            ));
        }
    }

    fn pulled(
        &self,
        to: &mut Parent,
        (x, y, w): (f32, f32, f32),
        (pull, chosen): (Pull, usize),
        entries: impl Iterator<Item = (String, Part)>,
    ) {
        for (n, (label, part)) in entries.enumerate() {
            let y = y + 28.0 + 26.0 * n as f32;
            let on = !matches!(part.1, Act::Missing(_));
            to.spawn((
                part,
                targets::choice(pull, n, part.1, n == chosen),
                Rim(ui_theme::BORDER_PANEL),
                Node {
                    border: UiRect::all(Val::Px(1.0)),
                    ..self.place(x, y, w, 26.0)
                },
                BackgroundColor(ui_theme::INPUT_BG.with_alpha(1.0)),
                BorderColor::all(ui_theme::BORDER_PANEL),
            ));
            let tone = ui_theme::TEXT_PRIMARY.with_alpha(if on { 1.0 } else { DIM });
            self.write(
                to,
                (x + 10.0, y + 13.0, w - 14.0),
                Left,
                label,
                14.0,
                tone,
                false,
            );
        }
    }

    fn icon(
        &self,
        to: &mut Parent,
        (x, y): (f32, f32),
        icon: &str,
        ring: Color,
        light: f32,
        part: Part,
    ) {
        to.spawn((
            part,
            Node {
                border: UiRect::all(self.px(1.6)),
                border_radius: ui_theme::radius(3.0),
                ..self.place(x, y, ICON, ICON)
            },
            BackgroundColor(WELL),
            BorderColor::all(ring),
        ))
        .with_children(|s| {
            if let Some(Some(picture)) = self.state.icons.get(icon) {
                s.spawn((
                    ImageNode::new(picture.clone()).with_color(Color::srgb(light, light, light)),
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                ));
            }
        });
    }

    /// The bar beside a list of `len` rows that shows `rows` of them.
    fn scroll(
        &self,
        to: &mut Parent,
        win: Win,
        (x, y, h): (f32, f32, f32),
        len: usize,
        rows: usize,
    ) {
        if len <= rows {
            return;
        }
        let size = rows as f32 / len as f32;
        let top = self.state.first(win, len, rows);
        let first = top as f32 / (len - rows) as f32;
        let part = Part(win, Act::Track);
        let mut track = to.spawn((
            part,
            // The rows out of view are not drawn, so a gamepad has to know
            // that the list goes on.
            MenuList {
                window: win.id().into(),
                list: targets::row_list(win, self.state.page).into(),
                axis: Axis::Down,
                before: top > 0,
                after: top + rows < len,
            },
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::MAX,
                ..self.place(x, y, 14.0, h)
            },
            BackgroundColor(WELL),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
        reach(&mut track, targets::part(part));
        track.with_children(|t| {
            t.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: self.px(2.0),
                    width: self.px(8.0),
                    top: Val::Percent(first * (1.0 - size) * 100.0),
                    height: Val::Percent(size * 100.0),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(ui_theme::TEXT_HEADER_CYAN),
            ));
        });
    }

    /// Credits with SWTOR's sign before them, against the right edge `x` or
    /// from the left edge.
    fn credits(&self, to: &mut Parent, (x, y, w): (f32, f32, f32), right: bool, n: i64, on: Color) {
        to.spawn(Node {
            justify_content: if right {
                JustifyContent::FlexEnd
            } else {
                JustifyContent::FlexStart
            },
            align_items: AlignItems::Center,
            column_gap: self.px(3.0),
            ..self.place(if right { x - w } else { x }, y - 12.0, w, 24.0)
        })
        .with_children(|b| {
            if let Some(sign) = self.state.sprites.as_ref().and_then(|s| s.get("credits")) {
                b.spawn((
                    ImageNode::new(sign.clone()),
                    Node {
                        width: self.px(15.0),
                        height: self.px(15.0),
                        ..default()
                    },
                ));
            }
            b.spawn((
                Text::new(credits_text(n)),
                ui_theme::text_font(self.font.as_ref(), 14.0 * self.scale),
                TextColor(on),
                TextLayout::no_wrap(),
            ));
        });
    }

    // --- The Escape menu --------------------------------------------------------

    fn menu(&self, to: &mut Parent) {
        let size = at::design(Win::Escape);
        self.card(to, (0.0, 0.0, size.x, size.y));
        for (n, (entry, label)) in MENU.into_iter().enumerate() {
            // SWTOR's tutorial window would open, with nothing in it.
            let act = match entry {
                Entry::Update => Act::Missing("Latest Update"),
                Entry::Tutorials => Act::Missing("Tutorials"),
                _ => Act::Menu(entry),
            };
            let on = !matches!(act, Act::Missing(_));
            let y = at::MENU_EDGE + at::MENU_PITCH * n as f32;
            let place = (at::MENU_EDGE, y, at::MENU_BUTTON.x, at::MENU_BUTTON.y);
            self.button(to, place, label, Part(Win::Escape, act), on);
        }
    }

    // --- The Abilities window -----------------------------------------------------

    fn ability_window(&self, to: &mut Parent) {
        const WIN: Win = Win::Abilities;
        let size = at::design(WIN);
        self.card(to, (0.0, 0.0, size.x, size.y));
        let typing = self.state.typing;
        let (bg, border) = ui_theme::input_colors(typing);
        let search = Part(WIN, Act::Search);
        let mut field = to.spawn((
            search,
            Rim(border),
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                ..self.place(20.0, 28.0, 220.0, 28.0)
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ));
        reach(&mut field, targets::part(search));
        let (shown, tone) = match (typing, self.state.search.as_str()) {
            (true, text) => (format!("{text}|"), ui_theme::TEXT_PRIMARY),
            (false, "") => ("Search".to_string(), ui_theme::TEXT_MUTED),
            (false, text) => (text.to_string(), ui_theme::TEXT_PRIMARY),
        };
        self.write(to, (30.0, 42.0, 200.0), Left, shown, 14.0, tone, false);
        let group = (300.0, 28.0, 190.0);
        self.pulldown(to, group, self.style, Part(WIN, Act::Open(Pull::Category)));

        let len = self.abilities.len();
        let first = self.state.first(WIN, len, at::ABILITY_ROWS);
        let tall = at::ABILITY_PITCH * at::ABILITY_ROWS as f32;
        self.scroll(
            to,
            WIN,
            (484.0, at::ABILITY_TOP, tall),
            len,
            at::ABILITY_ROWS,
        );
        if len == 0 {
            let none = "No ability has this name.";
            self.text(
                to,
                30.0,
                at::ABILITY_TOP + 20.0,
                none,
                14.0,
                ui_theme::TEXT_MUTED,
            );
        }
        let shown = self.abilities.iter().skip(first).take(at::ABILITY_ROWS);
        for (n, slot) in shown.enumerate() {
            let y = at::ABILITY_TOP + at::ABILITY_PITCH * n as f32;
            let a = &slot.ability;
            let part = Part(WIN, Act::Ability(slot.id));
            to.spawn((
                part,
                targets::ability(slot, n == 0),
                self.place(12.0, y, 466.0, 56.0),
            ));
            let wait = self.waits.get(&slot.id);
            let light = if wait.is_some() || !slot.in_range {
                DIM
            } else {
                1.0
            };
            let ring = if slot.is_in_use {
                ui_theme::BORDER_GOLD
            } else {
                ui_theme::BORDER_PANEL
            };
            self.icon(to, (17.0, y + 3.0), &a.icon, ring, light, part);
            if let Some(wait) = wait {
                let left = (42.0, y + 28.0, ICON);
                let white = ui_theme::TEXT_PRIMARY;
                self.write(
                    to,
                    left,
                    super::super::kit::Middle,
                    wait.to_string(),
                    18.0,
                    white,
                    true,
                );
            }
            let name = a.name.to_uppercase();
            let white = ui_theme::TEXT_PRIMARY;
            self.write(to, (76.0, y + 20.0, 350.0), Left, name, 14.5, white, true);
            let kind = if a.is_passive { "PASSIVE" } else { "ACTIVE" };
            self.text(to, 76.0, y + 39.0, kind, 12.0, ui_theme::TEXT_COUNT);
            if a.level > 0 {
                let level = a.level.to_string();
                self.write(
                    to,
                    (470.0, y + 28.0, 60.0),
                    Right,
                    level,
                    20.0,
                    white,
                    false,
                );
            }
            self.line(to, 76.0, y + 58.0, 394.0);
        }
        if self.state.pull == Some(Pull::Category) {
            let own = std::iter::once((
                self.style.to_string(),
                Part(WIN, Act::Pick(Pull::Category, 0)),
            ));
            let others = OTHER_GROUPS
                .into_iter()
                .map(|g| (g.to_string(), Part(WIN, Act::Missing(g))));
            self.pulled(to, group, (Pull::Category, 0), own.chain(others));
        }
    }

    // --- The vendor window ----------------------------------------------------------

    fn vendor_window(&self, to: &mut Parent) {
        const WIN: Win = Win::Vendor;
        let size = at::design(WIN);
        let s = self.state;
        self.card(to, (0.0, 0.0, size.x, at::VENDOR_CARD));
        // For sale has a pulldown for the disciplines between the other two.
        let (filter, sort) = if s.page == Page::Sale {
            let mid = (182.0, 6.0, 176.0);
            self.pulldown(to, mid, "All", Part(WIN, Act::Missing("Discipline Filter")));
            ((4.0, 6.0, 176.0), (360.0, 6.0, 176.0))
        } else {
            ((4.0, 6.0, 265.0), (271.0, 6.0, 265.0))
        };
        self.pulldown(
            to,
            filter,
            FILTERS[s.filter],
            Part(WIN, Act::Open(Pull::Filter)),
        );
        self.pulldown(to, sort, SORTS[s.sort], Part(WIN, Act::Open(Pull::Sort)));

        let len = self.rows.len();
        let first = s.first(WIN, len, at::VENDOR_ROWS);
        for n in 0..at::VENDOR_ROWS {
            let y = at::VENDOR_TOP + at::VENDOR_PITCH * n as f32;
            self.vendor_row(to, y, self.rows.get(first + n), n == 0);
        }
        let tall = at::VENDOR_PITCH * at::VENDOR_ROWS as f32 - 2.0;
        self.scroll(to, WIN, (518.0, at::VENDOR_TOP, tall), len, at::VENDOR_ROWS);

        let pages = [
            (Page::Sale, "FOR SALE"),
            (Page::Buyback, "BUY BACK"),
            (Page::Repair, "REPAIR"),
        ];
        for (n, (page, label)) in pages.into_iter().enumerate() {
            let on = page != Page::Repair || self.vendor.can_repair;
            let place = (2.0 + 140.0 * n as f32, at::VENDOR_TABS, 138.0, 28.0);
            self.page_tab(to, place, label, page, on);
        }

        let y = at::VENDOR_STRIP;
        let repair = self.vendor.can_repair && self.inventory.total_repair_cost() > 0;
        let part = |on: bool, act| Part(WIN, if on { act } else { Act::Block });
        let all = part(repair, Act::RepairAll);
        self.button(to, (2.0, y, 112.0, 26.0), "Repair All", all, repair);
        let guild = Part(WIN, Act::Missing("Guild Repair Funds"));
        let mut funds = to.spawn((
            guild,
            Node {
                border: UiRect::all(Val::Px(1.5)),
                border_radius: ui_theme::radius(3.0),
                ..self.place(126.0, y + 3.0, 20.0, 20.0)
            },
            BackgroundColor(WELL),
            BorderColor::all(ui_theme::BORDER_SUBTLE),
        ));
        reach(&mut funds, targets::part(guild));
        let faint = ui_theme::TEXT_HEADER_CYAN.with_alpha(DIM);
        self.text(to, 152.0, y + 13.0, "Guild Repair Funds", 14.0, faint);
        let junk = has_junk(self.inventory);
        let sell = part(junk, Act::SellJunk);
        self.button(to, (426.0, y, 112.0, 26.0), "Sell Junk", sell, junk);

        to.spawn((
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                ..self.place(378.0, at::VENDOR_MONEY, 160.0, 26.0)
            },
            BackgroundColor(WELL),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
        let mid = at::VENDOR_MONEY + 13.0;
        self.credits(to, (530.0, mid, 146.0), true, self.credits, GREEN);

        let list = match s.pull {
            Some(Pull::Filter) => Some((filter, &FILTERS[..], Pull::Filter, s.filter)),
            Some(Pull::Sort) => Some((sort, &SORTS[..], Pull::Sort, s.sort)),
            _ => None,
        };
        if let Some((place, labels, pull, chosen)) = list {
            let entries = labels
                .iter()
                .enumerate()
                .map(|(n, l)| (l.to_string(), Part(WIN, Act::Pick(pull, n))));
            self.pulled(to, place, (pull, chosen), entries);
        }
    }

    fn page_tab(
        &self,
        to: &mut Parent,
        (x, y, w, h): (f32, f32, f32, f32),
        label: &str,
        page: Page,
        on: bool,
    ) {
        let open = self.state.page == page;
        let (bg, border, tone) = ui_theme::pill_colors(open);
        let act = if on { Act::Page(page) } else { Act::Block };
        let part = Part(Win::Vendor, act);
        let mut made = to.spawn((
            part,
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::bottom(Val::Px(ui_theme::RADIUS_MD)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..self.place(x, y, w, h)
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ));
        if open {
            made.insert(ui_theme::pill_active_gradient());
        }
        reach(&mut made, targets::part(part));
        if on {
            made.insert(Rim(border));
        }
        made.with_children(|b| {
            b.spawn((
                Text::new(label),
                ui_theme::text_font(self.font.as_ref(), 14.0 * self.scale),
                TextColor(tone.with_alpha(if on { 1.0 } else { DIM })),
                TextLayout::no_wrap(),
            ));
        });
    }

    /// One row. Bought back items stand the other way round, as in SWTOR.
    fn vendor_row(&self, to: &mut Parent, y: f32, row: Option<&Row>, first: bool) {
        const WIN: Win = Win::Vendor;
        let back = self.state.page == Page::Buyback;
        let (icon, card) = if back { (458.0, 6.0) } else { (6.0, 62.0) };
        let act = row.map_or(Act::Block, |r| r.act);
        let mut made = to.spawn((
            Part(WIN, act),
            Node {
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                ..self.place(card, y, 448.0, 54.0)
            },
            BackgroundColor(ui_theme::ROW_BG.with_alpha(if row.is_some() { 0.88 } else { 0.4 })),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
        let Some(row) = row else { return };
        made.insert((
            Rim(ui_theme::BORDER_PANEL),
            targets::row(self.state.page, row, first),
        ));
        let tone = quality_colour(row.quality);
        self.icon(to, (icon, y + 2.0), &row.icon, tone, 1.0, Part(WIN, act));
        let price = if row.affordable {
            GREEN
        } else {
            ui_theme::TEXT_DANGER
        };
        let mid = y + 18.0;
        let name = row.name.as_str();
        if back {
            self.write(to, (444.0, mid, 310.0), Right, name, 14.0, tone, false);
            self.credits(to, (16.0, mid, 110.0), false, i64::from(row.price), price);
        } else {
            self.write(to, (72.0, mid, 310.0), Left, name, 14.0, tone, false);
            // A price in currencies stands under the credits, or alone.
            let others = !row.currencies.is_empty();
            if !others || row.price > 0 {
                let y = if others { mid - 9.0 } else { mid };
                self.credits(to, (502.0, y, 110.0), true, i64::from(row.price), price);
            }
            if others {
                let y = if row.price > 0 { mid + 9.0 } else { mid };
                let text = prices_text(&row.currencies);
                self.write(to, (502.0, y, 220.0), Right, &text, 12.5, price, false);
            }
        }
    }
}
