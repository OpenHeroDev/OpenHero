//! Escape menu Save Game and Load Game UI with multi-slot persistence.
//!
//! The Escape menu (`flash::game_windows`) has a `SAVE GAME` and a `LOAD GAME`
//! button. Clicking either sends `cmdOpenHeroSaveMenu`, which opens a modal listing the character's manual save
//! slots under `saves/<char_id>/slots/<slot_id>/`.

use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;
#[cfg(feature = "flash_hud")]
use bevy::ui::UiGlobalTransform;
use bevy::window::PrimaryWindow;
use swtor_world::save::{
    DEFAULT_CHAR_ID, SaveProfile, SaveSlotMeta, create_save_slot, delete_save_slot,
    list_save_slots, load_quests_text, restore_save_slot,
};
use swtor_world::travel::load_travel_state;

use crate::Game;
#[cfg(feature = "flash_hud")]
use crate::flash::retail_ui::{
    self as retail, CAN_PAY, CANNOT_PAY, Look, Part, PointerState, RetailControl, RetailScroll,
    SIZE_BODY, SIZE_HEADING, Style, TEXT, widgets,
};
#[cfg(feature = "flash_hud")]
use crate::menu_focus::{MenuAct, MenuHand, MenuTarget, OpenWindow, TargetId};

/// How many slots the window lists.
#[cfg(feature = "flash_hud")]
const SHOWN_SLOTS: usize = 12;

/// The gap between two rows. The same gap is under the heading and over the New
/// Save button. All sizes here are in SWTOR's own interface pixels.
#[cfg(feature = "flash_hud")]
const ROW_GAP: f32 = 8.0;
/// The margin between the window's panel and what is in it.
#[cfg(feature = "flash_hud")]
const MARGIN: f32 = 12.0;
/// How much room the list has around its rows, because the glow of a row reaches
/// that far. The first number is for the sides, the second for the top and the
/// bottom.
#[cfg(feature = "flash_hud")]
const GLOW: Vec2 = Vec2::new(7.0, 4.0);
/// The width of the scroll bar, and of the room that it takes from the rows.
#[cfg(feature = "flash_hud")]
const BAR: f32 = 11.0;
#[cfg(feature = "flash_hud")]
const BAR_ROOM: f32 = 19.0;

/// The colours of a character's name and details in SWTOR's character select.
#[cfg(feature = "flash_hud")]
const SLOT_NAME: Color = Color::srgb(1.0, 0.969, 0.769);
#[cfg(feature = "flash_hud")]
const SLOT_DETAIL: Color = Color::srgb(0.682, 0.945, 0.988);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveModalMode {
    Save,
    Load,
}

#[cfg(feature = "flash_hud")]
impl SaveModalMode {
    /// How many rows the list shows at once, and the height of one. SWTOR's row
    /// in the character select is 76 high. Load Game has no button under the
    /// list, so it has room for one row more.
    fn rows(self) -> (usize, f32) {
        match self {
            Self::Save => (6, 81.0),
            Self::Load => (7, 75.0),
        }
    }

    /// From the top of one row to the top of the next.
    fn pitch(self) -> f32 {
        self.rows().1 + ROW_GAP
    }

    /// The height of the list. It shows whole rows only.
    fn list_height(self) -> f32 {
        self.rows().0 as f32 * self.pitch() - ROW_GAP + 2.0 * GLOW.y
    }
}

/// The nearest place to `at` where the list begins with a whole row. `row` is
/// from the top of one row to the top of the next, and `most` is the end of the
/// list.
#[cfg(feature = "flash_hud")]
fn whole_rows(at: f32, row: f32, most: f32) -> f32 {
    if row <= 0.0 {
        return at.clamp(0.0, most);
    }
    ((at / row).round() * row).clamp(0.0, most)
}

#[derive(Resource, Default)]
pub(crate) struct SaveMenuState {
    pub modal: Option<SaveModalMode>,
    pub slots: Vec<SaveSlotMeta>,
    pub status: Option<String>,
    pub modal_rect: Option<[f32; 4]>,
    pub dirty: bool,
    pub was_open: bool,
    /// The scale the window's contents were last built at.
    pub drawn_scale: f32,
    pub target_char_id: Option<String>,
    pub from_char_select: bool,
    /// What the player pressed on a gamepad and has to confirm. A click with
    /// the mouse needs no question.
    pub(crate) asking: Option<SaveModalBtn>,
    /// How far the list of slots is scrolled.
    pub(crate) scroll_y: f32,
    /// Where the mouse holds the thumb of the scroll bar, as a part of the
    /// track.
    held_bar: Option<f32>,
    /// Whether the list is longer than its window, so that the scroll bar shows.
    bar_shown: bool,
}

impl SaveMenuState {
    pub(crate) fn open_modal(&mut self, mode: SaveModalMode) {
        let cid = active_char_id();
        if let Some(dir) = ::input::settings_dir() {
            self.slots = list_save_slots(&dir, &cid);
        }
        self.target_char_id = None;
        self.from_char_select = false;
        self.status = None;
        self.modal = Some(mode);
        self.dirty = true;
    }

    pub(crate) fn open_load_for_char(&mut self, char_id: String, from_char_select: bool) {
        if let Some(dir) = ::input::settings_dir() {
            self.slots = list_save_slots(&dir, &char_id);
        }
        self.target_char_id = Some(char_id);
        self.from_char_select = from_char_select;
        self.status = None;
        self.modal = Some(SaveModalMode::Load);
        self.dirty = true;
    }

    /// What a pressed button leads to. On a gamepad the buttons that overwrite
    /// and delete ask first, because the focus stands close to them.
    #[cfg(feature = "flash_hud")]
    fn press(&mut self, btn: SaveModalBtn, pad: bool) -> Option<SaveModalBtn> {
        match btn {
            SaveModalBtn::Cancel => {
                self.asking = None;
                self.dirty = true;
                None
            }
            SaveModalBtn::Confirm => {
                self.dirty = true;
                self.asking.take()
            }
            SaveModalBtn::Overwrite(_) | SaveModalBtn::Delete(_) if pad => {
                self.asking = Some(btn);
                self.dirty = true;
                None
            }
            btn => Some(btn),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn close_modal(&mut self) -> bool {
        if self.modal.take().is_some() {
            self.modal_rect = None;
            self.target_char_id = None;
            self.from_char_select = false;
            self.dirty = true;
            true
        } else {
            false
        }
    }

    #[allow(dead_code)]
    pub(crate) fn pointer_over(&self, x: f32, y: f32) -> bool {
        self.modal.is_some()
            && self
                .modal_rect
                .is_some_and(|[x0, y0, x1, y1]| x >= x0 && x <= x1 && y >= y0 && y <= y1)
    }
}

#[derive(Component)]
pub(crate) struct SaveModalRoot;

#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub(crate) enum SaveModalBtn {
    NewSave,
    Overwrite(String),
    Load(String),
    Delete(String),
    /// Does what the question asks about.
    Confirm,
    /// Leaves the question, and nothing happens.
    Cancel,
}

#[cfg(feature = "flash_hud")]
impl SaveModalBtn {
    /// The slot that the button belongs to.
    fn slot(&self) -> Option<&str> {
        match self {
            Self::Overwrite(slot) | Self::Load(slot) | Self::Delete(slot) => Some(slot),
            Self::NewSave | Self::Confirm | Self::Cancel => None,
        }
    }

