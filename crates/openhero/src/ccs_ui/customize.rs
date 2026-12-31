//! Step 4 (`Customize`) character creator screen.
//!
//! Renders the left `SPECIES` grid and `IDENTITY` (Male/Female + `PLAY VOICE`)
//! controls, a transparent center spacer (shared viewport rotation/zoom lives
//! in `ccs_ui::mod`), and the complete unclipped right-hand customization panel
//! (`NAME` input, random-name button, validation error banner, `RANDOMIZE`
//! button, and scrollable `CustomizeSlider` list with scrollbar).

use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;

use crate::ccs::{self, BackgroundInfo, CcsAction, CcsSnapshot, CcsStep};
use crate::flash::ui_theme::{
    BORDER_DANGER, BORDER_GOLD, BORDER_PANEL, ButtonKind, RADIUS_MD, RADIUS_SM, TEXT_DANGER,
    TEXT_HEADER_CYAN, TEXT_MUTED, TEXT_PRIMARY, accent_divider_node, button_colors,
    button_gradient, card_gradient, card_shadow, gold_glow, input_colors, panel_gradient,
    pill_colors, radius, text_font,
};
use crate::flash::window_frame::FrameMenus;
use crate::menu_focus::{MenuHand, TargetId, ids};
use crate::ui_sound;

use super::CcsUiState;
use super::icons::CcsIconCache;
use super::sliders::spawn_slider_list;

const MALE_GENDER: u32 = 1;
const FEMALE_GENDER: u32 = 2;
const MAX_NAME_CHARS: usize = 21;

/// The name field, for the menu focus.
fn name_id() -> TargetId {
    "name/field".into()
}

#[derive(Component)]
pub(crate) struct CustomizeRoot;

#[derive(Component)]
pub(super) struct SpeciesTile {
    id: u32,
    label: String,
}

#[derive(Component)]
pub(super) struct SpeciesTooltipText;

#[derive(Component)]
pub(super) struct GenderBtn {
    gender: u32,
}

#[derive(Component)]
pub(super) struct PlayVoiceBtn;

#[derive(Component)]
pub(super) struct NameInputBox;

#[derive(Component)]
pub(super) struct NameInputText;

#[derive(Component)]
pub(super) struct RandomNameBtn;

#[derive(Component)]
pub(super) struct NameErrorBanner;

#[derive(Component)]
pub(super) struct NameErrorText;

#[derive(Component)]
pub(super) struct RandomizeBtn;

#[derive(Default)]
pub(crate) struct CustomizeInputState {
    last_revision: u64,
    last_focused: bool,
    caret_timer: f32,
    caret_visible: bool,
    name_error_dismissed: bool,
    last_name_state: Option<(u64, bool, bool)>,
}

fn species_tile_border(selected: bool) -> Color {
    if selected { BORDER_GOLD } else { BORDER_PANEL }
}

