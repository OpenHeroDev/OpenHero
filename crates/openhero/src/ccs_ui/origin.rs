//! Step 3: Origin Story and Combat Style selection screen.
//!
//! Left panel displays the 4 faction Origin Story tiles and 8 Combat Style
//! tiles using `/resources/gfx/icons/character/<icon>.dds` via
//! [`CcsIconCache`], matching SWTOR's live `bwaui_character_create` movie.
//! The center remains transparent for the 3D hangar character preview, and the
//! right panel displays origin lore, style summary, and three discipline rows.

use bevy::prelude::*;

use crate::ccs::{self, CcsAction, CcsSnapshot};
use crate::flash::ui_theme;
use crate::menu_focus::MenuTarget;

use super::icons::CcsIconCache;

/// Identifies a clickable Origin Story tile.
#[derive(Component, Clone, Copy)]
pub(crate) struct OriginTileButton(pub(super) usize);

/// Identifies a clickable Combat Style tile.
#[derive(Component, Clone, Copy)]
pub(crate) struct StyleTileButton(pub(super) usize);

/// Spawns the Origin and Combat Style layout inside the middle content container.
pub(super) fn spawn_origin(
    parent: &mut ChildSpawnerCommands,
    snap: &CcsSnapshot,
    icons: &mut CcsIconCache,
    images: &mut Assets<Image>,
    install: Option<&viewer::SharedInstall>,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    let origins = ccs::origins_for_faction(snap.faction);
    let styles = ccs::styles_for_origin(snap.origin);
    let selected_origin = origins
        .iter()
        .find(|o| o.index == snap.origin)
        .or_else(|| origins.first());
    let selected_style = styles
        .iter()
        .find(|s| s.index == snap.style)
        .or_else(|| styles.first());

    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Stretch,
                padding: UiRect::axes(Val::Px(24.0), Val::Px(16.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
        ))
        .with_children(|row| {
            // Left panel: Origin Story and Combat Style grids.
            // Exact width = 4*74 + 3*8 (320px grid) + 2*14 (padding) + 2*1 (border) = 350px.
            row.spawn((
                super::CcsUiPanel,
                Node {
                    width: Val::Px(350.0),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(18.0),
                    padding: UiRect::all(Val::Px(14.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                    overflow: Overflow::clip_y(),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.018, 0.042, 0.078, 0.72)),
                BorderColor::all(ui_theme::BORDER_SUBTLE),
            ))
            .with_children(|left| {
                // Origin Stories (4-column row).
                left.spawn((
                    Text::new("CHOOSE YOUR ORIGIN STORY"),
                    ui_theme::text_font(bold.or(font), 13.0),
                    TextColor(ui_theme::TEXT_HEADER_CYAN),
                ));
                left.spawn(ui_theme::divider_node());
                left.spawn(Node {
                    width: Val::Px(320.0),
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(8.0),
                    ..default()
                })
                .with_children(|grid| {
                    for origin in &origins {
                        let selected = origin.index == snap.origin;
                        let tex = icons.load_character(origin.icon, install, images);
                        let mut target = super::target(super::origin_id(origin.index), "origins");
                        if selected {
                            target = target.first();
                        }
                        spawn_choice_tile(
                            grid,
                            (OriginTileButton(origin.index), target),
                            &origin.name,
                            tex,
                            selected,
                            font,
                            bold,
                        );
                    }
                });

                // Combat Styles (4-column x 2-row grid).
                left.spawn((
                    Text::new("CHOOSE YOUR STYLE"),
                    ui_theme::text_font(bold.or(font), 13.0),
                    TextColor(ui_theme::TEXT_HEADER_CYAN),
                ));
                left.spawn(ui_theme::divider_node());
                left.spawn(Node {
                    width: Val::Px(320.0),
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(8.0),
                    ..default()
                })
                .with_children(|grid| {
                    for style in &styles {
                        let selected = style.index == snap.style;
                        let tex = icons.load_character(style.icon, install, images);
                        spawn_choice_tile(
                            grid,
                            (
                                StyleTileButton(style.index),
                                super::target(super::style_id(style.index), "styles"),
                            ),
                            &style.name,
                            tex,
                            selected,
                            font,
                            bold,
                        );
                    }
                });
            });

            // Center spacer: keeps the 3D character preview completely unobstructed.
            row.spawn((
                Node {
                    flex_grow: 1.0,
                    min_width: Val::Px(120.0),
                    ..default()
                },
                BackgroundColor(Color::NONE),
            ));

            // Right panel: Origin & Style descriptions and Discipline list.
            row.spawn((
                super::CcsUiPanel,
                Node {
                    width: Val::Percent(30.0),
                    min_width: Val::Px(290.0),
                    max_width: Val::Px(410.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    padding: UiRect::all(Val::Px(16.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                    overflow: Overflow::clip_y(),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.018, 0.042, 0.078, 0.72)),
                BorderColor::all(ui_theme::BORDER_SUBTLE),
            ))
            .with_children(|right| {
                if let Some(orig) = selected_origin {
                    let allegiance_color = if snap.faction == 3 {
                        Color::srgb(0.92, 0.34, 0.32)
                    } else {
                        ui_theme::TEXT_HEADER_CYAN
                    };
                    right.spawn((
                        Text::new(orig.you_are.to_ascii_uppercase()),
                        ui_theme::text_font(font, 12.0),
                        TextColor(ui_theme::TEXT_HEADER_CYAN),
                    ));
                    right.spawn((
                        Text::new(orig.name.to_ascii_uppercase()),
                        ui_theme::text_font(bold.or(font), 26.0),
                        TextColor(ui_theme::TEXT_PRIMARY),
                    ));
                    right.spawn((
                        Text::new(orig.line.to_ascii_uppercase()),
                        ui_theme::text_font(bold.or(font), 12.0),
                        TextColor(allegiance_color),
                    ));
                    right.spawn(ui_theme::accent_divider_node(ui_theme::BORDER_PANEL));
                    right.spawn((
                        Text::new(orig.desc.clone()),
                        ui_theme::text_font(font, 13.0),
                        TextColor(ui_theme::TEXT_PRIMARY),
                    ));
                }

                if let Some(st) = selected_style {
                    right.spawn((
                        Text::new(st.desc.clone()),
                        ui_theme::text_font(font, 12.5),
                        TextColor(ui_theme::TEXT_COUNT),
                    ));
                    right.spawn(ui_theme::divider_node());

                    for disc in &st.disciplines {
                        let role_tex = icons.role_icon(disc.role, install, images);
                        right
                            .spawn(Node {
                                width: Val::Percent(100.0),
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(10.0),
                                padding: UiRect::vertical(Val::Px(4.0)),
                                ..default()
                            })
                            .with_children(|drow| {
                                if let Some(handle) = role_tex {
                                    drow.spawn((
                                        ImageNode::new(handle),
                                        Node {
                                            width: Val::Px(28.0),
                                            height: Val::Px(28.0),
                                            flex_shrink: 0.0,
                                            ..default()
                                        },
                                    ));
                                } else {
                                    let (glyph, tint) = match disc.role {
                                        2 => ("+", ui_theme::TEXT_SUCCESS),
                                        3 => ("S", ui_theme::TEXT_HEADER_CYAN),
                                        _ => ("X", ui_theme::TEXT_DANGER),
                                    };
                                    drow.spawn((
                                        Node {
                                            width: Val::Px(28.0),
                                            height: Val::Px(28.0),
                                            flex_shrink: 0.0,
                                            justify_content: JustifyContent::Center,
                                            align_items: AlignItems::Center,
                                            border: UiRect::all(Val::Px(1.0)),
                                            border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                                            ..default()
                                        },
                                        BackgroundColor(ui_theme::CARD_BG),
                                        BorderColor::all(tint),
                                    ))
                                    .with_children(|b| {
                                        b.spawn((
                                            Text::new(glyph),
                                            ui_theme::text_font(bold.or(font), 13.0),
                                            TextColor(tint),
                                        ));
                                    });
                                }

                                drow.spawn(Node {
                                    flex_direction: FlexDirection::Column,
                                    flex_grow: 1.0,
                                    ..default()
                                })
                                .with_children(|col| {
                                    col.spawn((
                                        Text::new(disc.name.to_ascii_uppercase()),
                                        ui_theme::text_font(bold.or(font), 12.5),
                                        TextColor(ui_theme::TEXT_PRIMARY),
                                    ));
                                    col.spawn((
                                        Text::new(disc.line.to_ascii_uppercase()),
                                        ui_theme::text_font(font, 10.5),
                                        TextColor(ui_theme::TEXT_HEADER_CYAN),
                                    ));
                                });
                            });
                    }
                }
            });
        });
}

fn spawn_choice_tile(
    parent: &mut ChildSpawnerCommands,
    marker: (impl Component, MenuTarget),
    label: &str,
    texture: Option<Handle<Image>>,
    selected: bool,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    let border = if selected {
        ui_theme::BORDER_GOLD
    } else {
        ui_theme::BORDER_PANEL
    };

    parent
        .spawn((
            Button,
            marker,
            Node {
                width: Val::Px(74.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(4.0),
                padding: UiRect::all(Val::Px(4.0)),
                border: UiRect::all(Val::Px(if selected { 2.0 } else { 1.0 })),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                ..default()
            },
            BackgroundColor(if selected {
                ui_theme::ROW_SELECTED_BG
            } else {
                ui_theme::CARD_BG
            }),
            BorderColor::all(border),
        ))
        .with_children(|tile| {
            if let Some(handle) = texture {
                tile.spawn((
                    ImageNode::new(handle),
                    Node {
                        width: Val::Px(62.0),
                        height: Val::Px(62.0),
                        ..default()
                    },
                ));
            } else {
                let initials: String = label
                    .split_whitespace()
                    .filter_map(|w| w.chars().next())
                    .take(2)
                    .collect();
                tile.spawn((
                    Node {
                        width: Val::Px(62.0),
                        height: Val::Px(62.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(ui_theme::INPUT_BG),
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new(initials),
                        ui_theme::text_font(bold.or(font), 16.0),
                        TextColor(ui_theme::TEXT_HEADER_CYAN),
                    ));
                });
            }

            tile.spawn((
                Text::new(label),
                ui_theme::text_font(font, 10.0),
                TextLayout {
                    justify: Justify::Center,
                    ..default()
                },
                TextColor(if selected {
                    ui_theme::TEXT_HEADER_GOLD
                } else {
                    ui_theme::TEXT_PRIMARY
                }),
            ));
        });
}

/// Handles clicks on Origin Story and Combat Style tiles.
pub(super) fn handle_origin_clicks(
    origins: Query<(&Interaction, &OriginTileButton), Changed<Interaction>>,
    styles: Query<(&Interaction, &StyleTileButton), Changed<Interaction>>,
) {
    for (interaction, tile) in &origins {
        if *interaction == Interaction::Pressed {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            ccs::push_action(CcsAction::SetOrigin(tile.0));
        }
    }
    for (interaction, tile) in &styles {
        if *interaction == Interaction::Pressed {
            crate::ui_sound::request("play_gui_interface_buttonclick");
            ccs::push_action(CcsAction::SetStyle(tile.0));
        }
    }
}
