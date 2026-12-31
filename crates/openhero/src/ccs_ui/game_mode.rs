//! Step 1: Game Mode selection screen.
//!
//! Displays the Starting Path choices (Full Campaign and Boosted Start) and
//! Venture Difficulties (Classic and Expert), alongside the mode lore panel
//! read from SWTOR's `str/gui/charactercreate` table.

use bevy::prelude::*;

use crate::ccs::{self, CcsAction, CcsSnapshot};
use crate::flash::ui_theme;
use crate::menu_focus::{Dir, MenuTarget, Neighbour};

use super::icons::CcsIconCache;

/// Identifies a clickable or inspectable Game Mode card.
#[derive(Component, Clone, Copy)]
pub(crate) struct GameModeCard {
    pub(super) mode_id: u32,
    pub(super) enabled: bool,
}

struct ModeEntry {
    id: u32,
    label: &'static str,
    icon: &'static str,
    enabled: bool,
}

const STARTING_PATHS: [ModeEntry; 2] = [
    ModeEntry {
        id: 1,
        label: "FULL CAMPAIGN",
        icon: "gamemode_campaign",
        enabled: true,
    },
    ModeEntry {
        id: 80,
        label: "BOOSTED START",
        icon: "gamemode_boosted",
        enabled: false,
    },
];

const VENTURE_MODES: [ModeEntry; 2] = [
    ModeEntry {
        id: 2,
        label: "CLASSIC",
        icon: "gamemode_classic",
        enabled: false,
    },
    ModeEntry {
        id: 3,
        label: "EXPERT",
        icon: "gamemode_expert",
        enabled: false,
    },
];

/// A card for the menu focus. The focus also reaches a locked one, but A does
/// nothing there.
fn card_target(entry: &ModeEntry, selected: bool) -> MenuTarget {
    let mut target = super::target(super::mode_id(entry.id), "modes");
    if selected {
        target = target.first();
    }
    if !entry.enabled {
        target = target.no_click();
    }
    let last_row = VENTURE_MODES.iter().any(|m| m.id == entry.id);
    if last_row {
        target = target.neighbour(Dir::Down, Neighbour::To(super::next_id()));
    }
    target
}

