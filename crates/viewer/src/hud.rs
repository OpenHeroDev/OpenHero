//! The viewer's HUD: one model built from the game each frame, and the Bevy
//! UI that draws it.
//!
//! Formatting and the model live here so they can be tested without a
//! window, as `options` and `talk` are. The viewer builds a [`Model`] from
//! its `Game` and calls [`apply`]; [`spawn`] creates the panels once.
//!
//! The HUD shows only what the game already knows: the sim's health,
//! resource, cooldowns and refusals, the rotation's suggestion, the buffs
//! and the enemies' casts. It never changes a rule.

use bevy::asset::RenderAssetUsages;
use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::RelativeCursorPosition;
use viewer::options::{ROWS, SubtitleStyle};

/// Six bar abilities and the basic attack.
pub const SLOTS: usize = 7;

/// Room for options' header, rows and note.
pub const MENU_ROWS: usize = ROWS.len() + 4;

/// SWTOR's wheel has three wedges. OpenHero mirrors another three on the far
/// side, Mass Effect style, for conversations with more replies.
pub const WHEEL_SIDE: usize = 3;
pub const WHEEL_CHOICES: usize = WHEEL_SIDE * 2;
/// The wheel's on-screen box and the hub's place in it.
pub const WHEEL_BOX: [f32; 2] = [700.0, 230.0];
pub const WHEEL_HUB: [f32; 2] = [350.0, 115.0];

/// The reply under a point from the wheel's hub: one of the six bearings,
/// if the point is far enough out and close enough to one.
pub fn wheel_reply(offset: [f32; 2], count: usize) -> Option<usize> {
    // Right top-to-bottom, then left top-to-bottom (the label order).
    const BEARINGS: [f32; WHEEL_CHOICES] = [45.0, 90.0, 135.0, 315.0, 270.0, 225.0];
    if (offset[0] * offset[0] + offset[1] * offset[1]).sqrt() < 35.0 {
        return None;
    }
    let bearing = offset[0].atan2(-offset[1]).to_degrees().rem_euclid(360.0);
    (0..count.min(WHEEL_CHOICES))
        .map(|i| (i, (bearing - BEARINGS[i] + 180.0).rem_euclid(360.0) - 180.0))
        .filter(|(_, apart)| apart.abs() <= 40.0)
        .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .map(|(i, _)| i)
}

/// The HUD is laid out for 1280×720. Scale it with the window, within
/// limits, so panels keep their proportions on a Steam Deck or a 4K screen.
pub fn hud_scale(width: f32, height: f32) -> f32 {
    (width / 1280.0).min(height / 720.0).clamp(0.5, 4.0)
}

/// What a slot is doing, in the order the HUD colours it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotState {
    Ready,
    /// The global cooldown or a cast is running.
    Gcd,
    /// The player's own cooldown or an interrupt's lockout.
    Cooling,
    /// Not enough resource.
    Unaffordable,
    /// The target is out of the ability's reach.
    OutOfRange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// What the keyboard profile binds it to, short.
    pub key: String,
    pub name: String,
    /// The ability's cost in the resource's own units (0: free).
    pub cost: i64,
    /// (left, total) in milliseconds.
    pub cooldown: Option<(u64, u64)>,
    pub state: SlotState,
    /// The one-button rotation's next ability.
    pub suggested: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastKind {
    Player,
    Gcd,
    /// An enemy cast an interrupt stops (purple).
    Interruptible,
    /// An enemy cast only moving avoids (orange).
    Unavoidable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cast {
    pub name: String,
    /// 0 to 100.
    pub percent: u32,
    pub left: String,
    pub kind: CastKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    /// 0 to 100.
    pub hp_percent: u32,
    pub hp_text: String,
    pub locked: bool,
    pub distance: String,
    pub cast: Option<Cast>,
    /// Debuffs on it, one short line.
    pub debuffs: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Talk {
    pub speaker: String,
    pub line: String,
    /// What the wheel offers, one paraphrase per wedge (not numbered).
    pub choices: Vec<String>,
    /// The focused reply, picked with Enter/Space, a click or the pad.
    pub selected: usize,
    /// The keys that move the conversation on.
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub rows: Vec<String>,
}

/// Everything the HUD draws for one frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub hp_percent: u32,
    pub hp_text: String,
    pub resource_percent: u32,
    pub resource_text: String,
    pub player_buffs: String,
    pub target: Option<Target>,
    pub cast: Option<Cast>,
    pub state: String,
    pub slots: Vec<Slot>,
    pub threats: Vec<String>,
    pub log: Vec<String>,
    pub status: Vec<String>,
    pub help: String,
    /// A close-range interaction prompt, when one is available.
    pub interact: Option<String>,
    pub talk: Option<Talk>,
    pub subtitle: SubtitleStyle,
    pub menu: Option<Menu>,
}

/// A panel or a piece inside one, so one query can update everything.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Combat,
    Talk,
    Menu,
    PlayerHpFill,
    PlayerHpText,
    PlayerResFill,
    PlayerResText,
    PlayerBuffs,
    TargetPanel,
    TargetName,
    TargetHpFill,
    TargetHpText,
    TargetCastPanel,
    TargetCastFill,
    TargetCastText,
    TargetDebuffs,
    CastPanel,
    CastFill,
    CastText,
    Slot(usize),
    SlotKey(usize),
    SlotName(usize),
    SlotCool(usize),
    SlotCost(usize),
    ThreatPanel,
    ThreatText,
    LogPanel,
    LogText,
    StatusText,
    HelpPanel,
    HelpText,
    InteractPrompt,
    TalkSpeaker,
    TalkLine,
    TalkWheel,
    TalkSubtitle,
    TalkWheelArt,
    TalkWheelArtSix,
    TalkFallback,
    TalkOption(usize),
    TalkNumber(usize),
    TalkOptions,
    TalkHint,
    MenuRow(usize),
}