    fn verb(&self) -> &'static str {
        match self {
            Self::NewSave => "New save",
            Self::Overwrite(_) => "Overwrite",
            Self::Load(_) => "Load",
            Self::Delete(_) => "Delete",
            Self::Confirm => "Yes",
            Self::Cancel => "Cancel",
        }
    }

    /// The button for the menu focus. `window` is the window it is in, or the
    /// question.
    fn target(&self, window: &str) -> MenuTarget {
        let (id, list) = match self {
            Self::NewSave => (TargetId::from("new_save"), "new_save"),
            Self::Overwrite(slot) => (TargetId::of("overwrite", slot), "slots"),
            Self::Load(slot) => (TargetId::of("load", slot), "slots"),
            Self::Delete(slot) => (TargetId::of("delete", slot), "delete"),
            Self::Confirm => (TargetId::from("confirm"), "answers"),
            Self::Cancel => (TargetId::from("cancel"), "answers"),
        };
        MenuTarget::new(window, id).in_list(list).click(self.verb())
    }
}

/// The title of the question.
#[cfg(feature = "flash_hud")]
fn question_title(asking: &SaveModalBtn) -> &'static str {
    match asking {
        SaveModalBtn::Delete(_) => "DELETE SAVE",
        _ => "OVERWRITE SAVE",
    }
}

/// What the player is asked before a gamepad overwrites or deletes a save.
#[cfg(feature = "flash_hud")]
fn question_text(asking: &SaveModalBtn, slots: &[SaveSlotMeta]) -> String {
    let (SaveModalBtn::Overwrite(id) | SaveModalBtn::Delete(id)) = asking else {
        return String::new();
    };
    let label = slots.iter().find(|s| s.slot_id == *id);
    let label = label.map_or("this save", |s| s.label.as_str());
    if matches!(asking, SaveModalBtn::Delete(_)) {
        format!("Do you want to delete \"{label}\"? You cannot bring a deleted save back.")
    } else {
        format!(
            "Do you want to overwrite \"{label}\"? The game as it is now takes the place of the old save, and you cannot bring the old save back."
        )
    }
}

