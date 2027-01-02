//! Embedded Bevy drag-and-drop menubar customizer for the Preferences window.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use flash_hud::menubar::{MenubarCategory, MenubarConfig, find_item};

use super::preferences_ui::PREFERENCES_ID;
use super::retail_ui::{
    CAN_PAY, CANNOT_PAY, DISABLED, HEADING, Look, Part, RetailControl, RetailLabel, SIZE_BODY,
    SIZE_SMALL, Style, TEXT, widgets,
};
use super::ui_theme;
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
    let style = Style::new(scale.clamp(0.35, 2.0), font.cloned(), None);
    let px = |v: f32| style.px(v);
    let words = |text: &str, size: f32, colour: Color| {
        (
            Text::new(text),
            ui_theme::text_font(font, size * style.scale),
            TextColor(colour),
        )
    };
    // A custom item is green. It has a colour of its own, and the others have
    // the one of their button.
    let item_colour = |custom: bool| if custom { CAN_PAY } else { TEXT };
    // The rim and the glyph of the small button shrink with it.
    let hide_side = 18.0;
    let hide_style = Style {
        scale: style.scale * hide_side / Part::ButtonIcon.natural_size().x,
        ..style.clone()
    };

    // Header row
    parent
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: px(10.0),
            width: Val::Percent(100.0),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|hdr| {
            hdr.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(4.0),
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                ..default()
            })
            .with_children(|title| {
                widgets::heading(title, &style, Node::default(), "Menubar Customizer");
                title.spawn(words(
                    "Drag items between columns, or click a column header to toggle it.",
                    SIZE_BODY,
                    TEXT,
                ));
            });
            widgets::button(
                hdr,
                &style,
                Node {
                    height: px(25.0),
                    padding: UiRect::horizontal(px(10.0)),
                    flex_shrink: 0.0,
                    ..default()
                },
                Part::ButtonPlain,
                "Reset Defaults",
                RetailControl::default(),
            )
            .insert((
                ResetBtn,
                target("menubar_reset".into(), "top").click("Reset the menu bar"),
            ));
        });

    widgets::divider(
        parent,
        &style,
        Node {
            width: Val::Percent(100.0),
            height: px(1.0),
            flex_shrink: 0.0,
            ..default()
        },
        Part::DividerFade,
    );

    // 6 category columns in a 2-row x 3-column CSS grid
    parent
        .spawn(Node {
            display: Display::Grid,
            grid_template_columns: RepeatedGridTrack::flex(3, 1.0),
            column_gap: px(10.0),
            row_gap: px(10.0),
            width: Val::Percent(100.0),
            min_width: Val::Px(0.0),
            align_items: AlignItems::Stretch,
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|cols| {
            for cat in MenubarCategory::ALL {
                let enabled = cfg.is_enabled(cat.key());
                let column = Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    min_width: Val::Px(0.0),
                    min_height: px(130.0),
                    padding: UiRect::all(px(10.0)),
                    row_gap: px(4.0),
                    flex_shrink: 0.0,
                    ..default()
                };
                let mut column =
                    widgets::panel(cols, &style, column, Part::ContentFrame, Look::Normal);
                column.insert((CategoryColumn(cat), Interaction::None));
                column.with_children(|col| {
                    // Category toggle header. A category that is on looks like
                    // the chosen row of a list.
                    let header = target(TargetId::of("category", cat.key()), cat.key());
                    let header = header.click(if enabled { "Turn off" } else { "Turn on" });
                    widgets::list_row(
                        col,
                        &style,
                        Node {
                            width: Val::Percent(100.0),
                            height: px(28.0),
                            justify_content: JustifyContent::SpaceBetween,
                            flex_shrink: 0.0,
                            ..default()
                        },
                        Part::ListRow,
                        "",
                        RetailControl::selected(enabled),
                    )
                    .insert((CategoryToggle(cat), header))
                    .with_children(|hdr| {
                        let colour = if enabled { HEADING } else { TEXT };
                        hdr.spawn((words(cat.display_name(), SIZE_BODY, colour), RetailLabel));
                        let (text, colour) = if enabled {
                            ("ON", CAN_PAY)
                        } else {
                            ("OFF", CANNOT_PAY)
                        };
                        hdr.spawn(words(text, SIZE_SMALL, colour));
                    });

                    // Items in this category
                    for (idx, id) in cfg.category_items(cat.key()).iter().enumerate() {
                        let Some(def) = find_item(id) else {
                            continue;
                        };
                        let mut row = widgets::button(
                            col,
                            &style,
                            Node {
                                width: Val::Percent(100.0),
                                min_width: Val::Px(0.0),
                                min_height: px(24.0),
                                flex_direction: FlexDirection::Row,
                                justify_content: JustifyContent::SpaceBetween,
                                column_gap: px(4.0),
                                padding: UiRect {
                                    left: px(8.0),
                                    top: px(2.0),
                                    right: px(4.0),
                                    bottom: px(2.0),
                                },
                                flex_shrink: 0.0,
                                ..default()
                            },
                            Part::ButtonPlain,
                            "",
                            RetailControl::default(),
                        );
                        row.insert((
                            ItemRow {
                                id: def.id.to_string(),
                                category: Some(cat),
                                index: Some(idx),
                            },
                            item_target(&def.id, Some(cat)),
                        ));
                        row.with_children(|row| {
                            row.spawn((
                                words(&def.label, SIZE_BODY, item_colour(def.is_custom)),
                                Node {
                                    flex_grow: 1.0,
                                    flex_basis: Val::Px(0.0),
                                    min_width: Val::Px(0.0),
                                    ..default()
                                },
                            ));
                            widgets::icon_button(
                                row,
                                &hide_style,
                                Node {
                                    width: px(hide_side),
                                    height: px(hide_side),
                                    flex_shrink: 0.0,
                                    ..default()
                                },
                                "x",
                                RetailControl::default(),
                            )
                            .insert(ItemHideBtn(def.id.to_string()));
                        });
                    }
                });
            }
        });

    // Hidden / unplaced items tray
    let hidden = cfg.unplaced_items();
    widgets::panel(
        parent,
        &style,
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(10.0),
            padding: UiRect::all(px(10.0)),
            width: Val::Percent(100.0),
            flex_shrink: 0.0,
            ..default()
        },
        Part::ContentFrame,
        Look::Normal,
    )
    .with_children(|tray| {
        tray.spawn(words(
            if hidden.is_empty() {
                "Hidden items: (none)"
            } else {
                "Hidden items (drag to a column):"
            },
            SIZE_BODY,
            if hidden.is_empty() { DISABLED } else { TEXT },
        ));
        if !hidden.is_empty() {
            tray.spawn(Node {
                display: Display::Grid,
                grid_template_columns: RepeatedGridTrack::flex(4, 1.0),
                column_gap: px(10.0),
                row_gap: px(10.0),
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|grid| {
                for def in hidden {
                    widgets::button(
                        grid,
                        &style,
                        Node {
                            width: Val::Percent(100.0),
                            min_width: Val::Px(0.0),
                            min_height: px(24.0),
                            padding: UiRect::axes(px(6.0), px(3.0)),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        Part::ButtonPlain,
                        "",
                        RetailControl::default(),
                    )
                    .insert((
                        ItemRow {
                            id: def.id.to_string(),
                            category: None,
                            index: None,
                        },
                        item_target(&def.id, None),
                    ))
                    .with_child(words(
                        &def.label,
                        SIZE_SMALL,
                        item_colour(def.is_custom),
                    ));
                }
            });
        }
    });
}

/// The item under the mouse while it is dragged. It looks like a chosen button.
fn ensure_ghost(commands: &mut Commands, state: &mut MenubarState) -> Entity {
    *state.ghost.get_or_insert_with(|| {
        commands
            .spawn((
                MenubarDragGhost,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
                    ..default()
                },
                RetailControl::selected(true),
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
                let style = Style::new(scale.clamp(0.35, 2.0), font.cloned(), None);
                let tf = ui_theme::text_font(font, SIZE_BODY * style.scale);
                // The window can have another size than at the last drag.
                commands.entity(ghost_entity).insert((
                    style.part(Part::ButtonPlain),
                    BackgroundColor(ui_theme::PILL_ACTIVE_BG),
                ));
                commands.entity(ghost_entity).despawn_children();
                commands.entity(ghost_entity).with_children(|p| {
                    p.spawn((Text::new(label), tf, TextColor(HEADING)));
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
