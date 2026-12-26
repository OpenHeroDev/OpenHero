//! Palette, typography, bar, portrait, and conversation wheel drawing helpers.

use bevy::asset::RenderAssetUsages;
use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::model::{Kind, Part, SlotState};
use crate::uiart;

pub(crate) fn panel() -> BackgroundColor {
    BackgroundColor(Color::srgba(0.012, 0.028, 0.056, 0.84))
}

pub(crate) fn edge() -> Color {
    Color::srgba(0.18, 0.56, 0.82, 0.62)
}

pub(crate) fn gold() -> Color {
    Color::srgb_u8(0xF5, 0xC5, 0x42)
}

pub(crate) fn dim() -> Color {
    Color::srgb(0.62, 0.68, 0.76)
}

pub(crate) fn white() -> Color {
    Color::srgb(0.84, 0.96, 1.0)
}

/// The subtitle and wheel labels: SWTOR's pale blue.
pub(crate) fn talk_blue() -> Color {
    Color::srgb_u8(0x71, 0xD9, 0xFF)
}

/// Text on the gold wedges.
pub(crate) fn wedge_ink() -> Color {
    Color::srgb(0.22, 0.15, 0.04)
}

pub(crate) fn hp_color(fraction: f32) -> Color {
    if fraction > 0.5 {
        Color::srgb(0.3, 0.72, 0.36)
    } else if fraction > 0.25 {
        Color::srgb(0.86, 0.7, 0.22)
    } else {
        Color::srgb(0.82, 0.25, 0.22)
    }
}

pub(crate) fn slot_background(state: SlotState, suggested: bool) -> Color {
    if suggested {
        return Color::srgba(0.5, 0.4, 0.12, 0.95);
    }
    match state {
        SlotState::Ready => Color::srgba(0.012, 0.032, 0.062, 0.92),
        SlotState::Gcd => Color::srgba(0.010, 0.024, 0.048, 0.94),
        SlotState::Cooling => Color::srgba(0.008, 0.018, 0.036, 0.94),
        SlotState::Unaffordable => Color::srgba(0.28, 0.08, 0.08, 0.95),
        SlotState::OutOfRange => Color::srgba(0.14, 0.12, 0.08, 0.95),
    }
}

pub(crate) fn slot_border(state: SlotState, suggested: bool) -> Color {
    if suggested {
        return gold();
    }
    match state {
        SlotState::Ready => Color::srgba(0.28, 0.72, 0.95, 0.85),
        SlotState::Gcd | SlotState::OutOfRange => Color::srgba(0.22, 0.48, 0.68, 0.55),
        SlotState::Cooling => Color::srgba(0.14, 0.34, 0.5, 0.45),
        SlotState::Unaffordable => Color::srgba(0.8, 0.3, 0.3, 0.8),
    }
}

pub(crate) fn slot_text(state: SlotState, suggested: bool) -> Color {
    if suggested {
        return Color::srgb(1.0, 0.94, 0.7);
    }
    match state {
        SlotState::Ready => white(),
        SlotState::Cooling | SlotState::Gcd => dim(),
        SlotState::Unaffordable => Color::srgb(0.95, 0.6, 0.55),
        SlotState::OutOfRange => Color::srgb(0.8, 0.75, 0.6),
    }
}

/// The tint a slot's own art takes. The picture is the game's blue frame, so
/// the tint is a multiplier: white leaves it as drawn, and each state pulls
/// it towards the colour the flat slot used to be.
pub(crate) fn slot_tint(state: SlotState, suggested: bool) -> Color {
    if suggested {
        return Color::srgb(1.0, 0.92, 0.62);
    }
    match state {
        SlotState::Ready => Color::WHITE,
        SlotState::Gcd => Color::srgb(0.72, 0.74, 0.76),
        SlotState::Cooling => Color::srgb(0.48, 0.51, 0.55),
        SlotState::Unaffordable => Color::srgb(1.0, 0.45, 0.42),
        SlotState::OutOfRange => Color::srgb(0.9, 0.84, 0.66),
    }
}

/// A menu row without the `>` the text panel puts in front of the cursor:
/// the window draws the game's own point there instead. The mark stays on the
/// row the model built, because that is how the rest of the HUD tells which
/// row is the cursor's.
pub(crate) fn unmark(row: &str) -> String {
    row.strip_prefix('>')
        .map_or_else(|| row.to_string(), |rest| rest.trim_start().to_string())
}