fn active_char_id() -> String {
    crate::story::current_toon()
        .map(|id| id.to_string())
        .unwrap_or_else(|| DEFAULT_CHAR_ID.to_string())
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Formats a default human-readable label for a new save slot.
pub(crate) fn format_slot_label(index: usize, area_name: &str) -> String {
    let clean = area_name.trim();
    if clean.is_empty() {
        format!("Save {index}")
    } else {
        format!("Save {index} — {clean}")
    }
}

/// Formats a Unix timestamp in seconds as `UTC YYYY-MM-DD HH:MM:SS` or relative fallback.
pub(crate) fn format_saved_at(saved_at: u64) -> String {
    if saved_at == 0 {
        return "Unknown time".to_string();
    }
    // Convert Unix seconds to UTC calendar date/time without external crates.
    let secs_per_day = 86_400u64;
    let days = (saved_at / secs_per_day) as i64;
    let rem = saved_at % secs_per_day;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02} UTC")
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

fn area_display_name(area: &viewer::AreaPlay) -> String {
    let raw = area.area.name.trim();
    if raw.is_empty() {
        area.id.clone()
    } else {
        raw.split(" (").next().unwrap_or(raw).trim().to_string()
    }
}

#[cfg(feature = "flash_hud")]
fn resolved_area_display_name(
    overlay: &crate::flash::Overlay,
    area: Option<&viewer::AreaPlay>,
) -> String {
    let zone = overlay.last_map_info.area_name.trim();
    let here = overlay.last_map_info.map_name.trim();
    match (zone.is_empty(), here.is_empty()) {
        (false, false) if here != zone => format!("{zone} — {here}"),
        (false, _) => zone.to_string(),
        (true, false) => here.to_string(),
        (true, true) => area.map_or_else(|| "Area".to_string(), area_display_name),
    }
}

pub(crate) fn setup_ui(mut commands: Commands) {
    #[cfg(feature = "flash_hud")]
    let mut cmd = commands.spawn((
        SaveModalRoot,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(0.0),
            top: Val::Percent(0.0),
            width: Val::Percent(0.0),
            height: Val::Percent(0.0),
            overflow: Overflow::clip(),
            // The edge of the panel's art is a little outside of the panel.
            overflow_clip_margin: OverflowClipMargin::border_box().with_margin(3.0),
            ..default()
        },
        GlobalZIndex(20),
        Visibility::Hidden,
    ));
    #[cfg(not(feature = "flash_hud"))]
    let mut cmd = commands.spawn((
        SaveModalRoot,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(0.0),
            top: Val::Percent(0.0),
            width: Val::Percent(0.0),
            height: Val::Percent(0.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(8.0),
            padding: UiRect::all(Val::Px(12.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(Color::srgba(0.028, 0.062, 0.108, 0.96)),
        GlobalZIndex(20),
        Visibility::Hidden,
    ));
    let _ = &mut cmd;
}

#[cfg(feature = "flash_hud")]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn update_ui(
    mut commands: Commands,
    mut state: ResMut<SaveMenuState>,
    mut overlay: ResMut<crate::flash::Overlay>,
    mut game: ResMut<Game>,
    mut taxis: Option<ResMut<crate::taxi::Taxis>>,
    mut qt: Option<ResMut<crate::travel::QuickTravel>>,
    mut walk: Option<ResMut<viewer::Walk>>,
    area: Option<Res<viewer::AreaPlay>>,
    loading: Query<(), With<crate::LoadingScreen>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut modal_q: Query<
        (Entity, &mut Node, &mut Visibility, &mut GlobalZIndex),
        With<SaveModalRoot>,
    >,
    modal_btns: Query<(&Interaction, &SaveModalBtn), Changed<Interaction>>,
    font: Option<Res<crate::flash::GameUiFont>>,
    mut rust_frames: ResMut<crate::flash::window_frame::RustWindowFrames>,
    ui_scale: Res<UiScale>,
    mut pad: SaveMenuPad,
) {
    use crate::flash::custom_menus::{LOAD_GAME_ID, SAVE_GAME_ID, SAVE_MENU_SIZE, even_inside};
    use crate::flash::docks::{modern_window_dock_frac, panel_content_scale};
    use crate::flash::window_frame::steady;

    let char_loaded = area.is_some() && loading.is_empty();
    let char_select_load_ok = state.from_char_select && crate::charselect::active();
    let mut save_open = overlay.windows.is_open(SAVE_GAME_ID);
    let mut load_open = overlay.windows.is_open(LOAD_GAME_ID);

    if save_open && (!char_loaded || !overlay.shown) {
        overlay.windows.set_open(SAVE_GAME_ID, false);
        rust_frames.close(SAVE_GAME_ID);
        save_open = false;
    }
    if load_open && (!(char_loaded || char_select_load_ok) || !overlay.shown) {
        overlay.windows.set_open(LOAD_GAME_ID, false);
        rust_frames.close(LOAD_GAME_ID);
        load_open = false;
    }

    let active_entry = if save_open {
        Some((SaveModalMode::Save, SAVE_GAME_ID))
    } else if load_open {
        Some((SaveModalMode::Load, LOAD_GAME_ID))
    } else {
        None
    };

    let Some((mode, menu_id)) = active_entry else {
        if state.was_open || state.modal.is_some() {
            state.modal = None;
            state.modal_rect = None;
            state.target_char_id = None;
            state.from_char_select = false;
            state.was_open = false;
            state.dirty = false;
        }
        state.asking = None;
        pad.menus.set_above(SAVE_GAME_ID, None);
        pad.menus.set_above(LOAD_GAME_ID, None);
        pad.menus.clear();
        for (_, _, mut vis, _) in &mut modal_q {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        return;
    };

    if state.from_char_select
        && mode == SaveModalMode::Load
        && let Some(selected) = crate::charselect::selected_toon()
    {
        let selected_id = selected.id.to_string();
        if state.target_char_id.as_deref() != Some(selected_id.as_str()) {
            if let Some(dir) = ::input::settings_dir() {
                state.slots = list_save_slots(&dir, &selected_id);
            }
            state.target_char_id = Some(selected_id);
            state.status = None;
            state.dirty = true;
        }
    }

    let cid = state.target_char_id.clone().unwrap_or_else(active_char_id);

    if !state.was_open || state.modal != Some(mode) {
        if let Some(dir) = ::input::settings_dir() {
            state.slots = list_save_slots(&dir, &cid);
        }
        state.status = None;
        state.modal = Some(mode);
        state.asking = None;
        state.scroll_y = 0.0;
        state.was_open = true;
        state.dirty = true;
    }

    // Hide docked Bevy content while a Flash modal (Escape menu, dialog,
    // defeat window) is open on top, or before the Rust frame publishes bounds.
    let stage = windows
        .single()
        .map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)))
        .unwrap_or_else(|_| Vec2::new(1920.0, 1080.0));
    let dock = (!overlay.modal_open())
        .then(|| modern_window_dock_frac(&rust_frames, stage, menu_id))
        .flatten();
    let Some(place) = dock else {
        state.modal_rect = None;
        state.asking = None;
        pad.menus.set_above(menu_id, None);
        pad.menus.clear();
        for (_, _, mut vis, _) in &mut modal_q {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        return;
    };

    // B at the question is its Cancel button.
    for press in pad.menus.presses(menu_id) {
        if press.act == MenuAct::Close && !press.is_for(menu_id) {
            state.press(SaveModalBtn::Cancel, true);
        }
    }
    for (_, by) in pad.menus.into_view(menu_id) {
        if let Ok((mut scroll, node, _)) = pad.list.single_mut() {
            scroll.y = crate::flash::window_frame::scrolled_into_view(scroll.y, by.y, node);
            state.scroll_y = scroll.y;
        }
    }
    pad.scroll(&mut state);
    pad.mark_rows();

    // Handle modal button clicks
    let mut close_all = false;
    let mut presses = Vec::new();
    for (interaction, btn) in &modal_btns {
        if *interaction == Interaction::Pressed {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            presses.extend(state.press(btn.clone(), pad.menus.is_pad()));
        }
    }
    for btn in &presses {
        match btn {
            // These two are about the question itself.
            SaveModalBtn::Confirm | SaveModalBtn::Cancel => {}
            SaveModalBtn::NewSave => {
                let now = now_unix_secs();
                let slot_id = format!("slot_{now}");
                let area_name = resolved_area_display_name(&overlay, area.as_deref());
                let label = format_slot_label(state.slots.len() + 1, &area_name);
                match save_current_to_slot(
                    &slot_id,
                    &label,
                    &area_name,
                    &mut game,
                    taxis.as_deref(),
                    qt.as_deref(),
                    walk.as_deref(),
                    area.as_deref(),
                ) {
                    Ok(meta) => {
                        let cid = active_char_id();
                        if let Some(dir) = ::input::settings_dir() {
                            state.slots = list_save_slots(&dir, &cid);
                        }
                        state.status = Some(format!("Saved: {}", meta.label));
                        game.log.push(format!("save: created '{}'", meta.label));
                    }
                    Err(e) => {
                        state.status = Some(format!("Save failed: {e}"));
                    }
                }
                state.dirty = true;
            }
            SaveModalBtn::Overwrite(slot_id) => {
                let area_name = resolved_area_display_name(&overlay, area.as_deref());
                let slot_idx = state
                    .slots
                    .iter()
                    .position(|s| &s.slot_id == slot_id)
                    .map_or(1, |i| state.slots.len().saturating_sub(i));
                let label = format_slot_label(slot_idx, &area_name);
                match save_current_to_slot(
                    slot_id,
                    &label,
                    &area_name,
                    &mut game,
                    taxis.as_deref(),
                    qt.as_deref(),
                    walk.as_deref(),
                    area.as_deref(),
                ) {
                    Ok(meta) => {
                        let cid = active_char_id();
                        if let Some(dir) = ::input::settings_dir() {
                            state.slots = list_save_slots(&dir, &cid);
                        }
                        state.status = Some(format!("Overwrote: {}", meta.label));
                        game.log.push(format!("save: overwrote '{}'", meta.label));
                    }
                    Err(e) => {
                        state.status = Some(format!("Save failed: {e}"));
                    }
                }
                state.dirty = true;
            }
            SaveModalBtn::Delete(slot_id) => {
                if let Some(dir) = ::input::settings_dir() {
                    match delete_save_slot(&dir, &cid, slot_id) {
                        Ok(()) => {
                            state.slots = list_save_slots(&dir, &cid);
                            state.status = Some("Deleted save slot.".to_string());
                        }
                        Err(e) => {
                            state.status = Some(format!("Delete failed: {e}"));
                        }
                    }
                }
                state.dirty = true;
            }
            SaveModalBtn::Load(slot_id) => {
                if state.from_char_select {
                    let result = ::input::settings_dir()
                        .ok_or_else(|| {
                            std::io::Error::new(std::io::ErrorKind::NotFound, "no settings dir")
                        })
                        .and_then(|dir| restore_save_slot(&dir, &cid, slot_id));
                    match result {
                        Ok(meta) => {
                            #[cfg(feature = "flash_hud")]
                            {
                                crate::flash::currencies::reload();
                                crate::flash::mail_ui::reload();
                                if let Some(t) = taxis.as_deref_mut() {
                                    t.read_again();
                                }
                            }
                            if let Some(toon) = cid
                                .parse::<u32>()
                                .ok()
                                .and_then(crate::charselect::load_toon_by_id)
                            {
                                game.log.push(format!(
                                    "load: launching '{}' from '{}'",
                                    toon.name, meta.label
                                ));
                                state.modal = None;
                                state.modal_rect = None;
                                state.target_char_id = None;
                                state.from_char_select = false;
                                state.was_open = false;
                                overlay.windows.set_open(LOAD_GAME_ID, false);
                                rust_frames.close(LOAD_GAME_ID);
                                crate::charselect::queue_play_toon(&mut commands, toon);
                                return;
                            }
                            state.status = Some("Load failed: character not found.".to_string());
                            state.dirty = true;
                        }
                        Err(e) => {
                            state.status = Some(format!("Load failed: {e}"));
                            state.dirty = true;
                        }
                    }
                } else {
                    match load_slot_into_session(
                        &cid,
                        slot_id,
                        &mut commands,
                        &mut game,
                        taxis.as_deref_mut(),
                        qt.as_deref_mut(),
                        walk.as_deref_mut(),
                        area.as_deref(),
                    ) {
                        Ok(meta) => {
                            game.log.push(format!("load: restored '{}'", meta.label));
                            overlay.clear_missions_cache();
                            close_all = true;
                        }
                        Err(e) => {
                            state.status = Some(format!("Load failed: {e}"));
                            state.dirty = true;
                        }
                    }
                }
            }
        }
    }

    if close_all {
        state.modal = None;
        state.modal_rect = None;
        state.was_open = false;
        overlay.windows.set_open(menu_id, false);
        rust_frames.close(menu_id);
        crate::flash::close_escape_menu(&mut overlay);
        return;
    }

    let ui_font = font.as_ref().and_then(|f| f.0.clone());

    if let Ok((modal_entity, mut node, mut vis, mut z)) = modal_q.single_mut() {
        let scale = panel_content_scale(menu_id, SAVE_MENU_SIZE, stage, ui_scale.0, place);
        let scale = steady(scale);
        let place = even_inside(place, stage);
        node.left = Val::Percent(place[0] * 100.0);
        node.top = Val::Percent(place[1] * 100.0);
        node.width = Val::Percent((place[2] - place[0]).max(0.001) * 100.0);
        node.height = Val::Percent((place[3] - place[1]).max(0.001) * 100.0);
        z.set_if_neq(GlobalZIndex(rust_frames.content_z_index(menu_id)));
        state.modal_rect = Some(place);
        if scale != state.drawn_scale {
            state.drawn_scale = scale;
            state.dirty = true;
        }
        let was_hidden = *vis == Visibility::Hidden;
        *vis = Visibility::Visible;
        if was_hidden || state.dirty {
            // The bar has its room from the first frame on.
            state.bar_shown = state.slots.len().min(SHOWN_SLOTS) > mode.rows().0;
            let bold = pad.bold.as_ref().and_then(|f| f.0.clone());
            let fonts = (ui_font, bold);
            rebuild_modal_ui(&mut commands, modal_entity, mode, &state, fonts, scale);
            state.dirty = false;
        }
    }
    let question = question_id(menu_id);
    let question = state
        .asking
        .as_ref()
        .map(|_| OpenWindow::question(&question));
    pad.menus.set_above(menu_id, question);
}

/// The name of the question above the Save Game or the Load Game window.
#[cfg(feature = "flash_hud")]
fn question_id(menu_id: &str) -> String {
    format!("{menu_id}/question")
}

/// The slot list, its scroll bar, the mouse and the shared menu focus.
#[cfg(feature = "flash_hud")]
#[derive(bevy::ecs::system::SystemParam)]
#[allow(clippy::type_complexity)]
pub(crate) struct SaveMenuPad<'w, 's> {
    menus: crate::flash::window_frame::FrameMenus<'w, 's>,
    hand: MenuHand<'w, 's>,
    bold: Option<Res<'w, crate::flash::GameUiFontBold>>,
    list: Query<
        'w,
        's,
        (
            &'static mut ScrollPosition,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
        With<SaveSlotList>,
    >,
    bar: Query<
        'w,
        's,
        (
            &'static mut RetailScroll,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
        With<SaveScrollBar>,
    >,
    /// The room of the scroll bar, which is there only while the bar is.
    rooms: Query<'w, 's, &'static mut Node, (With<SaveBarRoom>, Without<SaveModalRoot>)>,
    rows: Query<'w, 's, (&'static SaveSlotRow, &'static Interaction)>,
    buttons: Query<'w, 's, (&'static SaveModalBtn, &'static Interaction)>,
    marks: Query<'w, 's, (&'static SaveSlotMark, &'static mut RetailControl)>,
}

#[cfg(feature = "flash_hud")]
impl SaveMenuPad<'_, '_> {
    /// Scrolls the list with the wheel and with its bar, and lets the bar
    /// follow every way of scrolling.
    fn scroll(&mut self, state: &mut SaveMenuState) {
        if !self.hand.pressed(MouseButton::Left) || state.asking.is_some() {
            state.held_bar = None;
        }
        let Ok((mut scroll, node, at)) = self.list.single_mut() else {
            return;
        };
        let (all, window) = (node.content_size().y, node.size().y);
        // A list that was just made has no size yet.
        if window <= 0.0 {
            return;
        }
        let most = ((all - window) * node.inverse_scale_factor()).max(0.0);
        let row = state.modal.unwrap_or(SaveModalMode::Save).pitch() * state.drawn_scale;
        let mut to = state.scroll_y.min(most);
        // Nothing behind a question is scrolled.
        let cursor = self
            .hand
            .cursor_physical()
            .filter(|_| state.asking.is_none());
        if let Some(cursor) = cursor {
            let wheel = self.hand.scroll();
            if wheel.delta.y != 0.0 && node.contains_point(*at, cursor) {
                let notches = match wheel.unit {
                    bevy::input::mouse::MouseScrollUnit::Line => wheel.delta.y,
                    bevy::input::mouse::MouseScrollUnit::Pixel => wheel.delta.y / 100.0,
                };
                to -= notches * row;
            }
            if let Ok((bar, track, at)) = self.bar.single()
                && most > 0.0
            {
                let y = (cursor.y - at.translation.y) / track.size().y.max(1.0) + 0.5;
                if self.hand.just_pressed(MouseButton::Left) && track.contains_point(*at, cursor) {
                    state.held_bar = Some(bar.hold(y));
                }
                if let Some(held) = state.held_bar {
                    to = bar.dragged(held, y) * most;
                }
            }
        }
        to = to.clamp(0.0, most);
        state.scroll_y = to;
        // No row is cut off at the top or at the bottom.
        let shown = whole_rows(to, row, most);
        if scroll.y != shown {
            scroll.y = shown;
        }
        if let Ok((mut bar, ..)) = self.bar.single_mut() {
            bar.set_if_neq(RetailScroll {
                at: if most > 0.0 { to / most } else { 0.0 },
                shown: window / all.max(window),
            });
        }
        // A list that fits needs no bar, and its rows take the room of the bar.
        state.bar_shown = most > 1.0;
        let display = bar_display(state.bar_shown);
        for mut room in &mut self.rooms {
            if room.display != display {
                room.display = display;
            }
        }
    }

    /// Lights the row that the pointer is on. The buttons in a row take the
    /// pointer from it, so they count as well.
    fn mark_rows(&mut self) {
        for (mark, mut control) in &mut self.marks {
            let on_row = self
                .rows
                .iter()
                .any(|(row, at)| row.0 == mark.0 && *at != Interaction::None);
            let on_button = self.buttons.iter().any(|(button, at)| {
                button.slot() == Some(mark.0.as_str()) && *at != Interaction::None
            });
            let pointer = Some(if on_row || on_button {
                PointerState::Over
            } else {
                PointerState::Up
            });
            if control.pointer != pointer {
                control.pointer = pointer;
            }
        }
    }
}

#[cfg(feature = "flash_hud")]
#[derive(Component)]
pub(crate) struct SaveSlotList;

/// The scroll bar of the slot list.
#[cfg(feature = "flash_hud")]
#[derive(Component)]
pub(crate) struct SaveScrollBar;

/// The room that the scroll bar takes from the rows. The heading and the New
/// Save button leave the same room, so that they end where the rows end.
#[cfg(feature = "flash_hud")]
#[derive(Component)]
pub(crate) struct SaveBarRoom;

/// The line of the heading. It is as wide as the rows.
#[cfg(feature = "flash_hud")]
#[derive(Component)]
pub(crate) struct SaveHeading;

#[cfg(feature = "flash_hud")]
fn bar_display(shown: bool) -> Display {
    if shown { Display::Flex } else { Display::None }
}

/// The row of the slot with this name.
#[cfg(feature = "flash_hud")]
#[derive(Component)]
pub(crate) struct SaveSlotRow(String);

/// The strip behind a slot's label. It is lit while the pointer is on the row.
#[cfg(feature = "flash_hud")]
#[derive(Component)]
pub(crate) struct SaveSlotMark(String);

#[cfg(feature = "flash_hud")]
fn rebuild_modal_ui(
    commands: &mut Commands,
    root: Entity,
    mode: SaveModalMode,
    state: &SaveMenuState,
    (font, bold): (Option<Handle<Font>>, Option<Handle<Font>>),
    scale: f32,
) {
    use crate::flash::custom_menus::{LOAD_GAME_ID, SAVE_GAME_ID};

    let slots = state.slots.as_slice();
    let menu_id = match mode {
        SaveModalMode::Save => SAVE_GAME_ID,
        SaveModalMode::Load => LOAD_GAME_ID,
    };
    let style = Style::new(scale, font, bold);

    let room = || {
        (
            SaveBarRoom,
            Node {
                display: bar_display(state.bar_shown),
                width: style.px(BAR_ROOM),
                flex_shrink: 0.0,
                ..default()
            },
        )
    };
    // A line above or under the list begins and ends where the rows do.
    let line = |height: f32| Node {
        width: Val::Percent(100.0),
        height: style.px(height),
        padding: UiRect::horizontal(style.px(GLOW.x)),
        align_items: AlignItems::Center,
        flex_shrink: 0.0,
        ..default()
    };

    commands.entity(root).despawn_children();
    commands.entity(root).with_children(|parent| {
        let panel = Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            // The list's own room for the glow does the rest.
            row_gap: style.px(ROW_GAP - GLOW.y),
            padding: UiRect {
                left: style.px(MARGIN - GLOW.x),
                right: style.px(MARGIN - GLOW.x),
                top: style.px(MARGIN - 2.0),
                // The room for the glow under the last row is part of the margin.
                bottom: style.px(match mode {
                    SaveModalMode::Save => MARGIN,
                    SaveModalMode::Load => MARGIN - GLOW.y,
                }),
            },
            ..default()
        };
        widgets::panel(parent, &style, panel, Part::ContentFrame, Look::Normal).with_children(
            |panel| {
                panel.spawn(line(20.0)).with_children(|bar| {
                    heading(bar, &style, slots.len(), state.status.as_deref());
                    bar.spawn(room());
                });
                panel
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        height: style.px(mode.list_height()),
                        min_height: Val::ZERO,
                        ..default()
                    })
                    .with_children(|area| {
                        slot_list(area, &style, (menu_id, mode), state);
                        // The list tells the bar its place once it has a size.
                        area.spawn(room()).with_children(|room| {
                            room.spawn(Node {
                                height: Val::Percent(100.0),
                                padding: UiRect {
                                    left: style.px(BAR_ROOM - BAR - GLOW.x),
                                    right: style.px(GLOW.x),
                                    top: style.px(GLOW.y),
                                    bottom: style.px(GLOW.y),
                                },
                                ..default()
                            })
                            .with_children(|room| {
                                let bar = Node {
                                    width: style.px(BAR),
                                    height: Val::Percent(100.0),
                                    flex_shrink: 0.0,
                                    ..default()
                                };
                                widgets::scroll_bar(room, &style, bar, true, RetailScroll::FITS)
                                    .insert(SaveScrollBar);
                            });
                        });
                    });
                if mode == SaveModalMode::Save {
                    let foot = Node {
                        justify_content: JustifyContent::FlexEnd,
                        ..line(40.0)
                    };
                    panel.spawn(foot).with_children(|foot| {
                        let node = Node {
                            width: style.px(222.0),
                            height: Val::Percent(100.0),
                            flex_shrink: 0.0,
                            ..default()
                        };
                        let part = Part::ButtonNotchedBig;
                        let up = RetailControl::default();
                        widgets::button(foot, &style, node, part, "New Save", up).insert((
                            SaveModalBtn::NewSave.target(menu_id).first(),
                            SaveModalBtn::NewSave,
                        ));
                        foot.spawn(room());
                    });
                }
            },
        );

        if let Some(asking) = &state.asking {
            ask(parent, &style, &question_id(menu_id), asking, slots);
        }
    });
}

