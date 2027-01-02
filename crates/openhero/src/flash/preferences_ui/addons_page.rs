//! Embedded Addons page inside the Preferences window.
//!
//! Renders the live `AddonCatalog` with search, filters, rescan button,
//! restart/live-reload banners, 1-based load-order indices, package badges,
//! loader notices, and `[ON]`/`[OFF]` toggles.

use std::hash::{Hash, Hasher};

use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::prelude::*;
use tor_vfs::package::{AddonFormat, Affects};

use crate::addon_runtime::{AddonCatalog, AddonRescanRequest, AddonToggleRequest, AddonView};

use super::super::retail_ui::{
    CAN_PAY, CANNOT_PAY, DISABLED, HEADING, Look, Part, RetailControl, SIZE_BODY, SIZE_HEADING,
    SIZE_SMALL, Style, TEXT, TITLE_BLUE, widgets,
};
use super::super::ui_theme;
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

/// A small word beside the name of an addon.
fn spawn_badge(parent: &mut ChildSpawnerCommands, style: &Style, label: &str, colour: Color) {
    widgets::small_label(parent, style, Node::default(), label, colour)
        .insert(TextLayout::no_wrap());
}

pub(crate) fn build_page(
    parent: &mut ChildSpawnerCommands,
    catalog: Option<&AddonCatalog>,
    state: &AddonsPageState,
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
    let quiet = TEXT.with_alpha(0.75);

    // Top toolbar: search + rescan on row 1, filters on row 2 (never wraps unpredictably).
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
                    row1.spawn(words("FILTER:", SIZE_BODY, HEADING));
                    let hint = if state.typing {
                        "Type to filter addons..."
                    } else {
                        "Click here to filter addons..."
                    };
                    widgets::text_input(
                        row1,
                        &style,
                        Node {
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            min_width: Val::Px(0.0),
                            height: px(25.0),
                            ..default()
                        },
                        &state.search,
                        hint,
                        RetailControl::selected(state.typing),
                    )
                    .insert((
                        AddonAction::FocusSearch,
                        page_target("addon_search".into()).click("Type").text(),
                    ));
                    widgets::button(
                        row1,
                        &style,
                        Node {
                            height: px(25.0),
                            padding: UiRect::horizontal(px(12.0)),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        Part::ButtonPlain,
                        "Rescan",
                        RetailControl::default(),
                    )
                    .insert((
                        AddonAction::Rescan,
                        page_target("addon_rescan".into()).click("Rescan"),
                    ));
                });

            toolbar
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: px(24.0),
                    flex_shrink: 0.0,
                    ..default()
                })
                .with_children(|row2| {
                    for filter in AddonFilter::ALL {
                        widgets::radio(
                            row2,
                            &style,
                            Node {
                                height: px(30.0),
                                flex_shrink: 0.0,
                                ..default()
                            },
                            filter.label(),
                            RetailControl::selected(state.filter == filter),
                        )
                        .insert((
                            AddonAction::Filter(filter),
                            page_target(TargetId::of("addon_filter", filter.label()))
                                .click("Filter"),
                        ));
                    }
                });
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

    let Some(catalog) = catalog else {
        parent.spawn(words("Addon catalog is initializing.", SIZE_BODY, TEXT));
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
        widgets::panel(
            parent,
            &style,
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: px(4.0),
                padding: UiRect::axes(px(10.0), px(8.0)),
                flex_shrink: 0.0,
                ..default()
            },
            Part::ContentFrame,
            Look::Normal,
        )
        .with_children(|banner_box| {
            if !pending_names.is_empty() {
                let list_text = pending_names.join(", ");
                let text = format!(
                    "The following toggled addons require a game restart to take full effect: {list_text}."
                );
                banner_box.spawn(words(&text, SIZE_BODY, HEADING));
            }
            if let Some(banner) = &catalog.last_banner
                && !banner.text.is_empty()
            {
                let colour = if banner.is_warning { CANNOT_PAY } else { TEXT };
                banner_box.spawn(words(&banner.text, SIZE_BODY, colour));
            }
        });
    }

    // Addon list.
    widgets::panel(
        parent,
        &style,
        Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: px(6.0),
            padding: UiRect::all(px(8.0)),
            flex_shrink: 0.0,
            ..default()
        },
        Part::ContentFrame,
        Look::Normal,
    )
    .with_children(|list| {
        if catalog.entries.is_empty() {
            let dir_display = tor_vfs::overrides::default_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "the override folder".to_string());
            list.spawn(words(
                "No addons were found in your override folder. Place an addon folder or an addon zip archive there and select Rescan.",
                SIZE_BODY,
                TEXT,
            ));
            list.spawn(words(
                &format!("Override folder: {dir_display}"),
                SIZE_SMALL,
                quiet,
            ));
            return;
        }
        if filtered.is_empty() {
            list.spawn(words(
                "No addons match the current search text or filter.",
                SIZE_BODY,
                TEXT,
            ));
            return;
        }

        for (load_idx, entry) in filtered {
            // The row itself does nothing, so it has no mouse states.
            widgets::panel(
                list,
                &style,
                Node {
                    width: Val::Percent(100.0),
                    min_height: px(78.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    column_gap: px(10.0),
                    padding: UiRect::axes(px(16.0), px(10.0)),
                    flex_shrink: 0.0,
                    ..default()
                },
                Part::SaveRow,
                Look::Normal,
            )
            .with_children(|row_node| {
                row_node
                    .spawn(Node {
                        flex_direction: FlexDirection::Column,
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        min_width: Val::Px(0.0),
                        row_gap: px(3.0),
                        ..default()
                    })
                    .with_children(|info| {
                        info.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: px(10.0),
                            flex_wrap: FlexWrap::Wrap,
                            row_gap: px(4.0),
                            flex_shrink: 0.0,
                            ..default()
                        })
                        .with_children(|title_row| {
                            let on = entry.enabled;
                            let number = format!("#{}", load_idx + 1);
                            spawn_badge(title_row, &style, &number, HEADING);
                            title_row.spawn(words(
                                &entry.name,
                                SIZE_HEADING,
                                if on { HEADING } else { TEXT },
                            ));

                            let format_label = match entry.format {
                                AddonFormat::OpenHero => "OpenHero",
                                AddonFormat::SwtorModManagerZip => "SWTOR Zip",
                            };
                            spawn_badge(title_row, &style, format_label, quiet);

                            let (scope_label, scope_color) = match entry.affects {
                                Affects::Cosmetic => ("Cosmetic", TITLE_BLUE),
                                Affects::Sim => ("Sim", HEADING),
                            };
                            spawn_badge(title_row, &style, scope_label, scope_color);

                            let live = entry.live_reloadable && !entry.restart_required_pending;
                            let (label, colour) = if live {
                                ("Live", CAN_PAY)
                            } else {
                                ("Restart Req.", HEADING)
                            };
                            spawn_badge(title_row, &style, label, colour);
                        });

                        info.spawn(words(&format_metadata_line(entry), SIZE_SMALL, quiet));

                        if !entry.description.trim().is_empty() {
                            info.spawn(words(&entry.description, SIZE_BODY, TEXT));
                        }

                        for notice in &entry.notices {
                            info.spawn(words(notice, SIZE_SMALL, CANNOT_PAY));
                        }
                    });

                // The text has a colour of its own, so it is no label of the
                // button.
                widgets::button(
                    row_node,
                    &style,
                    Node {
                        min_width: px(64.0),
                        height: px(29.0),
                        padding: UiRect::horizontal(px(10.0)),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    Part::ButtonPlain,
                    "",
                    RetailControl::selected(entry.enabled),
                )
                .insert((
                    AddonAction::Toggle {
                        id: entry.id.clone(),
                        enabled: !entry.enabled,
                    },
                    page_target(TargetId::of("addon", &entry.id)).click(if entry.enabled {
                        "Turn off"
                    } else {
                        "Turn on"
                    }),
                ))
                .with_child(words(
                    if entry.enabled { "[ON]" } else { "[OFF]" },
                    SIZE_BODY,
                    if entry.enabled { CAN_PAY } else { DISABLED },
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
            let text = format!("{active_count} of {total_count} addons are currently active.");
            summary.spawn(words(&text, SIZE_BODY, TEXT));
            if !catalog.notices.is_empty() {
                let notice_count = catalog.notices.len();
                let first = &catalog.notices[0];
                let text = if notice_count == 1 {
                    format!("Package notice: {first}")
                } else {
                    format!("{notice_count} package notices were reported. First notice: {first}")
                };
                summary.spawn(words(&text, SIZE_SMALL, CANNOT_PAY));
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
