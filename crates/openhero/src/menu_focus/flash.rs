//! Connects the windows of SWTOR's movie to the menu focus.
//!
//! The HUD thread lists the parts of one window at a time, so this module
//! asks for the window that has the focus. It never waits for the answer. The
//! parts of the other windows stay as they were last seen.
//!
//! One conversion serves every window. What a window needs beyond it stands
//! in [`RULES`], one line for each exception.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use flash_hud::{FlashPart, FlashParts, OpenKind, PartKind, PartRect, PartView, PartsTarget};

use super::{
    Axis, Closer, Dir, Label, Layer, MenuAct, MenuFocus, MenuFocusSet, MenuList, MenuPointer,
    MenuPress, MenuScroll, MenuTarget, MenuTargets, MenuWindows, Name, Neighbour, OpenWindow,
    Reported, ScrollBy, TargetId, TargetKey, WindowId, WindowTraits, ids,
};
use crate::flash::Overlay;
use crate::flash::input::{
    PadOnMovie, click_at, close_companions, follow_companions, leave_field, shows_main_bars,
    wheel_at,
};

/// The list that drops down from a button of the window below it. The movie
/// draws it outside that window and does not count it as one of its own.
const DROP_LIST: &str = "movie_drop_list";
/// The clip that holds those lists.
const DROP_LAYER: &str = "_level0.pullDownLayer";
/// The quickbars, which take a carried icon. Their slots are `bar/1` and on.
const QUICKBAR: &str = "quickbar";
const QUICKBAR_SLOTS: usize = 12;
const COLLECTIONS: &str = "CollectionsWindow";
const COMPANIONS: &str = "AllianceWindow";
const CREW: &str = "CrewWindow";
/// The name that character select has in the rules. The movie draws it on the
/// whole stage and not in a window.
const SCREEN: &str = "Screen";

/// The movie's windows that `windows::collect` finds by a flag of the game,
/// and the names they have there.
const FLAGGED: &[(&str, &str)] = &[
    (ids::MISSION_LOG, "LogWindow"),
    (ids::MAP, "WorldMap"),
    (ids::GALAXY_MAP, "GalaxyMapWindow"),
    (ids::SHIP, "ShipSheet"),
    (ids::CREW_SKILLS, CREW),
    (ids::LAYOUT_EDITOR, "EditLayoutWindow"),
    (ids::TAXI, "TaxiWindow"),
    (ids::ELEVATOR, "ElevatorBoardWindow"),
    (ids::REWARDS, "MissionRewardWindow"),
    (ids::LOOT, "LootWindow"),
    (ids::DEFEAT, "DeathWindow"),
];

/// What the menu focus calls one of the movie's windows.
pub(crate) fn movie_window_id(movie: &str) -> &str {
    let flagged = FLAGGED.iter().find(|(_, name)| *name == movie);
    flagged.map_or(movie, |(id, _)| *id)
}

/// The names of the buttons that close a window. B does the same, so the
/// focus never goes to them.
const CLOSE_BUTTONS: &[&str] = &["mc_closeButton", "mc_btn_x", "btnClose", "btnExit"];

