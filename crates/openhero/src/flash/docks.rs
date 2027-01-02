//! Docked Bevy overlays (menubar editor, issue reporter, docked panels)
//! and fallback HUD visibility.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use input::options::WantedSize;

use super::Overlay;
use super::render::{OverlayNode, SharedHudGpuBridge};
use super::size_bar::SizeRange;
use super::ui_theme::{self, ButtonKind};
use super::window_frame::{RustFrameAnchor, RustFrameChrome, RustFrameSpec, RustWindowFrames};
use crate::menu_focus::{MenuTarget, ids};

/// The name of the LOAD button among the targets of character select.
const LOAD_TARGET: &str = "load";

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
///
/// `None` when the button is off the screen. The bounds can belong to another
/// HUD size than `hud_size` for a moment, while the HUD takes the window's size.
pub(super) fn char_select_play_dock_rect(raw: [f32; 4], hud_size: (u32, u32)) -> Option<[f32; 4]> {
    let hud_w = hud_size.0.max(1) as f32;
    let hud_h = hud_size.1.max(1) as f32;
    let [x0, y0, x1, y1] = raw;
    let w = (x1 - x0).max(1.0);
    let h = (y1 - y0).max(1.0);
    let left = (x0 - w * 0.16).max(0.0);
    let right = (x1 - w * 0.04).min(hud_w);
    let top = (y0 - h * 0.28).max(0.0);
    let bottom = (y1 + h * 0.28).min(hud_h);
    (right - left >= 1.0 && bottom - top >= 1.0).then_some([left, top, right, bottom])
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
            // Under every window, whose frames start at 9.
            GlobalZIndex(8),
            Visibility::Hidden,
        ))
        .with_children(|root| {
            root.spawn((
                CharSelectResumeBtn,
                Button,
                MenuTarget::new(ids::CHARACTER_SELECT, crate::charselect::RESUME_TARGET)
                    .click("Play"),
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
                MenuTarget::new(ids::CHARACTER_SELECT, LOAD_TARGET).click("Load"),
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

/// What RESUME does, and a gamepad's A on the selected row.
fn play_selected(commands: &mut Commands) {
    crate::ui_sound::request("play_gui_interface_buttonclick");
    if let Some(toon) = crate::charselect::selected_toon() {
        crate::charselect::queue_play_toon(commands, toon);
    }
}

/// Positions and handles the docked Character Select `RESUME` + `LOAD` buttons.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn char_select_play_dock(
    mut commands: Commands,
    mut overlay: ResMut<Overlay>,
    game: Res<crate::Game>,
    mut save_menu: Option<ResMut<crate::save_menu::SaveMenuState>>,
    gpu_bridge: Res<SharedHudGpuBridge>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    mut dock_q: Query<(&mut Node, &mut Visibility), With<CharSelectPlayDockRoot>>,
    mut label_q: Query<&mut TextFont, With<CharSelectPlayBtnLabel>>,
    resume_q: Query<&Interaction, (With<CharSelectResumeBtn>, Changed<Interaction>)>,
    load_q: Query<&Interaction, (With<CharSelectLoadBtn>, Changed<Interaction>)>,
    mut last_layout: Local<Option<([f32; 4], (u32, u32), f32)>>,
) {
    let asked = crate::charselect::take_play_request();
    if asked && crate::charselect::active() && !super::preferences_ui::covers_select(&game) {
        play_selected(&mut commands);
        return;
    }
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
        .flatten()
        .and_then(|raw| Some((raw, char_select_play_dock_rect(raw, hud_size)?)));
    let Some((raw, [x0, y0, x1, y1])) = rect else {
        if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
        return;
    };

    let win_sf = windows.single().map(|w| w.scale_factor()).unwrap_or(1.0);
    let btn_h_logical = ((y1 - y0) * 0.5) / win_sf.max(0.1) / ui_scale.0.max(0.1);
    let font_px = (btn_h_logical * 0.44).clamp(9.0, 14.0);
    let layout = (raw, hud_size, font_px);
    if *last_layout != Some(layout) {
        *last_layout = Some(layout);
        let hud_w = hud_size.0.max(1) as f32;
        let hud_h = hud_size.1.max(1) as f32;
        node.left = Val::Percent((x0 / hud_w * 100.0).clamp(0.0, 100.0));
        node.top = Val::Percent((y0 / hud_h * 100.0).clamp(0.0, 100.0));
        node.width = Val::Percent(((x1 - x0).max(1.0) / hud_w * 100.0).clamp(0.0, 100.0));
        node.height = Val::Percent(((y1 - y0).max(1.0) / hud_h * 100.0).clamp(0.0, 100.0));
        for mut tf in &mut label_q {
            tf.font_size = FontSize::Px(font_px);
        }
    }
    if *vis != Visibility::Visible {
        *vis = Visibility::Visible;
    }

    // A press beside the Preferences window, or through a gap in it, is not
    // for these buttons.
    if super::preferences_ui::covers_select(&game) {
        return;
    }
    if resume_q.iter().any(|i| *i == Interaction::Pressed) {
        play_selected(&mut commands);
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

/// Builds a draggable, centered, empty-interior Rust frame specification
/// for hosting a docked Bevy UI panel.
#[allow(dead_code)]
pub(crate) fn modern_window_shell_spec(id: &str, title: &str, size: [f32; 2]) -> RustFrameSpec {
    rust_frame_spec_at(id, title, RustFrameChrome::DockedPanel, size, None)
}

/// Builds a [`RustFrameSpec`] at a persisted top-left position (or centered
/// when `saved_position` is `None`).
pub(crate) fn rust_frame_spec_at(
    id: &str,
    title: &str,
    chrome: RustFrameChrome,
    size: [f32; 2],
    saved_position: Option<[f32; 2]>,
) -> RustFrameSpec {
    let anchor = match saved_position {
        Some([x, y]) => RustFrameAnchor::TopLeft(x, y),
        None => RustFrameAnchor::Center,
    };
    RustFrameSpec {
        id: id.to_string(),
        title: title.to_string(),
        chrome,
        width: size[0],
        height: size[1],
        anchor,
        close_on_escape: true,
    }
}

/// The insets inside the small frame of the Escape menu.
const DIALOG_INSETS: [f32; 4] = [2.0, 34.0, 2.0, 8.0];
/// The insets inside the older large frame of Preferences and the vendor.
const STANDARD_INSETS: [f32; 4] = [18.0, 54.0, 18.0, 22.0];

/// The insets (left, top, right, bottom) of a window's frame: the character
/// sheet's has a strip for tabs in place of the title.
pub(crate) fn insets(menu_id: &str) -> [f32; 4] {
    if menu_id == super::sheet_ui::CHARACTER_ID {
        return super::sheet_ui::STRIP_INSETS;
    }
    if menu_id == super::sheet_ui::INVENTORY_ID {
        return super::sheet_ui::TITLE_INSETS;
    }
    if menu_id == super::game_windows::ESCAPE_ID {
        return DIALOG_INSETS;
    }
    if menu_id == super::game_windows::VENDOR_ID || menu_id == super::preferences_ui::PREFERENCES_ID
    {
        return STANDARD_INSETS;
    }
    [
        MODERN_WINDOW_INSET_LEFT,
        MODERN_WINDOW_INSET_TOP,
        MODERN_WINDOW_INSET_RIGHT,
        MODERN_WINDOW_INSET_BOTTOM,
    ]
}

/// The size of the frame of a window whose inside has no layout units of its
/// own, on a stage of `stage` pixels, and what its size bar goes over. `design`
/// is the frame's size on a 1080p stage at 100%. The frame always fits the
/// stage.
pub(crate) fn panel_frame_size(
    menu_id: &str,
    design: [f32; 2],
    stage: Vec2,
    wanted: WantedSize,
) -> (Vec2, SizeRange) {
    let (border, body) = panel_border_and_body(menu_id, design);
    let room = (stage - border - Vec2::splat(24.0)).max(Vec2::splat(64.0)) / body;
    let range = SizeRange::new(
        wanted,
        (stage.y / 1080.0).clamp(1.0, 2.5),
        room.min_element(),
        SMALLEST_PANEL,
    );
    ((body * range.pixels() + border).round(), range)
}

/// The least a panel shrinks to: below this its text cannot be read.
const SMALLEST_PANEL: f32 = 0.6;

fn panel_border_and_body(menu_id: &str, design: [f32; 2]) -> (Vec2, Vec2) {
    let [left, top, right, bottom] = insets(menu_id);
    let border = Vec2::new(left + right, top + bottom);
    (border, Vec2::from_array(design) - border)
}

/// What to multiply the sizes inside such a window by, `place` being its
/// inside in screen fractions: 1 at the design size with `ui_scale` 1.
pub(crate) fn panel_content_scale(
    menu_id: &str,
    design: [f32; 2],
    stage: Vec2,
    ui_scale: f32,
    place: [f32; 4],
) -> f32 {
    let (_, body) = panel_border_and_body(menu_id, design);
    let inside = stage * Vec2::new(place[2] - place[0], place[3] - place[1]);
    (inside / body).min_element().max(0.2) / ui_scale.max(0.1)
}

/// Computes the docked Bevy interior rectangle in screen fractions
/// `[left, top, right, bottom]` (`0.0..=1.0`) from the live [`RustWindowFrames`]
/// bounds, so the interior moves in the same frame as the window around it.
pub(crate) fn modern_window_dock_frac(
    rust_frames: &RustWindowFrames,
    stage: Vec2,
    menu_id: &str,
) -> Option<[f32; 4]> {
    rust_frames.content_frac(menu_id, stage, insets(menu_id))
}

/// Returns whether normalized screen coordinates `(nx, ny)` fall inside the
/// docked Bevy interior of Rust window `menu_id`. Returns `false` over the
/// titlebar, `X` close button, and outer border so `RustWindowFrames` handles
/// window dragging and closing.
#[allow(dead_code)]
pub(crate) fn modern_window_covers(
    rust_frames: &RustWindowFrames,
    stage: Vec2,
    menu_id: &str,
    nx: f32,
    ny: f32,
) -> bool {
    let Some([left, top, right, bottom]) = modern_window_dock_frac(rust_frames, stage, menu_id)
    else {
        return false;
    };
    (left..=right).contains(&nx) && (top..=bottom).contains(&ny)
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
    mut node: Query<&mut Visibility, With<OverlayNode>>,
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
        return;
    }
    // SWTOR's own creator is this HUD; when the map picker is docked inside its
    // custom Flash shell, keep the HUD visible so the shell draws.
    let picker_fullscreen =
        picker.is_some() && !overlay.windows.is_open(super::custom_menus::TRAVEL_ID);
    // Character select's own loading screens stay in front of the interface.
    let preferences = game.flash_prefs_open && !crate::charselect::active();
    let want = if !preferences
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_play_dock_is_left_out_while_its_button_is_off_the_screen() {
        let small = (2240, 1260);
        // Where the button is on a 3840 by 2027 HUD, against the HUD's first size.
        let raw = [3300.0, 1800.0, 3600.0, 1880.0];
        assert_eq!(char_select_play_dock_rect(raw, small), None);
        assert_eq!(
            char_select_play_dock_rect(raw, (3840, 2027)),
            Some([3252.0, 1777.6, 3588.0, 1902.4])
        );
        // Off each of the other sides, and with only its edge on the screen.
        for raw in [
            [100.0, 1400.0, 300.0, 1450.0],
            [-400.0, 100.0, -200.0, 150.0],
            [100.0, -200.0, 300.0, -150.0],
            [2272.0, 100.0, 2472.0, 150.0],
        ] {
            assert_eq!(char_select_play_dock_rect(raw, small), None, "{raw:?}");
        }
        let [left, _, right, _] =
            char_select_play_dock_rect([2100.0, 100.0, 2300.0, 150.0], small).unwrap();
        assert!(left < right && right <= 2240.0);
    }

    #[test]
    fn panels_fit_the_stage_and_follow_the_hud_scale() {
        use crate::flash::custom_menus::{LOAD_GAME_ID, SAVE_MENU_SIZE, SPAWNER_MENU_SIZE};
        for design in [SAVE_MENU_SIZE, SPAWNER_MENU_SIZE] {
            for stage in [
                Vec2::new(614.0, 384.0),
                Vec2::new(1280.0, 720.0),
                Vec2::new(1280.0, 800.0),
                Vec2::new(1920.0, 1080.0),
                Vec2::new(3840.0, 2160.0),
            ] {
                let mut last = Vec2::ZERO;
                for hud in [0.5, 0.75, 1.0, 1.5, 2.0] {
                    let (size, _) = panel_frame_size(LOAD_GAME_ID, design, stage, hud.into());
                    assert!(size.x <= stage.x && size.y <= stage.y, "{size} on {stage}");
                    assert!(size.x >= last.x && size.y >= last.y);
                    last = size;
                }
            }
        }
        let deck = Vec2::new(1280.0, 800.0);
        let at = |hud: f32| panel_frame_size(LOAD_GAME_ID, SAVE_MENU_SIZE, deck, hud.into()).0;
        assert!(at(0.7).x < at(0.8).x && at(0.8).x < at(1.0).x);
        // Unchanged at 1080p and 100%.
        let hd = Vec2::new(1920.0, 1080.0);
        assert_eq!(
            panel_frame_size(LOAD_GAME_ID, SAVE_MENU_SIZE, hd, 1.0.into())
                .0
                .to_array(),
            SAVE_MENU_SIZE
        );
    }
}
