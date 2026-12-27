//! Pure Bevy UI for SWTOR character creation.
//!
//! Replaces `bwaui_character_create` with native Bevy UI nodes while keeping
//! the 3D hangar background, stage cameras, character preview, style
//! animations, voice samples, and opening crawl intact.

mod allegiance;
mod customize;
mod game_mode;
mod icons;
mod origin;
mod sliders;
#[cfg(test)]
mod tests;

use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::ccs::{self, CcsAction, CcsSnapshot, CcsStep};
use crate::flash::{GameUiFont, GameUiFontBold, ui_theme};

pub(crate) use customize::update_customize;
pub(crate) use icons::CcsIconCache;
pub(crate) use sliders::update_sliders;

/// Tracks the current Bevy character creation UI state across frames.
#[derive(Resource, Default)]
pub(crate) struct CcsUiState {
    pub(super) active: bool,
    pub(super) revision: u64,
    pub(super) step: Option<CcsStep>,
    pub(super) hud_hidden: bool,
    pub(super) name_focused: bool,
    pub(super) last_faction_click: Option<(u32, f64)>,
    pub(super) dragging_viewport: bool,
    pub(super) last_cursor_x: Option<f32>,
}

/// Root node of the character creation UI overlay.
#[derive(Component)]
pub(crate) struct CcsRoot;

/// Marks opaque side panels so center-viewport drag/wheel ignores them.
#[derive(Component)]
pub(crate) struct CcsUiPanel;

/// Marks the transparent middle viewport container used for character drag/zoom.
#[derive(Component)]
pub(crate) struct CcsBodyViewport;

/// Bottom-center camera rotation button.
#[derive(Component, Clone, Copy)]
pub(crate) struct CameraRotateBtn {
    pub(crate) delta: f32,
}

/// Bottom-center camera zoom toggle button.
#[derive(Component)]
pub(crate) struct CameraZoomBtn;

/// Text label inside [`CameraZoomBtn`].
#[derive(Component)]
pub(crate) struct CameraZoomText;

const BUTTON_ROTATE_STEP: f32 = 0.3;
const DRAG_ROTATE_SENSITIVITY: f32 = 0.012;

/// Bottom bar navigation buttons (`EXIT`/`BACK` and `NEXT`/`PLAY`).
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavButton {
    Back,
    Next,
}

const STEPS: [(CcsStep, &str); 4] = [
    (CcsStep::GameMode, "GAME MODE"),
    (CcsStep::Allegiance, "ALLEGIANCE"),
    (CcsStep::Origin, "ORIGIN"),
    (CcsStep::Customize, "CUSTOMIZE"),
];

/// Spawns, rebuilds, or despawns the character creation UI to match `ccs::active()`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_ui(
    mut commands: Commands,
    mut ui_state: ResMut<CcsUiState>,
    mut icons: ResMut<CcsIconCache>,
    mut images: ResMut<Assets<Image>>,
    install: Option<Res<viewer::SharedInstall>>,
    font: Option<Res<GameUiFont>>,
    bold: Option<Res<GameUiFontBold>>,
    roots: Query<Entity, With<CcsRoot>>,
) {
    if !ccs::active() {
        if ui_state.active || !roots.is_empty() {
            for entity in &roots {
                commands.entity(entity).despawn();
            }
            *ui_state = CcsUiState::default();
        }
        return;
    }

    let step = ccs::step();
    let revision = ccs::revision();
    let step_changed = ui_state.step != Some(step);
    let rev_changed = ui_state.revision != revision;
    let should_rebuild =
        !ui_state.active || step_changed || (step != CcsStep::Customize && rev_changed);

    if !should_rebuild {
        return;
    }

    let snap = ccs::snapshot();

    for entity in &roots {
        commands.entity(entity).despawn();
    }

    ui_state.active = true;
    ui_state.step = Some(snap.step);
    ui_state.revision = snap.revision;
    if step_changed {
        ui_state.name_focused = false;
    }

    let font_handle = font.as_deref().and_then(|f| f.0.as_ref());
    let bold_handle = bold.as_deref().and_then(|f| f.0.as_ref());
    let shared_install = install.as_deref();
    let vis = if ui_state.hud_hidden {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };

    commands
        .spawn((
            CcsRoot,
            GlobalZIndex(10),
            vis,
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            },
            BackgroundColor(Color::NONE),
        ))
        .with_children(|root| {
            spawn_top_bar(root, snap.step, font_handle, bold_handle);

            root.spawn((
                CcsBodyViewport,
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    min_height: Val::Px(0.0),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(Color::NONE),
            ))
            .with_children(|body| match snap.step {
                CcsStep::GameMode => game_mode::spawn_game_mode(
                    body,
                    &snap,
                    &mut icons,
                    &mut images,
                    shared_install,
                    font_handle,
                    bold_handle,
                ),
                CcsStep::Allegiance => allegiance::spawn_allegiance(
                    body,
                    &snap,
                    &mut icons,
                    &mut images,
                    shared_install,
                    font_handle,
                    bold_handle,
                ),
                CcsStep::Origin => origin::spawn_origin(
                    body,
                    &snap,
                    &mut icons,
                    &mut images,
                    shared_install,
                    font_handle,
                    bold_handle,
                ),
                CcsStep::Customize => customize::spawn_customize(
                    body,
                    &snap,
                    &mut icons,
                    &mut images,
                    shared_install,
                    font_handle,
                    bold_handle,
                ),
            });

            spawn_bottom_bar(root, &snap, font_handle, bold_handle);
        });
}

