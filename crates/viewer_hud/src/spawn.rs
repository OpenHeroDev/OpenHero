//! One-time Bevy UI tree construction for the fallback HUD and overlays.

use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::image::Image;
use bevy::prelude::*;
use bevy::ui::{Overflow, RelativeCursorPosition};

use crate::model::{CREATOR_ROWS, Kind, Part, TalkChoice, WheelArea};
use crate::style::*;
use crate::{
    LAYOUT_SCREEN, MENU_ROWS, SLOTS, WHEEL_BOX, WHEEL_CHOICES, WHEEL_HUB, WHEEL_SIDE, placed,
    profile_scale, uiart,
};

/// Creates the HUD once, at start-up. `art` is the game's own pictures when
/// the install gave them, and empty when it did not.
pub fn spawn(commands: &mut Commands, images: &mut Assets<Image>, art: &uiart::Art) {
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
                Visibility::Hidden,
            ))
            .with_children(|c| {
                player_frame(c, art);
                target_frame(c, art);
                status_frame(c);
                help_frame(c);
                threat_frame(c);
                log_frame(c);
                cast_frame(c);
                interact_frame(c);
                ability_bar(c, art);
            });
            // Fullscreen cutscene fade-to-black overlay sits behind the
            // dialogue wheel and subtitles so text stays readable.
            root.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.0)),
                Part(Kind::CutsceneFade),
                Visibility::Hidden,
            ));
            talk_frame(root, wheel, wheel_six);
            menu_frame(root, art);
            picker_frame(root);
            creator_frame(root);
            defeat_frame(root);
        });
}

/// The player frame's own size in the profile's pixels. The portrait ring the
/// game draws is 151 by 144, and the bars take 185 more beside it with a 6
/// pixel gap, so the whole frame is 342 by 144 where the game draws it.
const FRAME_PROFILE_SIZE: [f32; 2] = [342.0, 144.0];
const RING_PROFILE_SIZE: [f32; 2] = [151.0, 144.0];
/// The portrait disc inside that ring, and where the ring leaves it: the
/// portrait movie draws a 128 by 127 disc 5 pixels in and 7 down from the
/// ring's own corner.
const DISC_PROFILE_SIZE: f32 = 128.0;
const DISC_PROFILE_LEFT: f32 = 5.0;
const DISC_PROFILE_TOP: f32 = 7.0;
/// The bars' column, which starts after the ring and the gap and is as wide
/// as the health fill the bars movie draws.
const BARS_PROFILE_LEFT: f32 = 157.0;
const BARS_PROFILE_WIDTH: f32 = 185.0;