/// Spawns the Game Mode selection layout inside the middle content container.
pub(super) fn spawn_game_mode(
    parent: &mut ChildSpawnerCommands,
    snap: &CcsSnapshot,
    icons: &mut CcsIconCache,
    images: &mut Assets<Image>,
    install: Option<&viewer::SharedInstall>,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    let (intro, title, subtitle, desc) = ccs::game_mode_text();

    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: Val::Px(48.0),
                padding: UiRect::axes(Val::Px(36.0), Val::Px(24.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.008, 0.018, 0.036, 0.56)),
        ))
        .with_children(|row| {
            // Left column: Starting Path and Venture Difficulties.
            row.spawn(Node {
                width: Val::Percent(36.0),
                min_width: Val::Px(280.0),
                max_width: Val::Px(400.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(18.0),
                ..default()
            })
            .with_children(|left| {
                spawn_section(
                    left,
                    "STARTING PATH",
                    &STARTING_PATHS,
                    snap.game_mode,
                    icons,
                    images,
                    install,
                    font,
                    bold,
                );
                spawn_section(
                    left,
                    "VENTURE DIFFICULTIES",
                    &VENTURE_MODES,
                    snap.game_mode,
                    icons,
                    images,
                    install,
                    font,
                    bold,
                );
            });

            // Right column: Mode lore and level summary.
            row.spawn(Node {
                width: Val::Percent(44.0),
                min_width: Val::Px(320.0),
                max_width: Val::Px(540.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(10.0),
                padding: UiRect::all(Val::Px(20.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                ..default()
            })
            .insert((
                BackgroundColor(Color::srgba(0.022, 0.050, 0.092, 0.72)),
                BorderColor::all(ui_theme::BORDER_SUBTLE),
            ))
            .with_children(|right| {
                right.spawn((
                    Text::new(intro),
                    ui_theme::text_font(font, 15.0),
                    TextColor(ui_theme::TEXT_HEADER_CYAN),
                ));
                right.spawn((
                    Text::new(title.to_ascii_uppercase()),
                    ui_theme::text_font(bold.or(font), 30.0),
                    TextColor(ui_theme::TEXT_PRIMARY),
                ));
                right.spawn((
                    Text::new(subtitle.to_ascii_uppercase()),
                    ui_theme::text_font(bold.or(font), 13.0),
                    TextColor(ui_theme::TEXT_HEADER_CYAN),
                ));
                right.spawn(ui_theme::accent_divider_node(ui_theme::BORDER_PANEL));
                right.spawn((
                    Text::new(desc),
                    ui_theme::text_font(font, 14.0),
                    TextColor(ui_theme::TEXT_PRIMARY),
                ));
                right.spawn((
                    Text::new(
                        "Boosted Start and Venture difficulties are not yet available in OpenHero.",
                    ),
                    ui_theme::text_font(font, 12.0),
                    TextColor(ui_theme::TEXT_MUTED),
                ));
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_section(
    parent: &mut ChildSpawnerCommands,
    heading: &str,
    entries: &[ModeEntry],
    selected_id: u32,
    icons: &mut CcsIconCache,
    images: &mut Assets<Image>,
    install: Option<&viewer::SharedInstall>,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: Val::Px(10.0),
            ..default()
        })
        .with_children(|sec| {
            sec.spawn((
                Text::new(heading),
                ui_theme::text_font(bold.or(font), 13.0),
                TextColor(ui_theme::TEXT_HEADER_CYAN),
            ));
            sec.spawn(ui_theme::divider_node());
            sec.spawn(Node {
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(18.0),
                ..default()
            })
            .with_children(|cards| {
                for entry in entries {
                    let selected = entry.id == selected_id && entry.enabled;
                    let border = if selected {
                        ui_theme::BORDER_GOLD
                    } else if entry.enabled {
                        ui_theme::BORDER_ACCENT
                    } else {
                        ui_theme::BORDER_SUBTLE
                    };
                    let bg = if entry.enabled {
                        ui_theme::CARD_BG
                    } else {
                        Color::srgba(0.025, 0.052, 0.090, 0.55)
                    };
                    let label_color = if selected {
                        ui_theme::TEXT_HEADER_GOLD
                    } else if entry.enabled {
                        ui_theme::TEXT_PRIMARY
                    } else {
                        ui_theme::TEXT_MUTED
                    };

                    let tex = icons
                        .load_larger(entry.icon, install, images)
                        .or_else(|| icons.faction_emblem(2, install, images));

                    cards
                        .spawn((
                            Button,
                            GameModeCard {
                                mode_id: entry.id,
                                enabled: entry.enabled,
                            },
                            card_target(entry, selected),
                            Node {
                                width: Val::Px(122.0),
                                flex_direction: FlexDirection::Column,
                                align_items: AlignItems::Center,
                                row_gap: Val::Px(8.0),
                                padding: UiRect::all(Val::Px(10.0)),
                                border: UiRect::all(Val::Px(if selected { 2.0 } else { 1.0 })),
                                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                                ..default()
                            },
                            BackgroundColor(bg),
                            BorderColor::all(border),
                        ))
                        .with_children(|card| {
                            card.spawn((
                                Node {
                                    width: Val::Px(68.0),
                                    height: Val::Px(68.0),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border: UiRect::all(Val::Px(1.0)),
                                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                                    ..default()
                                },
                                BackgroundColor(ui_theme::INPUT_BG),
                                BorderColor::all(border),
                            ))
                            .with_children(|slot| {
                                if let Some(handle) = tex {
                                    let mut img = ImageNode::new(handle);
                                    if !entry.enabled {
                                        img.color = Color::srgba(0.55, 0.62, 0.70, 0.50);
                                    }
                                    slot.spawn((
                                        img,
                                        Node {
                                            width: Val::Px(56.0),
                                            height: Val::Px(56.0),
                                            ..default()
                                        },
                                    ));
                                } else {
                                    let glyph = match entry.id {
                                        1 => "I",
                                        80 => "80",
                                        2 => "C",
                                        _ => "E",
                                    };
                                    slot.spawn((
                                        Text::new(glyph),
                                        ui_theme::text_font(bold.or(font), 22.0),
                                        TextColor(label_color),
                                    ));
                                }
                            });

                            card.spawn((
                                Text::new(entry.label),
                                ui_theme::text_font(bold.or(font), 11.0),
                                TextColor(label_color),
                            ));

                            if !entry.enabled {
                                card.spawn((
                                    Text::new("LOCKED"),
                                    ui_theme::text_font(font, 9.5),
                                    TextColor(ui_theme::TEXT_MUTED),
                                ));
                            }
                        });
                }
            });
        });
}

/// Handles clicks on Game Mode cards.
pub(super) fn handle_game_mode_clicks(
    query: Query<(&Interaction, &GameModeCard), Changed<Interaction>>,
) {
    for (interaction, card) in &query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        if card.enabled {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            ccs::push_action(CcsAction::SetGameMode(card.mode_id));
        } else {
            crate::ui_sound::request("play_gui_interface_error");
        }
    }
}
