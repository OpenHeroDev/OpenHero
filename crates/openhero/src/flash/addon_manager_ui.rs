//! Docked Bevy UI for the Addon Manager (`openhero_mod_manager`).
//!
//! Renders inside a custom Flash `DockedPanel` shell so Flash owns the titlebar,
//! dragging, close button, and Escape stack while Bevy renders the searchable,
//! filterable addon list, badges, restart notices, and live toggle controls.

use std::hash::{Hash, Hasher};

use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use flash_hud::custom_menu::CustomMenuState;
use tor_vfs::package::{AddonFormat, Affects};

use crate::Game;
use crate::addon_runtime::{AddonCatalog, AddonRescanRequest, AddonToggleRequest, AddonView};

use super::Overlay;
use super::custom_menus::MOD_MANAGER_ID;
use super::docks::modern_window_dock_frac;
use super::render::GameUiFont;
use super::ui_theme::{self, ButtonKind};

const MAX_SEARCH_CHARS: usize = 64;
const SCROLL_STEP_PX: f32 = 36.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum AddonFilter {
    #[default]
    All,
    Cosmetic,
    Sim,
    RestartPending,
}

impl AddonFilter {
    const ALL: [Self; 4] = [Self::All, Self::Cosmetic, Self::Sim, Self::RestartPending];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Cosmetic => "Cosmetic",
            Self::Sim => "Sim",
            Self::RestartPending => "Restart Req.",
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct AddonManagerUiState {
    pub root: Option<Entity>,
    pub search: String,
    pub typing: bool,
    pub filter: AddonFilter,
    pub fingerprint: u64,
    pub was_hidden: bool,
    pub scroll_y: f32,
}

#[derive(Component)]
pub(crate) struct AddonDockRoot;

#[derive(Component)]
pub(crate) struct AddonListContainer;

#[derive(Component, Clone)]
pub(crate) enum AddonAction {
    FocusSearch,
    Filter(AddonFilter),
    Rescan,
    Toggle { id: String, enabled: bool },
    Close,
}

fn spawn_root(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            AddonDockRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(0.0),
                top: Val::Percent(0.0),
                width: Val::Percent(0.0),
                height: Val::Percent(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                padding: UiRect::all(Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(ui_theme::PANEL_BG),
            ui_theme::panel_gradient(),
            BorderColor::all(ui_theme::BORDER_PANEL),
            GlobalZIndex(20),
            Visibility::Hidden,
        ))
        .id()
}

fn compute_fingerprint(
    catalog: &AddonCatalog,
    state: &AddonManagerUiState,
    has_font: bool,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    catalog.revision.hash(&mut hasher);
    state.search.hash(&mut hasher);
    state.typing.hash(&mut hasher);
    state.filter.hash(&mut hasher);
    has_font.hash(&mut hasher);
    hasher.finish()
}

fn matches_filter(entry: &AddonView, filter: AddonFilter, query: &str) -> bool {
    let pass_filter = match filter {
        AddonFilter::All => true,
        AddonFilter::Cosmetic => entry.affects == Affects::Cosmetic,
        AddonFilter::Sim => entry.affects == Affects::Sim,
        AddonFilter::RestartPending => entry.requires_restart || entry.restart_required_pending,
    };
    if !pass_filter {
        return false;
    }
    if query.is_empty() {
        return true;
    }
    entry.name.to_ascii_lowercase().contains(query)
        || entry.id.to_ascii_lowercase().contains(query)
        || entry.author.to_ascii_lowercase().contains(query)
        || entry.description.to_ascii_lowercase().contains(query)
}

fn format_metadata_line(entry: &AddonView) -> String {
    let mut parts = Vec::new();
    let version = entry.version.trim();
    if !version.is_empty() {
        parts.push(format!("Version {version}"));
    }
    let author = entry.author.trim();
    if !author.is_empty() {
        parts.push(format!("Author {author}"));
    }
    parts.push(format!("ID {}", entry.id));
    let file_word = if entry.file_count == 1 {
        "file"
    } else {
        "files"
    };
    parts.push(format!("{} {file_word}", entry.file_count));
    parts.join(" • ")
}

fn spawn_badge(
    parent: &mut ChildSpawnerCommands,
    label: &str,
    text_color: Color,
    border_color: Color,
    bg_color: Color,
    font: Option<&Handle<Font>>,
) {
    parent
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(bg_color),
            BorderColor::all(border_color),
        ))
        .with_child((
            Text::new(label.to_string()),
            ui_theme::text_font(font, 11.0),
            TextColor(text_color),
        ));
}