/// The player's frame where the GUI profile puts it: the game's portrait ring
/// with the face the program rendered inside it, and the health and resource
/// bars beside it, filled with the bars movie's own art.
///
/// Anchor 8 is the bottom centre of the screen, so the frame's middle stands
/// -245 profile pixels left of the screen's middle and its bottom edge 41
/// above the bottom. The profile places the element whether or not it is
/// enabled, and this HUD draws it either way, because the saved layout on this
/// machine hides the frame and reads the player's health from the operations
/// frame instead.
fn player_frame(p: &mut ChildSpawnerCommands, art: &uiart::Art) {
    // The shipped profile's own place, for a machine with no profile to read.
    let fallback = swtor_world::ui::Element {
        name: "PlayerPortrait".to_string(),
        alignment: 8,
        x: -245.0,
        y: -41.0,
        width: 0.0,
        height: 0.0,
        scale: 1.0,
        alpha: 100.0,
        enabled: true,
        numbers: Vec::new(),
    };
    let element = art.player_frame().unwrap_or(&fallback);
    let k = profile_scale();
    let width = FRAME_PROFILE_SIZE[0] * k;
    let (left, bottom) = placed(element, width);
    p.spawn(Node {
        position_type: PositionType::Absolute,
        left: Val::Percent(50.0),
        bottom: Val::Px(bottom),
        width: Val::Px(width),
        height: Val::Px(FRAME_PROFILE_SIZE[1] * k),
        // `placed` counts its left edge from the screen's left edge, and this
        // node counts from the screen's middle.
        margin: UiRect {
            left: Val::Px(left - LAYOUT_SCREEN.0 / 2.0),
            ..default()
        },
        ..default()
    })
    .with_children(|f| {
        // The face first, then the ring over its edge, so the game's own metal
        // frame covers where the square render was clipped to a disc.
        frame_portrait(
            f,
            DISC_PROFILE_SIZE * k,
            DISC_PROFILE_LEFT * k,
            DISC_PROFILE_TOP * k,
        );
        if let Some(ring) = art.get("frame.portrait") {
            f.spawn((
                ImageNode {
                    image: ring,
                    image_mode: NodeImageMode::Stretch,
                    ..default()
                },
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Px(RING_PROFILE_SIZE[0] * k),
                    height: Val::Px(RING_PROFILE_SIZE[1] * k),
                    ..default()
                },
            ));
        }
        f.spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(BARS_PROFILE_LEFT * k),
            top: Val::Px(0.0),
            width: Val::Px(BARS_PROFILE_WIDTH * k),
            height: Val::Px(RING_PROFILE_SIZE[1] * k),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::Center,
            row_gap: Val::Px(2.0 * k),
            ..default()
        })
        .with_children(|c| {
            text(
                c,
                Kind::PlayerHpText,
                "You",
                13.0 * k,
                white(),
                Node::default(),
            );
            bar(
                c,
                Kind::PlayerHpFill,
                BARS_PROFILE_WIDTH * k,
                16.0 * k,
                art.get("bar.health").map(|image| (image, Color::WHITE)),
            );
            text(
                c,
                Kind::PlayerResText,
                "Resource",
                11.0 * k,
                dim(),
                Node::default(),
            );
            bar(
                c,
                Kind::PlayerResFill,
                BARS_PROFILE_WIDTH * k,
                10.0 * k,
                art.get("bar.hueable")
                    .map(|image| (image, Color::srgb(0.35, 0.55, 0.9))),
            );
            text(
                c,
                Kind::PlayerBuffs,
                "",
                10.0 * k,
                Color::srgb(0.75, 0.85, 0.95),
                Node {
                    max_width: Val::Px(BARS_PROFILE_WIDTH * k),
                    ..default()
                },
            );
        });
    });
}

/// The round portrait inside the player's frame: the face the program drawn
/// into it, clipped to a circle so a square render shows as the game's round
/// portrait. The disc is empty, and dark, until there is a face to put in it.
fn frame_portrait(parent: &mut ChildSpawnerCommands, size: f32, left: f32, top: f32) {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(left),
                top: Val::Px(top),
                width: Val::Px(size),
                height: Val::Px(size),
                border_radius: BorderRadius::all(Val::Px(size / 2.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.95)),
        ))
        .with_children(|disc| {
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
                Part(Kind::PlayerPortrait),
                Visibility::Hidden,
            ));
        });
}

fn target_frame(p: &mut ChildSpawnerCommands, art: &uiart::Art) {
    p.spawn((
        docked(330.0, Val::Percent(50.0), 120.0, 80.0),
        panel(),
        BorderColor::all(edge()),
        Part(Kind::TargetPanel),
        Visibility::Hidden,
    ))
    .with_children(|f| {
        backdrop(f, art, "frame.slots", Color::WHITE);
        f.spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(8.0),
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|row| {
            row.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                ..default()
            })
            .with_children(|c| {
                text(
                    c,
                    Kind::TargetName,
                    "No target",
                    15.0,
                    white(),
                    Node::default(),
                );
                bar(c, Kind::TargetHpFill, 226.0, 14.0, None);
                text(c, Kind::TargetHpText, "", 11.0, dim(), Node::default());
                c.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(2.0),
                        ..default()
                    },
                    Part(Kind::TargetCastPanel),
                    Visibility::Hidden,
                ))
                .with_children(|cast| {
                    text(
                        cast,
                        Kind::TargetCastText,
                        "",
                        11.0,
                        white(),
                        Node::default(),
                    );
                    bar(cast, Kind::TargetCastFill, 226.0, 8.0, None);
                });
                text(
                    c,
                    Kind::TargetDebuffs,
                    "",
                    10.0,
                    Color::srgb(0.9, 0.7, 0.55),
                    Node {
                        max_width: Val::Px(226.0),
                        ..default()
                    },
                );
            });
            portrait(row, Kind::TargetPortrait);
        });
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
            bottom: Val::Px(186.0),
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
            bottom: Val::Px(186.0),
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
            bottom: Val::Px(186.0),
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
        bar(f, Kind::CastFill, 430.0, 12.0, None);
    });
}