/// The heading over the list. At its right end is the number of saves, or what
/// the last button did.
#[cfg(feature = "flash_hud")]
fn heading(line: &mut ChildSpawnerCommands, style: &Style, count: usize, status: Option<&str>) {
    let (text, colour) = match status {
        None => (format!("{count} saved"), TEXT),
        Some(msg) if msg.contains("failed") => (msg.to_string(), CANNOT_PAY),
        Some(msg) if msg.starts_with("Saved") || msg.starts_with("Overwrote") => {
            (msg.to_string(), CAN_PAY)
        }
        Some(msg) => (msg.to_string(), TEXT),
    };
    line.spawn((
        SaveHeading,
        Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::ZERO,
            align_items: AlignItems::Center,
            column_gap: style.px(16.0),
            ..default()
        },
    ))
    .with_children(|line| {
        let fixed = Node {
            flex_shrink: 0.0,
            ..default()
        };
        widgets::heading(line, style, fixed, "SAVE SLOTS");
        line.spawn(Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::ZERO,
            justify_content: JustifyContent::FlexEnd,
            ..default()
        })
        .with_children(|end| {
            // A long text loses its end and not its beginning.
            end.spawn(Node {
                max_width: Val::Percent(100.0),
                min_width: Val::ZERO,
                overflow: Overflow::clip(),
                ..default()
            })
            .with_children(|end| {
                let whole = Node {
                    flex_shrink: 0.0,
                    ..default()
                };
                widgets::label(end, style, whole, &text, colour);
            });
        });
    });
}