#[derive(Component, Clone, Copy, Debug)]
pub struct Part(pub Kind);

/// A clickable wheel reply; its index matches the conversation's order.
#[derive(Component, Clone, Copy, Debug)]
pub struct TalkChoice(pub usize);

/// The wheel's box, used to turn a pointer position into a wedge.
#[derive(Component)]
pub struct WheelArea;

/// Milliseconds as seconds, one decimal.
pub fn seconds(ms: u64) -> String {
    format!("{:.1}", ms as f32 / 1000.0)
}

/// A fraction (0 to 1) as a bar width, clamped.
pub fn fill(fraction: f32) -> f32 {
    fraction.clamp(0.0, 1.0) * 100.0
}

/// Metres between two sim positions (the sim keeps centimetres).
pub fn distance(a: [i32; 3], b: [i32; 3]) -> f32 {
    let d: i64 = (0..3).map(|i| (a[i] as i64 - b[i] as i64).pow(2)).sum();
    (d as f32).sqrt() / 100.0
}

fn panel() -> BackgroundColor {
    BackgroundColor(Color::srgba(0.02, 0.035, 0.06, 0.84))
}

fn edge() -> Color {
    Color::srgba(0.55, 0.65, 0.8, 0.45)
}

fn gold() -> Color {
    Color::srgb(0.95, 0.8, 0.35)
}

fn dim() -> Color {
    Color::srgb(0.62, 0.68, 0.76)
}

fn white() -> Color {
    Color::srgb(0.93, 0.95, 0.98)
}

/// The subtitle and wheel labels: SWTOR's pale blue.
fn talk_blue() -> Color {
    Color::srgb(0.68, 0.86, 0.96)
}

/// Text on the gold wedges.
fn wedge_ink() -> Color {
    Color::srgb(0.22, 0.15, 0.04)
}

fn hp_color(fraction: f32) -> Color {
    if fraction > 0.5 {
        Color::srgb(0.3, 0.72, 0.36)
    } else if fraction > 0.25 {
        Color::srgb(0.86, 0.7, 0.22)
    } else {
        Color::srgb(0.82, 0.25, 0.22)
    }
}

fn slot_background(state: SlotState, suggested: bool) -> Color {
    if suggested {
        return Color::srgba(0.5, 0.4, 0.12, 0.95);
    }
    match state {
        SlotState::Ready => Color::srgba(0.1, 0.14, 0.2, 0.95),
        SlotState::Gcd => Color::srgba(0.08, 0.1, 0.14, 0.95),
        SlotState::Cooling => Color::srgba(0.05, 0.06, 0.09, 0.95),
        SlotState::Unaffordable => Color::srgba(0.28, 0.08, 0.08, 0.95),
        SlotState::OutOfRange => Color::srgba(0.14, 0.12, 0.08, 0.95),
    }
}

fn slot_border(state: SlotState, suggested: bool) -> Color {
    if suggested {
        return gold();
    }
    match state {
        SlotState::Ready => Color::srgba(0.65, 0.75, 0.9, 0.8),
        SlotState::Gcd | SlotState::OutOfRange => Color::srgba(0.4, 0.45, 0.55, 0.5),
        SlotState::Cooling => Color::srgba(0.3, 0.35, 0.42, 0.5),
        SlotState::Unaffordable => Color::srgba(0.8, 0.3, 0.3, 0.8),
    }
}

fn slot_text(state: SlotState, suggested: bool) -> Color {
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

fn text(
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
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(color),
        node,
        Part(kind),
    ));
}

