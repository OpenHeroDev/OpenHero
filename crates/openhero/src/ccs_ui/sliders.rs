//! Appearance slider list for Step 4 (`Customize`) of the character creator.
//!
//! Renders the complete vertical scrollable list of `CustomizeSlider` rows
//! matching `bwaui_character_create.dis`: uppercase label, 1-based numeric
//! value, padlock toggle, `<` auto-repeat decrement arrow, interactive tick
//! track with draggable thumb, `>` auto-repeat increment arrow, and a vertical
//! scrollbar synced with `ScrollPosition`.
//!
//! For a gamepad each row is one target. Left and right change its value, and
//! A or X locks it.

use bevy::prelude::*;

use crate::ccs::{self, CcsAction, CcsStep, SliderInfo};
use crate::flash::ui_theme::{
    BORDER_ACCENT, BORDER_GOLD, BORDER_PANEL, BORDER_SUBTLE, ButtonKind, INPUT_BG, RADIUS_SM,
    TEXT_COUNT, TEXT_HEADER_GOLD, TEXT_MUTED, TEXT_PRIMARY, button_colors, radius, text_font,
};
use crate::flash::window_frame::{FrameMenus, scrolled_into_view};
use crate::flash::{GameUiFont, GameUiFontBold};
use crate::menu_focus::{Axis, MenuAct, MenuHand, MenuTarget, TargetId, ids};
use crate::ui_sound;

const ARROW_REPEAT_DELAY: f32 = 0.35;
const ARROW_REPEAT_INTERVAL: f32 = 0.07;
const MAX_VISUAL_TICKS: usize = 32;
const WHEEL_SCROLL_STEP: f32 = 36.0;
const THUMB_WIDTH_PX: f32 = 6.0;
const TRACK_PAD_PX: f32 = 6.0;

#[derive(Component)]
pub(crate) struct SliderListContainer;

#[derive(Component)]
pub(crate) struct SliderScrollbarTrack;

#[derive(Component)]
pub(crate) struct SliderScrollbarThumb;

#[derive(Component)]
pub(super) struct SliderRow;

#[derive(Component)]
pub(super) struct SliderValueText {
    index: usize,
}

#[derive(Component)]
pub(super) struct SliderLockBtn {
    index: usize,
}

#[derive(Component)]
pub(super) struct SliderLockText {
    index: usize,
}

#[derive(Component)]
pub(super) struct SliderArrowBtn {
    index: usize,
    delta: i32,
}

/// Interactive inner rail whose `[0%, 100%]` width matches the exact center
/// positions of the first and last tick marks and the draggable thumb center.
#[derive(Component)]
pub(super) struct SliderTrack {
    index: usize,
}

#[derive(Component)]
pub(super) struct SliderThumb {
    index: usize,
}

#[derive(Clone, Copy)]
struct ArrowRepeat {
    index: usize,
    delta: i32,
    next_fire: f32,
}

#[derive(Default)]
pub(crate) struct SliderInputState {
    dragging: Option<usize>,
    last_drag_value: Option<usize>,
    dragging_scrollbar: bool,
    repeat: Option<ArrowRepeat>,
    last_revision: u64,
    last_keys: Vec<(usize, String, usize)>,
    last_thumb: Option<(f32, f32, bool)>,
}

/// Normalized `[0.0, 1.0]` center position along the slider rail for a 1-based
/// `value` in `1..=count`. A single-step slider (`count <= 1`) centers at `0.5`.
pub(crate) fn slider_tick_fraction(value: usize, count: usize) -> f32 {
    if count <= 1 {
        return 0.5;
    }
    let clamped = value.clamp(1, count);
    ((clamped - 1) as f32 / (count - 1) as f32).clamp(0.0, 1.0)
}

/// The list of the menu focus that the rows are in.
const LIST: &str = "sliders";