fn rebuild_contents(
    commands: &mut Commands,
    root: Entity,
    catalog: &AddonCatalog,
    state: &AddonManagerUiState,
    font: Option<&Handle<Font>>,
) {
    let query = state.search.trim().to_ascii_lowercase();
    let pending_names = catalog.pending_restart_names();
    let active_count = catalog.entries.iter().filter(|e| e.enabled).count();
    let total_count = catalog.entries.len();
    let filtered: Vec<&AddonView> = catalog
        .entries
        .iter()
        .filter(|e| matches_filter(e, state.filter, &query))
        .collect();

    commands
        .entity(root)
        .despawn_children()
        .with_children(|parent| {
            // Top toolbar: search box, filter pills, and Rescan button.
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(8.0),
                    flex_wrap: FlexWrap::Wrap,
                    row_gap: Val::Px(6.0),
                    flex_shrink: 0.0,
                    ..default()
                })
                .with_children(|toolbar| {
                    let (input_bg, input_border) = ui_theme::input_colors(state.typing);
                    toolbar
                        .spawn((
                            Button,
                            AddonAction::FocusSearch,
                            Node {
                                flex_grow: 1.0,
                                min_width: Val::Px(180.0),
                                padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(6.0),
                                ..default()
                            },
                            BackgroundColor(input_bg),
                            BorderColor::all(input_border),
                        ))
                        .with_children(|box_node| {
                            box_node.spawn((
                                Text::new("FILTER:"),
                                ui_theme::text_font(font, 12.0),
                                TextColor(ui_theme::TEXT_MUTED),
                            ));
                            let (display, color) = if state.search.is_empty() {
                                (
                                    if state.typing {
                                        "Type to filter addons...".to_string()
                                    } else {
                                        "Click here to filter addons...".to_string()
                                    },
                                    ui_theme::TEXT_MUTED,
                                )
                            } else {
                                (state.search.clone(), ui_theme::TEXT_PRIMARY)
                            };
                            box_node.spawn((
                                Text::new(display),
                                ui_theme::text_font(font, 13.0),
                                TextColor(color),
                            ));
                        });

                    for filter in AddonFilter::ALL {
                        let active = state.filter == filter;
                        let (bg, border, text) = ui_theme::pill_colors(active);
                        let mut pill = toolbar.spawn((
                            Button,
                            AddonAction::Filter(filter),
                            Node {
                                padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                ..default()
                            },
                            BackgroundColor(bg),
                            BorderColor::all(border),
                        ));
                        if active {
                            pill.insert((
                                ui_theme::pill_active_gradient(),
                                ui_theme::active_pill_shadow(),
                            ));
                        }
                        pill.with_child((
                            Text::new(filter.label()),
                            ui_theme::text_font(font, 12.5),
                            TextColor(text),
                        ));
                    }

                    let (rescan_bg, rescan_border, rescan_text) =
                        ui_theme::button_colors(ButtonKind::Secondary, true);
                    toolbar
                        .spawn((
                            Button,
                            AddonAction::Rescan,
                            Node {
                                padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                ..default()
                            },
                            BackgroundColor(rescan_bg),
                            ui_theme::button_gradient(ButtonKind::Secondary),
                            BorderColor::all(rescan_border),
                        ))
                        .with_child((
                            Text::new("Rescan"),
                            ui_theme::text_font(font, 12.5),
                            TextColor(rescan_text),
                        ));
                });

            parent.spawn(ui_theme::accent_divider_node(ui_theme::TEXT_HEADER_CYAN));

            // Restart-required or live-reload status banner.
            if !pending_names.is_empty() || catalog.last_banner.is_some() {
                let is_danger = pending_names.is_empty()
                    && catalog.last_banner.as_ref().is_some_and(|b| b.is_warning);
                let accent = if is_danger {
                    ui_theme::TEXT_DANGER
                } else {
                    ui_theme::TEXT_HEADER_GOLD
                };
                let border = if is_danger {
                    ui_theme::BORDER_DANGER
                } else {
                    ui_theme::BORDER_GOLD
                };
                parent
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(4.0),
                            padding: UiRect::axes(Val::Px(10.0), Val::Px(8.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        BackgroundColor(ui_theme::CARD_BG),
                        ui_theme::card_header_gradient(accent),
                        BorderColor::all(border),
                    ))
                    .with_children(|banner_box| {
                        if !pending_names.is_empty() {
                            let list_text = pending_names.join(", ");
                            banner_box.spawn((
                                Text::new(format!(
                                    "The following toggled addons require a game restart to take full effect: {list_text}."
                                )),
                                ui_theme::text_font(font, 12.5),
                                TextColor(ui_theme::TEXT_HEADER_GOLD),
                            ));
                        }
                        if let Some(banner) = &catalog.last_banner
                            && !banner.text.is_empty()
                        {
                            banner_box.spawn((
                                Text::new(banner.text.clone()),
                                ui_theme::text_font(font, 12.5),
                                TextColor(if banner.is_warning {
                                    ui_theme::TEXT_DANGER
                                } else {
                                    ui_theme::TEXT_PRIMARY
                                }),
                            ));
                        }
                    });
            }

            // Scrollable addon list container.
            parent
                .spawn((
                    AddonListContainer,
                    ScrollPosition(Vec2::new(0.0, state.scroll_y)),
                    Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        min_height: Val::Px(0.0),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(6.0),
                        padding: UiRect::all(Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                        overflow: Overflow::scroll_y(),
                        ..default()
                    },
                    BackgroundColor(ui_theme::CARD_BG),
                    ui_theme::card_gradient(),
                    BorderColor::all(ui_theme::BORDER_PANEL),
                    ui_theme::card_shadow(),
                ))
                .with_children(|list| {
                    if catalog.entries.is_empty() {
                        list.spawn((
                            Text::new(
                                "No addons were found in your override folder. Place an addon folder or a mod zip archive there and select Rescan.",
                            ),
                            ui_theme::text_font(font, 13.5),
                            TextColor(ui_theme::TEXT_MUTED),
                        ));
                        return;
                    }
                    if filtered.is_empty() {
                        list.spawn((
                            Text::new("No addons match the current search text or filter."),
                            ui_theme::text_font(font, 13.5),
                            TextColor(ui_theme::TEXT_MUTED),
                        ));
                        return;
                    }

                    for entry in filtered {
                        let mut row = list.spawn((
                            Node {
                                width: Val::Percent(100.0),
                                flex_direction: FlexDirection::Row,
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(10.0),
                                padding: UiRect::axes(Val::Px(10.0), Val::Px(8.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                                flex_shrink: 0.0,
                                ..default()
                            },
                            BackgroundColor(if entry.enabled {
                                ui_theme::ROW_SELECTED_BG
                            } else {
                                ui_theme::ROW_BG
                            }),
                            BorderColor::all(if entry.enabled {
                                ui_theme::BORDER_ACCENT
                            } else {
                                ui_theme::BORDER_SUBTLE
                            }),
                        ));
                        if entry.enabled {
                            row.insert(ui_theme::selected_row_gradient());
                        }
                        row.with_children(|row_node| {
                            row_node
                                .spawn(Node {
                                    flex_direction: FlexDirection::Column,
                                    flex_grow: 1.0,
                                    min_width: Val::Px(0.0),
                                    row_gap: Val::Px(3.0),
                                    ..default()
                                })
                                .with_children(|info| {
                                    info.spawn(Node {
                                        flex_direction: FlexDirection::Row,
                                        align_items: AlignItems::Center,
                                        column_gap: Val::Px(6.0),
                                        flex_wrap: FlexWrap::Wrap,
                                        row_gap: Val::Px(4.0),
                                        ..default()
                                    })
                                    .with_children(|title_row| {
                                        title_row.spawn((
                                            Text::new(entry.name.clone()),
                                            ui_theme::text_font(font, 14.0),
                                            TextColor(ui_theme::TEXT_PRIMARY),
                                        ));

                                        let format_label = match entry.format {
                                            AddonFormat::OpenHero => "OpenHero",
                                            AddonFormat::SwtorModManagerZip => "SWTOR Zip",
                                        };
                                        spawn_badge(
                                            title_row,
                                            format_label,
                                            ui_theme::TEXT_COUNT,
                                            ui_theme::BORDER_PANEL,
                                            ui_theme::PILL_BG,
                                            font,
                                        );

                                        let (scope_label, scope_color) = match entry.affects {
                                            Affects::Cosmetic => {
                                                ("Cosmetic", ui_theme::TEXT_HEADER_CYAN)
                                            }
                                            Affects::Sim => ("Sim", ui_theme::TEXT_HEADER_GOLD),
                                        };
                                        spawn_badge(
                                            title_row,
                                            scope_label,
                                            scope_color,
                                            ui_theme::BORDER_PANEL,
                                            ui_theme::PILL_BG,
                                            font,
                                        );

                                        if entry.live_reloadable && !entry.restart_required_pending
                                        {
                                            spawn_badge(
                                                title_row,
                                                "Live",
                                                ui_theme::TEXT_SUCCESS,
                                                ui_theme::TEXT_SUCCESS.with_alpha(0.55),
                                                ui_theme::PILL_BG,
                                                font,
                                            );
                                        } else {
                                            spawn_badge(
                                                title_row,
                                                "Restart Req.",
                                                ui_theme::TEXT_HEADER_GOLD,
                                                ui_theme::BORDER_GOLD,
                                                ui_theme::PILL_BG,
                                                font,
                                            );
                                        }
                                    });

                                    info.spawn((
                                        Text::new(format_metadata_line(entry)),
                                        ui_theme::text_font(font, 12.0),
                                        TextColor(ui_theme::TEXT_MUTED),
                                    ));

                                    if !entry.description.trim().is_empty() {
                                        info.spawn((
                                            Text::new(entry.description.clone()),
                                            ui_theme::text_font(font, 12.5),
                                            TextColor(ui_theme::TEXT_COUNT),
                                        ));
                                    }

                                    for notice in &entry.notices {
                                        info.spawn((
                                            Text::new(notice.clone()),
                                            ui_theme::text_font(font, 12.0),
                                            TextColor(ui_theme::TEXT_DANGER),
                                        ));
                                    }
                                });

                            let kind = if entry.enabled {
                                ButtonKind::Primary
                            } else {
                                ButtonKind::Ghost
                            };
                            let (btn_bg, btn_border, btn_text) =
                                ui_theme::button_colors(kind, true);
                            row_node
                                .spawn((
                                    Button,
                                    AddonAction::Toggle {
                                        id: entry.id.clone(),
                                        enabled: !entry.enabled,
                                    },
                                    Node {
                                        min_width: Val::Px(64.0),
                                        padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                                        border: UiRect::all(Val::Px(1.0)),
                                        border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                                        align_items: AlignItems::Center,
                                        justify_content: JustifyContent::Center,
                                        flex_shrink: 0.0,
                                        ..default()
                                    },
                                    BackgroundColor(btn_bg),
                                    ui_theme::button_gradient(kind),
                                    BorderColor::all(btn_border),
                                ))
                                .with_child((
                                    Text::new(if entry.enabled { "[ON]" } else { "[OFF]" }),
                                    ui_theme::text_font(font, 13.0),
                                    TextColor(btn_text),
                                ));
                        });
                    }
                });

            // Footer: active/total count, package notice summary, and Close button.
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(10.0),
                    flex_shrink: 0.0,
                    ..default()
                })
                .with_children(|footer| {
                    footer
                        .spawn(Node {
                            flex_direction: FlexDirection::Column,
                            flex_grow: 1.0,
                            min_width: Val::Px(0.0),
                            row_gap: Val::Px(2.0),
                            ..default()
                        })
                        .with_children(|left| {
                            left.spawn((
                                Text::new(format!(
                                    "{active_count} of {total_count} addons are currently active."
                                )),
                                ui_theme::text_font(font, 12.5),
                                TextColor(ui_theme::TEXT_COUNT),
                            ));
                            if !catalog.notices.is_empty() {
                                let notice_count = catalog.notices.len();
                                let first = &catalog.notices[0];
                                let summary = if notice_count == 1 {
                                    format!("Package notice: {first}")
                                } else {
                                    format!(
                                        "{notice_count} package notices were reported. First notice: {first}"
                                    )
                                };
                                left.spawn((
                                    Text::new(summary),
                                    ui_theme::text_font(font, 12.0),
                                    TextColor(ui_theme::TEXT_DANGER),
                                ));
                            }
                        });

                    let (close_bg, close_border, close_text) =
                        ui_theme::button_colors(ButtonKind::Secondary, true);
                    footer
                        .spawn((
                            Button,
                            AddonAction::Close,
                            Node {
                                padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                flex_shrink: 0.0,
                                ..default()
                            },
                            BackgroundColor(close_bg),
                            ui_theme::button_gradient(ButtonKind::Secondary),
                            BorderColor::all(close_border),
                        ))
                        .with_child((
                            Text::new("Close"),
                            ui_theme::text_font(font, 13.0),
                            TextColor(close_text),
                        ));
                });
        });
}