fn species_initials(label: &str) -> String {
    label
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

/// Spawns the complete Step 4 (`Customize`) layout inside the step content container.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_customize(
    parent: &mut ChildSpawnerCommands,
    snap: &CcsSnapshot,
    icons: &mut CcsIconCache,
    images: &mut Assets<Image>,
    install: Option<&viewer::SharedInstall>,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    let backgrounds = ccs::backgrounds_for_origin(snap.origin);

    parent
        .spawn((
            CustomizeRoot,
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Stretch,
                padding: UiRect::axes(Val::Px(20.0), Val::Px(8.0)),
                column_gap: Val::Px(16.0),
                ..default()
            },
        ))
        .with_children(|root| {
            // 1. Left column: unified SPECIES grid + IDENTITY (Male/Female + PLAY VOICE).
            root.spawn(Node {
                width: Val::Px(284.0),
                min_width: Val::Px(250.0),
                flex_shrink: 0.0,
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                row_gap: Val::Px(10.0),
                ..default()
            })
            .with_children(|left| {
                // Unified Species panel.
                left.spawn((
                    super::CcsUiPanel,
                    Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(8.0),
                        padding: UiRect::all(Val::Px(10.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: radius(RADIUS_MD),
                        flex_shrink: 1.0,
                        min_height: Val::Px(0.0),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    panel_gradient(),
                    BorderColor::all(BORDER_PANEL),
                    card_shadow(),
                ))
                .with_children(|species_card| {
                    species_card.spawn((
                        Text::new("SPECIES"),
                        text_font(bold.or(font), 13.0),
                        TextColor(TEXT_HEADER_CYAN),
                    ));

                    species_card
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            flex_wrap: FlexWrap::Wrap,
                            column_gap: Val::Px(6.0),
                            row_gap: Val::Px(6.0),
                            width: Val::Percent(100.0),
                            ..default()
                        })
                        .with_children(|grid| {
                            for bg in &backgrounds {
                                spawn_species_tile(
                                    grid,
                                    bg,
                                    bg.id == snap.background_id,
                                    icons,
                                    images,
                                    install,
                                    font,
                                );
                            }
                        });

                    let selected_label = backgrounds
                        .iter()
                        .find(|b| b.id == snap.background_id)
                        .map(|b| b.label.clone())
                        .unwrap_or_default();
                    species_card.spawn((
                        SpeciesTooltipText,
                        Text::new(selected_label),
                        text_font(font, 11.0),
                        TextColor(TEXT_MUTED),
                    ));
                });

                // Identity panel (Male/Female + PLAY VOICE).
                left.spawn((
                    super::CcsUiPanel,
                    Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: Val::Px(8.0),
                        padding: UiRect::all(Val::Px(10.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: radius(RADIUS_MD),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    panel_gradient(),
                    BorderColor::all(BORDER_PANEL),
                    card_shadow(),
                ))
                .with_children(|identity| {
                    identity.spawn((
                        Text::new("IDENTITY"),
                        text_font(bold.or(font), 12.0),
                        TextColor(TEXT_HEADER_CYAN),
                    ));

                    identity
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            column_gap: Val::Px(8.0),
                            width: Val::Percent(100.0),
                            ..default()
                        })
                        .with_children(|row| {
                            spawn_gender_button(
                                row,
                                MALE_GENDER,
                                "MALE",
                                snap.gender == MALE_GENDER,
                                bold.or(font),
                            );
                            spawn_gender_button(
                                row,
                                FEMALE_GENDER,
                                "FEMALE",
                                snap.gender == FEMALE_GENDER,
                                bold.or(font),
                            );
                        });

                    let (voice_bg, voice_border, voice_text) =
                        button_colors(ButtonKind::Secondary, true);
                    identity
                        .spawn((
                            PlayVoiceBtn,
                            Button,
                            super::target("identity/voice", "identity").click("Listen"),
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(30.0),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: radius(RADIUS_SM),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(voice_bg),
                            BorderColor::all(voice_border),
                            button_gradient(ButtonKind::Secondary),
                        ))
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new("PLAY VOICE"),
                                text_font(bold.or(font), 12.0),
                                TextColor(voice_text),
                            ));
                        });
                });
            });

            // 2. Center spacer: transparent flex spacer so shared shell viewport drag/zoom passes through.
            root.spawn(Node {
                flex_grow: 1.0,
                min_width: Val::Px(260.0),
                height: Val::Percent(100.0),
                ..default()
            });

            // 3. Right-hand customization panel (unclipped across 1280x720..=3840x2160).
            root.spawn((
                super::CcsUiPanel,
                Node {
                    width: Val::Px(400.0),
                    min_width: Val::Px(340.0),
                    max_width: Val::Px(440.0),
                    flex_shrink: 0.0,
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    padding: UiRect::all(Val::Px(12.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: radius(RADIUS_MD),
                    overflow: Overflow::clip(),
                    ..default()
                },
                panel_gradient(),
                BorderColor::all(BORDER_PANEL),
                card_shadow(),
            ))
            .with_children(|right| {
                // Name header + shuffle button.
                right
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        width: Val::Percent(100.0),
                        flex_shrink: 0.0,
                        ..default()
                    })
                    .with_children(|hdr| {
                        hdr.spawn((
                            Text::new("NAME"),
                            text_font(bold.or(font), 13.0),
                            TextColor(TEXT_HEADER_CYAN),
                        ));

                        let (r_bg, r_border, r_text) = button_colors(ButtonKind::Ghost, true);
                        hdr.spawn((
                            RandomNameBtn,
                            Button,
                            super::target("name/random", "name").click("Random name"),
                            Node {
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: radius(RADIUS_SM),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(r_bg),
                            BorderColor::all(r_border),
                        ))
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new("RANDOM NAME"),
                                text_font(font, 11.0),
                                TextColor(r_text),
                            ));
                        });
                    });

                // Name text input box.
                let (in_bg, in_border) = input_colors(false);
                right
                    .spawn((
                        NameInputBox,
                        Button,
                        super::target(name_id(), "name").click("Type").text(),
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(32.0),
                            padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: radius(RADIUS_SM),
                            align_items: AlignItems::Center,
                            flex_shrink: 0.0,
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(in_bg),
                        BorderColor::all(in_border),
                    ))
                    .with_children(|box_node| {
                        let (display, color) = if snap.name.is_empty() {
                            ("Enter character name...".to_string(), TEXT_MUTED)
                        } else {
                            (snap.name.clone(), TEXT_PRIMARY)
                        };
                        box_node.spawn((
                            NameInputText,
                            Text::new(display),
                            text_font(font, 14.0),
                            TextColor(color),
                        ));
                    });

                // Validation error banner (collapsed unless snap.name_error is Some).
                let has_err = snap.name_error.is_some();
                right
                    .spawn((
                        NameErrorBanner,
                        Node {
                            width: Val::Percent(100.0),
                            padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: radius(RADIUS_SM),
                            display: if has_err {
                                Display::Flex
                            } else {
                                Display::None
                            },
                            flex_shrink: 0.0,
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.28, 0.085, 0.095, 0.94)),
                        BorderColor::all(BORDER_DANGER),
                    ))
                    .with_children(|banner| {
                        banner.spawn((
                            NameErrorText,
                            Text::new(snap.name_error.clone().unwrap_or_default()),
                            text_font(font, 11.0),
                            TextColor(TEXT_DANGER),
                        ));
                    });

                // RANDOMIZE appearance button.
                let (rand_bg, rand_border, rand_text) = button_colors(ButtonKind::Primary, true);
                right
                    .spawn((
                        RandomizeBtn,
                        Button,
                        super::target("name/randomize", "name").click("Randomize"),
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(30.0),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: radius(RADIUS_SM),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            flex_shrink: 0.0,
                            ..default()
                        },
                        BackgroundColor(rand_bg),
                        BorderColor::all(rand_border),
                        button_gradient(ButtonKind::Primary),
                    ))
                    .with_children(|btn| {
                        btn.spawn((
                            Text::new("RANDOMIZE"),
                            text_font(bold.or(font), 12.0),
                            TextColor(rand_text),
                        ));
                    });

                right.spawn(accent_divider_node(BORDER_PANEL));

                // Scrollable CustomizeSlider list with vertical scrollbar.
                spawn_slider_list(right, &snap.sliders, font, bold);
            });
        });
}

