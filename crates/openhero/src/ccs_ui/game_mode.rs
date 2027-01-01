//! Step 1: Game Mode selection screen.
//!
//! Displays the Starting Path choices (Full Campaign and Boosted Start) and
//! Venture Difficulties (Classic and Expert), alongside the mode lore panel
//! read from SWTOR's `str/gui/charactercreate` table. Under it are the choices
//! that OpenHero adds: the difficulty and how abilities are learned.

use bevy::prelude::*;
use input::options::Difficulty;

use crate::ccs::{self, CcsAction, CcsSnapshot};
use crate::flash::ui_theme;
use crate::menu_focus::{Dir, MenuTarget, Neighbour, TargetId};

use super::icons::CcsIconCache;

/// Identifies a clickable or inspectable Game Mode card.
#[derive(Component, Clone, Copy)]
pub(crate) struct GameModeCard {
    pub(super) mode_id: u32,
    pub(super) enabled: bool,
}

/// A button of OpenHero's own choices.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    Difficulty(Difficulty),
    AbilitiesByLevel(bool),
}

impl Choice {
    /// For the menu focus. Each row of buttons is a list of its own.
    pub(super) fn id(self) -> TargetId {
        let list = self.list();
        match self {
            Choice::Difficulty(difficulty) => TargetId::of(list, difficulty.name()),
            Choice::AbilitiesByLevel(true) => TargetId::of(list, "by_level"),
            Choice::AbilitiesByLevel(false) => TargetId::of(list, "all"),
        }
    }

    fn list(self) -> &'static str {
        match self {
            Choice::Difficulty(_) => "difficulty",
            Choice::AbilitiesByLevel(_) => "abilities",
        }
    }
}

/// The difficulties to choose from. The sliders in Preferences allow others.
pub(super) const DIFFICULTIES: [Difficulty; 5] = [
    Difficulty::Story,
    Difficulty::Normal,
    Difficulty::Hard,
    Difficulty::Veteran,
    Difficulty::Master,
];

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

            // Right column: Mode lore and level summary, and OpenHero's choices.
            row.spawn(Node {
                width: Val::Percent(44.0),
                min_width: Val::Px(320.0),
                max_width: Val::Px(540.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(14.0),
                ..default()
            })
            .with_children(|column| {
                column
                    .spawn(Node {
                        width: Val::Percent(100.0),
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
                spawn_choices(column, snap, font, bold);
            });
        });
}

/// The difficulty and how abilities are learned, each with a line about what is
/// chosen.
fn spawn_choices(
    parent: &mut ChildSpawnerCommands,
    snap: &CcsSnapshot,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    let heading = |to: &mut ChildSpawnerCommands, text: &str| {
        to.spawn((
            Text::new(text),
            ui_theme::text_font(bold.or(font), 13.0),
            TextColor(ui_theme::TEXT_HEADER_CYAN),
        ));
    };
    let line = |to: &mut ChildSpawnerCommands, text: &str, color: Color| {
        to.spawn((
            Text::new(text),
            ui_theme::text_font(font, 12.5),
            TextColor(color),
        ));
    };
    let buttons = |to: &mut ChildSpawnerCommands, choices: &[(Choice, &str, bool)]| {
        to.spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(6.0),
            ..default()
        })
        .with_children(|row| {
            for (choice, label, chosen) in choices {
                let (bg, border, _) = ui_theme::pill_colors(*chosen);
                row.spawn((
                    Button,
                    *choice,
                    super::target(choice.id(), choice.list()),
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        height: Val::Px(32.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(if *chosen { 2.0 } else { 1.0 })),
                        border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                        ..default()
                    },
                    BackgroundColor(bg),
                    BorderColor::all(if *chosen {
                        ui_theme::BORDER_GOLD
                    } else {
                        border
                    }),
                ))
                .with_children(|button| {
                    button.spawn((
                        Text::new(*label),
                        ui_theme::text_font(bold.or(font), 12.0),
                        TextColor(if *chosen {
                            ui_theme::TEXT_HEADER_GOLD
                        } else {
                            ui_theme::TEXT_PRIMARY
                        }),
                    ));
                });
            }
        });
    };

    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                padding: UiRect::axes(Val::Px(20.0), Val::Px(14.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                ..default()
            },
            BackgroundColor(Color::srgba(0.022, 0.050, 0.092, 0.72)),
            BorderColor::all(ui_theme::BORDER_SUBTLE),
        ))
        .with_children(|card| {
            heading(card, "DIFFICULTY");
            let list =
                DIFFICULTIES.map(|d| (Choice::Difficulty(d), d.name(), d == snap.difficulty));
            buttons(card, &list);
            line(card, snap.difficulty.text(), ui_theme::TEXT_PRIMARY);

            heading(card, "ABILITIES");
            let by_level = snap.abilities_by_level;
            buttons(
                card,
                &[
                    (Choice::AbilitiesByLevel(true), "Learn by Level", by_level),
                    (
                        Choice::AbilitiesByLevel(false),
                        "All From the Start",
                        !by_level,
                    ),
                ],
            );
            line(
                card,
                if by_level {
                    "You start with the abilities of level 1 and get the others as you level up."
                } else {
                    "You have every ability of your class from the first fight on."
                },
                ui_theme::TEXT_PRIMARY,
            );
            line(
                card,
                "You can change both later: Preferences, Addons, Combat.",
                ui_theme::TEXT_MUTED,
            );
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

/// Handles clicks on OpenHero's own choices.
pub(super) fn handle_choices(query: Query<(&Interaction, &Choice), Changed<Interaction>>) {
    for (interaction, choice) in &query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        crate::ui_sound::request("play_gui_interface_buttonclick");
        ccs::push_action(match *choice {
            Choice::Difficulty(difficulty) => CcsAction::SetDifficulty(difficulty),
            Choice::AbilitiesByLevel(on) => CcsAction::SetAbilitiesByLevel(on),
        });
    }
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