/// Text with the dark offset shadow SWTOR's subtitles use.
fn shadowed(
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
            font_size: FontSize::Px(size),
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

fn bar(parent: &mut ChildSpawnerCommands, fill_kind: Kind, width: f32, height: f32) {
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
                    ..default()
                },
                BackgroundColor(Color::srgb(0.3, 0.72, 0.36)),
                Part(fill_kind),
            ));
        });
}

fn framed(width: f32, left: Val, top: Val, margin_left: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left,
        top,
        width: Val::Px(width),
        margin: UiRect {
            left: Val::Px(margin_left),
            ..default()
        },
        padding: UiRect::all(Val::Px(9.0)),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(4.0),
        border: UiRect::all(Val::Px(1.0)),
        ..default()
    }
}

const WHEEL_SIZE: u32 = 256;

/// The response wheel as pixels: three gold wedges on the right half, a pale
/// blue crescent on the left and the alignment hub in the middle. With `six`,
/// the crescent gives way to three mirrored wedges on the far side. Drawn
/// once at start-up, so the HUD needs no image file.
fn wheel_rgba(six: bool) -> Vec<u8> {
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

fn wheel_texture(images: &mut Assets<Image>, six: bool) -> Handle<Image> {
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

/// Creates the HUD once, at start-up.
pub fn spawn(commands: &mut Commands, images: &mut Assets<Image>) {
    let wheel = wheel_texture(images, false);
    let wheel_six = wheel_texture(images, true);
    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        })
        .with_children(|root| {
            root.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                Part(Kind::Combat),
            ))
            .with_children(|c| {
                player_frame(c);
                target_frame(c);
                status_frame(c);
                help_frame(c);
                threat_frame(c);
                log_frame(c);
                cast_frame(c);
                interact_frame(c);
                ability_bar(c);
            });
            talk_frame(root, wheel, wheel_six);
            menu_frame(root);
        });
}

fn player_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        framed(300.0, Val::Px(16.0), Val::Px(14.0), 0.0),
        panel(),
        BorderColor::all(edge()),
    ))
    .with_children(|f| {
        f.spawn(Node {
            width: Val::Percent(100.0),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|r| {
            text(r, Kind::PlayerHpText, "You", 16.0, white(), Node::default());
        });
        bar(f, Kind::PlayerHpFill, 280.0, 16.0);
        f.spawn(Node {
            width: Val::Percent(100.0),
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        })
        .with_children(|r| {
            text(
                r,
                Kind::PlayerResText,
                "Resource",
                12.0,
                dim(),
                Node::default(),
            );
        });
        bar(f, Kind::PlayerResFill, 280.0, 9.0);
        text(
            f,
            Kind::PlayerBuffs,
            "",
            11.0,
            Color::srgb(0.75, 0.85, 0.95),
            Node {
                max_width: Val::Px(282.0),
                ..default()
            },
        );
    });
}

fn target_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        framed(380.0, Val::Percent(50.0), Val::Px(14.0), -190.0),
        panel(),
        BorderColor::all(edge()),
        Part(Kind::TargetPanel),
        Visibility::Hidden,
    ))
    .with_children(|f| {
        text(
            f,
            Kind::TargetName,
            "No target",
            15.0,
            white(),
            Node::default(),
        );
        bar(f, Kind::TargetHpFill, 360.0, 15.0);
        text(f, Kind::TargetHpText, "", 12.0, dim(), Node::default());
        f.spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                ..default()
            },
            Part(Kind::TargetCastPanel),
            Visibility::Hidden,
        ))
        .with_children(|c| {
            text(c, Kind::TargetCastText, "", 12.0, white(), Node::default());
            bar(c, Kind::TargetCastFill, 360.0, 8.0);
        });
        text(
            f,
            Kind::TargetDebuffs,
            "",
            11.0,
            Color::srgb(0.9, 0.7, 0.55),
            Node {
                max_width: Val::Px(362.0),
                ..default()
            },
        );
    });
}

fn status_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(16.0),
            top: Val::Px(14.0),
            width: Val::Px(320.0),
            padding: UiRect::all(Val::Px(9.0)),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(3.0),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        panel(),
        BorderColor::all(edge()),
    ))
    .with_children(|f| {
        text(
            f,
            Kind::StatusText,
            "",
            12.0,
            Color::srgb(0.82, 0.88, 0.95),
            Node {
                max_width: Val::Px(300.0),
                ..default()
            },
        );
    });
}