fn interact_frame(p: &mut ChildSpawnerCommands) {
    p.spawn(Node {
        position_type: PositionType::Absolute,
        left: Val::Percent(50.0),
        bottom: Val::Px(206.0),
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

/// The game's frame behind one ability slot. Its tint is set every frame,
/// so the slot still says ready, cooling, unaffordable or suggested.
fn slot_art(parent: &mut ChildSpawnerCommands, art: Option<Handle<Image>>, index: usize) {
    let Some(image) = art else {
        return;
    };
    parent.spawn((
        ImageNode {
            image,
            image_mode: NodeImageMode::Stretch,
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
        Part(Kind::SlotArt(index)),
    ));
}

fn ability_bar(p: &mut ChildSpawnerCommands, art: &uiart::Art) {
    p.spawn(Node {
        position_type: PositionType::Absolute,
        left: Val::Percent(50.0),
        bottom: Val::Px(10.0),
        margin: UiRect {
            left: Val::Px(-(SLOTS as f32 * 70.0) / 2.0),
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
                        width: Val::Px(64.0),
                        height: Val::Px(60.0),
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
                    // The game's own slot frame, cut at the rectangle a movie
                    // draws; a whole picture stands in when no cut was read.
                    slot_art(
                        s,
                        art.get("slot.frame").or_else(|| art.get("frame.rounded")),
                        i,
                    );
                    s.spawn((
                        Text::new(""),
                        TextFont {
                            font_size: FontSize::Px(10.0),
                            ..default()
                        },
                        TextColor(dim()),
                        Node {
                            position_type: PositionType::Absolute,
                            right: Val::Px(4.0),
                            bottom: Val::Px(1.0),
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
                            max_width: Val::Px(58.0),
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
                            top: Val::Px(1.0),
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
            font_size: FontSize::Px(14.0),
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
            left: Val::Px(if far { 10.0 } else { 382.0 }),
            top: Val::Px(26.0 + (i % WHEEL_SIDE) as f32 * 38.0),
            width: Val::Px(228.0),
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
        // The compact SWTOR wheel sits bottom-centre; its hub is on the screen's midline.
        root.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                bottom: Val::Px(10.0),
                width: Val::Px(WHEEL_BOX[0]),
                height: Val::Px(WHEEL_BOX[1]),
                margin: UiRect {
                    left: Val::Px(-WHEEL_HUB[0]),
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
                        left: Val::Px(247.0),
                        top: Val::Px(11.0),
                        width: Val::Px(126.0),
                        height: Val::Px(126.0),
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
                (98.0, 36.0),
                (105.0, 63.0),
                (98.0, 90.0),
                (28.0, 36.0),
                (21.0, 63.0),
                (28.0, 90.0),
            ]
            .iter()
            .enumerate()
            {
                text(
                    w,
                    Kind::TalkNumber(i),
                    "",
                    13.0,
                    wedge_ink(),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(247.0 + x - 6.0),
                        top: Val::Px(11.0 + y - 8.0),
                        width: Val::Px(14.0),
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

fn menu_frame(p: &mut ChildSpawnerCommands, art: &uiart::Art) {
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
            // The window is as tall as its rows and never taller than the
            // screen; what does not fit is on the next page, not off the
            // bottom edge.
            max_height: Val::Percent(90.0),
            overflow: Overflow::clip(),
            ..default()
        },
        panel(),
        Part(Kind::Menu),
        Visibility::Hidden,
    ))
    .with_children(|f| {
        // The window's body is the plate the game stretches across a whole
        // window: nine-sliced, so the corners keep their curve at any size.
        backdrop(f, art, "window.body", Color::srgba(1.0, 1.0, 1.0, 0.6));
        // The header stays where it is; the rows under it page with the
        // cursor, so the keys that move the cursor are never paged away.
        menu_row(f, art, 0);
        for i in 1..MENU_ROWS {
            menu_row(f, art, i);
        }
        text(f, Kind::MenuPage, "", 11.0, dim(), Node::default());
    });
}

/// One row of the settings window: the game's own cell behind it, its button
/// plate behind the row the cursor is on, and the tab's point at the left of
/// that row. The text keeps the middle, so a row with nothing to say draws
/// nothing at all.
fn menu_row(p: &mut ChildSpawnerCommands, art: &uiart::Art, i: usize) {
    p.spawn((
        Node {
            width: Val::Percent(100.0),
            min_height: Val::Px(20.0),
            align_items: AlignItems::Center,
            padding: UiRect {
                left: Val::Px(18.0),
                right: Val::Px(6.0),
                ..default()
            },
            ..default()
        },
        Part(Kind::MenuRowFrame(i)),
    ))
    .with_children(|row| {
        let plates = [
            (
                "row.strip",
                Kind::MenuRowPlate(i),
                Color::srgba(0.82, 0.88, 1.0, 0.10),
            ),
            (
                "btn.frame",
                Kind::MenuRowButton(i),
                Color::srgba(0.62, 0.52, 0.26, 0.38),
            ),
        ];
        for (name, kind, tint) in plates {
            let Some(image) = art.get(name) else {
                continue;
            };
            row.spawn((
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
                Part(kind),
                Visibility::Hidden,
            ));
        }
        if let Some(image) = art.get("tab.point") {
            row.spawn((
                ImageNode {
                    image,
                    color: gold(),
                    ..default()
                },
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(2.0),
                    top: Val::Px(4.0),
                    width: Val::Px(12.0),
                    height: Val::Px(12.0),
                    ..default()
                },
                Part(Kind::MenuRowMark(i)),
                Visibility::Hidden,
            ));
        }
        text(row, Kind::MenuRow(i), "", 13.0, white(), Node::default());
    });
}

/// The area picker: a wide panel of rows, the cursor's in gold, and the keys
/// under them. It is drawn over the practice arena, which is why the arena
/// is still there behind it.
fn picker_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(50.0),
            top: Val::Percent(50.0),
            width: Val::Px(720.0),
            margin: UiRect {
                left: Val::Px(-360.0),
                top: Val::Px(-300.0),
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
        Part(Kind::Picker),
        Visibility::Hidden,
    ))
    .with_children(|f| {
        text(f, Kind::PickerTitle, "", 18.0, white(), Node::default());
        for i in 0..viewer::chooser::ROWS {
            text(f, Kind::PickerRow(i), "", 13.0, white(), Node::default());
        }
        text(f, Kind::PickerHint, "", 12.0, dim(), Node::default());
    });
}

/// The character creator: a narrow panel down the left side, so the
/// character stands clear of it on the right.
fn creator_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(24.0),
            top: Val::Percent(50.0),
            width: Val::Px(520.0),
            margin: UiRect {
                top: Val::Px(-260.0),
                ..default()
            },
            padding: UiRect::all(Val::Px(16.0)),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(3.0),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        panel(),
        BorderColor::all(Color::srgba(0.7, 0.8, 0.95, 0.6)),
        Part(Kind::Creator),
        Visibility::Hidden,
    ))
    .with_children(|f| {
        text(f, Kind::CreatorTitle, "", 18.0, white(), Node::default());
        for i in 0..CREATOR_ROWS {
            text(f, Kind::CreatorRow(i), "", 13.0, white(), Node::default());
        }
        text(f, Kind::CreatorNote, "", 12.0, white(), Node::default());
        text(f, Kind::CreatorHint, "", 11.0, dim(), Node::default());
    });
}

/// The player's defeat: a small panel in the middle of the screen, over
/// whichever HUD is drawing, with the way back's countdown.
fn defeat_frame(p: &mut ChildSpawnerCommands) {
    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(50.0),
            top: Val::Percent(50.0),
            width: Val::Px(460.0),
            margin: UiRect {
                left: Val::Px(-230.0),
                top: Val::Px(-84.0),
                ..default()
            },
            padding: UiRect::all(Val::Px(18.0)),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: Val::Px(6.0),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        panel(),
        BorderColor::all(gold()),
        Part(Kind::Defeat),
        Visibility::Hidden,
    ))
    .with_children(|f| {
        text(f, Kind::DefeatTitle, "", 26.0, gold(), Node::default());
        text(f, Kind::DefeatLine, "", 14.0, white(), Node::default());
        text(f, Kind::DefeatHint, "", 11.0, dim(), Node::default());
    });
}
