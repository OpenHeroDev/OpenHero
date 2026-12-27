//! Docked Bevy overlays (menubar editor, issue reporter, docked panels)
//! and fallback HUD visibility.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use flash_hud::custom_menu::{MenuAnchor, MenuSpec, WindowChrome};

use super::render::{GameUiFont, NameplateOverlayNode, OverlayNode, SharedHudGpuBridge};
use super::ui_theme::{self, ButtonKind};
use super::{Overlay, menubar_ui};

#[derive(Component)]
pub(super) struct CharSelectPlayDockRoot;

#[derive(Component)]
pub(super) struct CharSelectResumeBtn;

#[derive(Component)]
pub(super) struct CharSelectLoadBtn;

#[derive(Component)]
pub(super) struct CharSelectPlayBtnLabel;

/// Expands `btnPlay`'s single-button bounds into the full inner area of the
/// cyan left tab on Character Select (`[left, top, right, bottom]` in HUD px).
pub(super) fn char_select_play_dock_rect(raw: [f32; 4], hud_size: (u32, u32)) -> [f32; 4] {
    let hud_w = hud_size.0.max(1) as f32;
    let hud_h = hud_size.1.max(1) as f32;
    let [x0, y0, x1, y1] = raw;
    let w = (x1 - x0).max(1.0);
    let h = (y1 - y0).max(1.0);
    let left = (x0 - w * 0.16).clamp(0.0, hud_w);
    let right = (x1 - w * 0.04).clamp(left + 1.0, hud_w);
    let top = (y0 - h * 0.28).clamp(0.0, hud_h);
    let bottom = (y1 + h * 0.28).clamp(top + 1.0, hud_h);
    [left, top, right, bottom]
}

/// Spawns the docked Character Select `RESUME` + `LOAD` button stack over
/// SWTOR's Character Select PLAY button bounds.
pub(super) fn setup_char_select_dock(commands: &mut Commands, font: Option<&Handle<Font>>) {
    let (gold_bg, gold_border, gold_text) = ui_theme::button_colors(ButtonKind::Gold, true);
    let (sec_bg, sec_border, sec_text) = ui_theme::button_colors(ButtonKind::Secondary, true);

    commands
        .spawn((
            CharSelectPlayDockRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(0.0),
                top: Val::Percent(0.0),
                width: Val::Percent(0.0),
                height: Val::Percent(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                padding: UiRect::ZERO,
                ..default()
            },
            GlobalZIndex(20),
            Visibility::Hidden,
        ))
        .with_children(|root| {
            root.spawn((
                CharSelectResumeBtn,
                Button,
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    min_height: Val::Px(0.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    ..default()
                },
                BackgroundColor(gold_bg),
                ui_theme::button_gradient(ButtonKind::Gold),
                BorderColor::all(gold_border),
            ))
            .with_children(|b| {
                b.spawn((
                    CharSelectPlayBtnLabel,
                    Text::new("RESUME"),
                    ui_theme::text_font(font, 12.0),
                    TextColor(gold_text),
                ));
            });

            root.spawn((
                CharSelectLoadBtn,
                Button,
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    min_height: Val::Px(0.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    ..default()
                },
                BackgroundColor(sec_bg),
                ui_theme::button_gradient(ButtonKind::Secondary),
                BorderColor::all(sec_border),
            ))
            .with_children(|b| {
                b.spawn((
                    CharSelectPlayBtnLabel,
                    Text::new("LOAD"),
                    ui_theme::text_font(font, 12.0),
                    TextColor(sec_text),
                ));
            });
        });
}