/// What is different about some parts of a window.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    /// The focus never goes there.
    Ignore,
    /// The focus starts there.
    First,
    /// The name of what A does.
    Click(&'static str),
    /// Only a right click does something, so A does that too.
    RightOnly(&'static str),
    /// It cannot be picked up, and X does nothing.
    Plain,
    /// It stays in reach while it is disabled, but A does nothing.
    StaysDisabled,
    /// Without a text there is nothing in it.
    SkipEmpty,
    /// The same for a row of character select. A button on it needs no text.
    SkipRowWithoutText,
}

struct Rule {
    /// The movie's name of the window, or `Dialog`, or [`SCREEN`].
    window: &'static str,
    /// A piece of the part's path.
    part: &'static str,
    does: Does,
}

const fn rule(window: &'static str, part: &'static str, does: Does) -> Rule {
    Rule { window, part, does }
}

/// Every exception. All lines that fit a part count, in this order.
#[rustfmt::skip]
const RULES: &[Rule] = &[
    // Questions start on No. A message has only the first button. A question
    // that wants a typed word starts on its field, which is above the buttons.
    rule("Dialog", "mc_button1", Does::First),
    rule("Dialog", "mc_inputTextbox", Does::First),
    // An item of a body is taken with a right click. A does that, and X takes
    // everything ([`second_of`]).
    rule("LootWindow", "LootItem", Does::RightOnly("Take")),
    rule("LootWindow", "LootItem", Does::SkipEmpty),
    rule("LootWindow", "mc_takeAllButton", Does::Click("Take all")),
    rule("MissionRewardWindow", "mc_rewardContainer", Does::First),
    rule("MissionRewardWindow", "mc_rewardContainer", Does::Plain),
    rule("MissionRewardWindow", "mc_rewardContainer", Does::Click("Choose")),
    rule("MissionRewardWindow", "mc_acceptButton", Does::Click("Accept")),
    // Mail. Nothing can be put in a letter.
    rule("Mail", "mc_headerBody", Does::First),
    rule("Mail", "mc_headerBody", Does::Click("Open")),
    rule("Mail", "mc_select", Does::Click("Mark")),
    rule("Mail", "mc_getAttachments", Does::Click("Take all")),
    rule("Mail", "mc_delete", Does::Click("Delete")),
    rule("Mail", "mc_attachmentSlot", Does::Ignore),
    rule("MailViewWindow", "mc_mailSlot", Does::First),
    rule("MailViewWindow", "mc_mailSlot", Does::RightOnly("Take")),
    rule("MailViewWindow", "mc_takeCredits", Does::Click("Take")),
    rule("MailViewWindow", "mc_deleteButton", Does::Click("Delete")),
    // The mission log and the codex, which share a window.
    rule("LogWindow", "MissionLogTreeViewNode", Does::First),
    rule("LogWindow", "m_expandButton", Does::Ignore),
    rule("LogWindow", "smallButtonPlusMinus", Does::Ignore),
    rule("LogWindow", "chkbxTrack", Does::Click("Track")),
    rule("LogWindow", "btnAbandon", Does::Click("Abandon")),
    rule("LogWindow", "btnReset", Does::Click("Reset")),
    rule("LogWindow", "btnShare", Does::Ignore),
    rule("LogWindow", "btnDLEras", Does::Ignore),
    rule("LogWindow", "btnOpenExternalWindow", Does::Ignore),
    rule("LogWindow", "btnMinMax", Does::Ignore),
    rule("LogWindow", "RewardIcons.", Does::Plain),
    rule("LogWindow", "mc_zoomButton", Does::Ignore),
    rule("LogWindow", "mc_planetPopup", Does::Ignore),
    // The map. The magnifier and the small map repeat the icons.
    rule("WorldMap", "MapIcon", Does::Click("Use")),
    rule("WorldMap", "mc_zoomMapContainer", Does::Ignore),
    rule("WorldMap", "mc_leftPanel.mc_mapContainer", Does::Ignore),
    rule("WorldMap", "mc_leftPanel.btnMap", Does::Ignore),
    rule("WorldMap", "mcBg", Does::Ignore),
    rule("WorldMap", "mi2.lst", Does::Click("Travel")),
    // Travel. The player's own place is no destination.
    rule("TaxiWindow", "terminalIcon", Does::First),
    rule("TaxiWindow", "terminalIcon", Does::Click("Travel")),
    rule("TaxiWindow", "playerIcon", Does::Ignore),
    rule("ElevatorBoardWindow", "elevatorButton", Does::First),
    rule("ElevatorBoardWindow", "elevatorButton", Does::Click("Go")),
    rule("GalaxyMapWindow", "mc_regionsMC", Does::Click("Zoom in")),
    rule("GalaxyMapWindow", "mc_btnLoc", Does::Click("Show")),
    rule("GalaxyMapWindow", "mc_btnTravel", Does::Click("Travel")),
    rule("GalaxyMapWindow", "mc_btnTravel", Does::StaysDisabled),
    // Collections. A card shows its Inspect button only under the pointer,
    // and a right click on the card does the same.
    rule(COLLECTIONS, "mc_colCardItem", Does::First),
    rule(COLLECTIONS, "mc_displaySeasons", Does::First),
    rule(COLLECTIONS, "mc_colCardItem", Does::RightOnly("Inspect")),
    rule(COLLECTIONS, "mc_btnInspect", Does::Ignore),
    rule(COLLECTIONS, "mc_iconA", Does::Ignore),
    rule(COLLECTIONS, "mc_btnClaim", Does::Plain),
    rule(COLLECTIONS, "mc_btnClaim", Does::Click("Claim")),
    rule(COLLECTIONS, "mc_btnStore", Does::Ignore),
    rule(COLLECTIONS, "mc_btnBuyAccess", Does::Ignore),
    rule("ColInspectItemWindow", "PreviewItem", Does::Plain),
    rule("ColInspectItemWindow", "mc_btnPreview", Does::Ignore),
    rule("ColInspectItemWindow", "mc_btnClaim", Does::Click("Claim")),
    rule("ColInspectItemWindow", "mc_btnStore", Does::Ignore),
    rule("ColInspectItemWindow", "mc_btnBuyAccess", Does::Ignore),
    // Companions. A header opens and closes its group, as its small button
    // does. The game does not answer the ignored buttons.
    rule(COMPANIONS, "mc_treeView", Does::First),
    rule(COMPANIONS, "mc_btnSummonCompanion", Does::Click("Summon")),
    rule(COMPANIONS, "btnTravelTo", Does::Click("Travel")),
    rule(COMPANIONS, "m_expandButton", Does::Ignore),
    rule(COMPANIONS, "smallButtonPlusMinus", Does::Ignore),
    rule(COMPANIONS, "mc_btnSellJunk", Does::Ignore),
    rule(COMPANIONS, "mc_btnDumpInventory", Does::Ignore),
    rule(COMPANIONS, "btnLockout", Does::Ignore),
    rule(COMPANIONS, "lstInteractions", Does::Ignore),
    // Crew skills. The window is empty, so its X is all there is.
    rule(CREW, "mc_closeButton", Does::Click("Close")),
    rule(CREW, "mc_btnBundles", Does::Ignore),
    rule(CREW, "mc_skillsContainer", Does::Ignore),
    rule(CREW, "mc_crewContainer", Does::Ignore),
    // Character select. `is_on_select` picks its parts, and `mark_select`
    // tells the selected row from the others.
    rule(SCREEN, ".lstCharacters.", Does::SkipRowWithoutText),
    rule(SCREEN, ".btnDelete", Does::Click("Delete")),
    rule(SCREEN, ".btnCreate", Does::Click("Create")),
    rule(SCREEN, ".btnPreferences", Does::Click("Open")),
    rule(SCREEN, ".btnQuit", Does::Click("Quit")),
];

/// The buttons of character select that do something in OpenHero, besides the
/// rows. The buttons for the servers, the customer support, the credits and
/// the cinematics do nothing. Those of the origin stories only change a view
/// that is always empty.
const SELECT_BUTTONS: &[&str] = &["btnCreate", "btnPreferences", "btnQuit"];
/// The field above the rows that filters them, and the button that clears it.
const SELECT_SEARCH: &str = "search";
/// The list of the rows. Every name of a row begins with [`ROW_NAME`].
const SELECT_LIST: &str = "characters";
const ROW_NAME: &str = "character/";
/// Where the drawn part of a row begins, as a share of its width. The rest is
/// empty, or lies under the RESUME and LOAD buttons.
const ROW_ART: f64 = 0.474;

/// The buttons that LT and RT press.
const PAGE_BUTTONS: &[(&str, [&str; 2])] = &[
    ("MailViewWindow", ["btnLeft", "btnRight"]),
    (COLLECTIONS, ["mc_prevPage", "mc_nextPage"]),
];

/// Windows that open before their content is there. The first focus waits for
/// a part it should start on, but not for ever, because there may be none.
const FILLS_LATE: &[&str] = &[
    "TaxiWindow",
    "ElevatorBoardWindow",
    "LogWindow",
    COLLECTIONS,
    COMPANIONS,
];
const FILLS_FOR: f32 = 1.0;

/// Buttons inside a row. Their names come from the row.
const ROW_BUTTONS: &[&str] = &["mc_btnSummonCompanion", "mc_btnActivateAlert"];

/// Buttons that hand the keyboard to a text field by themselves. With a
/// gamepad the next B would then only leave that field.
const TAKES_KEYS: &[(&str, &str)] = &[(COLLECTIONS, "mc_btnClearFilters")];

/// Notches of the wheel that LT and RT turn in any other window.
const PAGE_NOTCHES: usize = 4;
/// How long the galaxy map has to stand still before its parts count, and
/// the longest wait for that, in seconds.
const MAP_REST: f32 = 0.25;
const MAP_REST_LIMIT: f32 = 3.0;
/// Notches a second that the right stick zooms the galaxy map by.
const ZOOM_SPEED: f32 = 4.0;
/// The most steps the galaxy map can be zoomed in.
const ZOOM_STEPS: usize = 3;
/// How long the HUD thread may take to answer before it is asked again. It
/// forgets a request when it loads another movie.
const ASK_AGAIN: f32 = 1.0;
/// How long the movie may take to close a window or to go back a page, before
/// the next way to close it is tried.
const CLOSE_AGAIN: f32 = 0.5;
/// How often a list is turned for one row, and how long each turn may take.
const SCROLL_TRIES: u8 = 8;
const SCROLL_WAIT: f32 = 0.35;

/// What X does in the whole window. The movie's own Take All button does the
/// same.
fn second_of(window: &WindowId) -> Option<Label> {
    (*window == *ids::LOOT).then(|| "Take all".into())
}

/// The name a window has in the rules and in the movie.
fn movie_name(parts: &FlashParts) -> &str {
    parts.window.as_ref().map_or("", |w| match w.kind {
        OpenKind::Dialog => "Dialog",
        OpenKind::ContextMenu => "ContextMenu",
        OpenKind::Screen => SCREEN,
        OpenKind::Window => &w.id,
    })
}

fn has_segment(path: &str, names: &[&str]) -> bool {
    path.split('.').any(|segment| names.contains(&segment))
}

fn is_close_button(part: &FlashPart) -> bool {
    has_segment(&part.path, CLOSE_BUTTONS)
}

fn in_drop_list(part: &FlashPart) -> bool {
    part.path.starts_with(DROP_LAYER)
}

/// The clip of a row of character select that this part belongs to.
fn select_row(path: &str) -> Option<&str> {
    let list = path.find(".lstCharacters.")?;
    let row = list + path[list..].find(".renderer")? + 1;
    let end = path[row..].find('.').map_or(path.len(), |i| row + i);
    Some(&path[..end])
}

/// Whether the part is the row itself and not a button on it.
fn is_select_row(part: &FlashPart) -> bool {
    select_row(&part.path).is_some_and(|row| &part.path[row.len()..] == ".ir")
}

/// Whether the focus has any business with this part of character select. The
/// clip that turns the character covers the whole stage, and Play on a row is
/// hidden behind the RESUME button.
fn is_on_select(part: &FlashPart) -> bool {
    is_select_row(part)
        || (select_row(&part.path).is_some() && has_segment(&part.path, &["btnDelete"]))
        || has_segment(&part.path, SELECT_BUTTONS)
        || has_segment(&part.path, &[SELECT_SEARCH])
}

/// What a part of character select is called. The movie uses the clip of a
/// row for another character when the list scrolls, so a row has the name of
/// its character.
fn select_name(parts: &FlashParts, part: &FlashPart) -> Option<String> {
    let mut segments = part.path.split('.');
    if let Some(button) = segments.find(|s| SELECT_BUTTONS.contains(s)) {
        return Some(button.to_string());
    }
    let row = select_row(&part.path)?;
    let mut all = parts.parts.iter();
    let own = all.find(|p| is_select_row(p) && select_row(&p.path) == Some(row))?;
    let name = match crate::charselect::id_in_row(&own.text) {
        Some(id) => row_name(id),
        None => format!("{ROW_NAME}{}", own.text),
    };
    if is_select_row(part) {
        return Some(name);
    }
    Some(delete_name(&name))
}

fn row_name(character: u32) -> String {
    format!("{ROW_NAME}{character}")
}

fn delete_name(row: &str) -> String {
    format!("delete/{row}")
}

/// Whether the target is the row of the selected character. A plays them.
fn is_selected_row(key: &TargetKey, selected: Option<u32>) -> bool {
    key.window == *ids::CHARACTER_SELECT
        && selected.is_some_and(|id| key.id.as_str() == row_name(id))
}

/// Says what A does on each row, where the focus starts, and what lies beside
/// the selected row. The RESUME button is a node of Bevy.
fn mark_select(targets: &mut [Reported], selected: Option<u32>) {
    let is_row = |t: &Reported| t.target.key.id.as_str().starts_with(ROW_NAME);
    let chosen = |t: &Reported| is_selected_row(&t.target.key, selected);
    let top_row = || {
        let rows = targets.iter().enumerate().filter(|(_, t)| is_row(t));
        rows.min_by(|a, b| a.1.rect.min.y.total_cmp(&b.1.rect.min.y))
            .map(|(i, _)| i)
    };
    let create = || {
        targets
            .iter()
            .position(|t| t.target.key.id.as_str() == "btnCreate")
    };
    let first = targets
        .iter()
        .position(chosen)
        .or_else(top_row)
        .or_else(create);
    for (i, part) in targets.iter_mut().enumerate() {
        let (is_row, chosen) = (is_row(part), chosen(part));
        let marks = &mut part.target.marks;
        marks.first = Some(i) == first;
        if chosen {
            let row = part.target.key.id.as_str();
            marks.left = Neighbour::To(crate::charselect::RESUME_TARGET.into());
            marks.right = Neighbour::To(delete_name(row).into());
        } else if let Some(row) = part.target.key.id.as_str().strip_prefix("delete/") {
            marks.left = Neighbour::To(row.into());
        }
        if is_row {
            part.target.actions.click = Some(if chosen { "Play" } else { "Select" }.into());
            if part.target.list.is_none() {
                part.target.list = Some(SELECT_LIST.into());
            }
        }
    }
}

/// Whether the rows of character select are still to come. `listed` is the
/// number of characters that the movie was given.
fn lacks_rows(parts: &FlashParts, listed: Option<usize>) -> bool {
    match listed {
        None => true,
        Some(0) => !parts.parts.iter().any(is_on_select),
        Some(_) => !parts.parts.iter().any(is_select_row),
    }
}

/// The Cancel button of a question.
fn cancel_button(parts: &FlashParts) -> Option<&FlashPart> {
    let mut all = parts.parts.iter();
    all.find(|p| {
        movie_name(parts) == "Dialog" && p.can_click() && has_segment(&p.path, &["mc_button1"])
    })
}

fn is_planet(part: &FlashPart) -> bool {
    part.path.contains("mc_btnLoc")
}

/// The bar a tab belongs to. A button may keep its handlers on a child.
fn tab_bar(part: &FlashPart) -> Option<&str> {
    let (mut parent, name) = part.path.rsplit_once('.')?;
    if ["m_hotspot", "mc_hotspot"].contains(&name) {
        parent = parent.rsplit_once('.')?.0;
    }
    let named = parent
        .rsplit('.')
        .next()
        .is_some_and(|bar| bar.to_ascii_lowercase().contains("btnbar"));
    (named || part.kind == PartKind::Tab).then_some(parent)
}

/// The tabs that LB and RB go through, from left to right: those of the
/// highest bar.
fn tabs(parts: &FlashParts) -> Vec<&FlashPart> {
    let highest = parts
        .parts
        .iter()
        .filter(|p| tab_bar(p).is_some())
        .min_by(|a, b| a.rect.y.total_cmp(&b.rect.y))
        .and_then(tab_bar);
    let mut tabs: Vec<&FlashPart> = parts
        .parts
        .iter()
        .filter(|p| highest.is_some() && tab_bar(p) == highest)
        .collect();
    tabs.sort_by(|a, b| a.rect.x.total_cmp(&b.rect.x));
    tabs
}

/// The open tab. The parts do not say which one it is, so this is the one the
/// gamepad opened last. The mission log can also be opened at its codex.
fn open_tab(parts: &FlashParts, last: usize) -> usize {
    if movie_name(parts) != "LogWindow" {
        return last;
    }
    let shows = |piece: &str| parts.parts.iter().any(|p| p.path.contains(piece));
    if shows("mc_contCodexTreeView") {
        4
    } else if shows("pnlMissions") {
        0
    } else {
        last
    }
}

/// Whether the galaxy is shown enlarged. Its regions take clicks only while
/// it is not. In a planet's view neither is there.
fn is_zoomed(parts: &FlashParts) -> bool {
    let shows = |piece: &str| parts.parts.iter().any(|p| p.path.contains(piece));
    movie_name(parts) == "GalaxyMapWindow"
        && parts.parts.iter().any(is_planet)
        && !shows("mc_regionsMC")
        && !shows("mc_btnTravel")
}

/// What a part is called. A codex entry is the same one after it was read,
/// a planet is known by its name and not by its place in the list, and a
/// button in a row belongs to what the row shows.
fn name_of(parts: &FlashParts, part: &FlashPart) -> String {
    if movie_name(parts) == SCREEN
        && let Some(name) = select_name(parts, part)
    {
        return name;
    }
    for button in ROW_BUTTONS {
        let Some((row, _)) = part.path.split_once(&format!(".{button}")) else {
            continue;
        };
        let spot = format!("{row}.mc_hotspot");
        let mut all = parts.parts.iter();
        if let Some(row) = all.find(|p| p.path == spot || p.path == row) {
            return format!("{}/{button}", row.id);
        }
    }
    if is_planet(part) && !part.text.is_empty() {
        return format!("planet/{}", part.text);
    }
    part.id.replace(" (new)", "")
}

fn physical(parts: &FlashParts, rect: &PartRect) -> Rect {
    let r = parts.rect_to_physical(rect);
    Rect::new(r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32)
}

/// Where a click reaches the part, as shares of its size.
fn aim(part: &FlashPart) -> Vec2 {
    if part.view == PartView::Hidden || part.rect.is_empty() {
        return Vec2::splat(0.5);
    }
    let share = |at: f64, from: f64, size: f64| ((at - from) / size).clamp(0.0, 1.0) as f32;
    Vec2::new(
        share(part.click.0, part.rect.x, part.rect.width),
        share(part.click.1, part.rect.y, part.rect.height),
    )
}

/// Turns a part into a target of `window`, unless the focus has no business
/// there.
fn target_of(parts: &FlashParts, part: &FlashPart, window: &str, name: String) -> Option<Reported> {
    let hidden = part.view == PartView::Hidden && part.list.is_none();
    let movie = movie_name(parts);
    let closes = is_close_button(part) && movie != CREW;
    if part.kind == PartKind::ScrollBar || part.covered || hidden || closes {
        return None;
    }
    if movie == SCREEN && !is_on_select(part) {
        return None;
    }
    let mut target = MenuTarget::new(window, TargetId::from(name));
    target = match part.kind {
        PartKind::Slot => target.second("Use").drag(),
        PartKind::TextField => target.click("Write").text(),
        _ => target,
    };
    let mut usable = part.enabled;
    let rules = RULES
        .iter()
        .filter(|r| r.window == movie && part.path.contains(r.part));
    for rule in rules {
        match rule.does {
            Does::Ignore => return None,
            Does::SkipEmpty if part.text.trim().is_empty() => return None,
            Does::SkipRowWithoutText if is_select_row(part) && part.text.trim().is_empty() => {
                return None;
            }
            Does::SkipEmpty | Does::SkipRowWithoutText => {}
            Does::First => target = target.first(),
            Does::Click(label) => target = target.click(label),
            Does::RightOnly(label) => {
                target = target.no_click().second(label);
                target.actions.drag = false;
            }
            Does::Plain => {
                target.actions.second = None;
                target.actions.drag = false;
            }
            Does::StaysDisabled => usable = true,
        }
    }
    if !usable {
        return None;
    }
    if !part.enabled {
        target.actions = Default::default();
    }
    if let Some(i) = part.list {
        target = target.in_list(&list_name(i));
    } else if let Some(bar) = tab_bar(part) {
        target = target.in_list(bar);
    }
    let (mut rect, mut aim) = (part.rect, aim(part));
    if movie == SCREEN && is_select_row(part) {
        rect.x += rect.width * ROW_ART;
        rect.width *= 1.0 - ROW_ART;
        aim = Vec2::splat(0.5);
    }
    // A list that makes only the rows it shows has none that are cut off.
    let made_when_shown = part.path.contains(".renderer");
    let clip = part
        .list
        .filter(|_| !made_when_shown)
        .and_then(|i| parts.lists.get(i))
        .map(|list| physical(parts, &list.view));
    Some(Reported {
        target: target.aim(aim.x, aim.y),
        rect: physical(parts, &rect),
        clip,
    })
}

fn list_name(i: usize) -> String {
    format!("list/{i}")
}

/// The targets of a window, or of the list that dropped down over it.
fn convert(parts: &FlashParts, window: &str, drop_list: bool) -> Vec<Reported> {
    let mut seen = HashSet::new();
    parts
        .parts
        .iter()
        .filter(|p| in_drop_list(p) == drop_list)
        .filter_map(|part| {
            let mut name = name_of(parts, part);
            while !seen.insert(name.clone()) {
                name.push('~');
            }
            target_of(parts, part, window, name)
        })
        .collect()
}

/// Whether the window still lacks the part that the focus starts on.
fn lacks_content(parts: &FlashParts, window: &str) -> bool {
    FILLS_LATE.contains(&movie_name(parts))
        && !convert(parts, window, false)
            .iter()
            .any(|t| t.target.marks.first)
}

/// The lists that go on beyond the rows they show.
fn lists_of(parts: &FlashParts, window: &str) -> Vec<MenuList> {
    let lists = parts.lists.iter().enumerate();
    lists
        .filter_map(|(i, list)| {
            let down = list.can_scroll_up || list.can_scroll_down;
            let (axis, before, after) = if down {
                (Axis::Down, list.can_scroll_up, list.can_scroll_down)
            } else {
                (Axis::Across, list.can_scroll_left, list.can_scroll_right)
            };
            (before || after).then(|| MenuList {
                window: window.into(),
                list: Name::from(list_name(i)),
                axis,
                before,
                after,
            })
        })
        .collect()
}

/// The running number at the end of a clip's name.
fn running_number(name: &str) -> Option<u64> {
    let digits = name.trim_start_matches(|c: char| !c.is_ascii_digit());
    digits.parse().ok()
}

/// The slots of the quickbars, numbered from 1. The movie numbers its clips as
/// it makes them, first bar first and first slot first. A bar with a slot
/// missing is left out, because its other slots could not be told apart.
fn quickbar_targets(parts: &FlashParts) -> Vec<Reported> {
    let mut bars: HashMap<u64, HashMap<u64, &FlashPart>> = HashMap::new();
    for part in &parts.parts {
        let mut names = part.path.split('.');
        let bar = names.find_map(|n| running_number(n.strip_prefix("quickslots")?));
        let slot = names
            .filter(|n| n.starts_with("ConversionSlot"))
            .find_map(running_number);
        if let (Some(bar), Some(slot)) = (bar, slot) {
            // The background of a slot and its icon are the same slot.
            bars.entry(bar).or_default().insert(slot, part);
        }
    }
    let mut bars: Vec<_> = bars.into_iter().collect();
    bars.sort_by_key(|(number, _)| *number);
    let mut targets = Vec::new();
    for (b, (_, slots)) in bars.into_iter().enumerate() {
        if slots.len() != QUICKBAR_SLOTS {
            continue;
        }
        let mut slots: Vec<_> = slots.into_iter().collect();
        slots.sort_by_key(|(number, _)| *number);
        for (s, (_, part)) in slots.into_iter().enumerate() {
            let number = b * QUICKBAR_SLOTS + s + 1;
            targets.push(Reported {
                target: MenuTarget::new(QUICKBAR, TargetId::of("bar", number))
                    .in_list("bar")
                    .drop_only(),
                rect: physical(parts, &part.rect),
                clip: None,
            });
        }
    }
    targets
}

/// The movie's windows that no flag of the game tells of.
fn named_windows(open: &[flash_hud::OpenWindow]) -> Vec<OpenWindow> {
    open.iter()
        .filter(|w| w.kind == OpenKind::Window && w.clicked)
        .filter(|w| !FLAGGED.iter().any(|(_, movie)| *movie == w.id))
        .map(|w| {
            let window = OpenWindow::new(&w.id);
            match w.id.as_str() {
                "PulldownWindow" | "PulldownWindowWithTitle" => window.layer(Layer::List),
                "SplitStack" => window.layer(Layer::Question),
                _ => window,
            }
        })
        .collect()
}

/// Which parts the HUD thread should list for a window of the menu focus.
/// `None` for a window that is not the movie's.
fn parts_for(window: &str, open: &[flash_hud::OpenWindow]) -> Option<PartsTarget> {
    match window {
        // `galaxy_map.rs` has the parts of OpenHero's own map.
        ids::GALAXY_MAP if !crate::flash::galaxy_map_ui::uses_movie() => return None,
        ids::DIALOG => return Some(PartsTarget::Dialog),
        ids::CONTEXT_MENU => return Some(PartsTarget::ContextMenu),
        ids::CHARACTER_SELECT => return Some(PartsTarget::Screen),
        ids::WARZONE_INVITE => return Some(PartsTarget::Top),
        _ => {}
    }
    let flagged = FLAGGED.iter().find(|(id, _)| *id == window);
    let movie = flagged.map_or(window, |(_, movie)| *movie);
    let known = flagged.is_some() || open.iter().any(|w| w.id == movie);
    known.then(|| PartsTarget::Window(movie.to_string()))
}

/// A row on its way into view.
#[derive(Debug, Clone, PartialEq)]
struct Scrolling {
    key: TargetKey,
    /// The content has to move down.
    down: bool,
    tries: u8,
    /// Where the row was before the last turn, and how many notches that had.
    last: Option<(f32, usize)>,
    generation: u64,
    waited: f32,
}

impl Scrolling {
    /// How many notches to turn now. The first turn shows how far one goes.
    fn notches(&self, top: f32, need: f32) -> usize {
        let each = self
            .last
            .map(|(before, notches)| (top - before).abs() / notches.max(1) as f32)
            .filter(|each| *each > 1.0);
        each.map_or(1, |each| {
            (need.abs() / each).ceil().clamp(1.0, 12.0) as usize
        })
    }
}

/// What this module remembers between frames.
#[derive(Resource, Debug, Default)]
struct MovieMenus {
    /// The parts asked for, the window they are for, and for how long.
    asked: Option<PartsTarget>,
    owner: Option<WindowId>,
    asked_for: f32,
    /// For how long the window has had the focus.
    focused_for: f32,
    /// The last list of parts that was read.
    generation: u64,
    /// A list has dropped down over the window.
    drop_open: bool,
    /// The galaxy map moves: for how long nothing has changed, and for how
    /// long it has moved.
    moving: Option<(f32, f32)>,
    zoomed: bool,
    zoom_turn: f32,
    /// The tab the gamepad opened last in each window.
    tabs: HashMap<WindowId, usize>,
    scrolling: Option<Scrolling>,
    /// The window that was asked to close by its button, and how long ago.
    closing: Option<(WindowId, f32)>,
    /// What the collections showed when they were told to go back, and how
    /// long ago that was.
    back: Option<(Vec<String>, f32)>,
    /// How much longer a text field that took the keys has to give them up.
    unfocus: f32,
    companions_shown: bool,
    /// The character that was selected when the rows were last reported.
    selected: Option<u32>,
}

impl MovieMenus {
    fn ask(&mut self, thread: &flash_hud::HudThread, want: Option<PartsTarget>, seconds: f32) {
        self.asked_for += seconds;
        let answered = thread.parts().target == want;
        let late = want.is_some() && !answered && self.asked_for >= ASK_AGAIN;
        if self.asked == want && !late {
            return;
        }
        match &want {
            Some(target) => thread.request_parts(target.clone()),
            None => thread.stop_parts(),
        }
        if self.asked != want {
            (self.moving, self.scrolling, self.back) = (None, None, None);
        }
        (self.asked, self.asked_for, self.generation) = (want, 0.0, 0);
    }

    /// Whether this answer should be read now. The galaxy map has to stand
    /// still first, because its parts are elsewhere by the time of a press.
    fn is_due(&mut self, generation: u64, is_map: bool, seconds: f32) -> bool {
        let new = generation != self.generation;
        self.generation = generation;
        if !is_map {
            return new;
        }
        if new {
            let moved = self.moving.map_or(0.0, |(_, moved)| moved);
            self.moving = Some((0.0, moved));
        }
        let Some((rest, moved)) = &mut self.moving else {
            return false;
        };
        *rest += seconds;
        *moved += seconds;
        let due = *rest >= MAP_REST || *moved >= MAP_REST_LIMIT;
        if due {
            self.moving = None;
        }
        due
    }
}

/// Reports the parts of the focused window. It runs before the windows are
/// collected, so a new list or dialog counts in the same frame.
fn report(
    overlay: Option<Res<Overlay>>,
    time: Res<Time<Real>>,
    focus: Res<MenuFocus>,
    pointer: Res<MenuPointer>,
    mut windows: ResMut<MenuWindows>,
    mut targets: ResMut<MenuTargets>,
    mut state: ResMut<MovieMenus>,
) {
    let Some(o) = overlay.as_deref() else {
        windows.set_movie_windows(None);
        *state = MovieMenus::default();
        return;
    };
    let state = &mut *state;
    let seconds = time.delta_secs().min(0.25);
    let open = o.thread.open_windows();
    let mut named = named_windows(&open);
    // A window opens at its first tab again.
    state.tabs.retain(|id, _| windows.is_open(id.as_str()));

    // An icon may go to the quickbar, whose slots are only looked up then.
    // Meanwhile the windows keep the targets they have.
    let on_bar = focus.window().is_some_and(|w| *w == *QUICKBAR);
    let bars = shows_main_bars(o) && !crate::charselect::active();
    let carrying = pointer.is_carrying() || on_bar;
    let want = if !focus.is_shown() {
        None
    } else if carrying {
        bars.then_some(PartsTarget::Screen)
    } else if focus.window().is_some_and(|w| *w == *DROP_LIST) {
        state.asked.clone()
    } else {
        let window = focus.window();
        if state.owner.as_ref() != window {
            (state.owner, state.focused_for) = (window.cloned(), 0.0);
        }
        // X does not wait for the parts of the window.
        if let Some(window) = window
            && let Some(second) = second_of(window)
            && targets.traits(window).is_none()
        {
            let traits = WindowTraits {
                second: Some(second),
                ..default()
            };
            targets.set_traits(window, traits);
        }
        state.focused_for += seconds;
        window.and_then(|w| parts_for(w.as_str(), &open))
    };
    state.ask(&o.thread, want, seconds);
    let parts = o.thread.parts();
    let answers = state.asked.is_some() && parts.target == state.asked;

    if answers && carrying {
        if state.is_due(parts.generation, false, seconds) {
            targets.report(QUICKBAR, quickbar_targets(&parts));
        }
    } else if answers && let Some(owner) = state.owner.clone() {
        let is_map = owner == *ids::GALAXY_MAP;
        let is_select = owner == *ids::CHARACTER_SELECT;
        let listed = crate::charselect::listed_count();
        if is_select {
            if listed.is_none() {
                // The wait for the rows begins when the movie has them.
                state.focused_for = 0.0;
            }
            // The game follows the movie's choice a little later, and then
            // the rows are marked anew.
            let selected = crate::charselect::shown();
            if state.selected != selected {
                (state.selected, state.generation) = (selected, 0);
            }
        }
        let was_moving = state.moving.is_some();
        if state.is_due(parts.generation, is_map, seconds) {
            let lacks = if is_select {
                lacks_rows(&parts, listed)
            } else {
                lacks_content(&parts, owner.as_str())
            };
            if state.focused_for < FILLS_FOR && lacks {
                // The same answer is looked at again in the next frame.
                state.generation = 0;
            }
            state.zoomed = is_zoomed(&parts);
            state.drop_open = parts.parts.iter().any(in_drop_list);
            if state.generation != 0 {
                show(&mut targets, &parts, &owner, state);
            }
        } else if state.moving.is_some() && !was_moving {
            freeze(&mut targets, &owner, state.zoomed);
        }
    } else if !carrying {
        state.drop_open = false;
    }

    if state.drop_open {
        named.push(OpenWindow::new(DROP_LIST).layer(Layer::List));
    }
    if bars {
        named.push(
            OpenWindow::new(QUICKBAR)
                .layer(Layer::Passive)
                .closer(Closer::Never),
        );
    }
    windows.set_movie_windows(Some(named));
}

/// Hands the parts of a window to the focus.
fn show(targets: &mut MenuTargets, parts: &FlashParts, owner: &WindowId, state: &MovieMenus) {
    let mut own = convert(parts, owner.as_str(), false);
    if state.zoomed {
        // B zooms out before it closes the map.
        for part in &mut own {
            part.target.marks.own_cancel = true;
        }
    }
    let is_select = *owner == *ids::CHARACTER_SELECT;
    if is_select {
        mark_select(&mut own, state.selected);
    }
    targets.report(owner, own);
    targets.report_lists(owner, lists_of(parts, owner.as_str()));
    let last = state.tabs.get(owner).copied().unwrap_or(0);
    let has_tabs = tabs(parts).len() > 1;
    let turns_pages = PAGE_BUTTONS.iter().any(|(w, _)| *w == movie_name(parts));
    targets.set_traits(
        owner,
        WindowTraits {
            // The RESUME button may be there before the rows are. The focus
            // starts anew on a new page, and so on the selected row.
            page: if is_select {
                Some(SELECT_LIST.into())
            } else if *owner == *ids::DIALOG {
                // The next question may come up before the last one is gone.
                // Its focus must start on the safe answer as well.
                let question = parts.window.as_ref();
                question.map(|w| Name::from(format!("question/{}", w.id)))
            } else {
                has_tabs.then(|| Name::from(format!("tab/{}", open_tab(parts, last))))
            },
            // It zooms the map, and it turns the character.
            own_stick: *owner == *ids::GALAXY_MAP || is_select,
            has_tabs,
            has_pages: turns_pages || !parts.lists.is_empty(),
            second: second_of(owner),
        },
    );
    if state.drop_open {
        targets.report(DROP_LIST, convert(parts, DROP_LIST, true));
        // Any turn of the wheel closes such a list.
        let traits = WindowTraits {
            own_stick: true,
            ..default()
        };
        targets.set_traits(DROP_LIST, traits);
    }
}

/// Keeps the parts of a moving map where they are, without what the buttons
/// do. A press now would meet whatever has moved there.
fn freeze(targets: &mut MenuTargets, owner: &WindowId, zoomed: bool) {
    let still: Vec<Reported> = targets
        .live()
        .iter()
        .filter(|t| t.key.window == *owner)
        .map(|t| {
            let mut target = MenuTarget::new(owner, t.key.id.clone()).no_click();
            target.list = t.list.clone();
            target.marks = t.marks.clone();
            target.marks.own_cancel |= zoomed;
            Reported {
                target: target.aim(t.aim.x, t.aim.y),
                rect: t.rect,
                clip: t.clip,
            }
        })
        .collect();
    targets.report(owner, still);
}

/// The middle of the list a target is in, or of the target itself.
fn wheel_place(targets: &MenuTargets, key: Option<&TargetKey>) -> Option<(f64, f64)> {
    let target = targets.find(key?)?;
    let at = target.clip.unwrap_or(target.rect).center();
    Some((f64::from(at.x), f64::from(at.y)))
}

/// Turns the wheel over the middle of the galaxy map. Its parts count again
/// once it stands still.
fn turn_map(
    o: &mut Overlay,
    targets: &mut MenuTargets,
    parts: &FlashParts,
    lines: f64,
    state: &mut MovieMenus,
) {
    wheel_at(o, parts.to_physical(parts.rect.center()), lines);
    state.zoomed |= lines > 0.0;
    state.moving = Some((0.0, 0.0));
    freeze(targets, &WindowId::from(ids::GALAXY_MAP), state.zoomed);
}

/// Does what the gamepad asked of a window of the movie. It runs after the
/// focus has moved and before `flash::input::pointer` hands the pointer on.
#[allow(clippy::too_many_arguments)]
fn act(
    overlay: Option<ResMut<Overlay>>,
    time: Res<Time<Real>>,
    focus: Res<MenuFocus>,
    pointer: Res<MenuPointer>,
    windows: Res<MenuWindows>,
    mut targets: ResMut<MenuTargets>,
    mut state: ResMut<MovieMenus>,
    mut on_movie: ResMut<PadOnMovie>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut presses: MessageReader<MenuPress>,
    mut scrolls: MessageReader<MenuScroll>,
) {
    let Some(mut overlay) = overlay else {
        on_movie.0 = false;
        presses.clear();
        scrolls.clear();
        return;
    };
    let o = &mut *overlay;
    let state = &mut *state;
    let seconds = time.delta_secs().min(0.25);
    let open = o.thread.open_windows();
    let is_ours = |id: &WindowId| {
        *id == *DROP_LIST || *id == *QUICKBAR || parts_for(id.as_str(), &open).is_some()
    };
    let window = focus.window().filter(|w| is_ours(w)).cloned();
    follow_companions(o, &mut state.companions_shown);
    // The RESUME and LOAD buttons lie over the movie and are not its parts.
    let on_node = focus
        .target()
        .and_then(|key| targets.find(key))
        .is_some_and(|t| t.entity.is_some());
    let on_part =
        window.is_some() && focus.target().is_some() && !on_node && pointer.free().is_none();
    on_movie.set_if_neq(PadOnMovie(pointer.is_pad() && on_part));
    let parts = o.thread.parts();
    let current = state.asked.is_some() && parts.target == state.asked;

    for press in presses.read() {
        let Some(id) = press.window.as_ref().filter(|id| is_ours(id)) else {
            continue;
        };
        let has_parts = current && state.owner.as_ref() == Some(id);
        match press.act {
            MenuAct::Close => {
                let place = wheel_place(&targets, focus.target());
                close(o, id, has_parts.then_some(&*parts), place, state);
            }
            MenuAct::LeaveText => {
                leave_field(o);
            }
            MenuAct::Second if *id == *ids::LOOT => {
                o.loot_commands.push(("cmdLootTakeAll".to_string(), None));
            }
            MenuAct::Tab(by) if has_parts => {
                let tabs = tabs(&parts);
                if tabs.len() < 2 {
                    continue;
                }
                let last = state.tabs.get(id).copied().unwrap_or(0);
                let next = next_tab(&tabs, open_tab(&parts, last), by);
                if click_at(o, parts.to_physical(tabs[next].click)) {
                    state.tabs.insert(id.clone(), next);
                }
            }
            MenuAct::Page(by) if *id != *DROP_LIST && *id != *ids::GALAXY_MAP => {
                let buttons = PAGE_BUTTONS.iter().find(|(w, _)| *w == movie_name(&parts));
                if let Some((_, names)) = buttons.filter(|_| has_parts) {
                    let name = names[usize::from(by > 0)];
                    let mut all = parts.parts.iter();
                    if let Some(part) = all.find(|p| p.can_click() && has_segment(&p.path, &[name]))
                    {
                        click_at(o, parts.to_physical(part.click));
                    }
                } else if let Some(at) = wheel_place(&targets, focus.target()) {
                    for _ in 0..PAGE_NOTCHES {
                        wheel_at(o, at, -f64::from(by));
                    }
                }
            }
            MenuAct::TargetCancel if has_parts && *id == *ids::GALAXY_MAP => {
                for _ in 0..ZOOM_STEPS {
                    turn_map(o, &mut targets, &parts, -1.0, state);
                }
            }
            _ => {}
        }
    }

    let clicked = pointer.is_pad() && pointer.just_pressed(&mouse, MouseButton::Left);
    if let Some(id) = window.as_ref().filter(|_| clicked && current)
        && let Some(key) = focus.target()
    {
        let is_it = |p: &FlashPart| name_of(&parts, p) == key.id.as_str();
        // The click selects a row. On the selected one it changes nothing,
        // and A does what the RESUME button does.
        if on_part && is_selected_row(key, crate::charselect::shown()) {
            crate::charselect::ask_to_play();
        }
        // A on a tab opens it as well.
        if let Some(tab) = tabs(&parts).iter().position(|p| is_it(p)) {
            state.tabs.insert(id.clone(), tab);
        }
        let takes = TAKES_KEYS.iter().any(|(window, piece)| {
            *window == movie_name(&parts)
                && parts
                    .parts
                    .iter()
                    .any(|p| p.path.contains(piece) && is_it(p))
        });
        if takes {
            state.unfocus = 1.0;
        }
    }
    if state.unfocus > 0.0 {
        state.unfocus -= seconds;
        if leave_field(o) {
            state.unfocus = 0.0;
        }
    }

    for scroll in scrolls.read() {
        if !is_ours(&scroll.window) || scroll.window == *DROP_LIST {
            continue;
        }
        match &scroll.by {
            ScrollBy::IntoView { target, by } => {
                state.scrolling = (by.y != 0.0).then(|| Scrolling {
                    key: TargetKey {
                        window: scroll.window.clone(),
                        id: target.clone(),
                    },
                    down: by.y > 0.0,
                    tries: SCROLL_TRIES,
                    last: None,
                    generation: parts.generation,
                    // The first turn does not wait.
                    waited: SCROLL_WAIT,
                });
            }
            ScrollBy::Row { dir, .. } => {
                if let Some(at) = wheel_place(&targets, focus.target()) {
                    let up = matches!(dir, Dir::Up | Dir::Left);
                    wheel_at(o, at, if up { 1.0 } else { -1.0 });
                }
            }
        }
    }
    keep_scrolling(o, &targets, parts.generation, seconds, state);

    let on_map = window.as_ref().is_some_and(|w| *w == *ids::GALAXY_MAP);
    if on_map
        && current
        && pointer.free().is_none()
        && let Some(lines) = zoom_step(pointer.stick().y, seconds, state)
    {
        turn_map(o, &mut targets, &parts, lines, state);
    }

    let on_select = window
        .as_ref()
        .is_some_and(|w| *w == *ids::CHARACTER_SELECT);
    if on_select && pointer.free().is_none() {
        crate::charselect::turn_with_stick(pointer.stick().x, seconds);
    }

    // The collections had no page to go back to, so B closes them.
    if let Some((before, waited)) = &mut state.back {
        *waited += seconds;
        let same = *before == collections_page(&parts);
        if !same || !current {
            state.back = None;
        } else if *waited >= CLOSE_AGAIN {
            state.back = None;
            press_close(o, &COLLECTIONS.into(), Some(&*parts), state);
        }
    }
    // A button that did not close its window.
    if let Some((id, waited)) = &mut state.closing {
        *waited += seconds;
        if !windows.is_open(id.as_str()) {
            state.closing = None;
        } else if *waited >= CLOSE_AGAIN {
            state.closing = None;
            o.thread.invoke_function("onHandleGUICancel", vec![]);
        }
    }
}

/// The enabled tab that comes after `at` in this direction, going round.
fn next_tab(tabs: &[&FlashPart], at: usize, by: i32) -> usize {
    let count = tabs.len();
    let step = if by < 0 { count - 1 } else { 1 };
    (1..count)
        .map(|n| (at + n * step) % count)
        .find(|i| tabs[*i].can_click())
        .unwrap_or(at.min(count - 1))
}

/// What the page of the collections holds, without the tree beside it.
fn collections_page(parts: &FlashParts) -> Vec<String> {
    let page = parts.parts.iter();
    page.filter(|p| p.path.contains("mc_displayManager"))
        .map(|p| format!("{}|{}", p.path, p.text))
        .collect()
}

/// Closes a window of the movie, or what is open inside it. `place` is where
/// the focus is.
fn close(
    o: &mut Overlay,
    id: &WindowId,
    parts: Option<&FlashParts>,
    place: Option<(f64, f64)>,
    state: &mut MovieMenus,
) {
    if *id == *ids::CONTEXT_MENU {
        let manager = "_global.as.UI.Component.TreeContextMenu.TreeContextMenuManager\
.m_treeContextMenuManager";
        o.thread.call(manager, "clearContextMenu", vec![]);
    } else if *id == *ids::DIALOG {
        cancel_question(o, parts);
    } else if *id == *DROP_LIST {
        if let Some(at) = place {
            wheel_at(o, at, 1.0);
        }
    } else if *id == *COMPANIONS {
        close_companions(o);
    } else if *id == *COLLECTIONS
        && let Some(parts) = parts
        && state.back.is_none()
    {
        // The same as the mouse's Back button. It does nothing at the top.
        let tree = "_global.as.UI.Window.CollectionsWindow.CollectionsWindow\
.m_instance.m_navFrame";
        o.thread.call(tree, "onMouseBackButton", vec![]);
        state.back = Some((collections_page(parts), 0.0));
    } else {
        press_close(o, id, parts, state);
    }
}

/// Answers a question with its own Cancel button, also while its text field
/// has the keys. A message without that button is closed as with Escape.
fn cancel_question(o: &mut Overlay, parts: Option<&FlashParts>) {
    // The keys must not stay with a field that is gone.
    leave_field(o);
    let cancel = parts.and_then(|parts| Some(parts.to_physical(cancel_button(parts)?.click)));
    if cancel.is_some_and(|at| click_at(o, at)) {
        return;
    }
    // A question that the movie does not show yet cannot be cancelled.
    if o.thread.movie_windows().dialog {
        o.thread.invoke_function("onHandleGUICancel", vec![]);
    }
}

/// Presses a window's own X. The movie then tells the game whatever it has
/// to. Without that button the movie closes the window that is on top.
fn press_close(o: &mut Overlay, id: &WindowId, parts: Option<&FlashParts>, state: &mut MovieMenus) {
    let button = parts.and_then(|parts| {
        let mut all = parts.parts.iter();
        let part = all.find(|p| is_close_button(p) && p.can_click())?;
        Some(parts.to_physical(part.click))
    });
    if button.is_some_and(|at| click_at(o, at)) {
        state.closing = Some((id.clone(), 0.0));
    } else {
        o.thread.invoke_function("onHandleGUICancel", vec![]);
    }
}

/// Turns a list until the row the focus went to is in view.
fn keep_scrolling(
    o: &mut Overlay,
    targets: &MenuTargets,
    generation: u64,
    seconds: f32,
    state: &mut MovieMenus,
) {
    let Some(scrolling) = &mut state.scrolling else {
        return;
    };
    scrolling.waited += seconds;
    if generation == scrolling.generation && scrolling.waited < SCROLL_WAIT {
        return;
    }
    let row = targets.find(&scrolling.key);
    let need = row.and_then(|t| Some((t.rect.min.y, t.clip?.center(), t.out_of_view()?.y)));
    // It is in view, or the last turn went past it.
    let Some((top, at, need)) = need.filter(|(_, _, need)| {
        *need != 0.0 && (*need > 0.0) == scrolling.down && scrolling.tries > 0
    }) else {
        state.scrolling = None;
        return;
    };
    let notches = scrolling.notches(top, need);
    let lines = if scrolling.down { 1.0 } else { -1.0 };
    for _ in 0..notches {
        wheel_at(o, (f64::from(at.x), f64::from(at.y)), lines);
    }
    scrolling.last = Some((top, notches));
    scrolling.tries -= 1;
    (scrolling.generation, scrolling.waited) = (generation, 0.0);
}

/// Whether the right stick zooms the galaxy map by a step now, and which way.
fn zoom_step(tilt: f32, seconds: f32, state: &mut MovieMenus) -> Option<f64> {
    if tilt == 0.0 {
        state.zoom_turn = 0.0;
        return None;
    }
    // The first step comes at once.
    if state.zoom_turn == 0.0 || state.zoom_turn.signum() != tilt.signum() {
        state.zoom_turn = tilt.signum();
    } else {
        state.zoom_turn += tilt * ZOOM_SPEED * seconds;
    }
    if state.zoom_turn.abs() < 1.0 {
        return None;
    }
    // Not to nothing, which would start over with a step at once.
    state.zoom_turn = tilt.signum() * f32::EPSILON;
    Some(f64::from(tilt.signum()))
}

/// Connects the movie's windows to the menu focus.
pub(super) struct MovieMenusPlugin;

impl Plugin for MovieMenusPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MovieMenus>()
            .init_resource::<PadOnMovie>()
            .add_systems(
                PreUpdate,
                (
                    report.before(super::windows::collect),
                    act.after(super::close_windows),
                )
                    .in_set(MenuFocusSet::Read),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flash_hud::Value;

    fn at(x: f64, y: f64, width: f64, height: f64) -> PartRect {
        PartRect {
            x,
            y,
            width,
            height,
        }
    }

    fn part(path: &str, kind: PartKind, text: &str, rect: PartRect) -> FlashPart {
        FlashPart {
            id: path.to_string(),
            path: path.to_string(),
            kind,
            text: text.to_string(),
            hint: String::new(),
            rect,
            visible: rect,
            click: rect.center(),
            enabled: true,
            view: PartView::Full,
            covered: false,
            list: None,
        }
    }

    fn button(path: &str) -> FlashPart {
        part(path, PartKind::Button, "", at(10.0, 20.0, 40.0, 20.0))
    }

    fn open(id: &str, kind: OpenKind) -> flash_hud::OpenWindow {
        flash_hud::OpenWindow {
            id: id.to_string(),
            kind,
            path: "_level0.w".to_string(),
            clicked: true,
        }
    }

    fn window(id: &str, parts: Vec<FlashPart>) -> FlashParts {
        FlashParts {
            window: Some(open(id, OpenKind::Window)),
            scale_factor: 2.0,
            parts,
            ..Default::default()
        }
    }

    fn ids_of(targets: &[Reported]) -> Vec<&str> {
        targets.iter().map(|t| t.target.key.id.as_str()).collect()
    }

    #[test]
    fn a_part_becomes_a_target_in_physical_pixels() {
        let mut row = button("_level0.w.row1");
        row.click = (20.0, 35.0);
        let x = button("_level0.w.mc_closeButton.m_hotspot");
        let targets = convert(&window("Any", vec![row, x]), "Any", false);
        // B closes the window, so its X is no target.
        assert_eq!(ids_of(&targets), ["_level0.w.row1"]);
        assert_eq!(targets[0].rect, Rect::new(20.0, 40.0, 100.0, 80.0));
        assert_eq!(targets[0].target.aim, Vec2::new(0.25, 0.75));
        assert_eq!(targets[0].clip, None);
    }

    #[test]
    fn what_a_click_cannot_reach_is_left_out() {
        let mut off = button("_level0.w.off");
        off.enabled = false;
        let mut under = button("_level0.w.under");
        under.covered = true;
        let mut away = button("_level0.w.away");
        away.view = PartView::Hidden;
        let bar = part(
            "_level0.w.sb",
            PartKind::ScrollBar,
            "",
            at(0.0, 0.0, 9.0, 90.0),
        );
        let parts = window("Any", vec![off, under, away, bar]);
        assert!(convert(&parts, "Any", false).is_empty());
    }

    #[test]
    fn a_row_scrolled_away_stays_a_target_of_its_list() {
        let mut row = button("_level0.w.row");
        (row.view, row.list) = (PartView::Hidden, Some(0));
        let mut parts = window("Any", vec![row]);
        parts.lists.push(flash_hud::FlashList {
            path: "_level0.w.list".into(),
            view: at(0.0, 50.0, 100.0, 50.0),
            content: at(0.0, 0.0, 100.0, 100.0),
            scroll_bar: None,
            can_scroll_up: true,
            can_scroll_down: false,
            can_scroll_left: false,
            can_scroll_right: false,
        });
        let targets = convert(&parts, "Any", false);
        assert_eq!(targets[0].clip, Some(Rect::new(0.0, 100.0, 200.0, 200.0)));
        let lists = lists_of(&parts, "Any");
        assert_eq!(targets[0].target.list, Some(lists[0].list.clone()));
        assert!(lists[0].before && !lists[0].after);
    }

    #[test]
    fn slots_and_text_fields_have_their_own_actions() {
        let rect = at(0.0, 0.0, 10.0, 10.0);
        let slot = part("_level0.w.slot1", PartKind::Slot, "", rect);
        let field = part("_level0.w.find", PartKind::TextField, "", rect);
        let targets = convert(&window("Bank", vec![slot, field]), "Bank", false);
        assert!(targets[0].target.actions.drag);
        assert!(targets[0].target.actions.second.is_some());
        assert!(targets[1].target.actions.text);
    }

    #[test]
    fn a_question_starts_on_no() {
        let mut parts = window(
            "Dialog",
            vec![
                button("_level0.d.mc_button0.m_hotspot"),
                button("_level0.d.mc_button1.m_hotspot"),
            ],
        );
        parts.window = Some(open("exit", OpenKind::Dialog));
        let targets = convert(&parts, ids::DIALOG, false);
        let first: Vec<bool> = targets.iter().map(|t| t.target.marks.first).collect();
        assert_eq!(first, [false, true]);
    }

    /// The Delete question of character select.
    fn delete_question(delete: bool) -> FlashParts {
        let field = "_level0.d.mc_inputTextbox.textField";
        let mut yes = button("_level0.d.mc_button0.m_hotspot");
        yes.enabled = delete;
        let mut parts = window(
            "Dialog",
            vec![
                yes,
                button("_level0.d.mc_button1.m_hotspot"),
                button("_level0.d.mc_closeButton.m_hotspot"),
                part(field, PartKind::TextField, "", at(0.0, 0.0, 90.0, 10.0)),
            ],
        );
        parts.window = Some(open("1", OpenKind::Dialog));
        parts
    }

    #[test]
    fn the_delete_question_offers_its_field_and_never_starts_on_delete() {
        // Delete is no target before the word is typed.
        for (typed, count) in [(false, 2), (true, 3)] {
            let targets = convert(&delete_question(typed), ids::DIALOG, false);
            assert_eq!(targets.len(), count);
            let field = targets.iter().find(|t| t.target.actions.text).unwrap();
            let id = |t: &Reported| t.target.key.id.as_str().to_string();
            let first: Vec<&Reported> = targets.iter().filter(|t| t.target.marks.first).collect();
            assert!(first.iter().all(|t| !id(t).contains("mc_button0")));
            // The focus starts on the highest of them.
            let top = first
                .iter()
                .min_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y));
            assert_eq!(top.map(|t| id(t)), Some(id(field)));
        }
    }

    #[test]
    fn b_presses_the_cancel_button_of_a_question() {
        for typed in [false, true] {
            let parts = delete_question(typed);
            let cancel = cancel_button(&parts).expect("the question has a Cancel button");
            assert!(cancel.path.contains("mc_button1"));
        }
        // A message has one button, and other windows are no questions.
        let mut message = delete_question(true);
        message.parts.retain(|p| !p.path.contains("mc_button1"));
        assert!(cancel_button(&message).is_none());
        let other = window("Any", vec![button("_level0.w.mc_button1.m_hotspot")]);
        assert!(cancel_button(&other).is_none());
    }

    const PANEL: &str = "_level0.c4.SelectionPanel";

    /// A row of character select on this clip, with its buttons.
    fn character(clip: u32, name: &str) -> Vec<FlashPart> {
        let row = format!("{PANEL}.lstCharacters.container.renderer{clip}");
        let y = f64::from(clip) * 86.0;
        let text = if name.is_empty() {
            String::new()
        } else {
            format!("{name} Tython Level 7 Sentinel")
        };
        let rect = at(100.0, y, 1000.0, 86.0);
        let delete = format!("{row}.mcNestedPlayState.btnDelete");
        vec![
            part(&format!("{row}.ir"), PartKind::ListRow, &text, rect),
            button(&format!("{row}.mcNestedPlayState.btnPlay")),
            part(&delete, PartKind::Button, "", at(1050.0, y, 40.0, 80.0)),
        ]
    }

    fn select(parts: Vec<FlashPart>) -> FlashParts {
        let mut parts = window(SCREEN, parts);
        parts.window = Some(open(SCREEN, OpenKind::Screen));
        parts
    }

    fn find<'a>(targets: &'a [Reported], id: &str) -> &'a MenuTarget {
        let mut all = targets.iter();
        &all.find(|t| t.target.key.id.as_str() == id)
            .unwrap_or_else(|| panic!("no target {id}"))
            .target
    }

    fn first_of(targets: &[Reported]) -> Vec<&str> {
        let first = targets.iter().filter(|t| t.target.marks.first);
        first.map(|t| t.target.key.id.as_str()).collect()
    }

    /// Targets named after characters, as the rows are once the game knows
    /// them, and the Create button.
    fn numbered(ids_and_places: &[(u32, f32)]) -> Vec<Reported> {
        let target = |id: String, y: f32| Reported {
            target: MenuTarget::new(ids::CHARACTER_SELECT, id),
            rect: Rect::new(0.0, y, 100.0, y + 50.0),
            clip: None,
        };
        let mut all = vec![target("btnCreate".into(), 900.0)];
        for (id, y) in ids_and_places {
            all.push(target(row_name(*id), *y));
            all.push(target(delete_name(&row_name(*id)), *y));
        }
        all
    }

    #[test]
    fn a_row_keeps_its_name_when_the_list_scrolls() {
        let names = |rows: Vec<Vec<FlashPart>>| -> Vec<String> {
            let parts = select(rows.into_iter().flatten().collect());
            let targets = convert(&parts, ids::CHARACTER_SELECT, false);
            ids_of(&targets).iter().map(|id| id.to_string()).collect()
        };
        let before = names(vec![character(0, "Jan"), character(1, "Vekra")]);
        // One notch further, the clip above shows the same character.
        let after = names(vec![character(0, "Vekra"), character(1, "Hero")]);
        assert_eq!(before.len(), 4);
        assert_eq!(before[2..], after[..2]);
        assert_ne!(before[0], before[2]);
        assert!(before[3].starts_with("delete/character/Vekra"));
        // A clip without a character is no row.
        let empty = names(vec![character(3, "")]);
        assert!(empty.iter().all(|id| !id.starts_with(ROW_NAME)));
    }

    #[test]
    fn character_select_offers_only_what_does_something() {
        let bar = "_level0.c9.ButtonBar";
        let mut parts = vec![
            button("_level0.c2.SpinnerHotspot.mc_hotspot"),
            button(&format!("{PANEL}.btnCreate")),
            button(&format!("{PANEL}.btnServer")),
            button("_level0.c7.ClassStoriesWidget.cntButtons.btn0"),
        ];
        parts.push(part(
            &format!("{PANEL}.search.textInput.textField"),
            PartKind::TextField,
            "",
            at(0.0, 0.0, 90.0, 10.0),
        ));
        for name in [
            "btnCSPortal",
            "btnCinematic",
            "btnPreferences",
            "btnCredits",
            "btnShardSelect",
            "btnQuit",
        ] {
            parts.push(button(&format!("{bar}.{name}")));
        }
        parts.extend(character(0, "Jan"));
        let targets = convert(&select(parts), ids::CHARACTER_SELECT, false);
        let label = |id: &str| find(&targets, id).actions.click.clone();
        assert_eq!(targets.len(), 6);
        assert_eq!(label("btnCreate").as_deref(), Some("Create"));
        assert_eq!(label("btnPreferences").as_deref(), Some("Open"));
        assert_eq!(label("btnQuit").as_deref(), Some("Quit"));
        assert!(targets.iter().any(|t| t.target.actions.text));
        let play = |t: &&Reported| t.target.key.id.as_str().contains("btnPlay");
        assert!(!targets.iter().any(|t| play(&t)));
    }

    #[test]
    fn a_row_is_as_wide_as_what_the_player_sees_of_it() {
        let parts = select(character(1, "Jan"));
        let targets = convert(&parts, ids::CHARACTER_SELECT, false);
        // The scale is 2, and the empty part of the row is on its left.
        assert_eq!(targets[0].rect.max.x, 2200.0);
        assert!((targets[0].rect.min.x - 1148.0).abs() < 0.5);
        assert_eq!(targets[0].target.aim, Vec2::splat(0.5));
    }

    #[test]
    fn a_plays_the_selected_row_and_selects_the_others() {
        let mut targets = numbered(&[(4, 0.0), (9, 100.0)]);
        mark_select(&mut targets, Some(9));
        let label = |id: &str| find(&targets, id).actions.click.clone();
        assert_eq!(label("character/9").as_deref(), Some("Play"));
        assert_eq!(label("character/4").as_deref(), Some("Select"));
        let key = |id: &str| find(&targets, id).key.clone();
        assert!(is_selected_row(&key("character/9"), Some(9)));
        assert!(!is_selected_row(&key("character/4"), Some(9)));
        assert!(!is_selected_row(&key("delete/character/9"), Some(9)));
        assert!(!is_selected_row(&key("character/9"), None));
        // The buttons beside the selected row.
        let row = &find(&targets, "character/9").marks;
        let to = |id: &str| Neighbour::To(id.into());
        assert_eq!(row.left, to(crate::charselect::RESUME_TARGET));
        assert_eq!(row.right, to("delete/character/9"));
        let delete = &find(&targets, "delete/character/9").marks;
        assert_eq!(delete.left, to("character/9"));
    }

    #[test]
    fn the_first_focus_is_on_the_selected_row_or_on_create() {
        let mut targets = numbered(&[(4, 100.0), (9, 0.0), (12, 200.0)]);
        mark_select(&mut targets, Some(12));
        assert_eq!(first_of(&targets), ["character/12"]);
        // The search hides the selected row, so the highest one is next.
        mark_select(&mut targets, Some(77));
        assert_eq!(first_of(&targets), ["character/9"]);
        let mut empty = numbered(&[]);
        mark_select(&mut empty, None);
        assert_eq!(first_of(&empty), ["btnCreate"]);
    }

    #[test]
    fn the_first_focus_waits_for_the_rows() {
        let create = button(&format!("{PANEL}.btnCreate"));
        let empty = select(vec![create.clone()]);
        assert!(lacks_rows(&empty, None));
        assert!(lacks_rows(&empty, Some(2)));
        // An account without characters has no rows to wait for.
        assert!(!lacks_rows(&empty, Some(0)));
        let mut parts = vec![create];
        parts.extend(character(0, "Jan"));
        assert!(!lacks_rows(&select(parts), Some(1)));
    }

    #[test]
    fn loot_is_taken_with_a_right_click_and_empty_rows_are_skipped() {
        let rect = at(0.0, 0.0, 10.0, 10.0);
        let row = |n: u32, text| {
            let path = format!("_level0.w.LootItem{n}.mc_iconButton.mc_icon");
            part(&path, PartKind::Slot, text, rect)
        };
        let parts = window("LootWindow", vec![row(7, "Medpac"), row(8, " ")]);
        let targets = convert(&parts, ids::LOOT, false);
        assert_eq!(targets.len(), 1);
        let actions = &targets[0].target.actions;
        assert!(actions.click.is_none() && !actions.drag);
        assert_eq!(actions.second.as_deref(), Some("Take"));
    }

    #[test]
    fn a_card_of_the_collections_is_inspected_and_its_claim_button_clicked() {
        let card = "_level0.w.mc_displayManager.mc_displayCards.mc_colCardItem3";
        let parts = window(
            COLLECTIONS,
            vec![
                button(&format!("{card}.mc_hotspot")),
                button(&format!("{card}.mc_btnInspect.m_hotspot")),
                button(&format!("{card}.mc_btnClaim.m_hotspot")),
            ],
        );
        let targets = convert(&parts, COLLECTIONS, false);
        assert_eq!(targets.len(), 2);
        let label = |i: usize| {
            let actions = &targets[i].target.actions;
            (actions.click.as_deref(), actions.second.as_deref())
        };
        assert_eq!(label(0), (None, Some("Inspect")));
        assert_eq!(label(1), (Some("Claim"), None));
    }

    #[test]
    fn a_summon_button_is_named_after_its_companion() {
        let tree = "_level0.w.mc_allianceTreeContainer.mc_treeViewContainer.mc_treeView";
        let row = |n: u32, name: &str| {
            let mut spot = button(&format!("{tree}.node{n}.mc_hotspot"));
            spot.id = format!("node|{name}");
            let summon = button(&format!("{tree}.node{n}.mc_btnSummonCompanion.m_hotspot"));
            [spot, summon]
        };
        let ids = |rows: Vec<[FlashPart; 2]>| -> Vec<String> {
            let parts = window(COMPANIONS, rows.into_iter().flatten().collect());
            let targets = convert(&parts, COMPANIONS, false);
            ids_of(&targets).iter().map(|id| id.to_string()).collect()
        };
        // The movie makes new clips when the list changes.
        let before = ids(vec![row(101, "T7"), row(102, "Kira")]);
        let after = ids(vec![row(208, "Kira")]);
        assert_eq!(after, before[2..]);
        assert_eq!(after[1], "node|Kira/mc_btnSummonCompanion");
    }

    #[test]
    fn the_first_focus_waits_for_the_content_of_a_window() {
        let frame = button("_level0.w.mc_btnCollapse.m_hotspot");
        let row = button("_level0.w.mc_treeViewContainer.mc_treeView.node1.mc_hotspot");
        let empty = window(COMPANIONS, vec![frame.clone()]);
        assert!(lacks_content(&empty, COMPANIONS));
        // Without any row the rest of the window can still have the focus.
        assert_eq!(convert(&empty, COMPANIONS, false).len(), 1);
        let filled = window(COMPANIONS, vec![frame.clone(), row]);
        assert!(!lacks_content(&filled, COMPANIONS));
        assert!(!lacks_content(&window("Mail", vec![frame]), "Mail"));
    }

    #[test]
    fn the_empty_crew_window_offers_its_close_button() {
        let parts = window(
            CREW,
            vec![
                button("_level0.w.mc_btnBundles.m_hotspot"),
                button("_level0.w.mc_closeButton.m_hotspot"),
            ],
        );
        let targets = convert(&parts, ids::CREW_SKILLS, false);
        assert_eq!(targets.len(), 1);
        let label = targets[0].target.actions.click.as_deref();
        assert_eq!(label, Some("Close"));
    }

    #[test]
    fn the_defeat_window_offers_only_what_can_be_chosen() {
        let mut medcenter = button("_level0.w.mc_button0.m_hotspot");
        medcenter.enabled = false;
        let revive = button("_level0.w.mc_button1.m_hotspot");
        let parts = window("DeathWindow", vec![medcenter, revive]);
        let targets = convert(&parts, ids::DEFEAT, false);
        assert_eq!(ids_of(&targets), ["_level0.w.mc_button1.m_hotspot"]);
    }

    #[test]
    fn a_disabled_travel_button_keeps_the_focus_and_offers_nothing() {
        let mut travel = button("_level0.w.mc_locHUD.mc_btnTravel.m_hotspot");
        travel.enabled = false;
        let parts = window("GalaxyMapWindow", vec![travel]);
        let targets = convert(&parts, ids::GALAXY_MAP, false);
        assert_eq!(targets[0].target.actions, Default::default());
    }

    #[test]
    fn every_rule_names_a_window_the_movie_can_open() {
        let others = [
            "Dialog",
            "Mail",
            "MailViewWindow",
            COLLECTIONS,
            COMPANIONS,
            "ColInspectItemWindow",
            SCREEN,
        ];
        for rule in RULES {
            let known = others.contains(&rule.window)
                || FLAGGED.iter().any(|(_, movie)| *movie == rule.window);
            assert!(known && !rule.part.is_empty(), "{}", rule.window);
        }
    }

    #[test]
    fn nothing_that_loses_a_mission_has_the_first_focus() {
        for rule in RULES.iter().filter(|r| r.does == Does::First) {
            assert!(!["btnAbandon", "btnReset", "mc_button0"].contains(&rule.part));
        }
    }

    #[test]
    fn a_codex_entry_is_the_same_after_it_was_read() {
        let mut new = button("_level0.w.node");
        new.id = "_level0.w.node|Tython (new)".into();
        let mut read = new.clone();
        read.id = "_level0.w.node|Tython".into();
        let parts = window("LogWindow", vec![]);
        assert_eq!(name_of(&parts, &new), name_of(&parts, &read));
    }

    #[test]
    fn two_parts_never_share_a_name() {
        let planet = |n: u32| {
            let path = format!("_level0.w.mc_btnLoc{n}.m_hotspot");
            part(&path, PartKind::Button, "Fleet", at(0.0, 0.0, 9.0, 9.0))
        };
        let parts = window("GalaxyMapWindow", vec![planet(1), planet(2)]);
        let targets = convert(&parts, ids::GALAXY_MAP, false);
        assert_eq!(ids_of(&targets), ["planet/Fleet", "planet/Fleet~"]);
    }

    #[test]
    fn b_zooms_out_only_where_the_galaxy_is_enlarged() {
        let planet = button("_level0.w.mc_btnLoc1.m_hotspot");
        let region = button("_level0.w.mc_regionsMC.mc_regionHuttSpace.m_hotspot");
        let travel = button("_level0.w.mc_btnTravel.m_hotspot");
        let map = |parts| is_zoomed(&window("GalaxyMapWindow", parts));
        assert!(map(vec![planet.clone()]));
        assert!(!map(vec![planet.clone(), region]));
        assert!(!map(vec![planet, travel.clone()]));
        assert!(!map(vec![travel]));
        assert!(!map(vec![]));
    }

    #[test]
    fn a_moving_map_waits_and_other_windows_do_not() {
        let mut state = MovieMenus::default();
        assert!(state.is_due(1, false, 0.1));
        assert!(!state.is_due(1, false, 0.1));
        for generation in 2..6 {
            assert!(!state.is_due(generation, true, 0.1));
        }
        assert!(!state.is_due(5, true, 0.1));
        assert!(state.is_due(5, true, 0.1));
        assert!(!state.is_due(5, true, 0.1));
        // Something that never stands still is read all the same.
        let waited = (6..100).position(|generation| state.is_due(generation, true, 0.1));
        assert!(waited.is_some_and(|n| n < 35));
    }

    #[test]
    fn the_stick_zooms_the_map_in_steps() {
        let mut state = MovieMenus::default();
        assert_eq!(zoom_step(1.0, 0.1, &mut state), Some(1.0));
        assert_eq!(zoom_step(1.0, 0.1, &mut state), None);
        assert_eq!(zoom_step(1.0, 0.2, &mut state), Some(1.0));
        assert_eq!(zoom_step(-0.5, 0.1, &mut state), Some(-1.0));
        assert_eq!(zoom_step(0.0, 0.1, &mut state), None);
    }

    #[test]
    fn a_dropped_list_is_a_window_of_its_own() {
        let option = button("_level0.pullDownLayer.list.row1");
        let parts = window("Mail", vec![button("_level0.w.mc_pulldown"), option]);
        let below = convert(&parts, "Mail", false);
        let list = convert(&parts, DROP_LIST, true);
        assert_eq!(ids_of(&below), ["_level0.w.mc_pulldown"]);
        assert_eq!(ids_of(&list), ["_level0.pullDownLayer.list.row1"]);
        assert!(list[0].target.key.window == *DROP_LIST);
    }

    #[test]
    fn only_windows_without_a_flag_are_named() {
        let mut card = open("TitleCard", OpenKind::Window);
        card.clicked = false;
        let all = [
            open("LogWindow", OpenKind::Window),
            open("Mail", OpenKind::Window),
            open("PulldownWindow", OpenKind::Window),
            card,
            open("exit", OpenKind::Dialog),
        ];
        let named = named_windows(&all);
        let seen: Vec<_> = named.iter().map(|w| (w.id.as_str(), w.layer)).collect();
        assert_eq!(
            seen,
            [("Mail", Layer::Window), ("PulldownWindow", Layer::List)]
        );
    }

    #[test]
    fn each_window_asks_for_its_own_parts() {
        let all = [open("Mail", OpenKind::Window)];
        let mail = PartsTarget::Window("Mail".into());
        assert_eq!(parts_for("Mail", &all), Some(mail));
        let loot = PartsTarget::Window("LootWindow".into());
        assert_eq!(parts_for(ids::LOOT, &all), Some(loot));
        assert_eq!(parts_for(ids::DIALOG, &all), Some(PartsTarget::Dialog));
        assert_eq!(parts_for("openhero_inventory", &all), None);
    }

    #[test]
    fn the_quickbar_counts_its_slots_from_one() {
        let slot = |bar: u32, n: u32| {
            let path = format!("_level0.quickslots{bar}.ConversionSlotQuickslot{n}.mc_icon");
            let x = f64::from(n) * 10.0;
            part(&path, PartKind::Slot, "", at(x, 0.0, 9.0, 9.0))
        };
        // The second bar comes first in the drawing order. A slot also has a
        // background. The third bar lacks a slot.
        let mut parts: Vec<FlashPart> = (130..142).map(|n| slot(90, n)).collect();
        parts.extend((95..107).map(|n| slot(80, n)));
        parts.push(button(
            "_level0.quickslots80.ConversionSlotQuickslot95.mc_bg",
        ));
        parts.extend((150..161).map(|n| slot(99, n)));
        let targets = quickbar_targets(&window("Screen", parts));
        assert_eq!(targets.len(), 24);
        assert_eq!(ids_of(&targets)[0], "bar/1");
        assert_eq!(ids_of(&targets)[23], "bar/24");
        // 96 is the second slot of bar 80, and 141 the last of bar 90.
        assert_eq!(targets[1].rect.min.x, 1920.0);
        assert_eq!(targets[23].rect.min.x, 2820.0);
        assert!(targets.iter().all(|t| t.target.marks.drop_only));
    }

    #[test]
    fn the_shoulder_buttons_go_round_the_highest_bar() {
        let tab = |bar: &str, n: u32, y| {
            let path = format!("_level0.w.{bar}.b{n}");
            let x = f64::from(n) * 50.0;
            part(&path, PartKind::Button, "", at(x, y, 40.0, 20.0))
        };
        let mut off = tab("pnlGroup.btnBar", 1, 10.0);
        off.enabled = false;
        let parts = window(
            "Any",
            vec![
                tab("pnlMissions.btnBar", 0, 60.0),
                tab("pnlGroup.btnBar", 2, 10.0),
                off,
                tab("pnlGroup.btnBar", 0, 10.0),
            ],
        );
        let tabs = tabs(&parts);
        assert_eq!(tabs.len(), 3);
        // The disabled tab in the middle is passed over.
        assert_eq!(next_tab(&tabs, 0, 1), 2);
        assert_eq!(next_tab(&tabs, 2, 1), 0);
        assert_eq!(next_tab(&tabs, 0, -1), 2);
    }

    #[test]
    fn a_list_learns_how_far_a_notch_goes() {
        let mut scrolling = Scrolling {
            key: TargetKey {
                window: "Any".into(),
                id: "row".into(),
            },
            down: false,
            tries: SCROLL_TRIES,
            last: None,
            generation: 0,
            waited: 0.0,
        };
        assert_eq!(scrolling.notches(500.0, -200.0), 1);
        scrolling.last = Some((530.0, 1));
        assert_eq!(scrolling.notches(500.0, -170.0), 6);
        // A list that did not move gets one more notch at a time.
        assert_eq!(scrolling.notches(530.0, -170.0), 1);
    }

    /// SWTOR's own movie, without a window on the screen.
    fn live_hud(root: &'static str) -> flash_hud::FlashHud {
        flash_hud::use_root(root);
        let place = tor_vfs::Install::find().expect("no SWTOR install found");
        let install = tor_vfs::Install::open(&place).expect("open SWTOR install");
        let mut hud = flash_hud::FlashHud::new(install, 1920, 1200).expect("start the HUD");
        // The layout saved on this computer may be for a larger screen, where
        // some windows would not fit on this one.
        hud.set_layout_overrides(vec![flash_hud::game::ProfileOption {
            bucket: "Global".into(),
            option: "GlobalScale".into(),
            value: flash_hud::game::OptionValue::Number(1.0),
        }]);
        for _ in 0..300 {
            hud.tick(std::time::Duration::from_millis(33));
            if hud.stage() == flash_hud::Stage::Ready {
                break;
            }
        }
        assert_eq!(hud.stage(), flash_hud::Stage::Ready);
        hud
    }

    fn run(hud: &mut flash_hud::FlashHud, frames: usize) {
        // In real time, because the movie loads a window's pictures meanwhile.
        let frame = std::time::Duration::from_millis(33);
        for _ in 0..frames {
            hud.tick(frame);
            std::thread::sleep(frame);
        }
    }

    /// Opens a window of the real movie and lists its parts as the game does.
    /// The D-pad must reach all of them. Gives the parts and the targets.
    fn live_window(
        hud: &mut flash_hud::FlashHud,
        window: &str,
        events: Vec<(&str, Vec<Value>)>,
    ) -> (FlashParts, Vec<Reported>) {
        for (event, args) in events {
            hud.invoke(event, args);
        }
        run(hud, 90);
        let open = hud.open_windows();
        let target = parts_for(window, &open);
        let target = target.unwrap_or_else(|| panic!("{window} is not open: {open:?}"));
        let start = std::time::Instant::now();
        let parts = hud.focus_parts(&target, &open);
        println!(
            "{window}: {} parts in {:.1} ms, of {open:?}",
            parts.parts.len(),
            start.elapsed().as_secs_f64() * 1000.0
        );
        let targets = convert(&parts, window, false);
        for part in &parts.parts {
            let used = targets.iter().any(|t| {
                t.target.key.id.as_str() == name_of(&parts, part) && t.target.key.window == *window
            });
            println!(
                "  {} {:?} {:?} on={} covered={} {:?} {:?} {:?}",
                if used { "*" } else { " " },
                part.kind,
                part.view,
                part.enabled,
                part.covered,
                part.path,
                part.text,
                (part.rect.x, part.rect.y, part.rect.width, part.rect.height)
            );
        }
        assert!(!targets.is_empty(), "{window} has no target");
        crate::flash::window_frame::pad_tests::assert_all_reached(window, window, &targets);
        (parts, targets)
    }

    fn live_hud_window(window: &str, events: Vec<(&str, Vec<Value>)>) {
        let mut hud = live_hud(flash_hud::HUD_ROOT);
        let (parts, _) = live_window(&mut hud, window, events);
        let closes = parts
            .parts
            .iter()
            .any(|p| is_close_button(p) && p.can_click());
        assert!(closes, "{window} has no close button that B can press");
    }

    fn on() -> Vec<Value> {
        vec![Value::Bool(true)]
    }

    #[test]
    #[ignore = "needs the SWTOR install"]
    fn live_the_mailbox_is_reached_and_closed() {
        let mut hud = live_hud(flash_hud::HUD_ROOT);
        let (parts, _) = live_window(&mut hud, "Mail", vec![("setShowMailWindow", on())]);
        // B clicks the X of the window. The movie closes the mailbox by itself.
        let x = parts.parts.iter().find(|p| is_close_button(p)).unwrap();
        let (x, y) = parts.to_physical(x.click);
        for event in [
            flash_hud::Mouse::Move { x, y },
            flash_hud::Mouse::Down { x, y, right: false },
            flash_hud::Mouse::Up { x, y, right: false },
        ] {
            hud.mouse(event);
            run(&mut hud, 2);
        }
        run(&mut hud, 60);
        let open = hud.open_windows();
        assert!(!open.iter().any(|w| w.id == "Mail"), "{open:?}");
    }

    #[test]
    #[ignore = "needs the SWTOR install"]
    fn live_the_mission_log_is_reached() {
        live_hud_window(ids::MISSION_LOG, vec![("onChangedMissionLogEnabled", on())]);
    }

    #[test]
    #[ignore = "needs the SWTOR install"]
    fn live_the_map_is_reached() {
        live_hud_window(ids::MAP, vec![("showWorldMap", on())]);
    }

    #[test]
    #[ignore = "needs the SWTOR install"]
    fn live_the_crew_skills_are_reached() {
        let event = "onChangedGuiCrewSkillsEnabled";
        live_hud_window(ids::CREW_SKILLS, vec![(event, on())]);
    }

    #[test]
    #[ignore = "open issue: the window does not open in this test"]
    fn live_the_companions_are_reached() {
        let event = "onChangedAllianceWindowEnabled";
        live_hud_window(COMPANIONS, vec![(event, on())]);
    }

    #[test]
    #[ignore = "needs the SWTOR install"]
    fn live_the_collections_are_reached() {
        let event = "onChangedGuiCollectionsWindowEnabled";
        live_hud_window(COLLECTIONS, vec![(event, on())]);
    }

    #[test]
    #[ignore = "needs the SWTOR install"]
    fn live_a_question_starts_on_no() {
        let mut hud = live_hud(flash_hud::HUD_ROOT);
        let text = |t: &str| Value::String(t.into());
        let args = vec![
            text("Title"),
            text("Question?"),
            text("Yes"),
            text("cmdOpenHeroTestYes"),
            Value::Number(0.0),
            text("No"),
            text("cmdOpenHeroTestNo"),
            Value::Number(0.0),
            Value::Bool(true),
        ];
        hud.invoke_function("displayDialog", args);
        let (parts, targets) = live_window(&mut hud, ids::DIALOG, Vec::new());
        let first: Vec<&str> = targets
            .iter()
            .filter(|t| t.target.marks.first)
            .map(|t| t.target.key.id.as_str())
            .collect();
        assert!(
            first.len() == 1 && first[0].contains("mc_button1"),
            "{first:?}"
        );
        assert!(cancel_button(&parts).is_some());
    }

    #[test]
    #[ignore = "needs the SWTOR install"]
    fn live_character_select_is_reached() {
        let mut hud = live_hud(flash_hud::CHARACTER_SELECT_ROOT);
        let rows = crate::charselect::test_rows(12);
        let mut events = vec![("createCharacterButtons", rows)];
        events.push(("setSelectedCharacter", vec![Value::Number(2.0)]));
        let (parts, targets) = live_window(&mut hud, ids::CHARACTER_SELECT, events);
        let rows: Vec<_> = targets
            .iter()
            .filter(|t| t.target.key.id.as_str().starts_with(ROW_NAME))
            .collect();
        assert!(rows.len() > 2, "the rows of the characters are targets");
        assert!(rows.iter().all(|t| t.target.list.is_some()));
        assert!(!lists_of(&parts, ids::CHARACTER_SELECT).is_empty());
    }
}