fn spawn_top_bar(
    parent: &mut ChildSpawnerCommands,
    current: CcsStep,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(62.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(24.0)),
                border: UiRect::bottom(Val::Px(1.0)),
                ..default()
            },
            ui_theme::panel_gradient(),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ))
        .with_children(|bar| {
            bar.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                ..default()
            })
            .with_children(|track| {
                let current_num = current as u8;
                for (idx, (step, label)) in STEPS.iter().enumerate() {
                    let step_num = *step as u8;
                    let is_active = *step == current;
                    let is_done = step_num < current_num;

                    if idx > 0 {
                        track.spawn((
                            Node {
                                width: Val::Px(56.0),
                                height: Val::Px(2.0),
                                margin: UiRect::bottom(Val::Px(16.0)),
                                ..default()
                            },
                            BackgroundColor(if step_num <= current_num {
                                ui_theme::BORDER_ACCENT
                            } else {
                                ui_theme::BORDER_SUBTLE
                            }),
                        ));
                    }

                    let dot_bg = if is_active {
                        ui_theme::TEXT_HEADER_GOLD
                    } else if is_done {
                        ui_theme::BORDER_ACCENT
                    } else {
                        ui_theme::INPUT_BG
                    };
                    let dot_border = if is_active {
                        ui_theme::BORDER_GOLD
                    } else {
                        ui_theme::BORDER_PANEL
                    };
                    let text_color = if is_active {
                        ui_theme::TEXT_HEADER_GOLD
                    } else if is_done {
                        ui_theme::TEXT_PRIMARY
                    } else {
                        ui_theme::TEXT_MUTED
                    };

                    track
                        .spawn(Node {
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::Center,
                            row_gap: Val::Px(5.0),
                            min_width: Val::Px(84.0),
                            ..default()
                        })
                        .with_children(|node| {
                            node.spawn((
                                Node {
                                    width: Val::Px(14.0),
                                    height: Val::Px(14.0),
                                    border: UiRect::all(Val::Px(2.0)),
                                    border_radius: ui_theme::radius(7.0),
                                    ..default()
                                },
                                BackgroundColor(dot_bg),
                                BorderColor::all(dot_border),
                            ));
                            node.spawn((
                                Text::new(*label),
                                ui_theme::text_font(
                                    if is_active { bold.or(font) } else { font },
                                    11.0,
                                ),
                                TextColor(text_color),
                            ));
                        });
                }
            });
        });
}

