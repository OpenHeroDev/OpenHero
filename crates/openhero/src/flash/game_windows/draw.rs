//! Draws the Escape menu, the Abilities window and the vendor window with
//! SWTOR's own controls ([`super::super::retail_ui`]). Every place is in design
//! units ([`super::layout`]).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};

use bevy::prelude::*;
use bevy::text::LetterSpacing;
use bevy::ui::widget::ImageNode;

use super::super::Slot;
use super::super::currencies::prices_text;
use super::super::inventory_ui::PlayerInventory;
use super::super::kit::{Left, Middle, Paint, Parent, Right, Tip};
use super::super::retail_ui::{
    self as retail, CAN_PAY, CANNOT_PAY, MONEY, Quality, RetailControl, RetailFollows, SIZE_BODY,
    SIZE_SMALL, Style, TEXT, widgets,
};
use super::super::sheet_ui::data::{ability_tip, item_tip_with, with_unmet};
use super::super::ui_theme;
use super::super::vendor::VendorSession;
use super::{
    Act, Entry, FILTERS, Loose, MENU, OTHER_GROUPS, Page, Part, Pull, Root, Row, SORTS, Win,
    WindowsState, layout as at, pointer_on, targets,
};
use crate::menu_focus::{Actions, Axis, MenuList, MenuTarget, symbols};
use crate::taxi::credits_text;