/// Positions and handles the docked Character Select `RESUME` + `LOAD` buttons.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn char_select_play_dock(
    mut commands: Commands,
    mut overlay: ResMut<Overlay>,
    mut save_menu: Option<ResMut<crate::save_menu::SaveMenuState>>,
    gpu_bridge: Res<SharedHudGpuBridge>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    mut dock_q: Query<(&mut Node, &mut Visibility), With<CharSelectPlayDockRoot>>,
    mut label_q: Query<&mut TextFont, With<CharSelectPlayBtnLabel>>,
    resume_q: Query<&Interaction, (With<CharSelectResumeBtn>, Changed<Interaction>)>,
    load_q: Query<&Interaction, (With<CharSelectLoadBtn>, Changed<Interaction>)>,
) {
    let Ok((mut node, mut vis)) = dock_q.single_mut() else {
        return;
    };
    let using_shared_gpu = gpu_bridge.active.load(std::sync::atomic::Ordering::Relaxed);
    let live_dock = overlay.thread.prefs_dock();
    let dock = if using_shared_gpu && overlay.frame_dock.char_select_play_rect.is_some() {
        overlay.frame_dock
    } else {
        live_dock
    };
    let hud_size = if using_shared_gpu {
        overlay.frame_size
    } else {
        overlay.size
    };
    let rect = (crate::charselect::active() && overlay.shown && !overlay.modal_open())
        .then_some(dock.char_select_play_rect)
        .flatten();
    let Some(raw) = rect else {
        if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
        return;
    };

    let [x0, y0, x1, y1] = char_select_play_dock_rect(raw, hud_size);
    let hud_w = hud_size.0.max(1) as f32;
    let hud_h = hud_size.1.max(1) as f32;
    node.left = Val::Percent((x0 / hud_w * 100.0).clamp(0.0, 100.0));
    node.top = Val::Percent((y0 / hud_h * 100.0).clamp(0.0, 100.0));
    node.width = Val::Percent(((x1 - x0).max(1.0) / hud_w * 100.0).clamp(0.0, 100.0));
    node.height = Val::Percent(((y1 - y0).max(1.0) / hud_h * 100.0).clamp(0.0, 100.0));
    if *vis != Visibility::Visible {
        *vis = Visibility::Visible;
    }

    let win_sf = windows.single().map(|w| w.scale_factor()).unwrap_or(1.0);
    let btn_h_logical = ((y1 - y0) * 0.5) / win_sf.max(0.1) / ui_scale.0.max(0.1);
    let font_px = (btn_h_logical * 0.44).clamp(9.0, 14.0);
    for mut tf in &mut label_q {
        tf.font_size = FontSize::Px(font_px);
    }

    if resume_q.iter().any(|i| *i == Interaction::Pressed) {
        crate::ui_sound::request("play_gui_interface_buttonclick");
        if let Some(toon) = crate::charselect::selected_toon() {
            crate::charselect::queue_play_toon(&mut commands, toon);
        }
    }
    if load_q.iter().any(|i| *i == Interaction::Pressed) {
        crate::ui_sound::request("play_gui_interface_buttonclick");
        if let Some(toon) = crate::charselect::selected_toon() {
            if let Some(save_menu) = save_menu.as_deref_mut() {
                save_menu.open_load_for_char(toon.id.to_string(), true);
            }
            super::custom_menus::open_builtin_menu(&mut overlay, super::custom_menus::LOAD_GAME_ID);
        }
    }
}

/// Logical-pixel insets inside the `DockedPanel` frame (SWTOR's `window_small`).
/// They leave the blue header with the title and the `X` button to Flash, and
/// a thin blue edge on the other sides, as SWTOR's inventory window has.
pub(crate) const MODERN_WINDOW_INSET_LEFT: f32 = 18.0;
pub(crate) const MODERN_WINDOW_INSET_TOP: f32 = 62.0;
pub(crate) const MODERN_WINDOW_INSET_RIGHT: f32 = 26.0;
pub(crate) const MODERN_WINDOW_INSET_BOTTOM: f32 = 46.0;

/// Builds a draggable, centered, empty-interior SWTOR `DockedPanel` shell
/// specification for hosting a docked Bevy UI panel.
pub(crate) fn modern_window_shell_spec(id: &str, title: &str, size: [f32; 2]) -> MenuSpec {
    modern_window_shell_spec_at(id, title, size, None)
}

/// Builds a `DockedPanel` shell specification at a persisted top-left position
/// (or centered when `saved_position` is `None`).
pub(crate) fn modern_window_shell_spec_at(
    id: &str,
    title: &str,
    size: [f32; 2],
    saved_position: Option<[f32; 2]>,
) -> MenuSpec {
    let anchor = match saved_position {
        Some([x, y]) => MenuAnchor::top_left(x, y),
        None => MenuAnchor::centered(0.0, 0.0),
    };
    MenuSpec {
        id: id.to_string(),
        title: title.to_string(),
        chrome: WindowChrome::DockedPanel,
        size,
        anchor,
        draggable: true,
        modal: false,
        close_on_escape: true,
        cache_static_chrome: true,
        children: Vec::new(),
    }
}

