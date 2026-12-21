//! Escape menu Save Game and Load Game UI with multi-slot persistence.
//!
//! When the player is loaded into an active character and opens the Escape
//! menu (`Overlay::game_options_open`), a compact **Save Game** / **Load Game**
//! bar docks below the menu. Clicking either button opens a modal listing the
//! character's manual save slots under `saves/<char_id>/slots/<slot_id>/`.

use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use swtor_world::save::{
    DEFAULT_CHAR_ID, SaveProfile, SaveSlotMeta, create_save_slot, delete_save_slot,
    list_save_slots, load_quests_text, restore_save_slot,
};
use swtor_world::travel::load_travel_state;

use crate::Game;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveModalMode {
    Save,
    Load,
}

#[derive(Resource, Default)]
pub(crate) struct SaveMenuState {
    pub modal: Option<SaveModalMode>,
    pub slots: Vec<SaveSlotMeta>,
    pub status: Option<String>,
    pub bar_rect: Option<[f32; 4]>,
    pub modal_rect: Option<[f32; 4]>,
    pub dirty: bool,
    pub was_open: bool,
}

impl SaveMenuState {
    pub(crate) fn close_modal(&mut self) -> bool {
        if self.modal.take().is_some() {
            self.modal_rect = None;
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub(crate) fn pointer_over(&self, x: f32, y: f32) -> bool {
        let hit = |r: Option<[f32; 4]>| {
            r.is_some_and(|[x0, y0, x1, y1]| x >= x0 && x <= x1 && y >= y0 && y <= y1)
        };
        hit(self.bar_rect) || (self.modal.is_some() && hit(self.modal_rect))
    }
}

#[derive(Component)]
pub(crate) struct SaveBarRoot;

#[derive(Component)]
pub(crate) struct SaveModalRoot;

#[derive(Component, Clone, Copy)]
pub(crate) enum SaveBarBtn {
    OpenSave,
    OpenLoad,
}

#[derive(Component, Clone)]
pub(crate) enum SaveModalBtn {
    NewSave,
    Overwrite(String),
    Load(String),
    Delete(String),
    Close,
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

pub(crate) fn setup_ui(mut commands: Commands) {
    commands.spawn((
        SaveBarRoot,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(10.0),
            padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.04, 0.07, 0.11, 0.94)),
        BorderColor::all(Color::srgba(0.75, 0.62, 0.25, 0.7)),
        GlobalZIndex(22),
        Visibility::Hidden,
    ));

    commands.spawn((
        SaveModalRoot,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(8.0),
            padding: UiRect::all(Val::Px(14.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.04, 0.07, 0.11, 0.97)),
        BorderColor::all(Color::srgba(0.85, 0.70, 0.30, 0.85)),
        GlobalZIndex(25),
        Visibility::Hidden,
    ));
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
    mut bar_q: Query<
        (Entity, &mut Node, &mut Visibility),
        (With<SaveBarRoot>, Without<SaveModalRoot>),
    >,
    mut modal_q: Query<
        (Entity, &mut Node, &mut Visibility),
        (With<SaveModalRoot>, Without<SaveBarRoot>),
    >,
    bar_btns: Query<(&Interaction, &SaveBarBtn), Changed<Interaction>>,
    modal_btns: Query<(&Interaction, &SaveModalBtn), Changed<Interaction>>,
    font: Option<Res<crate::flash::GameUiFont>>,
) {
    let char_loaded = area.is_some() && loading.is_empty();
    let active = char_loaded && overlay.shown && crate::flash::game_options_open(&overlay);

    if active && !state.was_open {
        let cid = active_char_id();
        if let Some(dir) = ::input::settings_dir() {
            state.slots = list_save_slots(&dir, &cid);
        }
        state.status = None;
        state.dirty = true;
    } else if !active && state.was_open {
        state.modal = None;
        state.bar_rect = None;
        state.modal_rect = None;
    }
    state.was_open = active;

    if !active {
        for (_, _, mut vis) in &mut bar_q {
            *vis = Visibility::Hidden;
        }
        for (_, _, mut vis) in &mut modal_q {
            *vis = Visibility::Hidden;
        }
        return;
    }

    // Handle bar button clicks
    for (interaction, btn) in &bar_btns {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let cid = active_char_id();
        if let Some(dir) = ::input::settings_dir() {
            state.slots = list_save_slots(&dir, &cid);
        }
        state.status = None;
        state.modal = Some(match btn {
            SaveBarBtn::OpenSave => SaveModalMode::Save,
            SaveBarBtn::OpenLoad => SaveModalMode::Load,
        });
        state.dirty = true;
    }

    // Handle modal button clicks
    let mut close_all = false;
    for (interaction, btn) in &modal_btns {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match btn {
            SaveModalBtn::Close => {
                state.close_modal();
            }
            SaveModalBtn::NewSave => {
                let now = now_unix_secs();
                let slot_id = format!("slot_{now}");
                let area_name = area.as_deref().map_or_else(|| "Area".into(), area_display_name);
                let label = format_slot_label(state.slots.len() + 1, &area_name);
                match save_current_to_slot(
                    &slot_id,
                    &label,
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
                let area_name = area.as_deref().map_or_else(|| "Area".into(), area_display_name);
                let label = state
                    .slots
                    .iter()
                    .find(|s| &s.slot_id == slot_id)
                    .map(|s| s.label.clone())
                    .unwrap_or_else(|| format_slot_label(1, &area_name));
                match save_current_to_slot(
                    slot_id,
                    &label,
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
                let cid = active_char_id();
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
                match load_slot_into_session(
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

    if close_all {
        state.modal = None;
        state.bar_rect = None;
        state.modal_rect = None;
        crate::flash::close_game_options(&mut overlay);
        return;
    }

    let Ok(window) = windows.single() else {
        return;
    };
    let win_w = window.width().max(800.0);
    let win_h = window.height().max(600.0);
    let ui_font = font.as_ref().and_then(|f| f.0.clone());

    // Position and rebuild the Save/Load bar centered near the bottom of the Escape menu.
    let bar_w = 270.0;
    let bar_h = 46.0;
    let bar_x = (win_w - bar_w) * 0.5;
    let bar_y = (win_h * 0.68).min(win_h - bar_h - 24.0);
    state.bar_rect = Some([bar_x, bar_y, bar_x + bar_w, bar_y + bar_h]);

    if let Ok((bar_entity, mut node, mut vis)) = bar_q.single_mut() {
        node.left = Val::Px(bar_x);
        node.top = Val::Px(bar_y);
        node.width = Val::Px(bar_w);
        node.height = Val::Px(bar_h);
        let was_hidden = *vis == Visibility::Hidden;
        *vis = Visibility::Visible;
        if was_hidden || state.dirty {
            rebuild_bar_ui(&mut commands, bar_entity, ui_font.clone());
        }
    }

    if let Ok((modal_entity, mut node, mut vis)) = modal_q.single_mut() {
        if let Some(mode) = state.modal {
            let modal_w = 500.0;
            let modal_h = 380.0;
            let modal_x = (win_w - modal_w) * 0.5;
            let modal_y = (win_h - modal_h) * 0.5;
            node.left = Val::Px(modal_x);
            node.top = Val::Px(modal_y);
            node.width = Val::Px(modal_w);
            node.height = Val::Px(modal_h);
            state.modal_rect = Some([modal_x, modal_y, modal_x + modal_w, modal_y + modal_h]);
            let was_hidden = *vis == Visibility::Hidden;
            *vis = Visibility::Visible;
            if was_hidden || state.dirty {
                rebuild_modal_ui(&mut commands, modal_entity, mode, &state.slots, state.status.as_deref(), ui_font);
                state.dirty = false;
            }
        } else {
            state.modal_rect = None;
            *vis = Visibility::Hidden;
            state.dirty = false;
        }
    }
}

fn text_font(font: Option<&Handle<Font>>, size: f32) -> TextFont {
    match font {
        Some(f) => TextFont {
            font: f.clone().into(),
            font_size: FontSize::Px(size),
            ..default()
        },
        None => TextFont::from_font_size(size),
    }
}

fn rebuild_bar_ui(commands: &mut Commands, root: Entity, font: Option<Handle<Font>>) {
    let gold = Color::srgb(0.95, 0.80, 0.35);
    let btn_bg = Color::srgba(0.10, 0.17, 0.27, 0.95);
    let btn_border = Color::srgba(0.75, 0.62, 0.25, 0.75);

    commands.entity(root).despawn_children();
    commands.entity(root).with_children(|parent| {
        for (label, action) in [("Save Game", SaveBarBtn::OpenSave), ("Load Game", SaveBarBtn::OpenLoad)] {
            parent
                .spawn((
                    Button,
                    action,
                    Node {
                        flex_grow: 1.0,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(btn_bg),
                    BorderColor::all(btn_border),
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new(label),
                        text_font(font.as_ref(), 13.0),
                        TextColor(gold),
                    ));
                });
        }
    });
}

fn rebuild_modal_ui(
    commands: &mut Commands,
    root: Entity,
    mode: SaveModalMode,
    slots: &[SaveSlotMeta],
    status: Option<&str>,
    font: Option<Handle<Font>>,
) {
    let gold = Color::srgb(0.95, 0.80, 0.35);
    let light = Color::srgb(0.90, 0.94, 0.98);
    let dim = Color::srgb(0.62, 0.70, 0.78);
    let btn_bg = Color::srgba(0.10, 0.17, 0.27, 0.95);
    let danger_bg = Color::srgba(0.32, 0.10, 0.10, 0.95);
    let row_bg = Color::srgba(0.07, 0.11, 0.18, 0.9);
    let border = Color::srgba(0.75, 0.62, 0.25, 0.55);

    let title = match mode {
        SaveModalMode::Save => "Save Game",
        SaveModalMode::Load => "Load Game",
    };

    commands.entity(root).despawn_children();
    commands.entity(root).with_children(|parent| {
        // Header
        parent
            .spawn(Node {
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                width: Val::Percent(100.0),
                ..default()
            })
            .with_children(|hdr| {
                hdr.spawn((Text::new(title), text_font(font.as_ref(), 16.0), TextColor(gold)));
                hdr.spawn((
                    Button,
                    SaveModalBtn::Close,
                    Node {
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(btn_bg),
                    BorderColor::all(border),
                ))
                .with_children(|b| {
                    b.spawn((Text::new("Close"), text_font(font.as_ref(), 12.0), TextColor(light)));
                });
            });

        if mode == SaveModalMode::Save {
            parent
                .spawn((
                    Button,
                    SaveModalBtn::NewSave,
                    Node {
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(7.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(btn_bg),
                    BorderColor::all(gold),
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new("New Save"),
                        text_font(font.as_ref(), 13.0),
                        TextColor(gold),
                    ));
                });
        }

        if let Some(msg) = status {
            parent.spawn((Text::new(msg), text_font(font.as_ref(), 12.0), TextColor(gold)));
        }

        // Slot list
        parent
            .spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                overflow: Overflow::scroll_y(),
                ..default()
            })
            .with_children(|list| {
                if slots.is_empty() {
                    list.spawn((
                        Text::new("No manual saves yet for this character."),
                        text_font(font.as_ref(), 13.0),
                        TextColor(dim),
                    ));
                    return;
                }
                for slot in slots.iter().take(12) {
                    list.spawn((
                        Node {
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            width: Val::Percent(100.0),
                            padding: UiRect::all(Val::Px(8.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            column_gap: Val::Px(8.0),
                            ..default()
                        },
                        BackgroundColor(row_bg),
                        BorderColor::all(border),
                    ))
                    .with_children(|row| {
                        row.spawn(Node {
                            flex_direction: FlexDirection::Column,
                            flex_grow: 1.0,
                            row_gap: Val::Px(2.0),
                            ..default()
                        })
                        .with_children(|info| {
                            info.spawn((
                                Text::new(&slot.label),
                                text_font(font.as_ref(), 13.0),
                                TextColor(light),
                            ));
                            info.spawn((
                                Text::new(format!(
                                    "Lv {}  |  {} cr  |  {}",
                                    slot.level,
                                    slot.credits,
                                    format_saved_at(slot.saved_at)
                                )),
                                text_font(font.as_ref(), 11.0),
                                TextColor(dim),
                            ));
                        });

                        let (primary_label, primary_action) = match mode {
                            SaveModalMode::Save => (
                                "Overwrite",
                                SaveModalBtn::Overwrite(slot.slot_id.clone()),
                            ),
                            SaveModalMode::Load => {
                                ("Load", SaveModalBtn::Load(slot.slot_id.clone()))
                            }
                        };
                        row.spawn((
                            Button,
                            primary_action,
                            Node {
                                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(btn_bg),
                            BorderColor::all(gold),
                        ))
                        .with_children(|b| {
                            b.spawn((
                                Text::new(primary_label),
                                text_font(font.as_ref(), 12.0),
                                TextColor(gold),
                            ));
                        });

                        row.spawn((
                            Button,
                            SaveModalBtn::Delete(slot.slot_id.clone()),
                            Node {
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(danger_bg),
                            BorderColor::all(border),
                        ))
                        .with_children(|b| {
                            b.spawn((
                                Text::new("Delete"),
                                text_font(font.as_ref(), 12.0),
                                TextColor(light),
                            ));
                        });
                    });
                }
            });
    });
}

/// Flushes active character state to `saves/<char_id>/` and snapshots it to `slot_id`.
#[cfg(feature = "flash_hud")]
fn save_current_to_slot(
    slot_id: &str,
    label: &str,
    game: &mut Game,
    taxis: Option<&crate::taxi::Taxis>,
    qt: Option<&crate::travel::QuickTravel>,
    walk: Option<&viewer::Walk>,
    area: Option<&viewer::AreaPlay>,
) -> std::io::Result<SaveSlotMeta> {
    let dir = ::input::settings_dir()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no settings dir"))?;
    let cid = active_char_id();

    let mut profile = SaveProfile::load(&dir, &cid).unwrap_or_else(|| {
        let class = viewer::run_env::var("OPENHERO_CLASS")
            .unwrap_or_else(|_| "jedi_knight".to_string());
        SaveProfile::new(&cid, class, crate::story::player_name())
    });
    profile.level = u32::from(game.player_level.max(1));
    profile.xp = game.player_xp;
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
    let yaw = 0.0f32;
    let area_id = area.map_or_else(String::new, |a| a.id.clone());
    let area_name = area.map_or_else(|| "Area".to_string(), area_display_name);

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

/// Restores `slot_id` into `saves/<char_id>/` and reloads live in-session state.
#[cfg(feature = "flash_hud")]
fn load_slot_into_session(
    slot_id: &str,
    commands: &mut Commands,
    game: &mut Game,
    taxis: Option<&mut crate::taxi::Taxis>,
    qt: Option<&mut crate::travel::QuickTravel>,
    walk: Option<&mut viewer::Walk>,
    area: Option<&viewer::AreaPlay>,
) -> std::io::Result<SaveSlotMeta> {
    let dir = ::input::settings_dir()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no settings dir"))?;
    let cid = active_char_id();
    let meta = restore_save_slot(&dir, &cid, slot_id)?;

    if let Some(profile) = SaveProfile::load(&dir, &cid) {
        game.player_level = profile.level.clamp(1, u32::from(u8::MAX)) as u8;
        game.player_xp = profile.xp;
        if let Some(t) = taxis {
            t.set_credits(profile.credits);
            if let Some(saved_taxis) = swtor_world::save::load_discovered_taxis(&dir, &cid) {
                t.reload_discovered(saved_taxis);
            }
        }
    }

    if let Some(quests_txt) = load_quests_text(&dir, &cid) {
        game.world.quests = sim::quests::Log::from_text(&quests_txt).0;
    }

    if let Some(q) = qt {
        q.state = load_travel_state(&dir, &cid);
        q.channel = None;
        q.last_sync_hash = 0;
    }

    let same_area = area.is_some_and(|a| !meta.area_id.is_empty() && a.id == meta.area_id);
    if same_area {
        if let Some(w) = walk {
            let placed = Vec3::from_array(meta.pos);
            let settled = viewer::area_to_bevy(
                w.collision.spawn_feet(&w.body, viewer::bevy_to_area(placed)),
            );
            w.motion = viewer::collision::Motion {
                feet: viewer::bevy_to_area(settled),
                ..Default::default()
            };
            if let Some(u) = game.world.units.iter_mut().find(|u| u.id == crate::PLAYER) {
                u.position = viewer::from_bevy(settled).map(|v| v.round() as i32);
            }
        }
    } else if !meta.area_id.is_empty() {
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
    }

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
        s.bar_rect = Some([100.0, 200.0, 300.0, 240.0]);
        assert!(s.pointer_over(150.0, 220.0));
        assert!(!s.pointer_over(50.0, 50.0));
        assert!(!s.close_modal());

        s.modal = Some(SaveModalMode::Save);
        s.modal_rect = Some([400.0, 400.0, 600.0, 600.0]);
        assert!(s.pointer_over(450.0, 450.0));
        assert!(s.close_modal());
        assert!(s.modal.is_none());
        assert!(!s.pointer_over(450.0, 450.0));
    }
}
