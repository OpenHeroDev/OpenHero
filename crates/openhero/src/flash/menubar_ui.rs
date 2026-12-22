//! Docked Bevy drag-and-drop menubar customizer overlaid on `PreferencesWindow`.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use flash_hud::menubar::{MenubarCategory, MenubarConfig, find_item};

#[derive(Resource)]
pub struct MenubarState {
    pub config: MenubarConfig,
    pub dragging: Option<String>,
    pub dirty: bool,
    pub applied_once: bool,
    pub last_scale: f32,
}

impl Default for MenubarState {
    fn default() -> Self {
        Self {
            config: load_menubar(),
            dragging: None,
            dirty: false,
            applied_once: false,
            last_scale: 0.0,
        }
    }
}

#[derive(Component)]
pub struct MenubarDockRoot;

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

/// URL for the OpenHero GitHub issue reporter opened from the Testing page.
pub const ISSUE_REPORTER_URL: &str = "https://github.com/Thisguyherenow/OpenHero/issues/new";

#[derive(Component)]
pub struct IssueReportBtn;

#[derive(Component)]
pub struct IssueReportLabel;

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

pub fn setup_dock(commands: &mut Commands) {
    commands.spawn((
        MenubarDockRoot,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Px(0.0),
            height: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(10.0)),
            row_gap: Val::Px(8.0),
            border: UiRect::all(Val::Px(1.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(Color::srgba(0.04, 0.07, 0.11, 0.96)),
        BorderColor::all(Color::srgba(0.75, 0.62, 0.25, 0.6)),
        GlobalZIndex(20),
        Visibility::Hidden,
    ));

    commands.spawn((
        MenubarDragGhost,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.14, 0.22, 0.34, 0.95)),
        BorderColor::all(Color::srgba(0.95, 0.80, 0.35, 0.9)),
        GlobalZIndex(30),
        Visibility::Hidden,
    ));

    commands
        .spawn((
            IssueReportBtn,
            Button,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(0.0),
                height: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgba(0.06, 0.11, 0.17, 0.96)),
            BorderColor::all(Color::srgba(0.75, 0.62, 0.25, 0.75)),
            GlobalZIndex(20),
            Visibility::Hidden,
        ))
        .with_children(|btn| {
            btn.spawn((
                IssueReportLabel,
                Text::new("Report Issue on GitHub"),
                TextFont::from_font_size(13.0),
                TextColor(Color::srgb(0.95, 0.80, 0.35)),
            ));
        });
}