/// How bright the icon of an ability is that cannot be used now.
const DIM: f32 = 0.45;
const ICON: f32 = 50.0;
/// The size of an ability's level.
const SIZE_LEVEL: f32 = 20.0;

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
    /// The part under the pointer, and the one that a button is held on. New
    /// controls begin with the right look, so that drawing a window again
    /// does not make the lit control flicker.
    pub lit: Option<Part>,
    pub held: Option<Part>,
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
                // The edge of a panel's art is a little outside of the panel.
                overflow_clip_margin: OverflowClipMargin::border_box().with_margin(3.0),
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
        tip.lines.extend(lines.map(|line| (line, TEXT)));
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

    fn retail(&self) -> Style {
        Style::from(&self.paint)
    }

    /// The state of a part's control. The window finds out itself what the
    /// pointer is over and plays the sounds itself.
    fn control(&self, part: Part, selected: bool, disabled: bool) -> RetailControl {
        RetailControl {
            selected,
            disabled,
            pointer: Some(pointer_on(part, self.lit, self.held)),
            ..default()
        }
    }

    /// Text with its middle at height `y` and a gap between its letters.
    fn spaced(
        &self,
        to: &mut Parent,
        (x, y, width): (f32, f32, f32),
        text: &str,
        size: f32,
        gap: f32,
        tone: Color,
    ) {
        to.spawn(Node {
            align_items: AlignItems::Center,
            overflow: Overflow::clip_x(),
            ..self.place(x, y - 24.0, width, 48.0)
        })
        .with_child((
            Text::new(text),
            ui_theme::text_font(self.font.as_ref(), size * self.scale),
            TextColor(tone),
            TextLayout::no_wrap(),
            LetterSpacing::Px(gap * self.scale),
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
        let state = self.control(part, false, !on);
        let node = self.place(x, y, w, h);
        let plain = retail::Part::ButtonPlain;
        let mut made = widgets::button(to, &self.retail(), node, plain, label, state);
        made.insert(part);
        reach(&mut made, targets::part(part));
    }

    /// A pulldown, closed. [`Self::pulled`] draws the list of the open one.
    fn pulldown(&self, to: &mut Parent, (x, y, w): (f32, f32, f32), label: &str, part: Part) {
        let open = matches!(part.1, Act::Open(pull) if self.state.pull == Some(pull));
        let state = self.control(part, open, matches!(part.1, Act::Missing(_)));
        let node = self.place(x, y, w, at::PULLDOWN);
        let mut made = widgets::dropdown(to, &self.retail(), node, label, state);
        made.insert(part);
        reach(&mut made, targets::part(part));
    }

    /// The list of the open pulldown. Its rows lie on it and are not its
    /// children, so that a gamepad finds them as it finds every other part.
    fn pulled(
        &self,
        to: &mut Parent,
        (x, y, w): (f32, f32, f32),
        (pull, chosen): (Pull, usize),
        entries: impl ExactSizeIterator<Item = (String, Part)>,
    ) {
        let style = self.retail();
        let top = y + at::PULLDOWN;
        let tall = at::PULLED_ROW * entries.len() as f32;
        widgets::dropdown_list(to, &style, self.place(x, top, w, tall))
            .insert(Part(pull.win(), Act::Block));
        for (n, (label, part)) in entries.enumerate() {
            let y = top + at::PULLED_ROW * n as f32;
            let state = self.control(part, n == chosen, matches!(part.1, Act::Missing(_)));
            let node = self.place(x, y, w, at::PULLED_ROW);
            widgets::dropdown_row(to, &style, node, &label, state)
                .insert((part, targets::choice(pull, n, part.1, n == chosen)));
        }
    }

    /// A slot with an icon. It glows while `glows` is set.
    #[allow(clippy::too_many_arguments)]
    fn icon(
        &self,
        to: &mut Parent,
        (x, y): (f32, f32),
        icon: &str,
        quality: Option<Quality>,
        glows: bool,
        light: f32,
        part: Part,
    ) {
        let slot = widgets::Slot {
            quick: false,
            filled: true,
            quality,
        };
        let state = self.control(part, glows, false);
        let node = self.place(x, y, ICON, ICON);
        let mut made = widgets::slot(to, &self.retail(), node, slot, state);
        made.insert(part);
        if let Some(Some(picture)) = self.state.icons.get(icon) {
            made.with_child((
                ImageNode::new(picture.clone()).with_color(Color::srgb(light, light, light)),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
            ));
        }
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
        let style = self.retail();
        let (track, thumb) = at::SCROLL_BAR;
        let node = self.place(x, y, track.natural_size().x, h);
        let back = BackgroundColor(ui_theme::INPUT_BG);
        if len <= rows {
            // SWTOR's Abilities window shows the empty track as well. Without it,
            // the margin at the right would be wider than the one at the left.
            to.spawn((node, style.part(track), back));
            return;
        }
        let size = rows as f32 / len as f32;
        let top = self.state.first(win, len, rows);
        let first = top as f32 / (len - rows) as f32;
        let part = Part(win, Act::Track);
        let state = self.control(part, false, false);
        let mut made = to.spawn((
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
            node,
            style.part(track),
            back,
            state.clone(),
        ));
        reach(&mut made, targets::part(part));
        made.with_child((
            Node {
                position_type: PositionType::Absolute,
                left: self.px(2.0),
                right: self.px(2.0),
                top: Val::Percent(first * (1.0 - size) * 100.0),
                height: Val::Percent(size * 100.0),
                ..default()
            },
            style.part(thumb),
            BackgroundColor(ui_theme::BORDER_ACCENT),
            // The whole bar takes the pointer, and the thumb shows it.
            state,
            RetailFollows,
        ));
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
                ui_theme::text_font(self.font.as_ref(), SIZE_BODY * self.scale),
                TextColor(on),
                TextLayout::no_wrap(),
            ));
        });
    }

    // --- The Escape menu --------------------------------------------------------

    fn menu(&self, to: &mut Parent) {
        for (n, (entry, label)) in MENU.into_iter().enumerate() {
            // SWTOR's tutorial window would open, with nothing in it.
            let act = match entry {
                Entry::Update => Act::Missing("Latest Update"),
                Entry::Tutorials => Act::Missing("Tutorials"),
                _ => Act::Menu(entry),
            };
            let on = !matches!(act, Act::Missing(_));
            let y = at::MENU_EDGE.y + at::MENU_PITCH * n as f32;
            let place = (at::MENU_EDGE.x, y, at::MENU_BUTTON.x, at::MENU_BUTTON.y);
            self.button(to, place, label, Part(Win::Escape, act), on);
        }
    }

    // --- The Abilities window -----------------------------------------------------

    fn ability_window(&self, to: &mut Parent) {
        const WIN: Win = Win::Abilities;
        let style = self.retail();
        // SWTOR has a dark panel over the whole inside.
        let Vec2 { x, y } = at::design(WIN);
        let (frame, plain) = (retail::Part::ContentFrame, retail::Look::Normal);
        widgets::panel(to, &style, self.place(0.0, 0.0, x, y), frame, plain);
        let typing = self.state.typing;
        let search = Part(WIN, Act::Search);
        let (x, y, w, h) = at::SEARCH;
        let text = self.state.search.as_str();
        let hint = if typing || !text.is_empty() {
            ""
        } else {
            "Search"
        };
        let state = self.control(search, typing, false);
        let node = self.place(x, y, w, h);
        let mut field = widgets::text_input(to, &style, node, "", hint, state);
        field.insert(search);
        reach(&mut field, targets::part(search));
        // What is typed is white, as in SWTOR. The line is the caret.
        let typed = format!("{text}{}", if typing { "|" } else { "" });
        if !typed.is_empty() {
            let place = (x + 10.0, y + h * 0.5, w - 20.0);
            self.write(to, place, Left, typed, SIZE_BODY, Color::WHITE, false);
        }
        let group = at::CATEGORY;
        self.pulldown(to, group, self.style, Part(WIN, Act::Open(Pull::Category)));

        let len = self.abilities.len();
        let first = self.state.first(WIN, len, at::ABILITY_ROWS);
        let tall = at::ABILITY_PITCH * at::ABILITY_ROWS as f32;
        let bar = (at::ABILITY_SCROLL, at::ABILITY_TOP, tall);
        self.scroll(to, WIN, bar, len, at::ABILITY_ROWS);
        if len == 0 {
            let none = "No ability has this name.";
            self.text(to, 30.0, at::ABILITY_TOP + 20.0, none, SIZE_BODY, TEXT);
        }
        let shown = self.abilities.iter().skip(first).take(at::ABILITY_ROWS);
        for (n, slot) in shown.enumerate() {
            let (x, y) = (
                at::ABILITY_LEFT,
                at::ABILITY_TOP + at::ABILITY_PITCH * n as f32,
            );
            let a = &slot.ability;
            let part = Part(WIN, Act::Ability(slot.id));
            // The line over the row is part of its art.
            let wide = retail::Part::ListRowWide;
            let node = self.place(x, y, at::ABILITY_ROW.x, at::ABILITY_ROW.y);
            let state = self.control(part, false, false);
            widgets::list_row(to, &style, node, wide, "", state)
                .insert((part, targets::ability(slot, n == 0)));
            let wait = self.waits.get(&slot.id);
            let light = if wait.is_some() || !slot.in_range {
                DIM
            } else {
                1.0
            };
            let icon = (x + at::ABILITY_ICON.x, y + at::ABILITY_ICON.y);
            self.icon(to, icon, &a.icon, None, slot.is_in_use, light, part);
            let white = Color::WHITE;
            if let Some(wait) = wait {
                let middle = (icon.0 + ICON * 0.5, icon.1 + ICON * 0.5, ICON);
                let wait = wait.to_string();
                self.write(to, middle, Middle, wait, 18.0, white, true);
            }
            let name = a.name.to_uppercase();
            let text = x + 64.5;
            self.spaced(to, (text, y + 20.0, 330.0), &name, SIZE_BODY, 1.0, white);
            let kind = if a.is_passive { "PASSIVE" } else { "ACTIVE" };
            let grey = white.with_alpha(0.8);
            self.spaced(to, (text, y + 38.0, 330.0), kind, SIZE_SMALL, 2.0, grey);
            if a.level > 0 {
                let level = a.level.to_string();
                let middle = (x + 425.0, y + 30.0, 40.0);
                self.write(to, middle, Middle, level, SIZE_LEVEL, white, false);
            }
        }
        if self.state.pull == Some(Pull::Category) {
            let mut entries = vec![(
                self.style.to_string(),
                Part(WIN, Act::Pick(Pull::Category, 0)),
            )];
            entries.extend(OTHER_GROUPS.map(|g| (g.to_string(), Part(WIN, Act::Missing(g)))));
            self.pulled(to, group, (Pull::Category, 0), entries.into_iter());
        }
    }

    // --- The vendor window ----------------------------------------------------------

    fn vendor_window(&self, to: &mut Parent) {
        const WIN: Win = Win::Vendor;
        let style = self.retail();
        let s = self.state;
        let pages = [
            (Page::Sale, "FOR SALE"),
            (Page::Buyback, "BUY BACK"),
            (Page::Repair, "REPAIR"),
        ];
        for (n, (page, label)) in pages.into_iter().enumerate() {
            let on = page != Page::Repair || self.vendor.can_repair;
            self.page_tab(to, n, label, page, on);
        }

        let (x, y, w, h) = at::VENDOR_FRAME;
        let frame = retail::Part::ContentFrame;
        let plain = retail::Look::Normal;
        widgets::panel(to, &style, self.place(x, y, w, h), frame, plain);
        // For sale has a pulldown for the disciplines between the other two.
        let (filter, sort) = if s.page == Page::Sale {
            let [filter, mid, sort] = at::SALE_PULLDOWNS;
            self.pulldown(to, mid, "All", Part(WIN, Act::Missing("Discipline Filter")));
            (filter, sort)
        } else {
            let [filter, sort] = at::OTHER_PULLDOWNS;
            (filter, sort)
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
        let tall = at::VENDOR_PITCH * (at::VENDOR_ROWS - 1) as f32 + at::VENDOR_PANEL.y;
        let bar = (at::VENDOR_SCROLL, at::VENDOR_TOP + 3.0, tall);
        self.scroll(to, WIN, bar, len, at::VENDOR_ROWS);

        let (y, tall) = (at::VENDOR_STRIP, at::MENU_BUTTON.y);
        let (wide, end) = (at::VENDOR_BUTTON, x + w);
        let repair = self.vendor.can_repair && self.inventory.total_repair_cost() > 0;
        let part = |on: bool, act| Part(WIN, if on { act } else { Act::Block });
        let all = part(repair, Act::RepairAll);
        self.button(to, (x, y, wide, tall), "Repair All", all, repair);
        let guild = Part(WIN, Act::Missing("Guild Repair Funds"));
        let state = self.control(guild, false, true);
        let node = self.place(x + wide + 12.0, y, 200.0, tall);
        let mut funds = widgets::checkbox(to, &style, node, "Guild Repair Funds", state);
        funds.insert(guild);
        reach(&mut funds, targets::part(guild));
        let junk = has_junk(self.inventory);
        let sell = part(junk, Act::SellJunk);
        let place = (end - wide, y, wide, tall);
        self.button(to, place, "Sell Junk", sell, junk);

        // SWTOR's box for the player's money looks like a text box.
        let (x, y, w, h) = at::VENDOR_MONEY;
        to.spawn((
            self.place(x, y, w, h),
            style.part(retail::Part::TextInput),
            BackgroundColor(ui_theme::INPUT_BG),
        ));
        let money = (x + w - 7.0, y + h * 0.5, w - 14.0);
        self.credits(to, money, true, self.credits, MONEY);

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

    fn page_tab(&self, to: &mut Parent, n: usize, label: &str, page: Page, on: bool) {
        let (x, y, w, h) = at::VENDOR_TAB;
        let act = if on { Act::Page(page) } else { Act::Block };
        let part = Part(Win::Vendor, act);
        let state = self.control(part, self.state.page == page, !on);
        let node = self.place(x + at::VENDOR_TAB_PITCH * n as f32, y, w, h);
        let kind = retail::Part::TabVendor;
        let mut made = widgets::tab(to, &self.retail(), node, kind, label, state);
        made.insert(part);
        reach(&mut made, targets::part(part));
    }

    /// One row. Bought back items stand the other way round, as in SWTOR. The
    /// panel beside the slot has the look of a plain button, which is the
    /// nearest shared art: a dark panel with a blue rim that lights up under
    /// the pointer.
    fn vendor_row(&self, to: &mut Parent, y: f32, row: Option<&Row>, first: bool) {
        const WIN: Win = Win::Vendor;
        let back = self.state.page == Page::Buyback;
        let (icon, panel) = at::vendor_row(back);
        let act = row.map_or(Act::Block, |r| r.act);
        let part = Part(WIN, act);
        let node = self.place(panel, y + 3.0, at::VENDOR_PANEL.x, at::VENDOR_PANEL.y);
        let state = self.control(part, false, row.is_none());
        let plain = retail::Part::ButtonPlain;
        let mut made = widgets::list_row(to, &self.retail(), node, plain, "", state);
        made.insert(part);
        let Some(row) = row else { return };
        made.insert(targets::row(self.state.page, row, first));
        let quality = Quality::from_number(row.quality);
        let tone = retail::quality_colour(quality);
        let slot = (icon, y + 3.0);
        self.icon(to, slot, &row.icon, Some(quality), false, 1.0, part);
        let price = if row.affordable { CAN_PAY } else { CANNOT_PAY };
        let mid = y + 18.0;
        let name = row.name.as_str();
        let (left, right) = (panel + 10.0, panel + at::VENDOR_PANEL.x - 8.0);
        if back {
            self.write(to, (right, mid, 310.0), Right, name, SIZE_BODY, tone, false);
            self.credits(to, (left, mid, 100.0), false, i64::from(row.price), price);
        } else {
            self.write(to, (left, mid, 310.0), Left, name, SIZE_BODY, tone, false);
            // A price in currencies stands under the credits, or alone.
            let others = !row.currencies.is_empty();
            if !others || row.price > 0 {
                let y = if others { mid - 5.0 } else { mid };
                self.credits(to, (right, y, 100.0), true, i64::from(row.price), price);
            }
            if others {
                let y = if row.price > 0 { mid + 13.0 } else { mid };
                let text = prices_text(&row.currencies);
                let place = (right, y, 220.0);
                self.write(to, place, Right, &text, SIZE_SMALL, price, false);
            }
        }
    }
}