fn help_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(16.0),
            top: Val::Px(168.0),
            width: Val::Px(320.0),
            padding: UiRect::all(Val::Px(7.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        panel(),
        BorderColor::all(Color::srgba(0.55, 0.65, 0.8, 0.25)),
        Part(Kind::HelpPanel),
    ))
    .with_children(|f| {
        text(
            f,
            Kind::HelpText,
            "",
            10.0,
            Color::srgb(0.7, 0.76, 0.84),
            Node {
                max_width: Val::Px(306.0),
                ..default()
            },
        );
    });
}

fn threat_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(16.0),
            bottom: Val::Px(96.0),
            width: Val::Px(380.0),
            padding: UiRect::all(Val::Px(7.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        panel(),
        BorderColor::all(Color::srgba(0.85, 0.45, 0.3, 0.55)),
        Part(Kind::ThreatPanel),
        Visibility::Hidden,
    ))
    .with_children(|f| {
        text(
            f,
            Kind::ThreatText,
            "",
            12.0,
            Color::srgb(1.0, 0.72, 0.45),
            Node {
                max_width: Val::Px(366.0),
                ..default()
            },
        );
    });
}

fn log_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(16.0),
            bottom: Val::Px(96.0),
            width: Val::Px(380.0),
            padding: UiRect::all(Val::Px(7.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        panel(),
        BorderColor::all(Color::srgba(0.55, 0.65, 0.8, 0.25)),
        Part(Kind::LogPanel),
        Visibility::Hidden,
    ))
    .with_children(|f| {
        text(
            f,
            Kind::LogText,
            "",
            11.0,
            Color::srgb(0.78, 0.84, 0.9),
            Node {
                max_width: Val::Px(366.0),
                ..default()
            },
        );
    });
}

fn cast_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(50.0),
            bottom: Val::Px(98.0),
            width: Val::Px(430.0),
            margin: UiRect {
                left: Val::Px(-215.0),
                ..default()
            },
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(2.0),
            align_items: AlignItems::Center,
            ..default()
        },
        Part(Kind::CastPanel),
        Visibility::Hidden,
    ))
    .with_children(|f| {
        text(f, Kind::CastText, "", 13.0, white(), Node::default());
        bar(f, Kind::CastFill, 430.0, 12.0);
    });
}

fn interact_frame(p: &mut ChildSpawnerCommands) {
    p.spawn(Node {
        position_type: PositionType::Absolute,
        left: Val::Percent(50.0),
        bottom: Val::Px(136.0),
        width: Val::Px(360.0),
        margin: UiRect {
            left: Val::Px(-180.0),
            ..default()
        },
        justify_content: JustifyContent::Center,
        ..default()
    })
    .with_children(|f| {
        text(f, Kind::InteractPrompt, "", 16.0, gold(), Node::default());
    });
}

fn ability_bar(p: &mut ChildSpawnerCommands) {
    p.spawn(Node {
        position_type: PositionType::Absolute,
        left: Val::Percent(50.0),
        bottom: Val::Px(16.0),
        margin: UiRect {
            left: Val::Px(-(SLOTS as f32 * 78.0) / 2.0),
            ..default()
        },
        flex_direction: FlexDirection::Row,
        column_gap: Val::Px(6.0),
        ..default()
    })
    .with_children(|bar_row| {
        for i in 0..SLOTS {
            bar_row
                .spawn((
                    Node {
                        width: Val::Px(72.0),
                        height: Val::Px(66.0),
                        padding: UiRect::all(Val::Px(3.0)),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        row_gap: Val::Px(1.0),
                        border: UiRect::all(Val::Px(2.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.1, 0.14, 0.2, 0.95)),
                    BorderColor::all(Color::srgba(0.65, 0.75, 0.9, 0.8)),
                    Part(Kind::Slot(i)),
                ))
                .with_children(|s| {
                    s.spawn((
                        Text::new(""),
                        TextFont {
                            font_size: FontSize::Px(10.0),
                            ..default()
                        },
                        TextColor(dim()),
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(4.0),
                            top: Val::Px(1.0),
                            ..default()
                        },
                        Part(Kind::SlotKey(i)),
                    ));
                    text(
                        s,
                        Kind::SlotName(i),
                        "",
                        11.0,
                        white(),
                        Node {
                            max_width: Val::Px(64.0),
                            ..default()
                        },
                    );
                    text(s, Kind::SlotCool(i), "", 15.0, white(), Node::default());
                    s.spawn((
                        Text::new(""),
                        TextFont {
                            font_size: FontSize::Px(9.0),
                            ..default()
                        },
                        TextColor(gold()),
                        Node {
                            position_type: PositionType::Absolute,
                            right: Val::Px(4.0),
                            bottom: Val::Px(1.0),
                            ..default()
                        },
                        Part(Kind::SlotCost(i)),
                    ));
                });
        }
    });
}

