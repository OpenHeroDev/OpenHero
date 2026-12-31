//! Embedded Addons page inside the Preferences window.
//!
//! Renders the live `AddonCatalog` with search, filter pills, rescan button,
//! restart/live-reload banners, 1-based load-order indices, package badges,
//! loader notices, and `[ON]`/`[OFF]` toggles.

use std::hash::{Hash, Hasher};

use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::prelude::*;
use tor_vfs::package::{AddonFormat, Affects};

use crate::addon_runtime::{AddonCatalog, AddonRescanRequest, AddonToggleRequest, AddonView};

use super::super::ui_theme::{self, ButtonKind};
use super::page_target;
use crate::menu_focus::TargetId;

const MAX_SEARCH_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum AddonFilter {
    #[default]
    All,
    Cosmetic,
    Sim,
    RestartPending,
}

impl AddonFilter {
    pub(crate) const ALL: [Self; 4] = [Self::All, Self::Cosmetic, Self::Sim, Self::RestartPending];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Cosmetic => "Cosmetic",
            Self::Sim => "Sim",
            Self::RestartPending => "Restart Req.",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct AddonsPageState {
    pub search: String,
    pub typing: bool,
    pub filter: AddonFilter,
}

#[derive(Component, Clone)]
pub(crate) enum AddonAction {
    FocusSearch,
    Filter(AddonFilter),
    Rescan,
    Toggle { id: String, enabled: bool },
}

pub(crate) fn compute_fingerprint(
    catalog: Option<&AddonCatalog>,
    state: &AddonsPageState,
    has_font: bool,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    catalog.map_or(0, |c| c.revision).hash(&mut hasher);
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

pub(crate) fn format_metadata_line(entry: &AddonView) -> String {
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
    if entry.file_count > 0 {
        let file_word = if entry.file_count == 1 {
            "file"
        } else {
            "files"
        };
        parts.push(format!("{} {file_word}", entry.file_count));
    }
    if entry.node_override_count > 0 {
        let node_word = if entry.node_override_count == 1 {
            "node"
        } else {
            "nodes"
        };
        parts.push(format!("{} {node_word}", entry.node_override_count));
    }
    if entry.wem_override_count > 0 {
        let sound_word = if entry.wem_override_count == 1 {
            "sound"
        } else {
            "sounds"
        };
        parts.push(format!("{} {sound_word}", entry.wem_override_count));
    }
    if entry.file_count == 0 && entry.node_override_count == 0 && entry.wem_override_count == 0 {
        parts.push("0 files".to_string());
    }
    parts.join(" • ")
}

fn spawn_badge(
    parent: &mut ChildSpawnerCommands,
    label: &str,
    text_color: Color,
    border_color: Color,
    bg_color: Color,
    font: Option<&Handle<Font>>,
    scale: f32,
) {
    let s = scale.clamp(0.35, 2.0);
    parent
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(5.0 * s), Val::Px(2.0 * s)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(bg_color),
            BorderColor::all(border_color),
        ))
        .with_child((
            Text::new(label.to_string()),
            ui_theme::text_font(font, 10.5 * s),
            TextColor(text_color),
        ));
}

