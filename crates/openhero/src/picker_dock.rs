//! Docked Bevy UI for the map-selection (`Picker`) and NPC-spawner
//! (`EnemyPicker`) testing menus inside custom Flash `DockedPanel` shells.

use std::hash::{Hash, Hasher};

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::flash::window_frame::RustWindowFrames;
use crate::flash::{GameUiFont, Overlay, docks, ui_theme};
use crate::{Game, area_stream, spawner};

pub(crate) const TRAVEL_ID: &str = "openhero_travel";
pub(crate) const SPAWNER_ID: &str = "openhero_spawner";

pub(crate) const TRAVEL_SHELL_SIZE: [f32; 2] = [860.0, 620.0];
pub(crate) const SPAWNER_SHELL_SIZE: [f32; 2] = [920.0, 680.0];

#[derive(Component)]
pub(crate) struct TravelDockRoot;

#[derive(Component)]
pub(crate) struct SpawnerDockRoot;

#[derive(Default)]
struct DockSlot {
    root: Option<Entity>,
    fingerprint: u64,
    was_res_open: bool,
    was_win_open: bool,
}

#[derive(Resource, Default)]
pub(crate) struct PickerDockState {
    travel: DockSlot,
    spawner: DockSlot,
}

fn ensure_registered(overlay: &mut Overlay) {
    for id in [TRAVEL_ID, SPAWNER_ID] {
        overlay.windows.register_rust_frame(id, true, true);
    }
}

fn sync_window_pair(
    slot: &mut DockSlot,
    overlay: &mut Overlay,
    rust_frames: &mut RustWindowFrames,
    stage: Vec2,
    menu_id: &str,
    res_open: bool,
) -> (bool, bool) {
    ensure_registered(overlay);
    let win_open = overlay.windows.is_open(menu_id);
    let mut close_res = false;
    let mut open_res = false;

    if !slot.was_res_open && res_open {
        if !win_open {
            overlay.windows.toggle(menu_id, &overlay.thread);
            rust_frames.open(menu_id, stage);
        }
    } else if slot.was_res_open && !res_open {
        if win_open {
            overlay.windows.set_open(menu_id, false);
            rust_frames.close(menu_id);
        }
    } else if slot.was_win_open && !win_open && res_open {
        close_res = true;
    } else if !slot.was_win_open && win_open && !res_open {
        open_res = true;
    }

    let now_res_open = res_open && !close_res;
    slot.was_res_open = now_res_open;
    slot.was_win_open = overlay.windows.is_open(menu_id);
    (close_res, open_res)
}

fn list_fingerprint(
    title: &str,
    filter: &str,
    count_label: &str,
    rows: &[String],
    hint: &str,
    has_font: bool,
    scale: f32,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    title.hash(&mut h);
    filter.hash(&mut h);
    count_label.hash(&mut h);
    rows.hash(&mut h);
    hint.hash(&mut h);
    has_font.hash(&mut h);
    ((scale * 200.0).round() as i32).hash(&mut h);
    h.finish()
}