pub(crate) fn text(
    parent: &mut ChildSpawnerCommands,
    kind: Kind,
    value: &str,
    size: f32,
    color: Color,
    node: Node,
) {
    parent.spawn((
        Text::new(value),
        TextFont {
            font_size: FontSize::Px(size.max(11.0)),
            ..default()
        },
        TextColor(color),
        TextShadow {
            offset: Vec2::new(0.0, 1.0),
            color: Color::srgba(0.0, 0.0, 0.0, 0.78),
        },
        node,
        Part(kind),
    ));
}

/// Text with the dark offset shadow SWTOR's subtitles use.
pub(crate) fn shadowed(
    parent: &mut ChildSpawnerCommands,
    kind: Kind,
    value: &str,
    size: f32,
    color: Color,
    justify: Justify,
    node: Node,
) {
    parent.spawn((
        Text::new(value),
        TextFont {
            font_size: FontSize::Px(size.max(11.0)),
            ..default()
        },
        TextColor(color),
        TextLayout::justify(justify),
        TextShadow {
            offset: Vec2::new(1.0, 2.0),
            color: Color::srgba(0.0, 0.0, 0.0, 0.85),
        },
        node,
        Part(kind),
    ));
}

/// A bar with the game's own fill. `fill_art` is the strip a movie draws the
/// bar from, and the tint multiplies it: white leaves the art as drawn, and a
/// colour is the class resource the bar component paints on at run time. The
/// strip is drawn at the bar's full width and the fill clips it, so a bar that
/// is half full shows the strip's left half rather than a squashed whole. A
/// bar with no art keeps the flat colour it had.
pub(crate) fn bar(
    parent: &mut ChildSpawnerCommands,
    fill_kind: Kind,
    width: f32,
    height: f32,
    fill_art: Option<(Handle<Image>, Color)>,
) {
    parent
        .spawn((
            Node {
                width: Val::Px(width),
                height: Val::Px(height),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.05, 0.07, 0.95)),
            BorderColor::all(Color::srgba(0.55, 0.62, 0.72, 0.4)),
        ))
        .with_children(|b| {
            b.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.3, 0.72, 0.36)),
                Part(fill_kind),
            ))
            .with_children(|fill| {
                let Some((image, tint)) = fill_art else {
                    return;
                };
                fill.spawn((
                    ImageNode {
                        image,
                        color: tint,
                        image_mode: NodeImageMode::Stretch,
                        ..default()
                    },
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Px(width),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                ));
            });
        });
}

/// A picture across the whole of its parent, drawn before the text that
/// follows it, nine-sliced when the table gives it insets. A panel with no
/// art keeps the flat colour it had.
pub(crate) fn backdrop(
    parent: &mut ChildSpawnerCommands,
    art: &uiart::Art,
    name: &str,
    tint: Color,
) {
    let Some(image) = art.get(name) else {
        return;
    };
    parent.spawn((
        ImageNode {
            image,
            color: tint,
            image_mode: art.mode(name),
            ..default()
        },
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
    ));
}

/// A frame docked to the bottom of the screen, as SWTOR keeps the player's
/// and the target's: `left` is a percentage of the window, `margin_left`
/// shifts it by pixels from there, and `bottom` is the gap below it.
pub(crate) fn docked(width: f32, left: Val, margin_left: f32, bottom: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left,
        bottom: Val::Px(bottom),
        width: Val::Px(width),
        margin: UiRect {
            left: Val::Px(margin_left),
            ..default()
        },
        padding: UiRect::all(Val::Px(9.0)),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(3.0),
        border: UiRect::all(Val::Px(1.0)),
        ..default()
    }
}

/// The round disc the game puts the player's and the target's face in, and
/// the face the program renders into it. The disc is clipped to a circle, so
/// a square render shows as the game's round portrait.
pub(crate) fn portrait(parent: &mut ChildSpawnerCommands, kind: Kind) {
    parent
        .spawn((
            Node {
                width: Val::Px(72.0),
                height: Val::Px(72.0),
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(36.0)),
                overflow: Overflow::clip(),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.95)),
            BorderColor::all(Color::srgb(0.72, 0.62, 0.32)),
        ))
        .with_children(|disc| {
            // Hidden until the program has a face to put in it.
            disc.spawn((
                ImageNode {
                    image_mode: NodeImageMode::Stretch,
                    ..default()
                },
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                Part(kind),
                Visibility::Hidden,
            ));
        });
}