pub(crate) fn build_page(
    parent: &mut ChildSpawnerCommands,
    catalog: Option<&AddonCatalog>,
    state: &AddonsPageState,
    font: Option<&Handle<Font>>,
    scale: f32,
) {
    let s = scale.clamp(0.35, 2.0);
    let px = |v: f32| Val::Px(v * s);
    let tf = |size: f32| ui_theme::text_font(font, size * s);

    // Top toolbar: search + rescan on row 1, filter pills on row 2 (never wraps unpredictably).
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: px(6.0),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|toolbar| {
            toolbar
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: px(8.0),
                    flex_shrink: 0.0,
                    ..default()
                })
                .with_children(|row1| {
                    let (input_bg, input_border) = ui_theme::input_colors(state.typing);
                    row1.spawn((
                        Button,
                        AddonAction::FocusSearch,
                        page_target("addon_search".into()).click("Type").text(),
                        Node {
                            flex_grow: 1.0,
                            min_width: Val::Px(0.0),
                            padding: UiRect::axes(px(9.0), px(5.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                            align_items: AlignItems::Center,
                            column_gap: px(6.0),
                            ..default()
                        },
                        BackgroundColor(input_bg),
                        BorderColor::all(input_border),
                    ))
                    .with_children(|box_node| {
                        box_node.spawn((
                            Text::new("FILTER:"),
                            tf(11.0),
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
                        box_node.spawn((Text::new(display), tf(11.5), TextColor(color)));
                    });

                    let (rescan_bg, rescan_border, rescan_text) =
                        ui_theme::button_colors(ButtonKind::Secondary, true);
                    row1.spawn((
                        Button,
                        AddonAction::Rescan,
                        page_target("addon_rescan".into()).click("Rescan"),
                        Node {
                            padding: UiRect::axes(px(10.0), px(5.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            flex_shrink: 0.0,
                            ..default()
                        },
                        BackgroundColor(rescan_bg),
                        ui_theme::button_gradient(ButtonKind::Secondary),
                        BorderColor::all(rescan_border),
                    ))
                    .with_child((
                        Text::new("Rescan"),
                        tf(11.5),
                        TextColor(rescan_text),
                    ));
                });

            toolbar
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: px(6.0),
                    flex_shrink: 0.0,
                    ..default()
                })
                .with_children(|row2| {
                    for filter in AddonFilter::ALL {
                        let active = state.filter == filter;
                        let (bg, border, text) = ui_theme::pill_colors(active);
                        let mut pill = row2.spawn((
                            Button,
                            AddonAction::Filter(filter),
                            page_target(TargetId::of("addon_filter", filter.label()))
                                .click("Filter"),
                            Node {
                                padding: UiRect::axes(px(9.0), px(4.5)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                flex_shrink: 0.0,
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
                        pill.with_child((Text::new(filter.label()), tf(11.5), TextColor(text)));
                    }
                });
        });

    parent.spawn(ui_theme::accent_divider_node(ui_theme::TEXT_HEADER_CYAN));

    let Some(catalog) = catalog else {
        parent.spawn((
            Text::new("Addon catalog is initializing."),
            tf(13.0),
            TextColor(ui_theme::TEXT_MUTED),
        ));
        return;
    };

    let query = state.search.trim().to_ascii_lowercase();
    let pending_names = catalog.pending_restart_names();
    let active_count = catalog.entries.iter().filter(|e| e.enabled).count();
    let total_count = catalog.entries.len();
    let filtered: Vec<(usize, &AddonView)> = catalog
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| matches_filter(e, state.filter, &query))
        .collect();

    // Restart-required or live-reload status banner.
    if !pending_names.is_empty() || catalog.last_banner.is_some() {
        let is_danger =
            pending_names.is_empty() && catalog.last_banner.as_ref().is_some_and(|b| b.is_warning);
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
                    row_gap: px(4.0),
                    padding: UiRect::axes(px(10.0), px(8.0)),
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
                        tf(12.0),
                        TextColor(ui_theme::TEXT_HEADER_GOLD),
                    ));
                }
                if let Some(banner) = &catalog.last_banner
                    && !banner.text.is_empty()
                {
                    banner_box.spawn((
                        Text::new(banner.text.clone()),
                        tf(12.0),
                        TextColor(if banner.is_warning {
                            ui_theme::TEXT_DANGER
                        } else {
                            ui_theme::TEXT_PRIMARY
                        }),
                    ));
                }
            });
    }

    // Addon list card.
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: px(6.0),
                padding: UiRect::all(px(8.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(ui_theme::CARD_BG),
            ui_theme::card_gradient(),
            BorderColor::all(ui_theme::BORDER_PANEL),
            ui_theme::card_shadow(),
        ))
        .with_children(|list| {
            if catalog.entries.is_empty() {
                let dir_display = tor_vfs::overrides::default_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "the override folder".to_string());
                list.spawn((
                    Text::new(
                        "No addons were found in your override folder. Place an addon folder or an addon zip archive there and select Rescan.",
                    ),
                    tf(13.0),
                    TextColor(ui_theme::TEXT_MUTED),
                ));
                list.spawn((
                    Text::new(format!("Override folder: {dir_display}")),
                    tf(12.0),
                    TextColor(ui_theme::TEXT_HEADER_CYAN),
                ));
                return;
            }
            if filtered.is_empty() {
                list.spawn((
                    Text::new("No addons match the current search text or filter."),
                    tf(13.0),
                    TextColor(ui_theme::TEXT_MUTED),
                ));
                return;
            }

            for (load_idx, entry) in filtered {
                let mut row = list.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        column_gap: px(10.0),
                        padding: UiRect::axes(px(10.0), px(8.0)),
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
                            row_gap: px(3.0),
                            ..default()
                        })
                        .with_children(|info| {
                            info.spawn(Node {
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                column_gap: px(6.0),
                                flex_wrap: FlexWrap::Wrap,
                                row_gap: px(4.0),
                                flex_shrink: 0.0,
                                ..default()
                            })
                            .with_children(|title_row| {
                                spawn_badge(
                                    title_row,
                                    &format!("#{}", load_idx + 1),
                                    ui_theme::TEXT_HEADER_GOLD,
                                    ui_theme::BORDER_GOLD,
                                    ui_theme::PILL_BG,
                                    font,
                                    s,
                                );

                                title_row.spawn((
                                    Text::new(entry.name.clone()),
                                    tf(13.5),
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
                                    s,
                                );

                                let (scope_label, scope_color) = match entry.affects {
                                    Affects::Cosmetic => ("Cosmetic", ui_theme::TEXT_HEADER_CYAN),
                                    Affects::Sim => ("Sim", ui_theme::TEXT_HEADER_GOLD),
                                };
                                spawn_badge(
                                    title_row,
                                    scope_label,
                                    scope_color,
                                    ui_theme::BORDER_PANEL,
                                    ui_theme::PILL_BG,
                                    font,
                                    s,
                                );

                                if entry.live_reloadable && !entry.restart_required_pending {
                                    spawn_badge(
                                        title_row,
                                        "Live",
                                        ui_theme::TEXT_SUCCESS,
                                        ui_theme::TEXT_SUCCESS.with_alpha(0.55),
                                        ui_theme::PILL_BG,
                                        font,
                                        s,
                                    );
                                } else {
                                    spawn_badge(
                                        title_row,
                                        "Restart Req.",
                                        ui_theme::TEXT_HEADER_GOLD,
                                        ui_theme::BORDER_GOLD,
                                        ui_theme::PILL_BG,
                                        font,
                                        s,
                                    );
                                }
                            });

                            info.spawn((
                                Text::new(format_metadata_line(entry)),
                                tf(11.5),
                                TextColor(ui_theme::TEXT_MUTED),
                            ));

                            if !entry.description.trim().is_empty() {
                                info.spawn((
                                    Text::new(entry.description.clone()),
                                    tf(12.0),
                                    TextColor(ui_theme::TEXT_COUNT),
                                ));
                            }

                            for notice in &entry.notices {
                                info.spawn((
                                    Text::new(notice.clone()),
                                    tf(11.5),
                                    TextColor(ui_theme::TEXT_DANGER),
                                ));
                            }
                        });

                    let kind = if entry.enabled {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Ghost
                    };
                    let (btn_bg, btn_border, btn_text) = ui_theme::button_colors(kind, true);
                    row_node
                        .spawn((
                            Button,
                            AddonAction::Toggle {
                                id: entry.id.clone(),
                                enabled: !entry.enabled,
                            },
                            page_target(TargetId::of("addon", &entry.id)).click(
                                if entry.enabled { "Turn off" } else { "Turn on" },
                            ),
                            Node {
                                min_width: px(60.0),
                                padding: UiRect::axes(px(12.0), px(6.0)),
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
                            tf(12.5),
                            TextColor(btn_text),
                        ));
                });
            }
        });

    // Summary line: active/total count and package notices.
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: px(2.0),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|summary| {
            summary.spawn((
                Text::new(format!(
                    "{active_count} of {total_count} addons are currently active."
                )),
                tf(12.0),
                TextColor(ui_theme::TEXT_COUNT),
            ));
            if !catalog.notices.is_empty() {
                let notice_count = catalog.notices.len();
                let first = &catalog.notices[0];
                let text = if notice_count == 1 {
                    format!("Package notice: {first}")
                } else {
                    format!("{notice_count} package notices were reported. First notice: {first}")
                };
                summary.spawn((Text::new(text), tf(11.5), TextColor(ui_theme::TEXT_DANGER)));
            }
        });
}