#[allow(clippy::too_many_arguments)]
fn populate_pick_list(
    commands: &mut Commands,
    root: Entity,
    title: &str,
    filter: &str,
    count_label: &str,
    rows: &[String],
    hint: &str,
    font: Option<&Handle<Font>>,
    scale: f32,
) {
    let (input_bg, input_border) = ui_theme::input_colors(!filter.is_empty());
    commands
        .entity(root)
        .despawn_children()
        .with_children(|parent| {
            // Two-tone section header + count
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    margin: UiRect::bottom(Val::Px(6.0 * scale)),
                    ..default()
                })
                .with_children(|hdr| {
                    hdr.spawn((
                        Text::new(title.to_string()),
                        ui_theme::text_font(font, 15.5 * scale),
                        TextColor(ui_theme::TEXT_HEADER_CYAN),
                    ));
                    hdr.spawn((
                        Text::new(count_label.to_string()),
                        ui_theme::text_font(font, 13.0 * scale),
                        TextColor(ui_theme::TEXT_COUNT),
                    ));
                });

            parent.spawn(ui_theme::accent_divider_node(ui_theme::TEXT_HEADER_CYAN));

            // Search / filter bar
            parent
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(Val::Px(10.0 * scale), Val::Px(6.0 * scale)),
                        margin: UiRect::axes(Val::Px(0.0), Val::Px(8.0 * scale)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: ui_theme::radius(ui_theme::RADIUS_MD * scale),
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0 * scale),
                        ..default()
                    },
                    BackgroundColor(input_bg),
                    BorderColor::all(input_border),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        Text::new("FILTER:"),
                        ui_theme::text_font(font, 12.0 * scale),
                        TextColor(ui_theme::TEXT_MUTED),
                    ));
                    bar.spawn((
                        Text::new(if filter.is_empty() {
                            "Type to filter...".to_string()
                        } else {
                            filter.to_string()
                        }),
                        ui_theme::text_font(font, 13.5 * scale),
                        TextColor(if filter.is_empty() {
                            ui_theme::TEXT_MUTED
                        } else {
                            ui_theme::TEXT_PRIMARY
                        }),
                    ));
                });

            // Elevated card list container
            parent
                .spawn((
                    Node {
                        flex_grow: 1.0,
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::all(Val::Px(6.0 * scale)),
                        row_gap: Val::Px(3.0 * scale),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: ui_theme::radius(ui_theme::RADIUS_MD * scale),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(ui_theme::CARD_BG),
                    ui_theme::card_gradient(),
                    BorderColor::all(ui_theme::BORDER_PANEL),
                    ui_theme::card_shadow(),
                ))
                .with_children(|list| {
                    for line in rows {
                        let picked = line.starts_with("> ");
                        let mut row_cmd = list.spawn((
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::axes(Val::Px(8.0 * scale), Val::Px(4.0 * scale)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: ui_theme::radius(ui_theme::RADIUS_SM * scale),
                                ..default()
                            },
                            BackgroundColor(if picked {
                                ui_theme::ROW_SELECTED_BG
                            } else {
                                ui_theme::ROW_BG
                            }),
                            BorderColor::all(if picked {
                                ui_theme::BORDER_ACCENT
                            } else {
                                Color::NONE
                            }),
                        ));
                        if picked {
                            row_cmd.insert(ui_theme::selected_row_gradient());
                        }
                        row_cmd.with_child((
                            Text::new(line.clone()),
                            ui_theme::text_font(font, 13.5 * scale),
                            TextColor(if picked {
                                ui_theme::TEXT_PRIMARY
                            } else {
                                ui_theme::TEXT_COUNT
                            }),
                        ));
                    }
                });

            let (mut div_node, div_bg) = ui_theme::divider_node();
            div_node.margin = UiRect::top(Val::Px(8.0 * scale));
            parent.spawn((div_node, div_bg));

            parent.spawn((
                Text::new(hint.to_string()),
                ui_theme::text_font(font, 12.0 * scale),
                TextColor(ui_theme::TEXT_MUTED),
                Node {
                    margin: UiRect::top(Val::Px(6.0 * scale)),
                    ..default()
                },
            ));
        });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update_docks(
    mut commands: Commands,
    mut state: ResMut<PickerDockState>,
    mut overlay: Option<ResMut<Overlay>>,
    mut game: ResMut<Game>,
    picker: Option<Res<viewer::chooser::Picker>>,
    enemy_picker: Option<Res<spawner::EnemyPicker>>,
    font: Option<Res<GameUiFont>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut rust_frames: ResMut<RustWindowFrames>,
    mut roots: Query<(Entity, &mut Node, &mut Visibility, &mut GlobalZIndex)>,
    ui_scale: Res<UiScale>,
) {
    let Some(overlay) = overlay.as_deref_mut() else {
        return;
    };
    let font_handle = font.as_deref().and_then(|f| f.0.clone());
    let stage = windows
        .single()
        .map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)))
        .unwrap_or_else(|_| Vec2::new(1920.0, 1080.0));

    // 1. Map selection (`openhero_travel`)
    let (close_travel, open_travel) = sync_window_pair(
        &mut state.travel,
        overlay,
        &mut rust_frames,
        stage,
        TRAVEL_ID,
        picker.is_some(),
    );
    if close_travel {
        commands.remove_resource::<viewer::chooser::Picker>();
        commands.remove_resource::<openhero_state::Picking>();
    } else if open_travel {
        commands.insert_resource(area_stream::OpenPickerRequest);
    }

    // 2. NPC spawner (`openhero_spawner`)
    let (close_spawner, open_spawner) = sync_window_pair(
        &mut state.spawner,
        overlay,
        &mut rust_frames,
        stage,
        SPAWNER_ID,
        enemy_picker.is_some(),
    );
    if close_spawner {
        spawner::close(&mut commands, &mut game);
    } else if open_spawner {
        commands.insert_resource(spawner::OpenRequest);
    }

    // 3. Layout & populate docked Bevy panels
    let modal_blocked = !overlay.shown || overlay.modal_open();

    // Travel dock
    let travel_rect = (!modal_blocked && !close_travel && picker.is_some())
        .then(|| docks::modern_window_dock_frac(&rust_frames, stage, TRAVEL_ID))
        .flatten();
    if let Some(frac) = travel_rect
        && let Some(p) = picker.as_deref()
    {
        let scale =
            docks::panel_content_scale(TRAVEL_ID, TRAVEL_SHELL_SIZE, stage, ui_scale.0, frac);
        let root = match state.travel.root {
            Some(e) => e,
            None => {
                let e = commands
                    .spawn((
                        TravelDockRoot,
                        GlobalZIndex(20),
                        Node {
                            position_type: PositionType::Absolute,
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(12.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(ui_theme::PANEL_BG),
                        ui_theme::panel_gradient(),
                        BorderColor::all(ui_theme::BORDER_PANEL),
                        Visibility::Hidden,
                    ))
                    .id();
                state.travel.root = Some(e);
                e
            }
        };
        if let Ok((_, mut node, mut vis, mut z)) = roots.get_mut(root) {
            node.left = Val::Percent(frac[0] * 100.0);
            node.top = Val::Percent(frac[1] * 100.0);
            node.width = Val::Percent((frac[2] - frac[0]).max(0.01) * 100.0);
            node.height = Val::Percent((frac[3] - frac[1]).max(0.01) * 100.0);
            node.padding = UiRect::all(Val::Px(12.0 * scale));
            z.set_if_neq(GlobalZIndex(rust_frames.content_z_index(TRAVEL_ID)));
            *vis = Visibility::Inherited;
        }
        let title = p.title();
        let filter = p.filter();
        let count_label = format!("{} / {}", p.len(), p.total());
        let rows = p.lines();
        let hint = p.hint();
        let fp = list_fingerprint(
            &title,
            filter,
            &count_label,
            &rows,
            hint,
            font_handle.is_some(),
            scale,
        );
        if state.travel.fingerprint != fp {
            state.travel.fingerprint = fp;
            populate_pick_list(
                &mut commands,
                root,
                &title,
                filter,
                &count_label,
                &rows,
                hint,
                font_handle.as_ref(),
                scale,
            );
        }
    } else if let Some(root) = state.travel.root
        && let Ok((_, _, mut vis, _)) = roots.get_mut(root)
    {
        *vis = Visibility::Hidden;
    }

    // Spawner dock
    let spawner_rect = (!modal_blocked && !close_spawner && enemy_picker.is_some())
        .then(|| docks::modern_window_dock_frac(&rust_frames, stage, SPAWNER_ID))
        .flatten();
    if let Some(frac) = spawner_rect
        && let Some(ep) = enemy_picker.as_deref()
    {
        let scale =
            docks::panel_content_scale(SPAWNER_ID, SPAWNER_SHELL_SIZE, stage, ui_scale.0, frac);
        let root = match state.spawner.root {
            Some(e) => e,
            None => {
                let e = commands
                    .spawn((
                        SpawnerDockRoot,
                        GlobalZIndex(20),
                        Node {
                            position_type: PositionType::Absolute,
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(12.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(ui_theme::PANEL_BG),
                        ui_theme::panel_gradient(),
                        BorderColor::all(ui_theme::BORDER_PANEL),
                        Visibility::Hidden,
                    ))
                    .id();
                state.spawner.root = Some(e);
                e
            }
        };
        if let Ok((_, mut node, mut vis, mut z)) = roots.get_mut(root) {
            node.left = Val::Percent(frac[0] * 100.0);
            node.top = Val::Percent(frac[1] * 100.0);
            node.width = Val::Percent((frac[2] - frac[0]).max(0.01) * 100.0);
            node.height = Val::Percent((frac[3] - frac[1]).max(0.01) * 100.0);
            node.padding = UiRect::all(Val::Px(12.0 * scale));
            z.set_if_neq(GlobalZIndex(rust_frames.content_z_index(SPAWNER_ID)));
            *vis = Visibility::Inherited;
        }
        let pl = spawner::pick_list(ep);
        let filter = ep.0.filter();
        let count_label = format!("{} / {}", ep.0.len(), ep.0.total());
        let fp = list_fingerprint(
            &pl.title,
            filter,
            &count_label,
            &pl.rows,
            &pl.hint,
            font_handle.is_some(),
            scale,
        );
        if state.spawner.fingerprint != fp {
            state.spawner.fingerprint = fp;
            populate_pick_list(
                &mut commands,
                root,
                &pl.title,
                filter,
                &count_label,
                &pl.rows,
                &pl.hint,
                font_handle.as_ref(),
                scale,
            );
        }
    } else if let Some(root) = state.spawner.root
        && let Ok((_, _, mut vis, _)) = roots.get_mut(root)
    {
        *vis = Visibility::Hidden;
    }
}