#[cfg(feature = "flash_hud")]
fn slot_list(
    area: &mut ChildSpawnerCommands,
    style: &Style,
    (menu_id, mode): (&str, SaveModalMode),
    state: &SaveMenuState,
) {
    let at = whole_rows(state.scroll_y, mode.pitch() * style.scale, f32::MAX);
    area.spawn((
        SaveSlotList,
        ScrollPosition(Vec2::new(0.0, at)),
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: style.px(ROW_GAP),
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            height: Val::Percent(100.0),
            padding: UiRect::axes(style.px(GLOW.x), style.px(GLOW.y)),
            overflow: Overflow::scroll_y(),
            ..default()
        },
    ))
    .with_children(|list| {
        if state.slots.is_empty() {
            let none = "No manual saves yet for this character.";
            widgets::label(list, style, Node::default(), none, TEXT);
            return;
        }
        for (n, slot) in state.slots.iter().take(SHOWN_SLOTS).enumerate() {
            let first = n == 0 && mode == SaveModalMode::Load;
            slot_row(list, style, (menu_id, mode), slot, first);
        }
    });
}

/// The row of one slot with its buttons. `first` has the focus at the start.
#[cfg(feature = "flash_hud")]
fn slot_row(
    list: &mut ChildSpawnerCommands,
    style: &Style,
    (menu_id, mode): (&str, SaveModalMode),
    slot: &SaveSlotMeta,
    first: bool,
) {
    let row = Node {
        width: Val::Percent(100.0),
        height: style.px(mode.rows().1),
        align_items: AlignItems::Center,
        // The text begins as far from the left end as the buttons end from the
        // right end. The strip behind the label has the rest of that distance.
        padding: UiRect {
            left: style.px(4.0),
            right: style.px(16.0),
            ..default()
        },
        column_gap: style.px(10.0),
        flex_shrink: 0.0,
        ..default()
    };
    let mut row = widgets::panel(list, style, row, Part::SaveRow, Look::Normal);
    // The row does nothing itself. It only knows that the pointer is on it.
    row.insert((SaveSlotRow(slot.slot_id.clone()), Interaction::default()));
    row.with_children(|row| {
        row.spawn(Node {
            flex_direction: FlexDirection::Column,
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            row_gap: style.px(3.0),
            ..default()
        })
        .with_children(|info| {
            // SWTOR's row has one picture for all states. The strip of the
            // lists in Preferences shows the pointer in its place.
            let strip = Node {
                width: Val::Percent(100.0),
                height: style.px(30.0),
                padding: UiRect::horizontal(style.px(12.0)),
                ..default()
            };
            let still = RetailControl {
                pointer: Some(PointerState::Up),
                ..default()
            };
            widgets::list_row(info, style, strip, Part::ListRow, "", still)
                .insert((
                    SaveSlotMark(slot.slot_id.clone()),
                    BackgroundColor(Color::NONE),
                ))
                .with_children(|strip| {
                    // The strip itself does not cut a long label off, because
                    // that would cut its glow.
                    strip
                        .spawn(Node {
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            min_width: Val::Px(0.0),
                            overflow: Overflow::clip(),
                            ..default()
                        })
                        .with_child((
                            Text::new(&slot.label),
                            crate::flash::ui_theme::text_font(
                                style.font.as_ref(),
                                SIZE_HEADING * style.scale,
                            ),
                            TextColor(SLOT_NAME),
                            TextLayout::no_wrap(),
                        ));
                });
            let detail = format!(
                "Lv {}  |  {} cr  |  {}",
                slot.level,
                slot.credits,
                format_saved_at(slot.saved_at)
            );
            let node = Node {
                // Not a margin, which Bevy cannot take while there is no room.
                padding: UiRect::left(style.px(12.0)),
                ..default()
            };
            widgets::label(info, style, node, &detail, SLOT_DETAIL);
        });

        let size = |width: f32, height: f32| Node {
            width: style.px(width),
            height: style.px(height),
            flex_shrink: 0.0,
            ..default()
        };
        let action = match mode {
            SaveModalMode::Save => SaveModalBtn::Overwrite(slot.slot_id.clone()),
            SaveModalMode::Load => SaveModalBtn::Load(slot.slot_id.clone()),
        };
        let target = action.target(menu_id);
        let target = if first { target.first() } else { target };
        let (part, state) = (Part::ButtonNotched, RetailControl::default());
        widgets::button(row, style, size(122.0, 33.0), part, action.verb(), state)
            .insert((target, action));

        let delete = SaveModalBtn::Delete(slot.slot_id.clone());
        let (part, state) = (Part::ButtonRed, RetailControl::default());
        widgets::button(row, style, size(90.0, 33.0), part, delete.verb(), state)
            .insert((delete.target(menu_id), delete));
    });
}

