//! Pure Bevy UI for SWTOR character creation.
//!
//! Replaces `bwaui_character_create` with native Bevy UI nodes while keeping
//! the 3D hangar background, stage cameras, character preview, style
//! animations, voice samples, and opening crawl intact.
//!
//! # On a gamepad
//!
//! The creator is a window of [`crate::menu_focus`], and each step is a page
//! of it. A clicks what has the focus. B goes one step back, or leaves the
//! name field first. On the first step it leaves the creator, as the Exit
//! button does. LB and RB go one step back and forward, but they neither
//! leave the creator nor make the character. The right stick turns the
//! character and zooms. Left and right change a slider, and A or X locks it.

mod allegiance;
mod customize;
mod game_mode;
mod icons;
mod origin;
mod sliders;
#[cfg(test)]
mod tests;

use bevy::prelude::*;

use crate::ccs::{self, CcsAction, CcsSnapshot, CcsStep};
use crate::flash::window_frame::FrameMenus;
use crate::flash::{GameUiFont, GameUiFontBold, ui_theme};
use crate::menu_focus::{
    Closer, Dir, MenuAct, MenuHand, MenuPointer, MenuTarget, MenuTargets, MenuWindows, Neighbour,
    OpenWindow, TargetId, WindowTraits, ids,
};

pub(crate) use customize::update_customize;
pub(crate) use icons::{CcsIconCache, cut_sprites_ahead};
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

/// Bottom-center camera rotation button. It turns the character while it is
/// held, at `speed` radians a second.
#[derive(Component, Clone, Copy)]
pub(crate) struct CameraRotateBtn {
    pub(crate) speed: f32,
}

/// Bottom-center camera zoom toggle button.
#[derive(Component)]
pub(crate) struct CameraZoomBtn;

/// Text label inside [`CameraZoomBtn`].
#[derive(Component)]
pub(crate) struct CameraZoomText;

const DRAG_ROTATE_SENSITIVITY: f32 = 0.012;
/// How far the right stick or a turn button turns the character in a second,
/// in radians. It is the older creator's speed.
const TURN_SPEED: f32 = 2.5;
/// How far the right stick is tilted up or down before the camera zooms. There
/// are only two distances, so a small tilt must not switch between them.
const STICK_ZOOM_TILT: f32 = 0.6;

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

/// The name of a step's page, for the memory of the menu focus.
fn page_name(step: CcsStep) -> &'static str {
    match step {
        CcsStep::GameMode => "game_mode",
        CcsStep::Allegiance => "allegiance",
        CcsStep::Origin => "origin",
        CcsStep::Customize => "customize",
    }
}

/// A part of the creator that the focus can go to. B comes to the creator as
/// [`MenuAct::TargetCancel`], because the window itself has the mark
/// [`Closer::Never`]. A tap of Start, which closes windows, would leave the
/// creator otherwise.
fn target(id: impl Into<TargetId>, list: &str) -> MenuTarget {
    MenuTarget::new(ids::CHARACTER_CREATOR, id)
        .in_list(list)
        .own_cancel()
}

fn mode_id(mode: u32) -> TargetId {
    TargetId::of("mode", mode)
}

fn faction_id(faction: u32) -> TargetId {
    TargetId::of("faction", faction)
}

fn origin_id(origin: usize) -> TargetId {
    TargetId::of("origin", origin)
}

fn style_id(style: usize) -> TargetId {
    TargetId::of("style", style)
}

fn next_id() -> TargetId {
    "bar/next".into()
}

/// Where Up leads from the bar at the bottom. On a wide screen the step's own
/// buttons lie too far to the side for the search to find them.
fn above_bar(snap: &CcsSnapshot) -> Neighbour {
    match snap.step {
        CcsStep::GameMode => {
            Neighbour::To(game_mode::Choice::AbilitiesByLevel(snap.abilities_by_level).id())
        }
        CcsStep::Allegiance => Neighbour::To(faction_id(snap.faction)),
        CcsStep::Origin => Neighbour::To(style_id(snap.style)),
        CcsStep::Customize => Neighbour::Auto,
    }
}