/// A reply label is a button: hover it to focus, click it to pick.
fn wheel_option(parent: &mut ChildSpawnerCommands, i: usize, far: bool) {
    parent.spawn((
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(16.0),
            ..default()
        },
        TextColor(talk_blue()),
        TextLayout::justify(if far { Justify::Right } else { Justify::Left }),
        TextShadow {
            offset: Vec2::new(1.0, 2.0),
            color: Color::srgba(0.0, 0.0, 0.0, 0.85),
        },
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(if far { 15.0 } else { 435.0 }),
            top: Val::Px(50.0 + (i % WHEEL_SIDE) as f32 * 54.0),
            width: Val::Px(250.0),
            padding: UiRect::axes(Val::Px(4.0), Val::Px(1.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.0)),
        BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.0)),
        Button,
        TalkChoice(i),
        Part(Kind::TalkOption(i)),
    ));
}

fn talk_frame(p: &mut ChildSpawnerCommands, wheel: Handle<Image>, wheel_six: Handle<Image>) {
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        },
        Part(Kind::Talk),
        Visibility::Hidden,
    ))
    .with_children(|root| {
        // The wheel sits bottom-centre; its hub is on the screen's midline.
        root.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                bottom: Val::Px(150.0),
                width: Val::Px(700.0),
                height: Val::Px(230.0),
                margin: UiRect {
                    left: Val::Px(-350.0),
                    ..default()
                },
                ..default()
            },
            Part(Kind::TalkWheel),
            WheelArea,
            RelativeCursorPosition::default(),
            Visibility::Hidden,
        ))
        .with_children(|w| {
            for (art, six) in [(wheel, false), (wheel_six, true)] {
                w.spawn((
                    ImageNode::new(art),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(260.0),
                        top: Val::Px(25.0),
                        width: Val::Px(180.0),
                        height: Val::Px(180.0),
                        ..default()
                    },
                    Part(if six {
                        Kind::TalkWheelArtSix
                    } else {
                        Kind::TalkWheelArt
                    }),
                ));
            }
            // Numbers sit inside the wedges; labels fan right, or left on the
            // far side for a four-to-six-choice (Mass Effect style) wheel.
            for (i, (x, y)) in [
                (140.0, 52.0),
                (150.0, 90.0),
                (140.0, 128.0),
                (40.0, 52.0),
                (30.0, 90.0),
                (40.0, 128.0),
            ]
            .iter()
            .enumerate()
            {
                text(
                    w,
                    Kind::TalkNumber(i),
                    "",
                    17.0,
                    wedge_ink(),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(260.0 + x - 8.0),
                        top: Val::Px(25.0 + y - 10.0),
                        width: Val::Px(18.0),
                        ..default()
                    },
                );
            }
            for i in 0..WHEEL_CHOICES {
                wheel_option(w, i, i >= WHEEL_SIDE);
            }
        });

        // More than six choices: a numbered list instead of the wheel.
        root.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                bottom: Val::Px(150.0),
                width: Val::Px(780.0),
                margin: UiRect {
                    left: Val::Px(-390.0),
                    ..default()
                },
                padding: UiRect::all(Val::Px(12.0)),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            panel(),
            BorderColor::all(Color::srgba(0.85, 0.72, 0.4, 0.6)),
            Part(Kind::TalkFallback),
            Visibility::Hidden,
        ))
        .with_children(|f| {
            text(
                f,
                Kind::TalkOptions,
                "",
                14.0,
                talk_blue(),
                Node {
                    max_width: Val::Px(756.0),
                    ..default()
                },
            );
        });

        // The speaker and subtitle; the player can put them above the wheel
        // or at the bottom, and add a dark backing.
        root.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                bottom: Val::Px(22.0),
                width: Val::Px(900.0),
                margin: UiRect {
                    left: Val::Px(-450.0),
                    ..default()
                },
                padding: UiRect::all(Val::Px(8.0)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(2.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.0)),
            Part(Kind::TalkSubtitle),
        ))
        .with_children(|f| {
            shadowed(
                f,
                Kind::TalkSpeaker,
                "",
                15.0,
                gold(),
                Justify::Center,
                Node::default(),
            );
            shadowed(
                f,
                Kind::TalkLine,
                "",
                21.0,
                talk_blue(),
                Justify::Center,
                Node {
                    max_width: Val::Px(900.0),
                    ..default()
                },
            );
            text(
                f,
                Kind::TalkHint,
                "",
                11.0,
                Color::srgb(0.78, 0.84, 0.92),
                Node::default(),
            );
        });
    });
}