fn spawn_species_tile(
    grid: &mut ChildSpawnerCommands,
    bg: &BackgroundInfo,
    selected: bool,
    icons: &mut CcsIconCache,
    images: &mut Assets<Image>,
    install: Option<&viewer::SharedInstall>,
    font: Option<&Handle<Font>>,
) {
    let icon_handle = icons.load_larger(&bg.image, install, images);
    let border = species_tile_border(selected);
    let mut target = super::target(TargetId::of("species", bg.id), "species");
    if selected {
        target = target.first();
    }

    let mut entity = grid.spawn((
        SpeciesTile {
            id: bg.id,
            label: bg.label.clone(),
        },
        Button,
        target,
        Node {
            width: Val::Px(58.0),
            height: Val::Px(58.0),
            border: UiRect::all(Val::Px(if selected { 2.0 } else { 1.0 })),
            border_radius: radius(RADIUS_SM),
            position_type: PositionType::Relative,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            overflow: Overflow::clip(),
            ..default()
        },
        card_gradient(),
        BorderColor::all(border),
    ));
    if selected {
        entity.insert(gold_glow());
    }

    entity.with_children(|tile| {
        if let Some(handle) = icon_handle {
            tile.spawn((
                ImageNode::new(handle),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
            ));
        } else {
            tile.spawn((
                Text::new(species_initials(&bg.label)),
                text_font(font, 14.0),
                TextColor(TEXT_PRIMARY),
            ));
        }
    });
}