/// A row for the menu focus. Its name comes from the slot, so the focus stays
/// on the hair colour when another species has more or fewer rows.
pub(super) fn row_target(slot: &str) -> MenuTarget {
    super::target(TargetId::of(LIST, slot), LIST)
        .adjust(Axis::Across)
        .second("Lock or unlock")
}

/// The slider that a target stands for.
pub(super) fn slider_of<'a>(sliders: &'a [SliderInfo], id: &TargetId) -> Option<&'a SliderInfo> {
    let slot = id.as_str().strip_prefix(LIST)?.strip_prefix('/')?;
    sliders.iter().find(|s| s.slot == slot)
}

fn is_color_slot(slot: &str) -> bool {
    let lower = slot.to_ascii_lowercase();
    lower.contains("color") || lower.contains("skin") || lower.contains("eye")
}

fn lock_colors(locked: bool) -> (Color, Color, Color) {
    if locked {
        (
            Color::srgba(0.19, 0.17, 0.09, 0.96),
            BORDER_GOLD,
            TEXT_HEADER_GOLD,
        )
    } else {
        (
            Color::srgba(0.038, 0.082, 0.138, 0.85),
            BORDER_SUBTLE,
            TEXT_MUTED,
        )
    }
}

fn arrow_colors(enabled: bool) -> (Color, Color, Color) {
    button_colors(ButtonKind::Secondary, enabled)
}

/// Spawns the scrollable slider list container with an interactive vertical
/// scrollbar alongside it.
pub(super) fn spawn_slider_list(
    parent: &mut ChildSpawnerCommands,
    sliders: &[SliderInfo],
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    parent
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            min_height: Val::Px(0.0),
            column_gap: Val::Px(6.0),
            ..default()
        })
        .with_children(|row| {
            row.spawn((
                SliderListContainer,
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(8.0),
                    flex_grow: 1.0,
                    min_width: Val::Px(0.0),
                    height: Val::Percent(100.0),
                    padding: UiRect::right(Val::Px(2.0)),
                    overflow: Overflow::scroll_y(),
                    ..default()
                },
                ScrollPosition::default(),
            ))
            .with_children(|list| {
                spawn_slider_rows(list, sliders, font, bold);
            });

            // Vertical scrollbar track + draggable thumb (shown only when content overflows).
            row.spawn((
                SliderScrollbarTrack,
                Interaction::default(),
                Node {
                    width: Val::Px(10.0),
                    height: Val::Percent(100.0),
                    flex_shrink: 0.0,
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: radius(4.0),
                    position_type: PositionType::Relative,
                    overflow: Overflow::clip(),
                    display: Display::None,
                    ..default()
                },
                BackgroundColor(INPUT_BG),
                BorderColor::all(BORDER_SUBTLE),
            ))
            .with_children(|track| {
                track.spawn((
                    SliderScrollbarThumb,
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(1.0),
                        right: Val::Px(1.0),
                        top: Val::Percent(0.0),
                        height: Val::Percent(100.0),
                        border_radius: radius(3.0),
                        ..default()
                    },
                    BackgroundColor(BORDER_PANEL),
                ));
            });
        });
}

