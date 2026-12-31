//! Embedded Bevy drag-and-drop menubar customizer for the Preferences window.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use flash_hud::menubar::{MenubarCategory, MenubarConfig, find_item};

use super::preferences_ui::PREFERENCES_ID;
use super::ui_theme::{self, ButtonKind};
use super::window_frame::FrameMenus;
use crate::menu_focus::{MenuHand, MenuTarget, TargetId};

#[derive(Resource)]
pub struct MenubarState {
    pub config: MenubarConfig,
    pub dragging: Option<String>,
    pub dirty: bool,
    pub ghost: Option<Entity>,
    pub applied_once: bool,
}

impl Default for MenubarState {
    fn default() -> Self {
        Self {
            config: load_menubar(),
            dragging: None,
            dirty: false,
            ghost: None,
            applied_once: false,
        }
    }
}

/// Pushes the saved menubar layout to the Flash HUD once the HUD is shown.
pub(crate) fn sync_startup(overlay: &mut super::Overlay, state: &mut MenubarState) {
    if overlay.shown && !state.applied_once {
        overlay.thread.set_menubar(state.config.clone());
        state.applied_once = true;
    }
}

#[derive(Component)]
pub struct MenubarDragGhost;

#[derive(Component)]
pub struct CategoryColumn(pub MenubarCategory);

#[derive(Component)]
pub struct CategoryToggle(pub MenubarCategory);

#[derive(Component)]
pub struct ItemRow {
    pub id: String,
    pub category: Option<MenubarCategory>,
    pub index: Option<usize>,
}

#[derive(Component)]
pub struct ItemHideBtn(pub String);

#[derive(Component)]
pub struct ResetBtn;

/// A part of the page for the menu focus. `list` is the column it is in.
fn target(id: TargetId, list: &str) -> MenuTarget {
    MenuTarget::new(PREFERENCES_ID, id).in_list(&format!("menubar/{list}"))
}

/// An icon can be carried. X hides one that is in a column. The small "x" on
/// it is therefore no target of its own.
fn item_target(id: &str, category: Option<MenubarCategory>) -> MenuTarget {
    let list = category.map_or("hidden", MenubarCategory::key);
    let target = target(TargetId::of("item", id), list).no_click().drag();
    if category.is_some() {
        target.second("Hide")
    } else {
        target
    }
}

/// URL for the OpenHero GitHub issue reporter opened from the Testing page.
pub const ISSUE_REPORTER_URL: &str = "https://github.com/Thisguyherenow/OpenHero/issues/new";

fn menubar_path() -> Option<std::path::PathBuf> {
    Some(input::settings_dir()?.join("menubar.txt"))
}

pub fn load_menubar() -> MenubarConfig {
    menubar_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| MenubarConfig::from_text(&s))
        .unwrap_or_default()
}

pub fn save_menubar(cfg: &MenubarConfig) {
    if let Some(path) = menubar_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, cfg.to_text());
    }
}

/// Opens the OpenHero GitHub issue reporter page in the system web browser.
pub(crate) fn open_issue_reporter() {
    #[cfg(target_os = "linux")]
    let result = std::process::Command::new("xdg-open")
        .arg(ISSUE_REPORTER_URL)
        .spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open")
        .arg(ISSUE_REPORTER_URL)
        .spawn();
    #[cfg(target_os = "windows")]
    let result = std::process::Command::new("cmd")
        .args(["/C", "start", "", ISSUE_REPORTER_URL])
        .spawn();
    if let Err(err) = result {
        warn!("could not open issue reporter {ISSUE_REPORTER_URL}: {err}");
    }
}