/// The insets (left, top, right, bottom) of a window's frame: the character
/// sheet's has a strip for tabs in place of the title.
pub(crate) fn insets(menu_id: &str) -> [f32; 4] {
    if menu_id == super::sheet_ui::CHARACTER_ID {
        return super::sheet_ui::STRIP_INSETS;
    }
    [
        MODERN_WINDOW_INSET_LEFT,
        MODERN_WINDOW_INSET_TOP,
        MODERN_WINDOW_INSET_RIGHT,
        MODERN_WINDOW_INSET_BOTTOM,
    ]
}

/// Computes the docked Bevy interior rectangle in screen fractions
/// `[left, top, right, bottom]` (`0.0..=1.0`) from the live Flash custom
/// `DockedPanel` bounds in the HUD frame being shown, so the interior moves
/// in the same frame as the window around it.
pub(crate) fn modern_window_dock_frac(overlay: &Overlay, menu_id: &str) -> Option<[f32; 4]> {
    let r = overlay.frame_rects.iter().find(|r| r.name == menu_id)?;
    let [left, top, right, bottom] = insets(menu_id);
    let sf = overlay.scale_factor.max(0.1);
    let stage_w = (f64::from(overlay.frame_size.0.max(1)) / sf) as f32;
    let stage_h = (f64::from(overlay.frame_size.1.max(1)) / sf) as f32;
    let x0 = (r.x_min as f32) + left;
    let y0 = (r.y_min as f32) + top;
    let x1 = ((r.x_max as f32) - right).max(x0 + 1.0);
    let y1 = ((r.y_max as f32) - bottom).max(y0 + 1.0);
    Some([
        (x0 / stage_w).clamp(0.0, 1.0),
        (y0 / stage_h).clamp(0.0, 1.0),
        (x1 / stage_w).clamp(0.0, 1.0),
        (y1 / stage_h).clamp(0.0, 1.0),
    ])
}