fn spawn_slider_rows(
    list: &mut ChildSpawnerCommands,
    sliders: &[SliderInfo],
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
) {
    if sliders.is_empty() {
        list.spawn((
            Text::new("No appearance sliders available."),
            text_font(font, 12.0),
            TextColor(TEXT_MUTED),
        ));
        return;
    }

    for sl in sliders {
        let (lock_bg, lock_border, lock_text) = lock_colors(sl.locked);
        let can_dec = !sl.locked && sl.value > 1;
        let can_inc = !sl.locked && sl.value < sl.count.max(1);
        let (dec_bg, dec_border, dec_text) = arrow_colors(can_dec);
        let (inc_bg, inc_border, inc_text) = arrow_colors(can_inc);
        let value_color = if sl.locked { TEXT_MUTED } else { TEXT_COUNT };
        let thumb_color = if sl.locked { TEXT_MUTED } else { TEXT_PRIMARY };
        let color_slider = is_color_slot(&sl.slot);

        list.spawn((
            SliderRow,
            row_target(&sl.slot),
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                ..default()
            },
        ))
        .with_children(|row| {
            // Top sub-row: uppercase label on left, numeric value + padlock on right.
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                width: Val::Percent(100.0),
                ..default()
            })
            .with_children(|header| {
                header.spawn((
                    Text::new(&sl.label),
                    text_font(bold.or(font), 12.0),
                    TextColor(TEXT_PRIMARY),
                ));

                header
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0),
                        ..default()
                    })
                    .with_children(|right| {
                        right.spawn((
                            SliderValueText { index: sl.index },
                            Text::new(sl.value.to_string()),
                            text_font(bold.or(font), 12.0),
                            TextColor(value_color),
                        ));

                        right
                            .spawn((
                                SliderLockBtn { index: sl.index },
                                Button,
                                Node {
                                    padding: UiRect::axes(Val::Px(6.0), Val::Px(1.0)),
                                    border: UiRect::all(Val::Px(1.0)),
                                    border_radius: radius(RADIUS_SM),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    ..default()
                                },
                                BackgroundColor(lock_bg),
                                BorderColor::all(lock_border),
                            ))
                            .with_children(|btn| {
                                btn.spawn((
                                    SliderLockText { index: sl.index },
                                    Text::new(if sl.locked { "LOCKED" } else { "LOCK" }),
                                    text_font(font, 10.0),
                                    TextColor(lock_text),
                                ));
                            });
                    });
            });

            // Bottom sub-row: `<` arrow, tick track + thumb, `>` arrow.
            row.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                width: Val::Percent(100.0),
                height: Val::Px(22.0),
                ..default()
            })
            .with_children(|controls| {
                spawn_arrow_button(
                    controls,
                    sl.index,
                    -1,
                    "<",
                    dec_bg,
                    dec_border,
                    dec_text,
                    bold.or(font),
                );

                // Outer track box with horizontal padding so the thumb never clips at ends.
                controls
                    .spawn((
                        Node {
                            flex_grow: 1.0,
                            height: Val::Px(18.0),
                            padding: UiRect::horizontal(Val::Px(TRACK_PAD_PX)),
                            border: UiRect::all(Val::Px(1.0)),
                            border_radius: radius(RADIUS_SM),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(INPUT_BG),
                        BorderColor::all(BORDER_PANEL),
                    ))
                    .with_children(|outer| {
                        // Inner rail: ticks, thumb, and pointer hit-testing share [0%, 100%].
                        outer
                            .spawn((
                                SliderTrack { index: sl.index },
                                Interaction::default(),
                                Node {
                                    width: Val::Percent(100.0),
                                    height: Val::Percent(100.0),
                                    position_type: PositionType::Relative,
                                    ..default()
                                },
                            ))
                            .with_children(|rail| {
                                let tick_count = if sl.count <= 1 {
                                    1
                                } else {
                                    sl.count.min(MAX_VISUAL_TICKS)
                                };
                                let tick_color = if color_slider {
                                    Color::srgba(0.48, 0.64, 0.80, 0.35)
                                } else {
                                    Color::srgba(0.36, 0.50, 0.64, 0.35)
                                };
                                for k in 0..tick_count {
                                    let tick_frac = if tick_count <= 1 {
                                        0.5
                                    } else {
                                        k as f32 / (tick_count - 1) as f32
                                    };
                                    rail.spawn((
                                        Node {
                                            position_type: PositionType::Absolute,
                                            left: Val::Percent(tick_frac * 100.0),
                                            margin: UiRect::left(Val::Px(-0.5)),
                                            top: Val::Percent(22.0),
                                            bottom: Val::Percent(22.0),
                                            width: Val::Px(1.0),
                                            ..default()
                                        },
                                        BackgroundColor(tick_color),
                                    ));
                                }

                                let thumb_frac = slider_tick_fraction(sl.value, sl.count);
                                rail.spawn((
                                    SliderThumb { index: sl.index },
                                    Node {
                                        position_type: PositionType::Absolute,
                                        left: Val::Percent(thumb_frac * 100.0),
                                        margin: UiRect::left(Val::Px(-(THUMB_WIDTH_PX * 0.5))),
                                        top: Val::Px(1.0),
                                        bottom: Val::Px(1.0),
                                        width: Val::Px(THUMB_WIDTH_PX),
                                        border_radius: radius(2.0),
                                        ..default()
                                    },
                                    BackgroundColor(thumb_color),
                                ));
                            });
                    });

                spawn_arrow_button(
                    controls,
                    sl.index,
                    1,
                    ">",
                    inc_bg,
                    inc_border,
                    inc_text,
                    bold.or(font),
                );
            });
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_arrow_button(
    parent: &mut ChildSpawnerCommands,
    index: usize,
    delta: i32,
    label: &str,
    bg: Color,
    border: Color,
    text_color: Color,
    font: Option<&Handle<Font>>,
) {
    parent
        .spawn((
            SliderArrowBtn { index, delta },
            Button,
            Node {
                width: Val::Px(22.0),
                height: Val::Px(20.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: radius(RADIUS_SM),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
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

fn step_slider_value(sl: &SliderInfo, delta: i32) {
    if sl.locked || sl.count == 0 {
        return;
    }
    let next = (sl.value as i32 + delta).clamp(1, sl.count as i32) as usize;
    if next != sl.value {
        ccs::push_action(CcsAction::SetSlider {
            index: sl.index,
            value: next,
        });
        ui_sound::request("play_gui_interface_buttonclick");
    }
}

/// Bundled queries for [`update_sliders`] so the system stays under Bevy's
/// 16-parameter limit.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SliderQueries<'w, 's> {
    lock_btns: Query<'w, 's, (&'static Interaction, &'static SliderLockBtn), Changed<Interaction>>,
    arrow_btns: Query<'w, 's, (&'static Interaction, &'static SliderArrowBtn)>,
    tracks: Query<
        'w,
        's,
        (
            &'static SliderTrack,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
    >,
    scrollbar_track: Query<
        'w,
        's,
        (
            &'static mut Node,
            &'static ComputedNode,
            &'static UiGlobalTransform,
        ),
        (
            With<SliderScrollbarTrack>,
            Without<SliderListContainer>,
            Without<SliderTrack>,
            Without<SliderScrollbarThumb>,
            Without<SliderThumb>,
        ),
    >,
    scrollbar_thumb: Query<
        'w,
        's,
        (&'static mut Node, &'static mut BackgroundColor),
        (
            With<SliderScrollbarThumb>,
            Without<SliderScrollbarTrack>,
            Without<SliderThumb>,
            Without<SliderLockBtn>,
        ),
    >,
    value_texts: Query<
        'w,
        's,
        (
            &'static SliderValueText,
            &'static mut Text,
            &'static mut TextColor,
        ),
        Without<SliderLockText>,
    >,
    lock_btn_styles: Query<
        'w,
        's,
        (
            &'static SliderLockBtn,
            &'static mut BackgroundColor,
            &'static mut BorderColor,
        ),
        (
            Without<SliderArrowBtn>,
            Without<SliderThumb>,
            Without<SliderScrollbarThumb>,
        ),
    >,
    lock_texts: Query<
        'w,
        's,
        (
            &'static SliderLockText,
            &'static mut Text,
            &'static mut TextColor,
        ),
        Without<SliderValueText>,
    >,
    thumbs: Query<
        'w,
        's,
        (
            &'static SliderThumb,
            &'static mut Node,
            &'static mut BackgroundColor,
        ),
        (
            Without<SliderLockBtn>,
            Without<SliderScrollbarThumb>,
            Without<SliderScrollbarTrack>,
        ),
    >,
    arrow_styles: Query<
        'w,
        's,
        (
            &'static SliderArrowBtn,
            &'static mut BackgroundColor,
            &'static mut BorderColor,
        ),
        (
            Without<SliderLockBtn>,
            Without<SliderThumb>,
            Without<SliderScrollbarThumb>,
        ),
    >,
}

/// Interactive system for the Step 4 appearance sliders: handles track dragging,
/// `<` / `>` auto-repeat arrows, padlock toggles, mouse-wheel and scrollbar
/// scrolling, and live synchronization from `ccs::snapshot()`.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn update_sliders(
    mut commands: Commands,
    time: Res<Time>,
    hand: MenuHand,
    mut menus: FrameMenus,
    font: Option<Res<GameUiFont>>,
    bold: Option<Res<GameUiFontBold>>,
    mut state: Local<SliderInputState>,
    mut list_q: Query<
        (
            Entity,
            &ComputedNode,
            &UiGlobalTransform,
            &mut ScrollPosition,
            Option<&Children>,
        ),
        With<SliderListContainer>,
    >,
    mut q: SliderQueries,
) {
    // They are read in every frame, so that none acts later.
    let presses = menus.presses(ids::CHARACTER_CREATOR);
    let into_view = menus.into_view(ids::CHARACTER_CREATOR);
    if !ccs::active() {
        *state = SliderInputState::default();
        return;
    }

    if ccs::step() != CcsStep::Customize {
        state.dragging = None;
        state.last_drag_value = None;
        state.dragging_scrollbar = false;
        state.repeat = None;
        state.last_thumb = None;
        return;
    }

    let mut snap_cache: Option<crate::ccs::CcsSnapshot> = None;

    let Ok((list_entity, list_node, list_at, mut scroll_pos, list_children)) = list_q.single_mut()
    else {
        return;
    };

    let cursor = hand.cursor_physical();
    let notches = hand.scroll().delta.y;

    let content_h = list_node.content_size().y.max(1.0);
    let view_h = list_node.size().y.max(1.0);
    let max_scroll = (content_h - view_h).max(0.0);
    let needs_scroll = max_scroll > 0.5;

    // Show scrollbar only when sliders content overflows its viewport.
    if let Ok((mut sb_style, sb_node, sb_at)) = q.scrollbar_track.single_mut() {
        let want_display = if needs_scroll {
            Display::Flex
        } else {
            Display::None
        };
        if sb_style.display != want_display {
            sb_style.display = want_display;
        }

        if needs_scroll {
            // Mouse wheel scroll when cursor is over the slider list.
            if notches != 0.0
                && let Some(pos) = cursor
                && list_node.contains_point(*list_at, pos)
            {
                scroll_pos.y = (scroll_pos.y - notches * WHEEL_SCROLL_STEP).clamp(0.0, max_scroll);
            }

            // Vertical scrollbar click & drag.
            if hand.just_pressed(MouseButton::Left)
                && let Some(pos) = cursor
                && sb_node.contains_point(*sb_at, pos)
            {
                state.dragging_scrollbar = true;
            }
            if state.dragging_scrollbar {
                if hand.pressed(MouseButton::Left) {
                    if let Some(pos) = cursor
                        && let Some(norm) = sb_node.normalize_point(*sb_at, pos)
                    {
                        let y_frac = (norm.y + 0.5).clamp(0.0, 1.0);
                        scroll_pos.y = (y_frac * max_scroll).clamp(0.0, max_scroll);
                    }
                } else {
                    state.dragging_scrollbar = false;
                }
            }
        } else {
            state.dragging_scrollbar = false;
            scroll_pos.y = 0.0;
        }
    }

    // The row with the focus of a gamepad comes into view.
    for (id, by) in into_view {
        if id.as_str().starts_with(LIST) {
            scroll_pos.y = scrolled_into_view(scroll_pos.y, by.y, list_node);
        }
    }

    // Update scrollbar thumb size, offset, and highlight.
    if needs_scroll {
        let thumb_frac = (view_h / content_h).clamp(0.10, 1.0);
        let scroll_frac = (scroll_pos.y / max_scroll).clamp(0.0, 1.0);
        let thumb_state = (scroll_frac, thumb_frac, state.dragging_scrollbar);
        if state.last_thumb != Some(thumb_state) {
            state.last_thumb = Some(thumb_state);
            for (mut node, mut bg) in &mut q.scrollbar_thumb {
                node.top = Val::Percent(scroll_frac * (1.0 - thumb_frac) * 100.0);
                node.height = Val::Percent(thumb_frac * 100.0);
                bg.0 = if state.dragging_scrollbar {
                    BORDER_ACCENT
                } else {
                    BORDER_PANEL
                };
            }
        }
    } else {
        state.last_thumb = None;
    }

    // The gamepad on a row. The right mouse button does nothing here.
    let locks = menus.is_pad() && hand.just_pressed(MouseButton::Right);
    if let Some(id) = menus.focused(ids::CHARACTER_CREATOR).filter(|_| locks) {
        let snap = snap_cache.get_or_insert_with(ccs::snapshot);
        if let Some(sl) = slider_of(&snap.sliders, id) {
            ccs::push_action(CcsAction::ToggleSliderLock(sl.index));
            ui_sound::request("play_gui_interface_buttonclick");
        }
    }
    for press in &presses {
        if let (MenuAct::Adjust(dir), Some(id)) = (press.act, &press.target) {
            let snap = snap_cache.get_or_insert_with(ccs::snapshot);
            if let Some(sl) = slider_of(&snap.sliders, id) {
                step_slider_value(sl, dir.sign());
            }
        }
    }

    // Padlock toggles.
    for (inter, lock) in &q.lock_btns {
        if *inter == Interaction::Pressed {
            ccs::push_action(CcsAction::ToggleSliderLock(lock.index));
            ui_sound::request("play_gui_interface_buttonclick");
        }
    }

    // Arrow `<` and `>` click + press-and-hold auto-repeat.
    let mut pressed_arrow: Option<(usize, i32)> = None;
    for (inter, arrow) in &q.arrow_btns {
        if *inter == Interaction::Pressed {
            pressed_arrow = Some((arrow.index, arrow.delta));
            break;
        }
    }

    if let Some((index, delta)) = pressed_arrow {
        let now = time.elapsed_secs();
        match state.repeat {
            Some(ref mut rep) if rep.index == index && rep.delta == delta => {
                if now >= rep.next_fire {
                    rep.next_fire = now + ARROW_REPEAT_INTERVAL;
                    let snap = snap_cache.get_or_insert_with(ccs::snapshot);
                    if let Some(sl) = snap.sliders.iter().find(|s| s.index == index) {
                        step_slider_value(sl, delta);
                    }
                }
            }
            _ => {
                state.repeat = Some(ArrowRepeat {
                    index,
                    delta,
                    next_fire: now + ARROW_REPEAT_DELAY,
                });
                let snap = snap_cache.get_or_insert_with(ccs::snapshot);
                if let Some(sl) = snap.sliders.iter().find(|s| s.index == index) {
                    step_slider_value(sl, delta);
                }
            }
        }
    } else {
        state.repeat = None;
    }

    // Track click & drag on the inner rail.
    if hand.just_pressed(MouseButton::Left)
        && !state.dragging_scrollbar
        && let Some(pos) = cursor
        && let Some((track, _, _)) = q
            .tracks
            .iter()
            .find(|(_, node, at)| node.contains_point(**at, pos))
    {
        let snap = snap_cache.get_or_insert_with(ccs::snapshot);
        let unlocked = snap
            .sliders
            .iter()
            .find(|s| s.index == track.index)
            .is_some_and(|s| !s.locked && s.count > 0);
        if unlocked {
            state.dragging = Some(track.index);
            state.last_drag_value = None;
        }
    }

    if let Some(drag_idx) = state.dragging {
        if hand.pressed(MouseButton::Left) {
            if let Some(pos) = cursor
                && let Some((_, node, at)) = q.tracks.iter().find(|(t, _, _)| t.index == drag_idx)
                && let Some(norm) = node.normalize_point(*at, pos)
            {
                let snap = snap_cache.get_or_insert_with(ccs::snapshot);
                if let Some(sl) = snap.sliders.iter().find(|s| s.index == drag_idx)
                    && sl.count > 0
                    && !sl.locked
                {
                    let ratio = (norm.x + 0.5).clamp(0.0, 1.0);
                    let value = if sl.count <= 1 {
                        1
                    } else {
                        1 + (ratio * (sl.count - 1) as f32).round() as usize
                    }
                    .clamp(1, sl.count);

                    if state.last_drag_value != Some(value) && value != sl.value {
                        state.last_drag_value = Some(value);
                        ccs::push_action(CcsAction::SetSlider {
                            index: drag_idx,
                            value,
                        });
                        ui_sound::request("play_gui_interface_buttonclick");
                    }
                }
            }
        } else {
            state.dragging = None;
            state.last_drag_value = None;
        }
    }

    // Sync slider UI when snapshot revision changes.
    let revision = ccs::revision();
    if state.last_revision == revision {
        return;
    }
    let snap = snap_cache.get_or_insert_with(ccs::snapshot);
    let keys: Vec<(usize, String, usize)> = snap
        .sliders
        .iter()
        .map(|s| (s.index, s.label.clone(), s.count))
        .collect();

    if state.last_keys != keys {
        state.last_keys = keys;
        state.last_revision = snap.revision;
        state.dragging = None;
        state.last_drag_value = None;
        state.repeat = None;
        state.last_thumb = None;
        if let Some(children) = list_children {
            for child in children.iter() {
                commands.entity(child).despawn();
            }
        }
        let font_h = font.as_ref().and_then(|f| f.0.as_ref());
        let bold_h = bold.as_ref().and_then(|f| f.0.as_ref());
        commands.entity(list_entity).with_children(|list| {
            spawn_slider_rows(list, &snap.sliders, font_h, bold_h);
        });
        return;
    }

    state.last_revision = snap.revision;

    for sl in &snap.sliders {
        for (vt, mut text, mut color) in &mut q.value_texts {
            if vt.index == sl.index {
                text.0 = sl.value.to_string();
                color.0 = if sl.locked { TEXT_MUTED } else { TEXT_COUNT };
            }
        }
        let (lock_bg, lock_border, lock_text) = lock_colors(sl.locked);
        for (lb, mut bg, mut border) in &mut q.lock_btn_styles {
            if lb.index == sl.index {
                bg.0 = lock_bg;
                *border = BorderColor::all(lock_border);
            }
        }
        for (lt, mut text, mut color) in &mut q.lock_texts {
            if lt.index == sl.index {
                text.0 = if sl.locked {
                    "LOCKED".to_string()
                } else {
                    "LOCK".to_string()
                };
                color.0 = lock_text;
            }
        }
        for (thumb, mut node, mut bg) in &mut q.thumbs {
            if thumb.index == sl.index {
                node.left = Val::Percent(slider_tick_fraction(sl.value, sl.count) * 100.0);
                bg.0 = if sl.locked {
                    TEXT_MUTED
                } else if state.dragging == Some(sl.index) {
                    BORDER_ACCENT
                } else {
                    TEXT_PRIMARY
                };
            }
        }
        for (arrow, mut bg, mut border) in &mut q.arrow_styles {
            if arrow.index == sl.index {
                let enabled = if arrow.delta < 0 {
                    !sl.locked && sl.value > 1
                } else {
                    !sl.locked && sl.value < sl.count.max(1)
                };
                let (abg, aborder, _) = arrow_colors(enabled);
                bg.0 = abg;
                *border = BorderColor::all(aborder);
            }
        }
    }
}
