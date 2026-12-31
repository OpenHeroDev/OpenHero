//! Step 2: Allegiance selection screen.
//!
//! Displays the Galactic Republic and Sith Empire faction emblems over the
//! transparent 3D hangar/starfield background. Single-click selects a faction
//! and double-click advances to Origin selection.

use bevy::prelude::*;

use crate::ccs::{self, CcsAction, CcsSnapshot};
use crate::flash::ui_theme;
use crate::menu_focus::{Dir, Neighbour};

use super::CcsUiState;
use super::icons::CcsIconCache;

const REPUBLIC: u32 = 2;
const EMPIRE: u32 = 3;

/// Marks a faction emblem button.
#[derive(Component, Clone, Copy)]
pub(crate) struct FactionButton(pub(super) u32);

/// Spawns the Allegiance selection layout inside the middle content container.
pub(super) fn spawn_allegiance(
    parent: &mut ChildSpawnerCommands,
    snap: &CcsSnapshot,
    icons: &mut CcsIconCache,
    images: &mut Assets<Image>,
    install: Option<&viewer::SharedInstall>,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(24.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.008, 0.016, 0.032, 0.30)),
        ))
        .with_children(|col| {
            col.spawn((
                Node {
                    width: Val::Px(380.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(8.0),
                    ..default()
                },
                BackgroundColor(Color::NONE),
            ))
            .with_children(|hdr| {
                hdr.spawn((
                    Text::new("CHOOSE YOUR ALLEGIANCE"),
                    ui_theme::text_font(bold.or(font), 16.0),
                    TextColor(ui_theme::TEXT_HEADER_CYAN),
                ));
                hdr.spawn(ui_theme::accent_divider_node(ui_theme::BORDER_PANEL));
            });

            col.spawn(Node {
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: Val::Px(48.0),
                ..default()
            })
            .with_children(|row| {
                spawn_faction_card(
                    row,
                    REPUBLIC,
                    "GALACTIC REPUBLIC",
                    Color::srgb(0.24, 0.62, 0.98),
                    snap.faction == REPUBLIC,
                    icons.faction_emblem(REPUBLIC, install, images),
                    font,
                    bold,
                );
                spawn_faction_card(
                    row,
                    EMPIRE,
                    "SITH EMPIRE",
                    Color::srgb(0.88, 0.24, 0.24),
                    snap.faction == EMPIRE,
                    icons.faction_emblem(EMPIRE, install, images),
                    font,
                    bold,
                );
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_faction_card(
    parent: &mut ChildSpawnerCommands,
    faction: u32,
    label: &str,
    accent: Color,
    selected: bool,
    emblem: Option<Handle<Image>>,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    let border = if selected {
        ui_theme::BORDER_GOLD
    } else {
        accent.with_alpha(0.35)
    };
    let bg = if selected {
        Color::srgba(0.04, 0.09, 0.16, 0.72)
    } else {
        Color::srgba(0.015, 0.032, 0.060, 0.42)
    };

    let mut target = super::target(super::faction_id(faction), "factions")
        .neighbour(Dir::Down, Neighbour::To(super::next_id()));
    if selected {
        target = target.first();
    }

    parent
        .spawn((
            Button,
            FactionButton(faction),
            target,
            Node {
                width: Val::Px(196.0),
                height: Val::Px(196.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                row_gap: Val::Px(12.0),
                padding: UiRect::all(Val::Px(16.0)),
                border: UiRect::all(Val::Px(2.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_LG),
                ..default()
            },
            BackgroundColor(bg),
            BorderColor::all(border),
        ))
        .with_children(|card| {
            if let Some(handle) = emblem {
                card.spawn((
                    ImageNode::new(handle),
                    Node {
                        width: Val::Px(120.0),
                        height: Val::Px(120.0),
                        ..default()
                    },
                ));
            } else {
                let monogram = if faction == EMPIRE { "SE" } else { "GR" };
                card.spawn((
                    Node {
                        width: Val::Px(120.0),
                        height: Val::Px(120.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(2.0)),
                        border_radius: ui_theme::radius(60.0),
                        ..default()
                    },
                    BackgroundColor(accent.with_alpha(0.18)),
                    BorderColor::all(accent),
                ))
                .with_children(|circle| {
                    circle.spawn((
                        Text::new(monogram),
                        ui_theme::text_font(bold.or(font), 34.0),
                        TextColor(accent),
                    ));
                });
            }

            card.spawn((
                Text::new(label),
                ui_theme::text_font(bold.or(font), 13.0),
                TextColor(if selected {
                    ui_theme::TEXT_HEADER_GOLD
                } else {
                    ui_theme::TEXT_PRIMARY
                }),
            ));
        });
}

/// Handles single-click selection and double-click advance on faction emblems.
pub(super) fn handle_allegiance_clicks(
    time: &Time,
    state: &mut CcsUiState,
    query: Query<(&Interaction, &FactionButton), Changed<Interaction>>,
) {
    let now = time.elapsed_secs_f64();
    for (interaction, btn) in &query {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let is_double = state
            .last_faction_click
            .is_some_and(|(prev, ts)| prev == btn.0 && (now - ts) < 0.42);
        state.last_faction_click = Some((btn.0, now));

        ccs::push_action(CcsAction::SetFaction(btn.0));
        if is_double {
            crate::ui_sound::request("play_gui_interface_characterselect_progress");
            ccs::push_action(CcsAction::StepForward);
            state.last_faction_click = None;
        } else {
            crate::ui_sound::request("play_gui_interface_buttonclick");
        }
    }
}