/// Applies one keyboard input event to the Addons search field. Returns `true`
/// if the search text or focus state changed.
pub(crate) fn handle_typing(state: &mut AddonsPageState, key: &KeyboardInput) -> bool {
    if !state.typing || key.state != ButtonState::Pressed {
        return false;
    }
    match key.key_code {
        KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter => {
            state.typing = false;
            true
        }
        KeyCode::Backspace => state.search.pop().is_some(),
        _ => {
            if let Some(text) = &key.text {
                let prev = state.search.clone();
                state
                    .search
                    .extend(text.chars().filter(|c| !c.is_control()));
                state.search = state.search.chars().take(MAX_SEARCH_CHARS).collect();
                state.search != prev
            } else {
                false
            }
        }
    }
}

/// Handles a pressed [`AddonAction`] button. Returns `true` if `state` changed.
pub(crate) fn handle_action(
    state: &mut AddonsPageState,
    action: AddonAction,
    toggle_writer: &mut MessageWriter<AddonToggleRequest>,
    rescan_writer: &mut MessageWriter<AddonRescanRequest>,
) -> bool {
    match action {
        AddonAction::FocusSearch => {
            let changed = !state.typing;
            state.typing = true;
            changed
        }
        AddonAction::Filter(filter) => {
            if state.filter != filter {
                state.filter = filter;
                true
            } else {
                false
            }
        }
        AddonAction::Rescan => {
            rescan_writer.write(AddonRescanRequest);
            false
        }
        AddonAction::Toggle { id, enabled } => {
            toggle_writer.write(AddonToggleRequest { id, enabled });
            false
        }
    }
}