/// The question over the window, as SWTOR's dialogs look.
#[cfg(feature = "flash_hud")]
fn ask(
    parent: &mut ChildSpawnerCommands,
    style: &Style,
    question: &str,
    asking: &SaveModalBtn,
    slots: &[SaveSlotMeta],
) {
    // The dark sheet covers the whole window, so that nothing behind it is
    // pressed.
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::all(style.px(20.0)),
                ..default()
            },
            Interaction::default(),
            bevy::ui::FocusPolicy::Block,
            BackgroundColor(Color::BLACK.with_alpha(0.6)),
        ))
        .with_children(|cover| {
            let node = Node {
                width: style.px(420.0),
                max_width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: style.px(14.0),
                // The title stands in the bar of the frame.
                padding: UiRect {
                    left: style.px(12.0),
                    top: style.px(48.0),
                    right: style.px(12.0),
                    bottom: style.px(18.0),
                },
                ..default()
            };
            widgets::panel(cover, style, node, Part::FrameDialog, Look::Normal).with_children(
                |ask| {
                    let title = Node {
                        position_type: PositionType::Absolute,
                        left: style.px(12.0),
                        top: style.px(13.0),
                        ..default()
                    };
                    let small = Style {
                        scale: style.scale * SIZE_HEADING / retail::SIZE_TITLE,
                        ..style.clone()
                    };
                    widgets::title(ask, &small, title, question_title(asking));
                    ask.spawn((
                        Text::new(question_text(asking, slots)),
                        crate::flash::ui_theme::text_font(
                            style.font.as_ref(),
                            SIZE_BODY * style.scale,
                        ),
                        TextColor(TEXT),
                        TextLayout::justify(Justify::Center),
                    ));
                    ask.spawn(Node {
                        justify_content: JustifyContent::SpaceBetween,
                        ..default()
                    })
                    .with_children(|row| {
                        // Cancel is the safe answer, so the focus starts there.
                        for (btn, label, part) in [
                            (SaveModalBtn::Cancel, "Cancel", Part::ButtonPlain),
                            (SaveModalBtn::Confirm, asking.verb(), Part::ButtonRed),
                        ] {
                            let target = btn.target(question).click(label);
                            let target = if btn == SaveModalBtn::Cancel {
                                target.first()
                            } else {
                                target
                            };
                            let node = Node {
                                width: style.px(130.0),
                                height: style.px(33.0),
                                ..default()
                            };
                            let state = RetailControl::default();
                            widgets::button(row, style, node, part, label, state)
                                .insert((target, btn));
                        }
                    });
                },
            );
        });
}

/// Flushes active character state to `saves/<char_id>/` and snapshots it to `slot_id`.
#[cfg(feature = "flash_hud")]
#[allow(clippy::too_many_arguments)]
fn save_current_to_slot(
    slot_id: &str,
    label: &str,
    area_name: &str,
    game: &mut Game,
    taxis: Option<&crate::taxi::Taxis>,
    qt: Option<&crate::travel::QuickTravel>,
    walk: Option<&viewer::Walk>,
    area: Option<&viewer::AreaPlay>,
) -> std::io::Result<SaveSlotMeta> {
    if game.saves_held() {
        return Err(std::io::Error::other(
            "the game cannot be saved during a conversation or cutscene",
        ));
    }
    let dir = ::input::settings_dir()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no settings dir"))?;
    let cid = active_char_id();

    // The bar, choices and rested experience since the last autosave.
    crate::charselect::save_loadouts(game);
    let mut profile = SaveProfile::load(&dir, &cid).unwrap_or_else(|| {
        let class =
            viewer::run_env::var("OPENHERO_CLASS").unwrap_or_else(|_| "jedi_knight".to_string());
        SaveProfile::new(&cid, class, crate::story::player_name())
    });
    profile.level = u32::from(game.player_level.max(1));
    profile.xp = game.player_xp;
    let (light, dark) = game.world.quests.alignment();
    profile.light_points = light;
    profile.dark_points = dark;
    if let Some(t) = taxis {
        profile.credits = t.credits();
    }
    profile.save(&dir)?;

    crate::story::save_quests(game);
    if let Some(q) = qt {
        let _ = swtor_world::travel::save_travel_state(&dir, &cid, &q.state);
    }
    if let Some(t) = taxis {
        let names = t.discovered_names();
        let _ = swtor_world::save::save_discovered_taxis(&dir, &cid, &names);
    }

    let pos = walk
        .map(|w| viewer::area_to_bevy(w.motion.feet).to_array())
        .or_else(|| {
            game.world
                .unit(crate::PLAYER)
                .map(|u| viewer::to_bevy(u.position).to_array())
        })
        .unwrap_or([0.0, 0.0, 0.0]);
    let yaw = game.rig.yaw;
    let area_id = area.map_or_else(String::new, |a| a.id.clone());
    let area_name = area_name.to_string();

    let meta = SaveSlotMeta {
        slot_id: slot_id.to_string(),
        label: label.to_string(),
        saved_at: now_unix_secs(),
        area_id,
        area_name,
        pos,
        yaw,
        level: profile.level,
        xp: profile.xp,
        credits: profile.credits,
    };
    create_save_slot(&dir, &cid, &meta)
}