fn spawn_gender_button(
    row: &mut ChildSpawnerCommands,
    gender: u32,
    label: &str,
    active: bool,
    font: Option<&Handle<Font>>,
) {
    let (bg, border, text_color) = pill_colors(active);
    row.spawn((
        GenderBtn { gender },
        Button,
        super::target(TargetId::of("identity", gender), "identity"),
        Node {
            flex_grow: 1.0,
            height: Val::Px(30.0),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: radius(RADIUS_SM),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(bg),
        BorderColor::all(border),
    ))
    .with_children(|btn| {
        btn.spawn((
            Text::new(label),
            text_font(font, 12.0),
            TextColor(text_color),
        ));
    });
}

/// Input resources for [`update_customize`].
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct CustomizeInput<'w, 's> {
    time: Res<'w, Time>,
    hand: MenuHand<'w, 's>,
    typed: MessageReader<'w, 's, KeyboardInput>,
    menus: FrameMenus<'w, 's>,
}

/// Click queries for [`update_customize`].
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct CustomizeClicks<'w, 's> {
    species_clicks:
        Query<'w, 's, (&'static Interaction, &'static SpeciesTile), Changed<Interaction>>,
    gender_clicks: Query<'w, 's, (&'static Interaction, &'static GenderBtn), Changed<Interaction>>,
    voice_q: Query<'w, 's, &'static Interaction, (With<PlayVoiceBtn>, Changed<Interaction>)>,
    rand_name_q: Query<'w, 's, &'static Interaction, (With<RandomNameBtn>, Changed<Interaction>)>,
    randomize_q: Query<'w, 's, &'static Interaction, (With<RandomizeBtn>, Changed<Interaction>)>,
}

/// Visual node queries for [`update_customize`].
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct CustomizeNodes<'w, 's> {
    species_q: Query<
        'w,
        's,
        (
            &'static Interaction,
            &'static SpeciesTile,
            &'static mut BorderColor,
            &'static mut Node,
        ),
    >,
    tooltip_q: Query<
        'w,
        's,
        &'static mut Text,
        (
            With<SpeciesTooltipText>,
            Without<NameInputText>,
            Without<NameErrorText>,
        ),
    >,
    gender_q: Query<
        'w,
        's,
        (
            &'static GenderBtn,
            &'static mut BackgroundColor,
            &'static mut BorderColor,
        ),
        (Without<SpeciesTile>, Without<NameInputBox>),
    >,
    name_box_q: Query<
        'w,
        's,
        (
            &'static Interaction,
            &'static ComputedNode,
            &'static UiGlobalTransform,
            &'static mut BackgroundColor,
            &'static mut BorderColor,
        ),
        (With<NameInputBox>, Without<GenderBtn>, Without<SpeciesTile>),
    >,
    name_text_q: Query<
        'w,
        's,
        (&'static mut Text, &'static mut TextColor),
        (
            With<NameInputText>,
            Without<SpeciesTooltipText>,
            Without<NameErrorText>,
        ),
    >,
    error_banner_q: Query<'w, 's, &'static mut Node, (With<NameErrorBanner>, Without<SpeciesTile>)>,
    error_text_q: Query<
        'w,
        's,
        &'static mut Text,
        (
            With<NameErrorText>,
            Without<SpeciesTooltipText>,
            Without<NameInputText>,
        ),
    >,
}

/// Interactive system for Step 4 (`Customize`): handles species selection, gender
/// and voice playback, `NAME` keyboard input, `RANDOMIZE`, and live
/// synchronization from `ccs::snapshot()`.
#[allow(clippy::type_complexity)]
pub(crate) fn update_customize(
    mut input: CustomizeInput,
    mut ui_state: ResMut<CcsUiState>,
    mut state: Local<CustomizeInputState>,
    root_q: Query<(), With<CustomizeRoot>>,
    clicks: CustomizeClicks,
    mut nodes: CustomizeNodes,
) {
    if !ccs::active() || root_q.is_empty() {
        input.typed.clear();
        *state = CustomizeInputState::default();
        return;
    }

    if ccs::step() != CcsStep::Customize {
        input.typed.clear();
        return;
    }

    let mut snap_cache: Option<crate::ccs::CcsSnapshot> = None;

    let cursor = input.hand.cursor_physical();

    // Species tile hover tooltip & click selection (fires once per press).
    let mut hovered_species: Option<String> = None;
    for (inter, tile, _, _) in &nodes.species_q {
        if *inter == Interaction::Hovered {
            hovered_species = Some(tile.label.clone());
        }
    }
    for (inter, tile) in &clicks.species_clicks {
        if *inter == Interaction::Pressed {
            ccs::push_action(CcsAction::SetBackground(tile.id));
            ui_sound::request("play_gui_interface_buttonclick");
        }
    }
    if let Some(tip) = hovered_species {
        for mut text in &mut nodes.tooltip_q {
            text.0 = tip.clone();
        }
    }

    // Gender toggles (fires once per press).
    for (inter, btn) in &clicks.gender_clicks {
        if *inter == Interaction::Pressed {
            ccs::push_action(CcsAction::SetGender(btn.gender));
            ui_sound::request("play_gui_interface_buttonclick");
        }
    }

    // Play Voice.
    if clicks.voice_q.iter().any(|i| *i == Interaction::Pressed) {
        ccs::push_action(CcsAction::PlayVoice);
    }

    // Random Name.
    if clicks
        .rand_name_q
        .iter()
        .any(|i| *i == Interaction::Pressed)
    {
        state.name_error_dismissed = false;
        ccs::push_action(CcsAction::RandomName);
        ui_sound::request("play_gui_interface_buttonclick");
    }

    // Randomize Appearance.
    if clicks
        .randomize_q
        .iter()
        .any(|i| *i == Interaction::Pressed)
    {
        ccs::push_action(CcsAction::RandomizeAppearance);
        ui_sound::request("play_gui_interface_buttonclick");
    }

    // Name input focus management. A press on the on-screen keyboard is
    // beside the name box, but it is for the name.
    let on_keyboard = input.menus.keyboard_open();
    if input.hand.just_pressed(MouseButton::Left) && !on_keyboard {
        let clicked_name_box = cursor.is_some_and(|pos| {
            nodes
                .name_box_q
                .iter()
                .any(|(_, node, at, _, _)| node.contains_point(*at, pos))
        });
        if clicked_name_box {
            ui_state.name_focused = true;
            state.caret_timer = 0.0;
            state.caret_visible = true;
        } else if ui_state.name_focused {
            ui_state.name_focused = false;
        }
    }
    // The D-pad went on to another button. The typing does not end when the
    // on-screen keyboard closes: its Enter key comes one frame later and does
    // that. Without the typing, that key would go to the next step.
    if !on_keyboard
        && input
            .menus
            .focused(ids::CHARACTER_CREATOR)
            .is_some_and(|id| *id != name_id())
    {
        ui_state.name_focused = false;
    }

    // Name keyboard typing (`maxChars = 21`).
    if ui_state.name_focused {
        state.caret_timer += input.time.delta_secs();
        if state.caret_timer >= 0.5 {
            state.caret_timer = 0.0;
            state.caret_visible = !state.caret_visible;
        }

        if !input.typed.is_empty() {
            let snap = snap_cache.get_or_insert_with(ccs::snapshot);
            let mut name = snap.name.clone();
            let mut changed = false;
            for ev in input.typed.read() {
                if ev.state != ButtonState::Pressed {
                    continue;
                }
                match &ev.logical_key {
                    Key::Backspace => {
                        if name.pop().is_some() {
                            changed = true;
                        }
                    }
                    Key::Escape | Key::Enter => {
                        ui_state.name_focused = false;
                    }
                    Key::Space => {
                        if name.chars().count() < MAX_NAME_CHARS {
                            name.push(' ');
                            changed = true;
                        }
                    }
                    Key::Character(text) => {
                        for ch in text.chars().filter(|c| !c.is_control()) {
                            if name.chars().count() < MAX_NAME_CHARS {
                                name.push(ch);
                                changed = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
            if changed {
                state.name_error_dismissed = false;
                ccs::push_action(CcsAction::SetName(name));
            }
        }
    } else {
        input.typed.clear();
        state.caret_visible = false;
    }

    // Sync visuals on snapshot revision or focus/caret changes.
    let revision = ccs::revision();
    let needs_sync = state.last_revision != revision || state.last_focused != ui_state.name_focused;
    if needs_sync {
        let snap = snap_cache.get_or_insert_with(ccs::snapshot);
        state.last_revision = snap.revision;
        state.last_focused = ui_state.name_focused;

        for (_, tile, mut border, mut node) in &mut nodes.species_q {
            let selected = tile.id == snap.background_id;
            *border = BorderColor::all(species_tile_border(selected));
            node.border = UiRect::all(Val::Px(if selected { 2.0 } else { 1.0 }));
        }

        for (btn, mut bg, mut border) in &mut nodes.gender_q {
            let active = btn.gender == snap.gender;
            let (pbg, pborder, _) = pill_colors(active);
            bg.0 = pbg;
            *border = BorderColor::all(pborder);
        }

        let (in_bg, in_border) = input_colors(ui_state.name_focused);
        for (_, _, _, mut bg, mut border) in &mut nodes.name_box_q {
            bg.0 = in_bg;
            *border = BorderColor::all(in_border);
        }

        let show_err = snap.name_error.is_some() && !state.name_error_dismissed;
        for mut node in &mut nodes.error_banner_q {
            node.display = if show_err {
                Display::Flex
            } else {
                Display::None
            };
        }
        if let Some(err) = &snap.name_error {
            for mut text in &mut nodes.error_text_q {
                text.0 = err.clone();
            }
        }
    }

    // Keep NameInputText in sync with caret blink and name edits.
    let name_state = (revision, ui_state.name_focused, state.caret_visible);
    if state.last_name_state != Some(name_state) {
        let snap = snap_cache.get_or_insert_with(ccs::snapshot);
        state.last_name_state = Some((snap.revision, ui_state.name_focused, state.caret_visible));
        for (mut text, mut color) in &mut nodes.name_text_q {
            if ui_state.name_focused {
                let caret = if state.caret_visible { "|" } else { "" };
                text.0 = format!("{}{}", snap.name, caret);
                color.0 = TEXT_PRIMARY;
            } else if snap.name.is_empty() {
                text.0 = "Enter character name...".to_string();
                color.0 = TEXT_MUTED;
            } else {
                text.0 = snap.name.clone();
                color.0 = TEXT_PRIMARY;
            }
        }
    }
}