/// What a button of the gamepad means on a step. LB and RB only turn pages.
fn pad_action(act: MenuAct, step: CcsStep) -> Option<CcsAction> {
    match act {
        MenuAct::TargetCancel | MenuAct::Close => Some(CcsAction::StepBack),
        MenuAct::Tab(by) if by < 0 && step != CcsStep::GameMode => Some(CcsAction::StepBack),
        MenuAct::Tab(by) if by > 0 && step != CcsStep::Customize => Some(CcsAction::StepForward),
        _ => None,
    }
}

/// What the right stick asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum StickAsks {
    Nothing,
    Turn(f32),
    Zoom(bool),
}

/// The larger tilt counts, so a turn does not zoom as well.
fn stick_asks(stick: Vec2, seconds: f32) -> StickAsks {
    if stick.x.abs() > stick.y.abs() {
        StickAsks::Turn(stick.x * TURN_SPEED * seconds)
    } else if stick.y.abs() >= STICK_ZOOM_TILT {
        StickAsks::Zoom(stick.y > 0.0)
    } else {
        StickAsks::Nothing
    }
}

/// Zooms in or out, unless the camera is there already.
fn zoom_to(zoom_in: bool) {
    if zoom_in == ccs::zoomed() {
        return;
    }
    ccs::push_action(CcsAction::SetZoom(zoom_in));
    crate::ui_sound::request(if zoom_in {
        "play_gui_interface_zoomin"
    } else {
        "play_gui_interface_zoomout"
    });
}

/// Reports the creator to the menu focus.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct CreatorWindow<'w, 's> {
    windows: Option<ResMut<'w, MenuWindows>>,
    targets: Option<ResMut<'w, MenuTargets>>,
    loading: Query<'w, 's, (), With<crate::LoadingScreen>>,
    open: Local<'s, bool>,
}