/// Restores `slot_id` into `saves/<cid>/` and reloads live in-session state.
#[cfg(feature = "flash_hud")]
#[allow(clippy::too_many_arguments)]
fn load_slot_into_session(
    cid: &str,
    slot_id: &str,
    commands: &mut Commands,
    game: &mut Game,
    mut taxis: Option<&mut crate::taxi::Taxis>,
    qt: Option<&mut crate::travel::QuickTravel>,
    walk: Option<&mut viewer::Walk>,
    area: Option<&viewer::AreaPlay>,
) -> std::io::Result<SaveSlotMeta> {
    let dir = ::input::settings_dir()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no settings dir"))?;
    let meta = restore_save_slot(&dir, cid, slot_id)?;
    // The slot takes the place of everything a scene changed.
    game.forget_scene();
    crate::story::forget_intro();
    crate::flash::built_saber::mark_changed();
    crate::flash::codex::reload();
    crate::flash::currencies::reload();
    crate::flash::mail_ui::reload();
    if let Some(t) = taxis.as_deref_mut() {
        t.reload_discovered(swtor_world::save::load_discovered_taxis(&dir, cid));
    }

    if let Some(profile) = SaveProfile::load(&dir, cid) {
        game.player_level = profile.level.clamp(1, u32::from(u8::MAX)) as u8;
        game.player_xp = profile.xp;
        game.player_rested_xp = profile.rested.xp;
        // Their loadouts too, or the next save would write over them.
        if let Some(toon) = crate::charselect::toon_of(cid) {
            crate::charselect::take_up_kit(game, &toon);
            commands.insert_resource(crate::LoadoutRequest);
        }
        if let Some(t) = taxis {
            t.set_credits(profile.credits);
        }
    }

    game.world.quests = match load_quests_text(&dir, cid) {
        Some(quests_txt) => sim::quests::Log::from_text(&quests_txt).0,
        None => sim::quests::Log::default(),
    };
    if let Some(me) = game.world.units.iter_mut().find(|u| u.id == crate::PLAYER) {
        me.hp = me.max_hp;
        me.target = None;
    }
    game.queued.clear();
    game.tactical.reset();
    game.defeat = None;

    if let Some(q) = qt {
        q.state = load_travel_state(&dir, cid);
        q.channel = None;
        q.last_sync_hash = 0;
    }

    commands.queue(|world: &mut World| {
        if let Some(mut inv) =
            world.get_resource_mut::<crate::flash::inventory_ui::PlayerInventory>()
        {
            inv.clear_seed();
        }
        if let Some(mut outfits) = world.get_resource_mut::<crate::flash::outfitter::Outfits>() {
            outfits.clear_loaded();
        }
        if let Some(mut companion) = world.get_resource_mut::<crate::companions::ActiveCompanion>()
        {
            companion.spec_id = None;
        }
    });

    if !meta.area_id.is_empty() {
        let target_id = meta.area_id.clone();
        let target_name = meta.area_name.clone();
        let spawn = swtor_world::areas::TaxiPoint {
            name: target_name.clone(),
            position: [
                meta.pos[0] / viewer::model::GR2_TO_METRES,
                meta.pos[1] / viewer::model::GR2_TO_METRES,
                meta.pos[2] / viewer::model::GR2_TO_METRES,
            ],
            rotation: [0.0, meta.yaw.to_degrees(), 0.0],
        };
        commands.queue(move |world: &mut World| {
            crate::area_switch::switch_area(
                world,
                crate::area_stream::AreaChoice {
                    id: target_id,
                    spawn: Some(spawn),
                },
                Some(target_name),
            );
        });
    } else if let Some(w) = walk {
        let placed = Vec3::from_array(meta.pos);
        let settled = viewer::area_to_bevy(
            w.collision
                .spawn_feet(&w.body, viewer::bevy_to_area(placed)),
        );
        w.motion = viewer::collision::Motion {
            feet: viewer::bevy_to_area(settled),
            ..Default::default()
        };
        if let Some(u) = game.world.units.iter_mut().find(|u| u.id == crate::PLAYER) {
            u.position = viewer::from_bevy(settled).map(|v| v.round() as i32);
        }
    }
    let _ = area;

    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_label_and_timestamp_formatting() {
        assert_eq!(format_slot_label(1, "Tython"), "Save 1 — Tython");
        assert_eq!(format_slot_label(2, "   "), "Save 2");
        assert_eq!(format_saved_at(0), "Unknown time");
        assert_eq!(format_saved_at(1_700_000_100), "2023-11-14 22:15:00 UTC");
    }

    #[test]
    fn save_menu_state_modal_and_hit_test() {
        let mut s = SaveMenuState::default();
        assert!(!s.pointer_over(0.50, 0.72));
        assert!(!s.close_modal());

        s.modal = Some(SaveModalMode::Save);
        s.modal_rect = Some([0.30, 0.20, 0.70, 0.78]);
        assert!(s.pointer_over(0.45, 0.45));
        assert!(!s.pointer_over(0.10, 0.10));
        assert!(s.close_modal());
        assert!(s.modal.is_none());
        assert!(!s.pointer_over(0.45, 0.45));
    }

    #[cfg(feature = "flash_hud")]
    fn slot(id: &str) -> SaveSlotMeta {
        SaveSlotMeta {
            slot_id: id.to_string(),
            label: format!("Save {id}"),
            saved_at: 1_700_000_100,
            area_id: "1".to_string(),
            area_name: "Tython".to_string(),
            pos: [0.0; 3],
            yaw: 0.0,
            level: 10,
            xp: 0,
            credits: 0,
        }
    }

    /// The inside of the window on a 1080p screen.
    #[cfg(feature = "flash_hud")]
    const INSIDE: UVec2 = UVec2::new(730, 626);

    #[cfg(feature = "flash_hud")]
    fn draw_window(commands: &mut Commands, mode: SaveModalMode, state: &SaveMenuState) {
        let root = commands
            .spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            })
            .id();
        rebuild_modal_ui(commands, root, mode, state, (None, None), 1.0);
    }

    /// The places of the nodes with a marker, from top to bottom.
    #[cfg(feature = "flash_hud")]
    fn places<C: Component>(app: &mut App) -> Vec<Rect> {
        let world = app.world_mut();
        let mut all: Vec<Rect> = world
            .query_filtered::<(&ComputedNode, &UiGlobalTransform), With<C>>()
            .iter(world)
            .map(|(node, at)| Rect::from_center_size(at.translation, node.size()))
            .collect();
        all.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
        all
    }

    #[cfg(feature = "flash_hud")]
    #[test]
    fn the_heading_and_the_button_line_up_with_the_rows() {
        use crate::flash::window_frame::pad_tests::drawn;

        let close = |a: f32, b: f32| (a - b).abs() <= 1.0;
        for mode in [SaveModalMode::Save, SaveModalMode::Load] {
            for bar_shown in [false, true] {
                for status in [None, Some("Load failed: ".repeat(30))] {
                    let state = SaveMenuState {
                        modal: Some(mode),
                        slots: (0..9).map(|n| slot(&n.to_string())).collect(),
                        status,
                        bar_shown,
                        ..default()
                    };
                    let mut app = drawn(INSIDE, |commands| draw_window(commands, mode, &state));
                    let rows = places::<SaveSlotRow>(&mut app);
                    let row = rows[0];
                    let heading = places::<SaveHeading>(&mut app)[0];
                    assert!(
                        close(heading.min.x, row.min.x) && close(heading.max.x, row.max.x),
                        "{mode:?}, bar {bar_shown}: {heading:?} over {row:?}"
                    );
                    // The outermost part at the right is as far from the edge as
                    // the rows are at the left.
                    let last = if bar_shown {
                        places::<SaveScrollBar>(&mut app)[0].max.x
                    } else {
                        row.max.x
                    };
                    assert!(close(row.min.x, MARGIN));
                    assert!(close(INSIDE.x as f32 - last, MARGIN), "{mode:?}: {last}");

                    let world = app.world_mut();
                    let mut buttons =
                        world.query::<(&SaveModalBtn, &ComputedNode, &UiGlobalTransform)>();
                    let new = buttons
                        .iter(world)
                        .find(|(btn, ..)| **btn == SaveModalBtn::NewSave)
                        .map(|(_, node, at)| at.translation.x + node.size().x * 0.5);
                    assert_eq!(new.is_some(), mode == SaveModalMode::Save);
                    assert!(new.is_none_or(|right| close(right, row.max.x)), "{new:?}");
                }
            }
        }
    }

    #[cfg(feature = "flash_hud")]
    #[test]
    fn the_list_shows_whole_rows_only() {
        use crate::flash::window_frame::pad_tests::drawn;

        for mode in [SaveModalMode::Save, SaveModalMode::Load] {
            let state = SaveMenuState {
                modal: Some(mode),
                slots: (0..9).map(|n| slot(&n.to_string())).collect(),
                // Somewhere inside the third row.
                scroll_y: mode.pitch() * 2.3,
                bar_shown: true,
                ..default()
            };
            let mut app = drawn(INSIDE, |commands| draw_window(commands, mode, &state));
            let list = places::<SaveSlotList>(&mut app)[0];
            assert!((list.height() - mode.list_height()).abs() <= 1.0);
            let inside = |row: &&Rect| row.max.y > list.min.y && row.min.y < list.max.y;
            let rows = places::<SaveSlotRow>(&mut app);
            let shown: Vec<&Rect> = rows.iter().filter(inside).collect();
            assert_eq!(shown.len(), mode.rows().0, "{mode:?}");
            for row in shown {
                assert!(
                    row.min.y >= list.min.y && row.max.y <= list.max.y,
                    "{mode:?}: {row:?} in {list:?}"
                );
            }
        }
        assert_eq!(whole_rows(130.0, 88.0, 264.0), 88.0);
        assert_eq!(whole_rows(140.0, 88.0, 264.0), 176.0);
        assert_eq!(whole_rows(300.0, 88.0, 264.0), 264.0);
        // A list without a size stays where it is.
        assert_eq!(whole_rows(30.0, 0.0, 264.0), 30.0);
    }

    #[cfg(feature = "flash_hud")]
    #[test]
    fn a_gamepad_is_asked_before_a_save_is_lost() {
        let mut s = SaveMenuState::default();
        let delete = SaveModalBtn::Delete("a".into());
        // The mouse has never been asked.
        assert_eq!(s.press(delete.clone(), false), Some(delete.clone()));
        assert_eq!(s.press(delete.clone(), true), None);
        assert_eq!(s.asking, Some(delete.clone()));
        assert_eq!(s.press(SaveModalBtn::Cancel, true), None);
        assert_eq!(s.asking, None);
        // Nothing is left to confirm.
        assert_eq!(s.press(SaveModalBtn::Confirm, true), None);
        let overwrite = SaveModalBtn::Overwrite("a".into());
        assert_eq!(s.press(overwrite.clone(), true), None);
        assert_eq!(s.press(SaveModalBtn::Confirm, true), Some(overwrite));
        assert_eq!(s.asking, None);
        let load = SaveModalBtn::Load("a".into());
        assert_eq!(s.press(load.clone(), true), Some(load));
    }

    #[cfg(feature = "flash_hud")]
    #[test]
    fn the_dpad_reaches_every_save_and_the_question_starts_on_cancel() {
        use crate::flash::custom_menus::{LOAD_GAME_ID, SAVE_GAME_ID};
        use crate::flash::window_frame::pad_tests::{assert_all_reached, laid_out};

        for (mode, window, first) in [
            (SaveModalMode::Save, SAVE_GAME_ID, "new_save"),
            (SaveModalMode::Load, LOAD_GAME_ID, "load/0"),
        ] {
            for asking in [None, Some(SaveModalBtn::Delete("1".into()))] {
                let state = SaveMenuState {
                    modal: Some(mode),
                    slots: (0..9).map(|n| slot(&n.to_string())).collect(),
                    asking: asking.clone(),
                    ..default()
                };
                // The inside of the window on a 1080p screen.
                let parts = laid_out(INSIDE, |commands| {
                    draw_window(commands, mode, &state);
                });
                let (window, first) = match asking {
                    None => (window.to_string(), first),
                    Some(_) => (question_id(window), "cancel"),
                };
                let start = assert_all_reached(&window, &window, &parts);
                assert_eq!(start, Some(TargetId::from(first)));
            }
        }
    }

    #[cfg(feature = "flash_hud")]
    #[test]
    fn the_scroll_bar_follows_the_mouse() {
        let bar = RetailScroll {
            at: 0.5,
            shown: 0.5,
        };
        // The thumb goes from a quarter to three quarters of the track, and it
        // stays where it is when the mouse takes it.
        let held = bar.hold(0.3);
        assert!((bar.dragged(held, 0.3) - 0.5).abs() < 1e-4);
        assert!((bar.dragged(held, 0.55) - 1.0).abs() < 1e-4);
        assert_eq!(bar.dragged(held, -1.0), 0.0);
        // Beside the thumb, its middle jumps to the mouse.
        assert_eq!(bar.hold(0.9), 0.25);
        assert_eq!(RetailScroll::FITS.dragged(0.2, 0.9), 0.0);
    }

    #[cfg(feature = "flash_hud")]
    #[test]
    fn the_buttons_of_a_slot_stay_inside_its_row_and_the_window() {
        use crate::flash::window_frame::pad_tests::drawn;

        let size = INSIDE;
        for mode in [SaveModalMode::Save, SaveModalMode::Load] {
            let long = "a very long name of a place ".repeat(8);
            let state = SaveMenuState {
                modal: Some(mode),
                slots: vec![slot(&long), slot("2")],
                asking: Some(SaveModalBtn::Overwrite(long)),
                ..default()
            };
            let mut app = drawn(size, |commands| {
                draw_window(commands, mode, &state);
            });
            let world = app.world_mut();
            let rows: Vec<Rect> = world
                .query_filtered::<(&ComputedNode, &UiGlobalTransform), With<SaveSlotRow>>()
                .iter(world)
                .map(|(node, at)| Rect::from_center_size(at.translation, node.size()))
                .collect();
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().all(|row| row.height() == mode.rows().1));
            let window = Rect::from_corners(Vec2::ZERO, size.as_vec2());
            let mut buttons = world.query::<(&SaveModalBtn, &ComputedNode, &UiGlobalTransform)>();
            for (btn, node, at) in buttons.iter(world) {
                let place = Rect::from_center_size(at.translation, node.size());
                let fits = |room: &Rect| room.contains(place.min) && room.contains(place.max);
                assert!(fits(&window), "{btn:?}: {place:?}");
                if btn.slot().is_some() {
                    assert!(rows.iter().any(fits), "{btn:?}: {place:?}");
                }
            }
        }
    }
}