/// Builds the Menubar Customizer as normal page content inside Preferences.
pub(crate) fn build_embedded_page(
    parent: &mut ChildSpawnerCommands,
    cfg: &MenubarConfig,
    font: Option<&Handle<Font>>,
    scale: f32,
) {
    let s = scale.clamp(0.35, 2.0);
    let px = |v: f32| Val::Px(v * s);
    let tf = |size: f32| ui_theme::text_font(font, size * s);
    let gold = ui_theme::TEXT_HEADER_GOLD;
    let light = ui_theme::TEXT_PRIMARY;
    let dim = ui_theme::TEXT_MUTED;

    // Header row
    parent
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(8.0),
            width: Val::Percent(100.0),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|hdr| {
            hdr.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(2.0),
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                ..default()
            })
            .with_children(|title| {
                title.spawn((
                    Text::new("MENUBAR CUSTOMIZER"),
                    tf(12.5),
                    TextColor(ui_theme::TEXT_HEADER_CYAN),
                ));
                title.spawn((
                    Text::new("Drag items between columns, or click a column header to toggle it."),
                    tf(11.0),
                    TextColor(dim),
                ));
            });
            let (r_bg, r_border, r_text) = ui_theme::button_colors(ButtonKind::Secondary, true);
            hdr.spawn((
                ResetBtn,
                Button,
                target("menubar_reset".into(), "top").click("Reset the menu bar"),
                Node {
                    padding: UiRect::axes(px(9.0), px(4.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    flex_shrink: 0.0,
                    ..default()
                },
                BackgroundColor(r_bg),
                ui_theme::button_gradient(ButtonKind::Secondary),
                BorderColor::all(r_border),
            ))
            .with_children(|btn| {
                btn.spawn((Text::new("Reset Defaults"), tf(11.0), TextColor(r_text)));
            });
        });

    parent.spawn(ui_theme::accent_divider_node(ui_theme::TEXT_HEADER_CYAN));

    // 6 category columns in a 2-row x 3-column CSS grid
    parent
        .spawn(Node {
            display: Display::Grid,
            grid_template_columns: RepeatedGridTrack::flex(3, 1.0),
            column_gap: px(8.0),
            row_gap: px(8.0),
            width: Val::Percent(100.0),
            min_width: Val::Px(0.0),
            align_items: AlignItems::Stretch,
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|cols| {
            for cat in MenubarCategory::ALL {
                let enabled = cfg.is_enabled(cat.key());
                let mut col_entity = cols.spawn((
                    CategoryColumn(cat),
                    Interaction::None,
                    Node {
                        flex_direction: FlexDirection::Column,
                        width: Val::Percent(100.0),
                        min_width: Val::Px(0.0),
                        min_height: px(110.0),
                        padding: UiRect::all(px(6.0)),
                        row_gap: px(3.0),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    BackgroundColor(if enabled {
                        ui_theme::CARD_BG
                    } else {
                        Color::srgba(0.025, 0.045, 0.078, 0.78)
                    }),
                    BorderColor::all(if enabled {
                        ui_theme::BORDER_PANEL
                    } else {
                        ui_theme::BORDER_SUBTLE
                    }),
                ));
                if enabled {
                    col_entity.insert((ui_theme::card_gradient(), ui_theme::card_shadow()));
                }
                col_entity.with_children(|col| {
                    // Category toggle header
                    let (t_bg, t_border, _) = ui_theme::pill_colors(enabled);
                    let header = target(TargetId::of("category", cat.key()), cat.key());
                    let header = header.click(if enabled { "Turn off" } else { "Turn on" });
                    let mut toggle = col.spawn((
                        CategoryToggle(cat),
                        Button,
                        header,
                        Node {
                            width: Val::Percent(100.0),
                            padding: UiRect::axes(px(6.0), px(3.5)),
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        BackgroundColor(if enabled {
                            t_bg
                        } else {
                            Color::srgba(0.14, 0.06, 0.07, 0.85)
                        }),
                        BorderColor::all(if enabled {
                            t_border
                        } else {
                            ui_theme::BORDER_DANGER
                        }),
                    ));
                    if enabled {
                        toggle.insert((
                            ui_theme::pill_active_gradient(),
                            ui_theme::active_pill_shadow(),
                        ));
                    } else {
                        toggle.insert(ui_theme::card_header_gradient(ui_theme::BORDER_DANGER));
                    }
                    toggle.with_children(|hdr| {
                        hdr.spawn((
                            Text::new(cat.display_name()),
                            tf(11.5),
                            TextColor(if enabled { gold } else { dim }),
                        ));
                        hdr.spawn((
                            Text::new(if enabled { "ON" } else { "OFF" }),
                            tf(10.5),
                            TextColor(if enabled {
                                ui_theme::TEXT_SUCCESS
                            } else {
                                ui_theme::TEXT_DANGER
                            }),
                        ));
                    });

                    // Items in this category
                    for (idx, id) in cfg.category_items(cat.key()).iter().enumerate() {
                        let Some(def) = find_item(id) else {
                            continue;
                        };
                        let (x_bg, x_border, x_text) =
                            ui_theme::button_colors(ButtonKind::Danger, true);
                        col.spawn((
                            ItemRow {
                                id: def.id.to_string(),
                                category: Some(cat),
                                index: Some(idx),
                            },
                            Button,
                            item_target(&def.id, Some(cat)),
                            Node {
                                width: Val::Percent(100.0),
                                flex_direction: FlexDirection::Row,
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                column_gap: px(4.0),
                                min_width: Val::Px(0.0),
                                padding: UiRect::axes(px(5.0), px(2.5)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                                flex_shrink: 0.0,
                                ..default()
                            },
                            BackgroundColor(if def.is_custom {
                                Color::srgba(0.06, 0.16, 0.12, 0.92)
                            } else {
                                ui_theme::ROW_BG
                            }),
                            BorderColor::all(ui_theme::BORDER_SUBTLE),
                        ))
                        .with_children(|row| {
                            row.spawn((
                                Text::new(def.label),
                                tf(11.0),
                                TextColor(if def.is_custom {
                                    ui_theme::TEXT_SUCCESS
                                } else {
                                    light
                                }),
                            ));
                            row.spawn((
                                ItemHideBtn(def.id.to_string()),
                                Button,
                                Node {
                                    padding: UiRect::axes(px(4.0), px(1.0)),
                                    border: UiRect::all(Val::Px(1.0)),
                                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                                    flex_shrink: 0.0,
                                    ..default()
                                },
                                BackgroundColor(x_bg),
                                BorderColor::all(x_border),
                            ))
                            .with_children(|xb| {
                                xb.spawn((Text::new("x"), tf(10.0), TextColor(x_text)));
                            });
                        });
                    }
                });
            }
        });

    // Hidden / unplaced items tray
    let hidden = cfg.unplaced_items();
    parent
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(5.0),
                padding: UiRect::all(px(6.0)),
                width: Val::Percent(100.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(ui_theme::CARD_BG),
            ui_theme::card_gradient(),
            BorderColor::all(ui_theme::BORDER_SUBTLE),
        ))
        .with_children(|tray| {
            tray.spawn((
                Text::new(if hidden.is_empty() {
                    "Hidden items: (none)"
                } else {
                    "Hidden items (drag to a column):"
                }),
                tf(11.0),
                TextColor(dim),
            ));
            if !hidden.is_empty() {
                tray.spawn(Node {
                    display: Display::Grid,
                    grid_template_columns: RepeatedGridTrack::flex(4, 1.0),
                    column_gap: px(6.0),
                    row_gap: px(4.0),
                    width: Val::Percent(100.0),
                    flex_shrink: 0.0,
                    ..default()
                })
                .with_children(|grid| {
                    for def in hidden {
                        grid.spawn((
                            ItemRow {
                                id: def.id.to_string(),
                                category: None,
                                index: None,
                            },
                            Button,
                            item_target(&def.id, None),
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::axes(px(6.0), px(3.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                flex_shrink: 0.0,
                                ..default()
                            },
                            BackgroundColor(ui_theme::PILL_BG),
                            BorderColor::all(ui_theme::BORDER_PANEL),
                        ))
                        .with_children(|chip| {
                            chip.spawn((Text::new(def.label), tf(11.0), TextColor(light)));
                        });
                    }
                });
            }
        });
}

fn ensure_ghost(commands: &mut Commands, state: &mut MenubarState) -> Entity {
    *state.ghost.get_or_insert_with(|| {
        commands
            .spawn((
                MenubarDragGhost,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    ..default()
                },
                BackgroundColor(ui_theme::PILL_ACTIVE_BG),
                ui_theme::pill_active_gradient(),
                BorderColor::all(ui_theme::BORDER_GOLD),
                ui_theme::active_pill_shadow(),
                GlobalZIndex(35),
                Visibility::Hidden,
            ))
            .id()
    })
}

/// Clears any active menubar drag state and hides the floating drag ghost.
pub(crate) fn clear_drag<F: bevy::ecs::query::QueryFilter>(
    state: &mut MenubarState,
    ghost_q: &mut Query<(&mut Node, &mut Visibility), F>,
) {
    state.dragging = None;
    if let Some(entity) = state.ghost
        && let Ok((_, mut vis)) = ghost_q.get_mut(entity)
        && *vis != Visibility::Hidden
    {
        *vis = Visibility::Hidden;
    }
}

/// Processes clicks, drag-and-drop, and reset actions for the embedded Menubar
/// Customizer page. Returns `true` when `state.config` changed and the page
/// should be rebuilt.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_embedded<F: bevy::ecs::query::QueryFilter>(
    commands: &mut Commands,
    state: &mut MenubarState,
    hand: &MenuHand,
    menus: &FrameMenus,
    windows: &Query<&Window, With<PrimaryWindow>>,
    ghost_q: &mut Query<(&mut Node, &mut Visibility), F>,
    toggles: &Query<(Ref<Interaction>, &CategoryToggle)>,
    hide_btns: &Query<(&Interaction, &ItemHideBtn), Changed<Interaction>>,
    resets: &Query<&Interaction, (With<ResetBtn>, Changed<Interaction>)>,
    rows: &Query<(&Interaction, &ItemRow)>,
    cols: &Query<(&Interaction, &CategoryColumn)>,
    font: Option<&Handle<Font>>,
    scale: f32,
) -> bool {
    let mut changed = false;

    for (inter, toggle) in toggles {
        if inter.is_changed() && *inter == Interaction::Pressed {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            let next = !state.config.is_enabled(toggle.0.key());
            state.config.set_enabled(toggle.0.key(), next);
            changed = true;
        }
    }

    for (inter, hide) in hide_btns {
        if *inter == Interaction::Pressed {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            state.config.hide_item(&hide.0);
            state.dragging = None;
            changed = true;
        }
    }

    for inter in resets {
        if *inter == Interaction::Pressed {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            state.config = MenubarConfig::default();
            state.dragging = None;
            changed = true;
        }
    }

    // X on a gamepad. The right mouse button does nothing here.
    if menus.is_pad() && hand.just_pressed(MouseButton::Right) && !changed {
        let under = rows
            .iter()
            .find(|(inter, row)| **inter != Interaction::None && row.category.is_some());
        if let Some((_, row)) = under {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            state.config.hide_item(&row.id);
            state.dragging = None;
            changed = true;
        }
    }

    if menus.was_cancelled() {
        state.dragging = None;
    }

    if hand.just_pressed(MouseButton::Left) && !changed {
        for (inter, row) in rows {
            if *inter == Interaction::Pressed {
                state.dragging = Some(row.id.clone());
                break;
            }
        }
    }

    if hand.just_released(MouseButton::Left)
        && let Some(dragged_id) = state.dragging.take()
    {
        let mut dropped = false;
        for (inter, row) in rows {
            if *inter != Interaction::None
                && let Some(cat) = row.category
                && row.id != dragged_id
            {
                state.config.move_item(&dragged_id, cat.key(), row.index);
                dropped = true;
                changed = true;
                break;
            }
        }
        // The mouse is over the column behind the header too. A gamepad is only
        // on the header.
        if !dropped
            && menus.is_pad()
            && let Some((_, header)) = toggles.iter().find(|(i, _)| **i != Interaction::None)
        {
            state.config.move_item(&dragged_id, header.0.key(), None);
            dropped = true;
            changed = true;
        }
        if !dropped {
            for (inter, col) in cols {
                if *inter != Interaction::None {
                    state.config.move_item(&dragged_id, col.0.key(), None);
                    changed = true;
                    break;
                }
            }
        }
    }

    if let Some(id) = state.dragging.clone() {
        let ghost_entity = ensure_ghost(commands, state);
        if let Ok(win) = windows.single()
            && let Some(pos) = hand.cursor_logical()
            && let Ok((mut g_node, mut g_vis)) = ghost_q.get_mut(ghost_entity)
        {
            g_node.left = Val::Percent((pos.x + 12.0) / win.width().max(1.0) * 100.0);
            g_node.top = Val::Percent((pos.y + 8.0) / win.height().max(1.0) * 100.0);
            if *g_vis == Visibility::Hidden {
                *g_vis = Visibility::Visible;
                let label = find_item(&id).map_or_else(|| id.clone(), |d| d.label);
                let tf = ui_theme::text_font(font, 12.0 * scale.clamp(0.35, 1.5));
                commands.entity(ghost_entity).despawn_children();
                commands.entity(ghost_entity).with_children(|p| {
                    p.spawn((Text::new(label), tf, TextColor(ui_theme::TEXT_HEADER_GOLD)));
                });
            }
        }
    } else if let Some(ghost_entity) = state.ghost
        && let Ok((_, mut g_vis)) = ghost_q.get_mut(ghost_entity)
        && *g_vis != Visibility::Hidden
    {
        *g_vis = Visibility::Hidden;
    }

    if changed {
        state.dirty = true;
        save_menubar(&state.config);
    }

    changed
}