pub fn rebuild_dock_ui(
    commands: &mut Commands,
    root: Entity,
    cfg: &MenubarConfig,
    font: Option<Handle<Font>>,
    scale: f32,
) {
    let s = scale.clamp(0.35, 1.5);
    let px = |v: f32| Val::Px(v * s);
    let text_font = |size: f32| match &font {
        Some(f) => TextFont {
            font: f.clone().into(),
            font_size: FontSize::Px(size * s),
            ..default()
        },
        None => TextFont::from_font_size(size * s),
    };
    let gold = Color::srgb(0.95, 0.80, 0.35);
    let light = Color::srgb(0.90, 0.94, 0.98);
    let dim = Color::srgb(0.55, 0.62, 0.70);

    commands.entity(root).despawn_children();
    commands.entity(root).with_children(|parent| {
        // Header row
        parent
            .spawn(Node {
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                width: Val::Percent(100.0),
                ..default()
            })
            .with_children(|hdr| {
                hdr.spawn((
                    Text::new(
                        "MENUBAR CUSTOMIZER  (drag items between icons, click icon to toggle)",
                    ),
                    text_font(14.0),
                    TextColor(gold),
                ));
                hdr.spawn((
                    ResetBtn,
                    Button,
                    Node {
                        padding: UiRect::axes(px(10.0), px(4.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.12, 0.16, 0.22, 0.95)),
                    BorderColor::all(Color::srgba(0.75, 0.62, 0.25, 0.6)),
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("Reset Defaults"),
                        text_font(12.0),
                        TextColor(light),
                    ));
                });
            });

        // 6 category columns
        parent
            .spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: px(6.0),
                width: Val::Percent(100.0),
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_grow: 1.0,
                flex_shrink: 1.0,
                overflow: Overflow::clip(),
                ..default()
            })
            .with_children(|cols| {
                for cat in MenubarCategory::ALL {
                    let enabled = cfg.is_enabled(cat.key());
                    let col_bg = if enabled {
                        Color::srgba(0.07, 0.11, 0.17, 0.92)
                    } else {
                        Color::srgba(0.05, 0.06, 0.09, 0.75)
                    };
                    cols.spawn((
                        CategoryColumn(cat),
                        Interaction::None,
                        Node {
                            flex_direction: FlexDirection::Column,
                            flex_grow: 1.0,
                            flex_shrink: 1.0,
                            flex_basis: Val::Px(0.0),
                            min_width: Val::Px(0.0),
                            min_height: Val::Px(0.0),
                            padding: UiRect::all(px(5.0)),
                            row_gap: px(3.0),
                            border: UiRect::all(Val::Px(1.0)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(col_bg),
                        BorderColor::all(if enabled {
                            Color::srgba(0.45, 0.58, 0.75, 0.45)
                        } else {
                            Color::srgba(0.30, 0.32, 0.36, 0.35)
                        }),
                    ))
                    .with_children(|col| {
                        // Category toggle header
                        col.spawn((
                            CategoryToggle(cat),
                            Button,
                            Node {
                                padding: UiRect::axes(px(6.0), px(4.0)),
                                justify_content: JustifyContent::SpaceBetween,
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(if enabled {
                                Color::srgba(0.14, 0.24, 0.36, 0.95)
                            } else {
                                Color::srgba(0.18, 0.10, 0.10, 0.85)
                            }),
                            BorderColor::all(Color::srgba(0.75, 0.62, 0.25, 0.5)),
                        ))
                        .with_children(|hdr| {
                            hdr.spawn((
                                Text::new(cat.display_name()),
                                text_font(13.0),
                                TextColor(if enabled { gold } else { dim }),
                            ));
                            hdr.spawn((
                                Text::new(if enabled { "ON" } else { "OFF" }),
                                text_font(12.0),
                                TextColor(if enabled {
                                    Color::srgb(0.45, 0.90, 0.55)
                                } else {
                                    Color::srgb(0.90, 0.45, 0.45)
                                }),
                            ));
                        });

                        // Items in this category
                        for (idx, id) in cfg.category_items(cat.key()).iter().enumerate() {
                            let Some(def) = find_item(id) else {
                                continue;
                            };
                            col.spawn((
                                ItemRow {
                                    id: def.id.to_string(),
                                    category: Some(cat),
                                    index: Some(idx),
                                },
                                Button,
                                Node {
                                    flex_direction: FlexDirection::Row,
                                    justify_content: JustifyContent::SpaceBetween,
                                    align_items: AlignItems::Center,
                                    min_width: Val::Px(0.0),
                                    padding: UiRect::axes(px(5.0), px(2.0)),
                                    border: UiRect::all(Val::Px(1.0)),
                                    overflow: Overflow::clip(),
                                    ..default()
                                },
                                BackgroundColor(if def.is_custom {
                                    Color::srgba(0.14, 0.20, 0.14, 0.92)
                                } else {
                                    Color::srgba(0.10, 0.15, 0.22, 0.92)
                                }),
                                BorderColor::all(Color::srgba(0.35, 0.48, 0.65, 0.4)),
                            ))
                            .with_children(|row| {
                                row.spawn((
                                    Text::new(def.label),
                                    text_font(12.0),
                                    TextColor(if def.is_custom {
                                        Color::srgb(0.65, 0.95, 0.65)
                                    } else {
                                        light
                                    }),
                                ));
                                row.spawn((
                                    ItemHideBtn(def.id.to_string()),
                                    Button,
                                    Node {
                                        padding: UiRect::axes(px(4.0), px(1.0)),
                                        ..default()
                                    },
                                    BackgroundColor(Color::srgba(0.25, 0.10, 0.10, 0.8)),
                                ))
                                .with_children(|xb| {
                                    xb.spawn((Text::new("x"), text_font(11.0), TextColor(dim)));
                                });
                            });
                        }
                    });
                }
            });

        // Hidden / unplaced items tray
        let hidden = cfg.unplaced_items();
        parent
            .spawn(Node {
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::Center,
                column_gap: px(6.0),
                row_gap: px(4.0),
                padding: UiRect::all(px(6.0)),
                width: Val::Percent(100.0),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            })
            .insert((
                BackgroundColor(Color::srgba(0.05, 0.08, 0.12, 0.9)),
                BorderColor::all(Color::srgba(0.35, 0.45, 0.60, 0.35)),
            ))
            .with_children(|tray| {
                tray.spawn((
                    Text::new(if hidden.is_empty() {
                        "Hidden items: (none)"
                    } else {
                        "Hidden items (drag to a column):"
                    }),
                    text_font(12.0),
                    TextColor(dim),
                ));
                for def in hidden {
                    tray.spawn((
                        ItemRow {
                            id: def.id.to_string(),
                            category: None,
                            index: None,
                        },
                        Button,
                        Node {
                            padding: UiRect::axes(px(6.0), px(3.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.12, 0.15, 0.20, 0.9)),
                        BorderColor::all(Color::srgba(0.45, 0.55, 0.68, 0.4)),
                    ))
                    .with_children(|chip| {
                        chip.spawn((Text::new(def.label), text_font(12.0), TextColor(light)));
                    });
                }
            });
    });
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_dock(
    mut commands: Commands,
    state: &mut MenubarState,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut dock_q: Query<(Entity, &mut Node, &mut Visibility), With<MenubarDockRoot>>,
    mut ghost_q: Query<
        (Entity, &mut Node, &mut Visibility),
        (With<MenubarDragGhost>, Without<MenubarDockRoot>),
    >,
    toggles: Query<(&Interaction, &CategoryToggle), Changed<Interaction>>,
    hide_btns: Query<(&Interaction, &ItemHideBtn), Changed<Interaction>>,
    resets: Query<&Interaction, (With<ResetBtn>, Changed<Interaction>)>,
    rows: Query<(&Interaction, &ItemRow)>,
    cols: Query<(&Interaction, &CategoryColumn)>,
    ui_scale: f32,
    font: Option<Res<super::GameUiFont>>,
    dock_rect: Option<[f32; 4]>,
    active: bool,
    hud_size: (u32, u32),
) {
    let font_handle = font.and_then(|f| f.0.clone());
    let Ok((dock_entity, mut dock_node, mut dock_vis)) = dock_q.single_mut() else {
        return;
    };

    if !active {
        if *dock_vis != Visibility::Hidden {
            *dock_vis = Visibility::Hidden;
        }
        if let Ok((_, _, mut g_vis)) = ghost_q.single_mut()
            && *g_vis != Visibility::Hidden
        {
            *g_vis = Visibility::Hidden;
        }
        state.dragging = None;
        return;
    }

    let mut cur_scale = state.last_scale.max(0.5);
    if let Some([x0, y0, x1, y1]) = dock_rect {
        let hud_w = hud_size.0.max(1) as f32;
        let hud_h = hud_size.1.max(1) as f32;
        let inset = 4.0;
        let left = (x0 + inset).clamp(0.0, hud_w);
        let top = (y0 + inset).clamp(0.0, hud_h);
        let right = (x1 - inset).clamp(left, hud_w);
        let bottom = (y1 - inset).clamp(top, hud_h);
        let next_left = Val::Percent(left / hud_w * 100.0);
        let next_top = Val::Percent(top / hud_h * 100.0);
        let next_width = Val::Percent((right - left) / hud_w * 100.0);
        let next_height = Val::Percent((bottom - top) / hud_h * 100.0);
        if dock_node.left != next_left {
            dock_node.left = next_left;
        }
        if dock_node.top != next_top {
            dock_node.top = next_top;
        }
        if dock_node.width != next_width {
            dock_node.width = next_width;
        }
        if dock_node.height != next_height {
            dock_node.height = next_height;
        }
        let win_sf = windows.single().map(|w| w.scale_factor()).unwrap_or(1.0);
        let eff_w = (right - left) / win_sf.max(0.1) / ui_scale.max(0.1);
        cur_scale = (eff_w / 960.0).clamp(0.35, 1.5);
        let next_pad = UiRect::all(Val::Px(10.0 * cur_scale));
        let next_gap = Val::Px(8.0 * cur_scale);
        if dock_node.padding != next_pad {
            dock_node.padding = next_pad;
        }
        if dock_node.row_gap != next_gap {
            dock_node.row_gap = next_gap;
        }
        if *dock_vis == Visibility::Hidden || (cur_scale - state.last_scale).abs() > 0.02 {
            *dock_vis = Visibility::Visible;
            state.last_scale = cur_scale;
            rebuild_dock_ui(
                &mut commands,
                dock_entity,
                &state.config,
                font_handle.clone(),
                cur_scale,
            );
        }
    }

    let mut changed = false;

    for (inter, toggle) in &toggles {
        if *inter == Interaction::Pressed {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            let next = !state.config.is_enabled(toggle.0.key());
            state.config.set_enabled(toggle.0.key(), next);
            changed = true;
        }
    }

    for (inter, hide) in &hide_btns {
        if *inter == Interaction::Pressed {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            state.config.hide_item(&hide.0);
            state.dragging = None;
            changed = true;
        }
    }

    for inter in &resets {
        if *inter == Interaction::Pressed {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            state.config = MenubarConfig::default();
            state.dragging = None;
            changed = true;
        }
    }

    // Start dragging when pressing an item row (unless a hide button was pressed).
    if mouse.just_pressed(MouseButton::Left) && !changed {
        for (inter, row) in &rows {
            if *inter == Interaction::Pressed {
                state.dragging = Some(row.id.clone());
                break;
            }
        }
    }

    // Drop on mouse release.
    if mouse.just_released(MouseButton::Left)
        && let Some(dragged_id) = state.dragging.take()
    {
        let mut dropped = false;
        for (inter, row) in &rows {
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
        if !dropped {
            for (inter, col) in &cols {
                if *inter != Interaction::None {
                    state.config.move_item(&dragged_id, col.0.key(), None);
                    changed = true;
                    break;
                }
            }
        }
    }

    // Update drag ghost.
    if let Ok((ghost_entity, mut g_node, mut g_vis)) = ghost_q.single_mut() {
        if let Some(ref id) = state.dragging
            && let Ok(win) = windows.single()
            && let Some(pos) = win.cursor_position()
        {
            g_node.left = Val::Percent((pos.x + 12.0) / win.width().max(1.0) * 100.0);
            g_node.top = Val::Percent((pos.y + 8.0) / win.height().max(1.0) * 100.0);
            if *g_vis == Visibility::Hidden {
                *g_vis = Visibility::Visible;
                let label = find_item(id).map_or_else(|| id.clone(), |d| d.label);
                let tf = match &font_handle {
                    Some(f) => TextFont {
                        font: f.clone().into(),
                        font_size: FontSize::Px(12.0 * cur_scale),
                        ..default()
                    },
                    None => TextFont::from_font_size(12.0 * cur_scale),
                };
                commands.entity(ghost_entity).despawn_children();
                commands.entity(ghost_entity).with_children(|p| {
                    p.spawn((
                        Text::new(label),
                        tf,
                        TextColor(Color::srgb(0.95, 0.80, 0.35)),
                    ));
                });
            }
        } else {
            *g_vis = Visibility::Hidden;
        }
    }

    if changed {
        state.dirty = true;
        save_menubar(&state.config);
        rebuild_dock_ui(
            &mut commands,
            dock_entity,
            &state.config,
            font_handle,
            cur_scale,
        );
    }
}

/// Screen-space rectangle (`[x0, y0, x1, y1]` in HUD pixels) for the docked
/// GitHub issue reporter button in the footer strip below `mc_scrollListMask`.
pub fn issue_button_rect(dock_rect: [f32; 4], hud_size: (u32, u32)) -> [f32; 4] {
    let [x0, y0, x1, y1] = dock_rect;
    let hud_w = hud_size.0.max(1) as f32;
    let hud_h = hud_size.1.max(1) as f32;
    let pane_w = (x1 - x0).max(1.0);
    let pane_h = (y1 - y0).max(1.0);
    let left = (x0 + 4.0).clamp(0.0, hud_w);
    let top = (y1 + (pane_h * 0.036).max(8.0)).clamp(0.0, hud_h);
    let width = (pane_w * 0.28).max(120.0);
    let height = (pane_h * 0.056).max(20.0);
    let right = (left + width).clamp(left, hud_w);
    let bottom = (top + height).clamp(top, hud_h);
    [left, top, right, bottom]
}

/// Opens the OpenHero GitHub issue reporter page in the system web browser.
fn open_issue_reporter() {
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

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_issue_dock(
    windows: Query<&Window, With<PrimaryWindow>>,
    mut btn_q: Query<
        (
            &Interaction,
            &mut Node,
            &mut Visibility,
            &mut BackgroundColor,
            &mut BorderColor,
        ),
        With<IssueReportBtn>,
    >,
    mut label_q: Query<&mut TextFont, With<IssueReportLabel>>,
    pressed_q: Query<&Interaction, (With<IssueReportBtn>, Changed<Interaction>)>,
    ui_scale: f32,
    font: Option<Res<super::GameUiFont>>,
    dock_rect: Option<[f32; 4]>,
    active: bool,
    hud_size: (u32, u32),
) {
    let Ok((interaction, mut node, mut vis, mut bg, mut border)) = btn_q.single_mut() else {
        return;
    };
    if !active {
        *vis = Visibility::Hidden;
        return;
    }
    let Some(rect) = dock_rect else {
        *vis = Visibility::Hidden;
        return;
    };
    let [left, top, right, bottom] = issue_button_rect(rect, hud_size);
    let hud_w = hud_size.0.max(1) as f32;
    let hud_h = hud_size.1.max(1) as f32;
    node.left = Val::Percent(left / hud_w * 100.0);
    node.top = Val::Percent(top / hud_h * 100.0);
    node.width = Val::Percent((right - left) / hud_w * 100.0);
    node.height = Val::Percent((bottom - top) / hud_h * 100.0);
    *vis = Visibility::Visible;

    let win_sf = windows.single().map(|w| w.scale_factor()).unwrap_or(1.0);
    let eff_w = (rect[2] - rect[0]).max(1.0) / win_sf.max(0.1) / ui_scale.max(0.1);
    let cur_scale = (eff_w / 960.0).clamp(0.45, 1.5);
    if let Ok(mut tf) = label_q.single_mut() {
        tf.font_size = FontSize::Px(13.0 * cur_scale);
        if let Some(handle) = font.and_then(|f| f.0.clone()) {
            tf.font = handle.into();
        }
    }

    match *interaction {
        Interaction::Pressed => {
            *bg = BackgroundColor(Color::srgba(0.18, 0.28, 0.40, 0.98));
            *border = BorderColor::all(Color::srgba(0.98, 0.85, 0.40, 1.0));
        }
        Interaction::Hovered => {
            *bg = BackgroundColor(Color::srgba(0.12, 0.20, 0.30, 0.98));
            *border = BorderColor::all(Color::srgba(0.95, 0.80, 0.35, 0.95));
        }
        Interaction::None => {
            *bg = BackgroundColor(Color::srgba(0.06, 0.11, 0.17, 0.96));
            *border = BorderColor::all(Color::srgba(0.75, 0.62, 0.25, 0.75));
        }
    }

    for inter in &pressed_q {
        if *inter == Interaction::Pressed {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            open_issue_reporter();
        }
    }
}