fn spawn_bottom_bar(
    parent: &mut ChildSpawnerCommands,
    snap: &CcsSnapshot,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    let current = snap.step;
    let back_label = if current == CcsStep::GameMode {
        "X  EXIT"
    } else {
        "<<  BACK"
    };
    let (next_label, next_kind) = if current == CcsStep::Customize {
        ("PLAY  >", ui_theme::ButtonKind::Gold)
    } else {
        ("NEXT  >>", ui_theme::ButtonKind::Primary)
    };

    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(60.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(28.0)),
                border: UiRect::top(Val::Px(1.0)),
                ..default()
            },
            ui_theme::panel_gradient(),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ))
        .with_children(|bar| {
            let (back_bg, back_border, back_fg) =
                ui_theme::button_colors(ui_theme::ButtonKind::Secondary, true);
            bar.spawn((
                Button,
                NavButton::Back,
                Node {
                    min_width: Val::Px(112.0),
                    height: Val::Px(36.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    padding: UiRect::horizontal(Val::Px(18.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    ..default()
                },
                BackgroundColor(back_bg),
                BorderColor::all(back_border),
            ))
            .with_children(|btn| {
                btn.spawn((
                    Text::new(back_label),
                    ui_theme::text_font(bold.or(font), 12.5),
                    TextColor(back_fg),
                ));
            });

            if snap.show_character {
                bar.spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0),
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                        ..default()
                    },
                    BackgroundColor(ui_theme::CARD_BG),
                    BorderColor::all(ui_theme::BORDER_PANEL),
                ))
                .with_children(|cam| {
                    spawn_camera_rotate_btn(cam, -BUTTON_ROTATE_STEP, "<", bold.or(font));

                    let (z_bg, z_border, z_text) =
                        ui_theme::button_colors(ui_theme::ButtonKind::Secondary, true);
                    cam.spawn((
                        CameraZoomBtn,
                        Button,
                        Node {
                            padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                            height: Val::Px(26.0),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(z_bg),
                        BorderColor::all(z_border),
                        ui_theme::button_gradient(ui_theme::ButtonKind::Secondary),
                    ))
                    .with_children(|btn| {
                        btn.spawn((
                            CameraZoomText,
                            Text::new(if snap.zoomed { "ZOOM OUT" } else { "ZOOM IN" }),
                            ui_theme::text_font(bold.or(font), 11.0),
                            TextColor(z_text),
                        ));
                    });

                    spawn_camera_rotate_btn(cam, BUTTON_ROTATE_STEP, ">", bold.or(font));
                });
            }

            let (next_bg, next_border, next_fg) = ui_theme::button_colors(next_kind, true);
            bar.spawn((
                Button,
                NavButton::Next,
                Node {
                    min_width: Val::Px(118.0),
                    height: Val::Px(36.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    padding: UiRect::horizontal(Val::Px(20.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    ..default()
                },
                BackgroundColor(next_bg),
                BorderColor::all(next_border),
            ))
            .with_children(|btn| {
                btn.spawn((
                    Text::new(next_label),
                    ui_theme::text_font(bold.or(font), 12.5),
                    TextColor(next_fg),
                ));
            });
        });
}

fn spawn_camera_rotate_btn(
    parent: &mut ChildSpawnerCommands,
    delta: f32,
    label: &str,
    font: Option<&Handle<Font>>,
) {
    let (bg, border, text_color) = ui_theme::button_colors(ui_theme::ButtonKind::Ghost, true);
    parent
        .spawn((
            CameraRotateBtn { delta },
            Button,
            Node {
                width: Val::Px(26.0),
                height: Val::Px(26.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(bg),
            BorderColor::all(border),
            ui_theme::button_gradient(ui_theme::ButtonKind::Ghost),
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                ui_theme::text_font(font, 13.0),
                TextColor(text_color),
            ));
        });
}

/// Camera and viewport hit-test parameters for [`handle_input`].
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ShellCameraParams<'w, 's> {
    mouse: Res<'w, ButtonInput<MouseButton>>,
    wheel: Res<'w, AccumulatedMouseScroll>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    rotate_q: Query<'w, 's, (&'static Interaction, &'static CameraRotateBtn)>,
    zoom_btn_q: Query<'w, 's, &'static Interaction, (With<CameraZoomBtn>, Changed<Interaction>)>,
    zoom_text_q: Query<'w, 's, &'static mut Text, With<CameraZoomText>>,
    body_q:
        Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform), With<CcsBodyViewport>>,
    panels_q: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform), With<CcsUiPanel>>,
}

