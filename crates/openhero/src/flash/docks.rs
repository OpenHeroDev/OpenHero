//! Docked Bevy overlays (menubar editor, issue reporter) and fallback HUD visibility.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use super::render::{GameUiFont, NameplateOverlayNode, OverlayNode, SharedHudGpuBridge};
use super::{Overlay, menubar_ui};
use crate::hud;

/// While the SWTOR HUD draws, the viewer's own combat panels stay hidden.
pub(super) fn hide_own_combat_panels(
    overlay: Res<Overlay>,
    mut parts: Query<(&hud::Part, &mut Visibility)>,
) {
    if !overlay.shown {
        return;
    }
    for (part, mut v) in &mut parts {
        if part.0 == hud::Kind::Combat && *v != Visibility::Hidden {
            *v = Visibility::Hidden;
        }
    }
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
    let dock = if gpu_bridge.active.load(std::sync::atomic::Ordering::Relaxed) {
        overlay.frame_dock
    } else {
        overlay.thread.prefs_dock()
    };
    let hud_size = if gpu_bridge.active.load(std::sync::atomic::Ordering::Relaxed) {
        overlay.frame_size
    } else {
        overlay.size
    };
    let active = overlay.shown && dock.open && dock.menubar_page_active;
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
    let dock = if using_shared_gpu {
        overlay.frame_dock
    } else {
        overlay.thread.prefs_dock()
    };
    let hud_size = if using_shared_gpu {
        overlay.frame_size
    } else {
        overlay.size
    };
    let active = overlay.shown && dock.open && dock.testing_page_active;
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
) {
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
    // SWTOR's own creator is this HUD.
    let want = if !game.flash_prefs_open
        && ((creating.is_some() && !crate::creator::swtor_screen())
            || picker.is_some()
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