fn menu_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(50.0),
            top: Val::Percent(50.0),
            width: Val::Px(660.0),
            margin: UiRect {
                left: Val::Px(-330.0),
                top: Val::Px(-310.0),
                ..default()
            },
            padding: UiRect::all(Val::Px(18.0)),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(2.0),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        panel(),
        BorderColor::all(Color::srgba(0.7, 0.8, 0.95, 0.6)),
        Part(Kind::Menu),
        Visibility::Hidden,
    ))
    .with_children(|f| {
        for i in 0..MENU_ROWS {
            text(f, Kind::MenuRow(i), "", 13.0, white(), Node::default());
        }
    });
}

/// Draws one frame's model into the entities `spawn` created.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    model: &Model,
    text: &mut Query<(&Part, &mut Text)>,
    node: &mut Query<(&Part, &mut Node)>,
    background: &mut Query<(&Part, &mut BackgroundColor)>,
    border: &mut Query<(&Part, &mut BorderColor)>,
    visibility: &mut Query<(&Part, &mut Visibility)>,
    colour: &mut Query<(&Part, &mut TextColor)>,
    fonts: &mut Query<(&Part, &mut TextFont)>,
) {
    let combat = model.talk.is_none() && model.menu.is_none();
    let talk = model.talk.as_ref().filter(|_| model.menu.is_none());
    let wheel_choices = talk.map_or(0, |t| t.choices.len());
    let wheel = (1..=WHEEL_CHOICES).contains(&wheel_choices);
    let selected = talk.map_or(usize::MAX, |t| t.selected);
    for (part, mut v) in visibility.iter_mut() {
        let show = match part.0 {
            Kind::Combat => combat,
            Kind::Talk => talk.is_some(),
            Kind::TalkWheel => wheel,
            Kind::TalkWheelArt => wheel && wheel_choices <= WHEEL_SIDE,
            Kind::TalkWheelArtSix => wheel && wheel_choices > WHEEL_SIDE,
            Kind::TalkFallback => talk.is_some() && wheel_choices > WHEEL_CHOICES,
            Kind::TalkOption(i) | Kind::TalkNumber(i) => wheel && i < wheel_choices,
            Kind::Menu => model.menu.is_some(),
            Kind::TargetPanel => model.target.is_some(),
            Kind::CastPanel => model.cast.is_some(),
            Kind::TargetCastPanel => model.target.as_ref().is_some_and(|t| t.cast.is_some()),
            Kind::ThreatPanel => !model.threats.is_empty(),
            Kind::LogPanel => !model.log.is_empty(),
            Kind::HelpPanel => combat,
            Kind::InteractPrompt => combat && model.interact.is_some(),
            _ => continue,
        };
        *v = if show {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }

    for (part, mut t) in text.iter_mut() {
        let value = match part.0 {
            Kind::PlayerHpText => format!("You   {}", model.hp_text),
            Kind::PlayerResText => model.resource_text.clone(),
            Kind::PlayerBuffs => model.player_buffs.clone(),
            Kind::TargetName => model.target.as_ref().map_or_else(
                || "No target".to_string(),
                |t| format!("{}{}", t.name, if t.locked { "   LOCKED" } else { "" }),
            ),
            Kind::TargetHpText => model
                .target
                .as_ref()
                .map_or_else(String::new, |t| format!("{}   {}", t.hp_text, t.distance)),
            Kind::TargetCastText => model
                .target
                .as_ref()
                .and_then(|t| t.cast.as_ref())
                .map_or_else(String::new, |c| format!("{}   {}", c.name, c.left)),
            Kind::TargetDebuffs => model
                .target
                .as_ref()
                .map_or_else(String::new, |t| t.debuffs.clone()),
            Kind::CastText => model
                .cast
                .as_ref()
                .map_or_else(String::new, |c| format!("{}   {}", c.name, c.left)),
            Kind::SlotKey(i) => model
                .slots
                .get(i)
                .map_or_else(String::new, |s| s.key.clone()),
            Kind::SlotName(i) => model
                .slots
                .get(i)
                .map_or_else(String::new, |s| s.name.clone()),
            Kind::SlotCool(i) => model
                .slots
                .get(i)
                .and_then(|s| s.cooldown)
                .map_or_else(String::new, |(left, _)| seconds(left)),
            Kind::SlotCost(i) => model
                .slots
                .get(i)
                .filter(|s| s.cost > 0)
                .map_or_else(String::new, |s| s.cost.to_string()),
            Kind::StatusText => model.status.join("\n"),
            Kind::HelpText => model.help.clone(),
            Kind::InteractPrompt => model.interact.clone().unwrap_or_default(),
            Kind::ThreatText => model.threats.join("\n"),
            Kind::LogText => model.log.join("\n"),
            Kind::TalkSpeaker => model
                .talk
                .as_ref()
                .map_or_else(String::new, |t| t.speaker.clone()),
            Kind::TalkLine => model
                .talk
                .as_ref()
                .map_or_else(String::new, |t| t.line.clone()),
            Kind::TalkOption(i) => model
                .talk
                .as_ref()
                .and_then(|t| t.choices.get(i))
                .cloned()
                .unwrap_or_default(),
            Kind::TalkNumber(i) => format!("{}", i + 1),
            Kind::TalkOptions => model.talk.as_ref().map_or_else(String::new, |t| {
                t.choices
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("{}. {c}", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n")
            }),
            Kind::TalkHint => model
                .talk
                .as_ref()
                .map_or_else(String::new, |t| t.hint.clone()),
            Kind::MenuRow(i) => model
                .menu
                .as_ref()
                .and_then(|m| m.rows.get(i))
                .cloned()
                .unwrap_or_default(),
            _ => continue,
        };
        if t.0 != value {
            t.0 = value;
        }
    }

    for (part, mut n) in node.iter_mut() {
        // Subtitles sit above the wheel when the player asked for that and
        // there are choices; otherwise at the bottom.
        if part.0 == Kind::TalkSubtitle {
            n.bottom = Val::Px(if wheel && model.subtitle.above {
                390.0
            } else {
                22.0
            });
            continue;
        }
        let percent = match part.0 {
            Kind::PlayerHpFill => fill(model.hp_percent as f32 / 100.0),
            Kind::PlayerResFill => fill(model.resource_percent as f32 / 100.0),
            Kind::TargetHpFill => {
                fill(model.target.as_ref().map_or(0, |t| t.hp_percent) as f32 / 100.0)
            }
            Kind::CastFill => fill(model.cast.as_ref().map_or(0, |c| c.percent) as f32 / 100.0),
            Kind::TargetCastFill => fill(
                model
                    .target
                    .as_ref()
                    .and_then(|t| t.cast.as_ref())
                    .map_or(0, |c| c.percent) as f32
                    / 100.0,
            ),
            _ => continue,
        };
        n.width = Val::Percent(percent);
    }

    for (part, mut b) in background.iter_mut() {
        let colour = match part.0 {
            Kind::PlayerHpFill => hp_color(model.hp_percent as f32 / 100.0),
            Kind::PlayerResFill => Color::srgb(0.35, 0.55, 0.9),
            Kind::TargetHpFill => {
                hp_color(model.target.as_ref().map_or(0, |t| t.hp_percent) as f32 / 100.0)
            }
            Kind::CastFill => match model.cast.as_ref().map_or(CastKind::Player, |c| c.kind) {
                CastKind::Player => Color::srgb(0.35, 0.6, 0.95),
                CastKind::Gcd => Color::srgb(0.5, 0.55, 0.62),
                CastKind::Interruptible => Color::srgb(0.68, 0.35, 0.95),
                CastKind::Unavoidable => Color::srgb(0.95, 0.55, 0.2),
            },
            Kind::TargetCastFill => match model
                .target
                .as_ref()
                .and_then(|t| t.cast.as_ref())
                .map_or(CastKind::Unavoidable, |c| c.kind)
            {
                CastKind::Interruptible => Color::srgb(0.68, 0.35, 0.95),
                _ => Color::srgb(0.95, 0.55, 0.2),
            },
            Kind::Slot(i) => model
                .slots
                .get(i)
                .map_or(Color::srgba(0.1, 0.14, 0.2, 0.95), |s| {
                    slot_background(s.state, s.suggested)
                }),
            Kind::TalkSubtitle => Color::srgba(0.005, 0.01, 0.02, model.subtitle.background),
            Kind::TalkOption(i) => {
                if i == selected {
                    Color::srgba(0.95, 0.8, 0.35, 0.16)
                } else {
                    Color::srgba(0.0, 0.0, 0.0, 0.0)
                }
            }
            _ => continue,
        };
        if b.0 != colour {
            b.0 = colour;
        }
    }

    for (part, mut c) in border.iter_mut() {
        let colour = match part.0 {
            Kind::Slot(i) => model
                .slots
                .get(i)
                .map_or(edge(), |s| slot_border(s.state, s.suggested)),
            Kind::TalkOption(i) if i == selected => gold(),
            Kind::TalkOption(_) => Color::srgba(0.0, 0.0, 0.0, 0.0),
            _ => continue,
        };
        if c.top != colour {
            *c = BorderColor::all(colour);
        }
    }

    for (part, mut c) in colour.iter_mut() {
        let value = match part.0 {
            Kind::SlotName(i) => model
                .slots
                .get(i)
                .map_or_else(white, |s| slot_text(s.state, s.suggested)),
            Kind::SlotCool(i) => model
                .slots
                .get(i)
                .map_or_else(white, |s| slot_text(s.state, s.suggested)),
            Kind::TalkSpeaker => {
                let [r, g, b] = model.subtitle.speaker_rgb();
                Color::srgb(r, g, b)
            }
            Kind::TalkOption(i) => {
                if i == selected {
                    white()
                } else {
                    talk_blue()
                }
            }
            Kind::TalkNumber(i) => {
                if i == selected {
                    Color::srgb(1.0, 0.94, 0.7)
                } else {
                    wedge_ink()
                }
            }
            Kind::MenuRow(i) => {
                if model
                    .menu
                    .as_ref()
                    .and_then(|m| m.rows.get(i))
                    .is_some_and(|row| row.starts_with('>'))
                {
                    gold()
                } else {
                    white()
                }
            }
            _ => continue,
        };
        if c.0 != value {
            c.0 = value;
        }
    }

    for (part, mut font) in fonts.iter_mut() {
        let size = match part.0 {
            Kind::TalkSpeaker => 15.0 * model.subtitle.scale,
            Kind::TalkLine => 21.0 * model.subtitle.scale,
            _ => continue,
        };
        let size = FontSize::Px(size);
        if font.font_size != size {
            font.font_size = size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_show_one_decimal() {
        assert_eq!(seconds(0), "0.0");
        assert_eq!(seconds(1_500), "1.5");
        assert_eq!(seconds(60), "0.1");
    }

    #[test]
    fn a_point_maps_to_the_nearest_wedge() {
        assert_eq!(wheel_reply([100.0, -100.0], 6), Some(0));
        assert_eq!(wheel_reply([100.0, 0.0], 6), Some(1));
        assert_eq!(wheel_reply([100.0, 100.0], 6), Some(2));
        assert_eq!(wheel_reply([-100.0, -100.0], 6), Some(3));
        assert_eq!(wheel_reply([-100.0, 0.0], 6), Some(4));
        assert_eq!(wheel_reply([-100.0, 100.0], 6), Some(5));
        assert_eq!(wheel_reply([0.0, 0.0], 6), None);
        assert_eq!(wheel_reply([-100.0, 0.0], 3), None);
    }

    #[test]
    fn the_hud_scales_with_the_window() {
        assert_eq!(hud_scale(1280.0, 720.0), 1.0);
        assert_eq!(hud_scale(1920.0, 1080.0), 1.5);
        assert_eq!(hud_scale(3840.0, 2160.0), 3.0);
        assert_eq!(hud_scale(1280.0, 800.0), 1.0);
        assert_eq!(hud_scale(640.0, 360.0), 0.5);
    }

    #[test]
    fn bars_clamp() {
        assert_eq!(fill(-1.0), 0.0);
        assert_eq!(fill(0.5), 50.0);
        assert_eq!(fill(2.0), 100.0);
    }

    #[test]
    fn distance_is_metres() {
        assert_eq!(distance([0, 0, 0], [300, 400, 0]), 5.0);
        assert_eq!(distance([0, 0, 0], [0, 0, 0]), 0.0);
    }

    #[test]
    fn the_wheel_has_gold_wedges_a_blue_hub_and_clear_corners() {
        let sample = |six: bool, x: usize, y: usize| {
            let data = wheel_rgba(six);
            let i = (y * WHEEL_SIZE as usize + x) * 4;
            [data[i], data[i + 1], data[i + 2], data[i + 3]]
        };
        let gold = sample(false, 218, 128);
        assert!(gold[0] > 150 && gold[1] > 100 && gold[2] < 120, "{gold:?}");
        let hub = sample(false, 128, 128);
        assert!(hub[2] > hub[0], "{hub:?}");
        let crescent = sample(false, 30, 128);
        assert_eq!(crescent[3], 70, "{crescent:?}");
        assert_eq!(sample(false, 2, 2)[3], 0);
        // The far side is blue on a three-choice wheel, gold on a six.
        let far_short = sample(false, 38, 128);
        let far_six = sample(true, 38, 128);
        assert_eq!(far_short[3], 70, "{far_short:?}");
        assert!(far_six[0] > 150 && far_six[3] == 255, "{far_six:?}");
    }

    #[test]
    fn a_slot_reads_key_name_cost_and_time() {
        let slot = Slot {
            key: "1".into(),
            name: "strike".into(),
            cost: 3,
            cooldown: Some((1_500, 15_000)),
            state: SlotState::Cooling,
            suggested: false,
        };
        assert_eq!(seconds(slot.cooldown.unwrap().0), "1.5");
        assert_eq!(slot.cost, 3);
    }
}