/// Processes navigation buttons, step-screen clicks, camera controls, and keyboard shortcuts.
#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_input(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mut ui_state: ResMut<CcsUiState>,
    nav_buttons: Query<(&Interaction, &NavButton), Changed<Interaction>>,
    mode_cards: Query<(&Interaction, &game_mode::GameModeCard), Changed<Interaction>>,
    faction_cards: Query<(&Interaction, &allegiance::FactionButton), Changed<Interaction>>,
    origin_tiles: Query<(&Interaction, &origin::OriginTileButton), Changed<Interaction>>,
    style_tiles: Query<(&Interaction, &origin::StyleTileButton), Changed<Interaction>>,
    mut cam: ShellCameraParams,
    mut roots: Query<&mut Visibility, With<CcsRoot>>,
) {
    if !ccs::active() {
        ui_state.dragging_viewport = false;
        ui_state.last_cursor_x = None;
        return;
    }

    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    if ctrl && keys.just_pressed(KeyCode::KeyU) {
        ui_state.hud_hidden = !ui_state.hud_hidden;
        let next_vis = if ui_state.hud_hidden {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        for mut vis in &mut roots {
            *vis = next_vis;
        }
        return;
    }

    if ui_state.hud_hidden {
        return;
    }

    game_mode::handle_game_mode_clicks(mode_cards);
    allegiance::handle_allegiance_clicks(&time, &mut ui_state, faction_cards);
    origin::handle_origin_clicks(origin_tiles, style_tiles);

    let show_character = ccs::show_character();
    let zoomed = ccs::zoomed();
    if show_character {
        for (inter, btn) in &cam.rotate_q {
            if *inter == Interaction::Pressed {
                ccs::push_action(CcsAction::Rotate(btn.delta));
            }
        }

        if cam.zoom_btn_q.iter().any(|i| *i == Interaction::Pressed) {
            let next_zoom = !zoomed;
            ccs::push_action(CcsAction::ToggleZoom);
            crate::ui_sound::request(if next_zoom {
                "play_gui_interface_zoomin"
            } else {
                "play_gui_interface_zoomout"
            });
        }

        let zoom_label = if zoomed { "ZOOM OUT" } else { "ZOOM IN" };
        for mut text in &mut cam.zoom_text_q {
            if text.0 != zoom_label {
                text.0 = zoom_label.to_string();
            }
        }

        let cursor = cam
            .windows
            .iter()
            .next()
            .and_then(|w| w.physical_cursor_position());
        let over_panel = cursor.is_some_and(|pos| {
            cam.panels_q
                .iter()
                .any(|(node, at)| node.contains_point(*at, pos))
        });
        let over_viewport = cursor.is_some_and(|pos| {
            cam.body_q
                .iter()
                .any(|(node, at)| node.contains_point(*at, pos))
        }) && !over_panel;

        if cam.mouse.just_pressed(MouseButton::Left) && over_viewport {
            ui_state.dragging_viewport = true;
            ui_state.last_cursor_x = cursor.map(|p| p.x);
        }
        if ui_state.dragging_viewport {
            if cam.mouse.pressed(MouseButton::Left) {
                if let Some(pos) = cursor {
                    if let Some(prev_x) = ui_state.last_cursor_x {
                        let dx = pos.x - prev_x;
                        if dx.abs() > 0.5 {
                            ccs::push_action(CcsAction::Rotate(dx * DRAG_ROTATE_SENSITIVITY));
                        }
                    }
                    ui_state.last_cursor_x = Some(pos.x);
                }
            } else {
                ui_state.dragging_viewport = false;
                ui_state.last_cursor_x = None;
            }
        }

        if cam.wheel.delta.y != 0.0 && over_viewport {
            let zoom_in = cam.wheel.delta.y > 0.0;
            if zoom_in != zoomed {
                ccs::push_action(CcsAction::SetZoom(zoom_in));
                crate::ui_sound::request(if zoom_in {
                    "play_gui_interface_zoomin"
                } else {
                    "play_gui_interface_zoomout"
                });
            }
        }
    } else {
        ui_state.dragging_viewport = false;
        ui_state.last_cursor_x = None;
    }

    for (interaction, nav) in &nav_buttons {
        if *interaction != Interaction::Pressed {
            continue;
        }
        crate::ui_sound::request("play_gui_interface_characterselect_progress");
        match nav {
            NavButton::Back => ccs::push_action(CcsAction::StepBack),
            NavButton::Next => {
                if ui_state.step == Some(CcsStep::Customize) {
                    ccs::push_action(CcsAction::SubmitPlay);
                } else {
                    ccs::push_action(CcsAction::StepForward);
                }
            }
        }
    }

    if keys.just_pressed(KeyCode::Escape) {
        if ui_state.name_focused {
            ui_state.name_focused = false;
        } else {
            crate::ui_sound::request("play_gui_interface_characterselect_progress");
            ccs::push_action(CcsAction::Cancel);
        }
    } else if keys.just_pressed(KeyCode::Enter) && !ui_state.name_focused {
        crate::ui_sound::request("play_gui_interface_characterselect_progress");
        if ui_state.step == Some(CcsStep::Customize) {
            ccs::push_action(CcsAction::SubmitPlay);
        } else {
            ccs::push_action(CcsAction::StepForward);
        }
    }
}