/// Put a rendered face into its disc. A frame with no face hides the image
/// through its `Visibility`, so the disc keeps its dark background.
pub(crate) fn set_portrait(photo: &mut ImageNode, face: &Option<Handle<Image>>) {
    let Some(face) = face else {
        return;
    };
    if photo.image != *face {
        photo.image = face.clone();
    }
}

pub(crate) const WHEEL_SIZE: u32 = 256;

/// The response wheel as pixels: three gold wedges on the right half, a pale
/// blue crescent on the left and the alignment hub in the middle. With `six`,
/// the crescent gives way to three mirrored wedges on the far side. Drawn
/// once at start-up, so the HUD needs no image file.
pub(crate) fn wheel_rgba(six: bool) -> Vec<u8> {
    let n = WHEEL_SIZE as usize;
    let mut data = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let dx = x as f32 - 127.5;
            let dy = y as f32 - 127.5;
            let r = (dx * dx + dy * dy).sqrt();
            let a = dy.atan2(dx).to_degrees();
            let aa = if a < 0.0 { a + 360.0 } else { a };
            let mut c = [0u8, 0, 0, 0];
            if r > 126.0 {
                let i = (y * n + x) * 4;
                data[i..i + 4].copy_from_slice(&c);
                continue;
            }

            // The blue crescent on the left, then the thin outer ring.
            if !six && r > 60.0 && r < 118.0 && a.abs() > 92.0 {
                c = [30, 120, 190, 70];
            }
            if (118.5..124.0).contains(&r) {
                c = [70, 190, 245, 220];
            }

            // Three wedges on the right: top, middle, bottom. A six-choice
            // wheel adds the mirrored three on the far side.
            let right = (-62.0..=-22.0).contains(&a)
                || (-18.0..=18.0).contains(&a)
                || (22.0..=62.0).contains(&a);
            let left = six
                && ((118.0..=158.0).contains(&aa)
                    || (162.0..=198.0).contains(&aa)
                    || (202.0..=242.0).contains(&aa));
            if (60.0..118.0).contains(&r) && (right || left) {
                let edge_angle = [-62.0, -22.0, -18.0, 18.0, 22.0, 62.0]
                    .iter()
                    .any(|e| (a - e).abs() < 1.2)
                    || (six
                        && [118.0, 158.0, 162.0, 198.0, 202.0, 242.0]
                            .iter()
                            .any(|e| (aa - e).abs() < 1.2));
                let edge_radius = (r - 60.0).abs() < 1.5 || (r - 118.0).abs() < 1.5;
                if edge_angle || edge_radius {
                    c = [120, 80, 25, 255];
                } else {
                    let t = (r - 60.0) / 58.0;
                    c = [
                        (230.0 - 30.0 * t) as u8,
                        (178.0 - 40.0 * t) as u8,
                        (70.0 - 30.0 * t) as u8,
                        255,
                    ];
                }
            }

            // The hub: dark disc, blue ring, blue core and four short rays.
            if r < 60.0 {
                c = [8, 20, 34, 255];
            }
            if (46.0..52.0).contains(&r) {
                c = [60, 180, 235, 255];
            }
            if r < 26.0 {
                c = [20, 70, 110, 255];
            }
            if r > 26.0
                && r < 42.0
                && (a.abs() < 6.0 || (a.abs() - 90.0).abs() < 6.0 || (a.abs() - 180.0).abs() < 6.0)
            {
                c = [90, 200, 245, 255];
            }
            if r < 13.0 {
                c = [140, 225, 255, 255];
            }

            let i = (y * n + x) * 4;
            data[i..i + 4].copy_from_slice(&c);
        }
    }
    data
}

pub(crate) fn wheel_texture(images: &mut Assets<Image>, six: bool) -> Handle<Image> {
    images.add(Image::new(
        Extent3d {
            width: WHEEL_SIZE,
            height: WHEEL_SIZE,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        wheel_rgba(six),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ))
}