impl CreatorWindow<'_, '_> {
    /// `step` is the open step, or none while the creator is closed.
    fn report(&mut self, step: Option<CcsStep>) {
        let Some(windows) = self.windows.as_deref_mut() else {
            return;
        };
        let Some(step) = step else {
            if std::mem::take(&mut *self.open) {
                windows.close(ids::CHARACTER_CREATOR);
            }
            return;
        };
        *self.open = true;
        let mut window = OpenWindow::new(ids::CHARACTER_CREATOR).closer(Closer::Never);
        // The step is already there behind the loading screen and behind the
        // opening crawl, and nothing may be pressed on it then. The crawl
        // reads the gamepad itself.
        if !self.loading.is_empty() || ccs::crawling() {
            window = window.reads_pad();
        }
        windows.open(window);
        if let Some(targets) = self.targets.as_deref_mut() {
            let traits = WindowTraits {
                page: Some(page_name(step).into()),
                own_stick: matches!(step, CcsStep::Origin | CcsStep::Customize),
                has_tabs: true,
                ..default()
            };
            targets.set_traits(ids::CHARACTER_CREATOR, traits);
        }
    }
}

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
    mut window: CreatorWindow,
) {
    window.report(ccs::active().then(ccs::step));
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

    let vis = if ui_state.hud_hidden {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    spawn_step(
        &mut commands,
        &snap,
        vis,
        &mut icons,
        &mut images,
        install.as_deref(),
        font.as_deref().and_then(|f| f.0.as_ref()),
        bold.as_deref().and_then(|f| f.0.as_ref()),
    );
}

/// Spawns the whole screen of one step: the bars and what is between them.
#[allow(clippy::too_many_arguments)]
fn spawn_step(
    commands: &mut Commands,
    snap: &CcsSnapshot,
    vis: Visibility,
    icons: &mut CcsIconCache,
    images: &mut Assets<Image>,
    install: Option<&viewer::SharedInstall>,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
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
            spawn_top_bar(root, snap.step, font, bold);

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
                CcsStep::GameMode => {
                    game_mode::spawn_game_mode(body, snap, icons, images, install, font, bold)
                }
                CcsStep::Allegiance => {
                    allegiance::spawn_allegiance(body, snap, icons, images, install, font, bold)
                }
                CcsStep::Origin => {
                    origin::spawn_origin(body, snap, icons, images, install, font, bold)
                }
                CcsStep::Customize => {
                    customize::spawn_customize(body, snap, icons, images, install, font, bold)
                }
            });

            spawn_bottom_bar(root, snap, font, bold);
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
    let (back_hint, next_hint) = (
        if current == CcsStep::GameMode {
            "Exit"
        } else {
            "Previous step"
        },
        if current == CcsStep::Customize {
            "Play"
        } else {
            "Next step"
        },
    );
    let part = |id: TargetId, hint: &'static str| {
        target(id, "bar")
            .click(hint)
            .neighbour(Dir::Up, above_bar(snap))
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
                part("bar/back".into(), back_hint),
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
                    spawn_camera_rotate_btn(
                        cam,
                        -TURN_SPEED,
                        "<",
                        part("bar/turn_left".into(), "Turn"),
                        bold.or(font),
                    );

                    let (z_bg, z_border, z_text) =
                        ui_theme::button_colors(ui_theme::ButtonKind::Secondary, true);
                    cam.spawn((
                        CameraZoomBtn,
                        Button,
                        part("bar/zoom".into(), "Zoom"),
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

                    spawn_camera_rotate_btn(
                        cam,
                        TURN_SPEED,
                        ">",
                        part("bar/turn_right".into(), "Turn"),
                        bold.or(font),
                    );
                });
            }

            let (next_bg, next_border, next_fg) = ui_theme::button_colors(next_kind, true);
            bar.spawn((
                Button,
                NavButton::Next,
                part(next_id(), next_hint),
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
    speed: f32,
    label: &str,
    target: MenuTarget,
    font: Option<&Handle<Font>>,
) {
    let (bg, border, text_color) = ui_theme::button_colors(ui_theme::ButtonKind::Ghost, true);
    parent
        .spawn((
            CameraRotateBtn { speed },
            Button,
            target,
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
    hand: MenuHand<'w, 's>,
    pointer: Option<Res<'w, MenuPointer>>,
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
    choices: Query<(&Interaction, &game_mode::Choice), Changed<Interaction>>,
    faction_cards: Query<(&Interaction, &allegiance::FactionButton), Changed<Interaction>>,
    origin_tiles: Query<(&Interaction, &origin::OriginTileButton), Changed<Interaction>>,
    style_tiles: Query<(&Interaction, &origin::StyleTileButton), Changed<Interaction>>,
    mut cam: ShellCameraParams,
    mut roots: Query<&mut Visibility, With<CcsRoot>>,
    mut menus: FrameMenus,
) {
    // They are read in every frame, so that none acts later.
    let presses = menus.presses(ids::CHARACTER_CREATOR);
    // The opening crawl covers the creator, and the new character already
    // exists. Escape and Enter are not for the creator then.
    if !ccs::active() || ccs::crawling() {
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
    game_mode::handle_choices(choices);
    allegiance::handle_allegiance_clicks(&time, &mut ui_state, faction_cards);
    origin::handle_origin_clicks(origin_tiles, style_tiles);

    let show_character = ccs::show_character();
    let zoomed = ccs::zoomed();
    // A long frame must not turn the character far at once.
    let seconds = time.delta_secs().min(0.1);
    if show_character {
        for (inter, btn) in &cam.rotate_q {
            if *inter == Interaction::Pressed {
                ccs::push_action(CcsAction::Rotate(btn.speed * seconds));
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

        let cursor = cam.hand.cursor_physical();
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

        if cam.hand.just_pressed(MouseButton::Left) && over_viewport {
            ui_state.dragging_viewport = true;
            ui_state.last_cursor_x = cursor.map(|p| p.x);
        }
        if ui_state.dragging_viewport {
            if cam.hand.pressed(MouseButton::Left) {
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

        let notches = cam.hand.scroll().delta.y;
        if notches != 0.0 && over_viewport {
            zoom_to(notches > 0.0);
        }

        // The right stick belongs to the free pointer while that is on.
        let free = cam.pointer.as_deref().is_some_and(|p| p.free().is_some());
        if !free && menus.focused(ids::CHARACTER_CREATOR).is_some() {
            match stick_asks(cam.hand.stick(), seconds) {
                StickAsks::Turn(by) => ccs::push_action(CcsAction::Rotate(by)),
                StickAsks::Zoom(zoom_in) => zoom_to(zoom_in),
                StickAsks::Nothing => {}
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

    for press in presses {
        let leaves = matches!(press.act, MenuAct::TargetCancel | MenuAct::LeaveText);
        if leaves && ui_state.name_focused {
            ui_state.name_focused = false;
        } else if let Some(action) = pad_action(press.act, ccs::step()) {
            crate::ui_sound::request("play_gui_interface_characterselect_progress");
            ccs::push_action(action);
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