/// Updates the docked Bevy Addon Manager panel when `openhero_mod_manager` is open.
#[allow(clippy::too_many_arguments)]
pub(super) fn update(
    mut commands: Commands,
    overlay: Option<ResMut<Overlay>>,
    game: Res<Game>,
    catalog: Option<Res<AddonCatalog>>,
    mut state: ResMut<AddonManagerUiState>,
    font: Option<Res<GameUiFont>>,
    mouse: Res<ButtonInput<MouseButton>>,
    wheel: Res<AccumulatedMouseScroll>,
    mut typed: MessageReader<KeyboardInput>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut root_q: Query<(&mut Node, &mut Visibility), With<AddonDockRoot>>,
    mut list_q: Query<
        (&mut ScrollPosition, &ComputedNode, &UiGlobalTransform),
        With<AddonListContainer>,
    >,
    buttons: Query<(&Interaction, &AddonAction), Changed<Interaction>>,
    mut toggle_writer: MessageWriter<AddonToggleRequest>,
    mut rescan_writer: MessageWriter<AddonRescanRequest>,
) {
    let Some(mut overlay) = overlay else {
        return;
    };
    let mut is_open = overlay.windows.is_open(MOD_MANAGER_ID);
    if is_open
        && (!overlay.shown
            || game.talk.is_some()
            || game.creating
            || crate::ccs::active()
            || crate::charselect::active())
    {
        overlay.thread.set_custom_menu_visible(MOD_MANAGER_ID, false);
        overlay
            .windows
            .set_custom_state(MOD_MANAGER_ID, CustomMenuState::Hidden);
        is_open = false;
    }

    if !is_open {
        typed.clear();
        if let Some(root) = state.root.take() {
            commands.entity(root).despawn();
        }
        state.typing = false;
        state.was_hidden = true;
        state.scroll_y = 0.0;
        overlay.addon_typing = false;
        return;
    }

    let root = *state.root.get_or_insert_with(|| spawn_root(&mut commands));

    let dock = (!overlay.modal_open())
        .then(|| modern_window_dock_frac(&overlay, MOD_MANAGER_ID))
        .flatten();
    let Some(place) = dock else {
        if let Ok((_, mut vis)) = root_q.get_mut(root)
            && *vis != Visibility::Hidden
        {
            *vis = Visibility::Hidden;
        }
        state.typing = false;
        state.was_hidden = true;
        overlay.addon_typing = false;
        typed.clear();
        return;
    };

    if let Ok((mut node, mut vis)) = root_q.get_mut(root) {
        node.left = Val::Percent(place[0] * 100.0);
        node.top = Val::Percent(place[1] * 100.0);
        node.width = Val::Percent((place[2] - place[0]).max(0.001) * 100.0);
        node.height = Val::Percent((place[3] - place[1]).max(0.001) * 100.0);
        if *vis != Visibility::Visible {
            *vis = Visibility::Visible;
        }
    }

    let mut pressed_actions = Vec::new();
    for (interaction, action) in &buttons {
        if *interaction == Interaction::Pressed {
            pressed_actions.push(action.clone());
        }
    }

    if mouse.just_pressed(MouseButton::Left)
        && !pressed_actions
            .iter()
            .any(|a| matches!(a, AddonAction::FocusSearch))
    {
        state.typing = false;
    }

    for action in pressed_actions {
        crate::ui_sound::request("play_gui_interface_buttonclick");
        match action {
            AddonAction::FocusSearch => {
                state.typing = true;
            }
            AddonAction::Filter(filter) => {
                if state.filter != filter {
                    state.filter = filter;
                    state.scroll_y = 0.0;
                }
            }
            AddonAction::Rescan => {
                rescan_writer.write(AddonRescanRequest);
            }
            AddonAction::Toggle { id, enabled } => {
                toggle_writer.write(AddonToggleRequest { id, enabled });
            }
            AddonAction::Close => {
                overlay.thread.set_custom_menu_visible(MOD_MANAGER_ID, false);
                overlay
                    .windows
                    .set_custom_state(MOD_MANAGER_ID, CustomMenuState::Hidden);
                state.typing = false;
                overlay.addon_typing = false;
                return;
            }
        }
    }

    for key in typed.read() {
        if !state.typing || key.state != ButtonState::Pressed {
            continue;
        }
        match key.key_code {
            KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter => {
                state.typing = false;
            }
            KeyCode::Backspace => {
                if state.search.pop().is_some() {
                    state.scroll_y = 0.0;
                }
            }
            _ => {
                if let Some(text) = &key.text {
                    let prev = state.search.clone();
                    state.search.extend(text.chars().filter(|c| !c.is_control()));
                    state.search = state.search.chars().take(MAX_SEARCH_CHARS).collect();
                    if state.search != prev {
                        state.scroll_y = 0.0;
                    }
                }
            }
        }
    }
    overlay.addon_typing = state.typing;

    if wheel.delta.y != 0.0
        && let Ok(window) = windows.single()
        && let Some(cursor) = window.physical_cursor_position()
        && let Ok((mut scroll, computed, transform)) = list_q.single_mut()
        && computed.contains_point(*transform, cursor)
    {
        let max_scroll = (computed.content_size().y - computed.size().y).max(0.0);
        scroll.y = (scroll.y - wheel.delta.y * SCROLL_STEP_PX).clamp(0.0, max_scroll);
        state.scroll_y = scroll.y;
    }

    let Some(catalog) = catalog.as_deref() else {
        return;
    };
    let font_handle = font.as_deref().and_then(|f| f.0.clone());
    let fp = compute_fingerprint(catalog, &state, font_handle.is_some());
    if state.was_hidden || state.fingerprint != fp {
        state.fingerprint = fp;
        state.was_hidden = false;
        rebuild_contents(
            &mut commands,
            root,
            catalog,
            &state,
            font_handle.as_ref(),
        );
    }
}