/// Returns whether normalized screen coordinates `(nx, ny)` fall inside the
/// docked Bevy interior of custom Flash `DockedPanel` `menu_id`. Returns
/// `false` over the Flash titlebar, `X` close button, and outer border so Flash
/// handles window dragging and closing.
pub(crate) fn modern_window_covers(overlay: &Overlay, menu_id: &str, nx: f32, ny: f32) -> bool {
    let Some([left, top, right, bottom]) = modern_window_dock_frac(overlay, menu_id) else {
        return false;
    };
    (left..=right).contains(&nx) && (top..=bottom).contains(&ny)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn menubar_dock(
    commands: Commands,
    overlay: Res<Overlay>,
    mut state: ResMut<menubar_ui::MenubarState>,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    dock_q: Query<(Entity, &mut Node, &mut Visibility), With<menubar_ui::MenubarDockRoot>>,
    ghost_q: Query<
        (Entity, &mut Node, &mut Visibility),
        (
            With<menubar_ui::MenubarDragGhost>,
            Without<menubar_ui::MenubarDockRoot>,
        ),
    >,
    toggles: Query<(&Interaction, &menubar_ui::CategoryToggle), Changed<Interaction>>,
    hide_btns: Query<(&Interaction, &menubar_ui::ItemHideBtn), Changed<Interaction>>,
    resets: Query<&Interaction, (With<menubar_ui::ResetBtn>, Changed<Interaction>)>,
    rows: Query<(&Interaction, &menubar_ui::ItemRow)>,
    cols: Query<(&Interaction, &menubar_ui::CategoryColumn)>,
    ui_scale: Res<UiScale>,
    font: Option<Res<GameUiFont>>,
    gpu_bridge: Res<SharedHudGpuBridge>,
) {
    if overlay.shown && !state.applied_once {
        state.applied_once = true;
        overlay.thread.set_menubar(state.config.clone());
    }
    let live_dock = overlay.thread.prefs_dock();
    let dock = if gpu_bridge.active.load(std::sync::atomic::Ordering::Relaxed)
        && overlay.frame_dock.open == live_dock.open
        && overlay.frame_dock.menubar_page_active == live_dock.menubar_page_active
    {
        overlay.frame_dock
    } else {
        live_dock
    };
    let hud_size = if gpu_bridge.active.load(std::sync::atomic::Ordering::Relaxed) {
        overlay.frame_size
    } else {
        overlay.size
    };
    let active = overlay.shown && !overlay.modal_open() && dock.open && dock.menubar_page_active;
    menubar_ui::update_dock(
        commands, &mut state, mouse, windows, dock_q, ghost_q, toggles, hide_btns, resets, rows,
        cols, ui_scale.0, font, dock.rect, active, hud_size,
    );
    if state.dirty {
        state.dirty = false;
        overlay.thread.set_menubar(state.config.clone());
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn issue_dock(
    overlay: Res<Overlay>,
    windows: Query<&Window, With<PrimaryWindow>>,
    btn_q: Query<
        (
            &Interaction,
            &mut Node,
            &mut Visibility,
            &mut BackgroundColor,
            &mut BorderColor,
        ),
        With<menubar_ui::IssueReportBtn>,
    >,
    label_q: Query<&mut TextFont, With<menubar_ui::IssueReportLabel>>,
    pressed_q: Query<&Interaction, (With<menubar_ui::IssueReportBtn>, Changed<Interaction>)>,
    ui_scale: Res<UiScale>,
    font: Option<Res<GameUiFont>>,
    gpu_bridge: Res<SharedHudGpuBridge>,
) {
    let using_shared_gpu = gpu_bridge.active.load(std::sync::atomic::Ordering::Relaxed);
    let live_dock = overlay.thread.prefs_dock();
    let dock = if using_shared_gpu
        && overlay.frame_dock.open == live_dock.open
        && overlay.frame_dock.testing_page_active == live_dock.testing_page_active
    {
        overlay.frame_dock
    } else {
        live_dock
    };
    let hud_size = if using_shared_gpu {
        overlay.frame_size
    } else {
        overlay.size
    };
    let active = overlay.shown && !overlay.modal_open() && dock.open && dock.testing_page_active;
    menubar_ui::update_issue_dock(
        windows, btn_q, label_q, pressed_q, ui_scale.0, font, dock.rect, active, hud_size,
    );
}

/// While the character creator, area picker, or loading screen is open, the
/// SWTOR HUD stays hidden so it never draws over menus or loading art.
#[allow(clippy::too_many_arguments)]
pub(super) fn step_aside(
    overlay: Res<Overlay>,
    game: Res<crate::Game>,
    creating: Option<Res<crate::creator::CreatorScreen>>,
    picker: Option<Res<viewer::chooser::Picker>>,
    picking: Option<Res<crate::Picking>>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut node: Query<&mut Visibility, (With<OverlayNode>, Without<NameplateOverlayNode>)>,
    mut np_node: Query<&mut Visibility, (With<NameplateOverlayNode>, Without<OverlayNode>)>,
    mut last_paused: Local<Option<bool>>,
) {
    let want_paused = crate::ccs::active() && !game.flash_prefs_open;
    if *last_paused != Some(want_paused) {
        *last_paused = Some(want_paused);
        overlay.thread.set_paused(want_paused);
    }
    if !overlay.shown {
        for mut v in &mut node {
            if *v != Visibility::Hidden {
                *v = Visibility::Hidden;
            }
        }
        for mut v in &mut np_node {
            if *v != Visibility::Hidden {
                *v = Visibility::Hidden;
            }
        }
        return;
    }
    // SWTOR's own creator is this HUD; when the map picker is docked inside its
    // custom Flash shell, keep the HUD visible so the shell draws.
    let picker_fullscreen =
        picker.is_some() && !overlay.windows.is_open(super::custom_menus::TRAVEL_ID);
    let want = if !game.flash_prefs_open
        && (creating.is_some()
            || crate::ccs::active()
            || picker_fullscreen
            || picking.is_some()
            || !loading.is_empty())
    {
        Visibility::Hidden
    } else {
        Visibility::Visible
    };
    for mut v in &mut node {
        if *v != want {
            *v = want;
        }
    }
    let np_want =
        if want == Visibility::Hidden || !overlay.nameplates_shown || overlay.last_dialog_active {
            Visibility::Hidden
        } else {
            Visibility::Visible
        };
    for mut v in &mut np_node {
        if *v != np_want {
            *v = np_want;
        }
    }
}
