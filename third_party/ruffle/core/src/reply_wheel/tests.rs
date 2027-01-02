use super::*;
use crate::display_object::{GotoInfo, StopOrPlay};
use crate::external::set_avm1_path;
use crate::player::Player;
use crate::swtor_test_movie::{
    Code, area, at, bytes, call, deck_of, deck_with, function, object, push, real, set, text,
};
use std::sync::{Arc, Mutex};
use swf::avm1::types::Action;
use swf::{
    ExportedAsset, FillStyle, FrameLabel, PlaceObject, PlaceObjectAction, PointDelta, Rectangle,
    RemoveObject, Shape, ShapeFlag, ShapeRecord, ShapeStyles, Sprite, StyleChangeData, SwfStr, Tag,
};

/// A clip that takes clicks, `size` large at `place` in the clip around it.
fn button(inside: &str, name: &str, depth: f64, place: (f64, f64), size: (f64, f64)) -> Code {
    let clip = format!("{inside}.{name}");
    [
        call(inside, "createEmptyMovieClip", &[text(name), real(depth)]),
        area(&clip, size.0, size.1),
        set(&clip, "_x", real(place.0)),
        set(&clip, "_y", real(place.1)),
        set(&clip, "onRelease", function(&[], &[])),
    ]
    .concat()
}

const CONVERSATION: &str = "as.UI.Window.Conversation";

/// A rectangle from the clip's upper left corner.
fn sheet(id: u16, width: f64, height: f64) -> Tag<'static> {
    let (x, y) = (Twips::from_pixels(width), Twips::from_pixels(height));
    let bounds = Rectangle {
        x_min: Twips::ZERO,
        x_max: x,
        y_min: Twips::ZERO,
        y_max: y,
    };
    let edge = |dx, dy| ShapeRecord::StraightEdge {
        delta: PointDelta::new(dx, dy),
    };
    Tag::DefineShape(Box::new(Shape {
        version: 1,
        id,
        shape_bounds: bounds,
        edge_bounds: bounds,
        flags: ShapeFlag::empty(),
        styles: ShapeStyles {
            fill_styles: vec![FillStyle::Color(Color::WHITE)],
            line_styles: Vec::new(),
        },
        shape: vec![
            ShapeRecord::StyleChange(Box::new(StyleChangeData {
                move_to: Some(Point::ZERO),
                fill_style_0: None,
                fill_style_1: Some(1),
                line_style: None,
                new_styles: None,
            })),
            edge(x, Twips::ZERO),
            edge(Twips::ZERO, y),
            edge(-x, Twips::ZERO),
            edge(Twips::ZERO, -y),
        ],
    }))
}

/// The clip for the signs in the wheel's hollow. It has an empty frame and one for
/// each side. Each sign lies on a larger sheet, as in SWTOR's file.
fn signs() -> Vec<Tag<'static>> {
    let stop = bytes(&[Action::Stop]).leak();
    let label = |name| {
        Tag::FrameLabel(FrameLabel {
            label: SwfStr::from_utf8_str(name),
            is_anchor: false,
        })
    };
    let place = |id, depth, x, y| {
        Tag::PlaceObject(Box::new(PlaceObject {
            version: 2,
            action: PlaceObjectAction::Place(id),
            depth,
            matrix: Some(swf::Matrix::translate(
                Twips::from_pixels(x),
                Twips::from_pixels(y),
            )),
            color_transform: None,
            ratio: None,
            name: None,
            clip_depth: None,
            class_name: None,
            filters: None,
            background_color: None,
            blend_mode: None,
            clip_actions: None,
            has_image: false,
            is_bitmap_cached: None,
            is_visible: None,
            amf_data: None,
        }))
    };
    vec![
        sheet(1, 62.0, 60.0),
        sheet(2, 30.0, 32.0),
        Tag::DefineSprite(Sprite {
            id: 3,
            num_frames: 3,
            tags: vec![
                label("default"),
                Tag::DoAction(stop),
                Tag::ShowFrame,
                label("lightside"),
                place(1, 1, 0.0, 0.0),
                place(2, 2, 14.0, 6.0),
                Tag::ShowFrame,
                label("darkside"),
                Tag::RemoveObject(RemoveObject {
                    character_id: None,
                    depth: 2,
                }),
                place(2, 3, 11.0, 7.0),
                Tag::ShowFrame,
            ],
        }),
        Tag::ExportAssets(vec![ExportedAsset {
            id: 3,
            name: SwfStr::from_utf8_str("signs"),
        }]),
    ]
}

/// A text field with these words.
fn field(inside: &str, name: &str, depth: f64, says: &str) -> Code {
    let place = [real(200.0), real(40.0 * depth), real(300.0), real(20.0)];
    let [x, y, width, height] = place;
    [
        call(
            inside,
            "createTextField",
            &[text(name), real(depth), x, y, width, height],
        ),
        set(&format!("{inside}.{name}"), "text", text(says)),
        set(&format!("{inside}.{name}"), "type", text("dynamic")),
    ]
    .concat()
}

/// SWTOR's wheel for three replies, with its names. It is 138 units wide and its
/// upper left corner is at (500, 600).
fn wheel() -> Arc<Mutex<Player>> {
    wheel_with(Vec::new())
}

/// The same, with a script that runs at the end of the wheel's own.
fn wheel_with(more: Code) -> Arc<Mutex<Player>> {
    let window = format!("{CONVERSATION}.ConversationResponse.m_conversationResponse");
    let three = format!("{window}.m_threeChoice");
    let mut script: Code = Vec::new();
    script.extend(set("as.UI.Window", "Conversation", object()));
    script.extend(set(CONVERSATION, "ConversationResponse", object()));
    let class = format!("{CONVERSATION}.ConversationResponse");
    script.extend(set(&class, "m_conversationResponse", object()));
    script.extend(call(
        "_root",
        "createEmptyMovieClip",
        &[text("window"), real(70.0)],
    ));
    script.extend(call(
        "window",
        "createEmptyMovieClip",
        &[text("wheel"), real(1.0)],
    ));
    script.extend(call(
        "window",
        "attachMovie",
        &[text("signs"), text("mc_alignment"), real(2.0)],
    ));
    script.extend(set("window.wheel", "_x", real(500.0)));
    script.extend(set("window.wheel", "_y", real(600.0)));
    script.extend(call(
        "window.wheel",
        "createEmptyMovieClip",
        &[text("mc_background"), real(1.0)],
    ));
    script.extend(area("window.wheel.mc_background", 138.0, 124.0));
    script.extend(set(&window, "m_threeChoice", object()));
    script.extend(set(&three, "m_movieClip", at("window.wheel")));
    // Out of order, with the text beside each of them.
    for (number, depth, y) in [("Three", 4.0, 110.0), ("One", 2.0, 0.0), ("Two", 3.0, 55.0)] {
        let (clip, size) = (format!("mc_button{number}"), (300.0, 40.0));
        script.extend(button("window.wheel", &clip, depth, (100.0, y), size));
        // The lit piece, which SWTOR adds to the wheel, and the pressed one.
        let clip = format!("window.wheel.{clip}");
        script.extend(call(
            &clip,
            "createEmptyMovieClip",
            &[text("m_buttonMC"), real(1.0)],
        ));
        for (look, depth, blend) in [("lit", 1.0, "add"), ("pressed", 2.0, "normal")] {
            let looks = format!("{clip}.m_buttonMC");
            script.extend(call(
                &looks,
                "createEmptyMovieClip",
                &[text(look), real(depth)],
            ));
            let look = format!("{looks}.{look}");
            script.extend(area(&look, 40.0, 30.0));
            script.extend(set(&look, "blendMode", text(blend)));
        }
        let words = format!("text{number}");
        script.extend(field("window.wheel", &words, depth + 10.0, number));
        let (button, label) = (
            format!("m_choice{number}Button"),
            format!("m_choice{number}Text"),
        );
        script.extend(set(&three, &button, object()));
        script.extend(set(&three, &label, object()));
        let field = at(&format!("window.wheel.{words}"));
        script.extend(set(&format!("{three}.{label}"), "m_textField", field));
    }
    script.extend(more);
    deck_of(signs(), script)
}

#[test]
fn the_reply_wheel_is_found_by_its_class() {
    let player = wheel();
    let mut player = player.lock().unwrap();
    let mut wheel =
        |replies: usize| player.mutate_with_update_context(|context| find(context, replies));
    assert_eq!(wheel(2), None, "SWTOR has another one for two replies");
    let three = wheel(3).expect("the wheel");
    // The hollow is a little to the left of the middle of the picture (569, 662),
    // and above it.
    let ([x, y], radius) = three.round.expect("it is round");
    assert_eq!((x.round(), y.round(), radius.round()), (563.0, 659.0, 69.0));
    let tops: Vec<_> = three.buttons.iter().map(|b| b[1].round()).collect();
    assert_eq!(tops, [600.0, 655.0, 710.0]);
    let lines = player.mutate_with_update_context(|context| describe(context, 3));
    assert!(
        lines
            .iter()
            .any(|l| l.contains("clip mc_buttonOne") && l.contains("clicks")),
        "{lines:?}"
    );
    // SWTOR keeps the wheel and hides it while a list of replies is up.
    player.mutate_with_update_context(|context| {
        let clip = wheel_clip(context, 3).expect("the clip");
        clip.set_visible(context, false);
    });
    let hidden = player.mutate_with_update_context(|context| find(context, 3));
    assert_eq!(hidden, None);
}

const RED: Option<[f32; 3]> = Some([0.88, 0.16, 0.18]);
const BLUE: Option<[f32; 3]> = Some([0.15, 0.50, 0.95]);
const GOLD: [f32; 3] = [0.95, 0.81, 0.38];
/// The same gold as a letter has it.
const GOLD_LETTERS: Option<[u8; 3]> = Some([242, 207, 97]);

/// Puts the mouse on this reply or takes it off.
fn point_at(player: &Mutex<Player>, button: &str, on: bool) {
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(|context| {
            let on = crate::external::Value::Bool(on);
            assert!(set_avm1_path(context, button, "m_mouseOver", on));
        });
}

/// Dresses these replies, with or without gold words.
fn dress(player: &Mutex<Player>, pieces: &[Option<[f32; 3]>], words: bool) -> Dressed {
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(|context| dress_replies(context, pieces, words.then_some(GOLD)))
}

/// The colour that the letters of each of these fields have in place of SWTOR's.
fn letters(player: &Mutex<Player>, inside: &str, fields: &[&str]) -> Vec<Option<[u8; 3]>> {
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(|context| {
            let root = context.stage.root_clip().unwrap();
            let around = inside
                .split('.')
                .fold(root, |clip, name| child(clip, name).expect(name));
            fields
                .iter()
                .map(|name| {
                    let field = child(around, name).and_then(|field| field.as_edit_text());
                    let color = field.expect(name).letters_color()?;
                    Some([color.r, color.g, color.b])
                })
                .collect()
        })
}

#[test]
fn a_lit_piece_has_the_colour_of_its_reply() {
    let player = wheel();
    let looks = |name: &str| {
        player
            .lock()
            .unwrap()
            .mutate_with_update_context(|context| {
                let wheel = wheel_clip(context, 3).unwrap();
                let looks = child(child(wheel, name).unwrap(), "m_buttonMC").unwrap();
                ["lit", "pressed"].map(|look| {
                    let look = child(looks, look).unwrap();
                    (look.blend_mode(), look.base().color_transform())
                })
            })
    };
    // SWTOR adds its own light to the wheel. A reply without points keeps it.
    let own = (ExtendedBlendMode::Add, ColorTransform::IDENTITY);
    let pieces = [RED, BLUE, None];
    assert!(dress(&player, &pieces, false).changed);
    assert!(!dress(&player, &pieces, false).changed, "once is enough");
    for (name, color) in BUTTONS.iter().zip(pieces) {
        let [lit, pressed] = looks(name);
        assert_eq!(
            pressed,
            (ExtendedBlendMode::Normal, ColorTransform::IDENTITY)
        );
        let Some(color) = color else {
            assert_eq!(lit, own, "{name}");
            continue;
        };
        assert_eq!(lit.0, ExtendedBlendMode::HardLight);
        // A little brighter, because the wheel's own lines darken it.
        let wanted = color.map(|c| (c * 1.12 * 255.0).round().min(255.0) as i16);
        assert_eq!([lit.1.r_add, lit.1.g_add, lit.1.b_add], wanted);
    }
    // The next replies can use the same pieces.
    assert!(dress(&player, &[None; 3], false).changed);
    assert!(!dress(&player, &[None; 3], false).changed, "once is enough");
    assert!(BUTTONS.iter().all(|name| looks(name)[0] == own));
}

#[test]
fn the_words_of_the_reply_under_the_mouse_are_gold() {
    let player = wheel();
    let three = format!("{CONVERSATION}.ConversationResponse.m_conversationResponse.m_threeChoice");
    let fields = ["textOne", "textTwo", "textThree"];
    let now = || letters(&player, "window.wheel", &fields);
    let pieces = [RED, BLUE, None];
    dress(&player, &pieces, true);
    assert_eq!(now(), [None; 3], "the mouse is on none of them");
    point_at(&player, &format!("{three}.m_choiceTwoButton"), true);
    assert!(dress(&player, &pieces, true).changed);
    assert_eq!(now(), [None, GOLD_LETTERS, None]);
    assert!(!dress(&player, &pieces, true).changed, "once is enough");
    // The player switches the gold words off and on again.
    assert!(dress(&player, &pieces, false).changed);
    assert_eq!(now(), [None; 3]);
    dress(&player, &pieces, true);
    point_at(&player, &format!("{three}.m_choiceTwoButton"), false);
    point_at(&player, &format!("{three}.m_choiceOneButton"), true);
    assert!(dress(&player, &pieces, true).changed);
    assert_eq!(now(), [GOLD_LETTERS, None, None]);
}

/// The boxes that SWTOR lays over the pieces and their words. Each tells the
/// button of its reply when the mouse comes and goes.
fn hotspots() -> Code {
    let three = format!("{CONVERSATION}.ConversationResponse.m_conversationResponse.m_threeChoice");
    let mut script: Code = Vec::new();
    for (i, number) in NUMBERS.iter().enumerate() {
        let (name, depth) = (format!("mc_btn{}Hotspot", i + 1), 20.0 + i as f64);
        let (place, size) = ((100.0, 55.0 * i as f64), (300.0, 40.0));
        script.extend(button("window.wheel", &name, depth, place, size));
        let clip = format!("window.wheel.{name}");
        for (event, on) in [("onRollOver", true), ("onRollOut", false)] {
            let on = push(swf::avm1::types::Value::Bool(on));
            let tell = set(
                &format!("{three}.m_choice{number}Button"),
                "m_mouseOver",
                on,
            );
            script.extend(set(&clip, event, function(&[], &[tell])));
        }
        script.extend(set(&three, &format!("m_choice{number}Hotspot"), at(&clip)));
    }
    script
}

#[test]
fn a_wheel_that_comes_up_below_a_still_mouse_lights_its_reply() {
    let player = wheel_with(hotspots());
    let fields = ["textOne", "textTwo", "textThree"];
    let now = || letters(&player, "window.wheel", &fields);
    let show = |on: bool| {
        player
            .lock()
            .unwrap()
            .mutate_with_update_context(|context| {
                let clip = wheel_clip(context, 3).unwrap();
                clip.set_visible(context, on);
            });
    };
    let mouse = |x: f64, y: f64| {
        let event = crate::events::PlayerEvent::MouseMove { x, y };
        player.lock().unwrap().handle_event(event);
    };
    let dress = || dress(&player, &[RED, BLUE, None], true);
    // The gamepad puts the mouse on the second reply before the wheel is there.
    show(false);
    mouse(650.0, 675.0);
    assert!(!dress().missed, "there is no wheel yet");
    show(true);
    // The same place again is no move, so the movie does not look for it.
    mouse(650.0, 675.0);
    assert!(dress().missed);
    assert_eq!(now(), [None; 3]);
    player.lock().unwrap().look_below_mouse();
    let dressed = dress();
    assert_eq!((dressed.changed, dressed.missed), (true, false));
    assert_eq!(now(), [None, GOLD_LETTERS, None]);
    // A move tells the buttons by itself.
    mouse(650.0, 730.0);
    assert!(!dress().missed);
    assert_eq!(now(), [None, None, GOLD_LETTERS]);
    mouse(20.0, 20.0);
    assert!(!dress().missed, "the mouse is on none of them");
    assert_eq!(now(), [None; 3]);
}

#[test]
fn the_words_are_gold_in_a_list_of_replies_too() {
    let list = format!("{CONVERSATION}.ExpandedConversationResponses");
    let rows = format!("{list}.m_expandedConversationResponses.m_responses");
    let mut script: Code = Vec::new();
    script.extend(set("as.UI.Window", "Conversation", object()));
    script.extend(set(CONVERSATION, "ExpandedConversationResponses", object()));
    script.extend(set(&list, "m_expandedConversationResponses", object()));
    script.extend(set(
        &format!("{list}.m_expandedConversationResponses"),
        "m_responses",
        [
            push(swf::avm1::types::Value::Int(0)),
            vec![Action::InitArray],
        ]
        .concat(),
    ));
    script.extend(call(
        "_root",
        "createEmptyMovieClip",
        &[text("list"), real(70.0)],
    ));
    let fields = ["a", "b", "c", "d"];
    for (i, name) in fields.iter().enumerate() {
        let row = format!("{rows}.{i}");
        script.extend(field("list", name, 1.0 + i as f64, name));
        script.extend(set(&rows, &i.to_string(), object()));
        script.extend(set(&row, "m_txtbxLabel", object()));
        let field = at(&format!("list.{name}"));
        script.extend(set(&format!("{row}.m_txtbxLabel"), "m_textField", field));
    }
    let player = deck_with(script);
    point_at(&player, &format!("{rows}.3"), true);
    assert!(dress(&player, &[None, RED, None, BLUE], true).changed);
    let now = letters(&player, "list", &fields);
    assert_eq!(now, [None, None, None, GOLD_LETTERS]);
}

#[test]
fn the_sign_stands_in_the_middle_of_the_hollow() {
    let player = wheel();
    let dress = || dress(&player, &[RED, BLUE, None], false);
    dress();
    assert_eq!(dress(), Dressed::default(), "no sign");
    for (frame, sign) in [(2, SideSign::Light), (3, SideSign::Dark)] {
        player
            .lock()
            .unwrap()
            .mutate_with_update_context(|context| {
                let root = context.stage.root_clip().unwrap();
                let clip = child(child(root, "window").unwrap(), "mc_alignment").unwrap();
                clip.as_movie_clip().unwrap().goto_frame(
                    context,
                    GotoInfo {
                        frame,
                        stop_or_play: StopOrPlay::Stop,
                    },
                );
            });
        let dressed = dress();
        assert!(dressed.changed);
        assert_eq!(dressed.sign, Some(sign));
        let again = dress();
        assert_eq!((again.changed, again.sign), (false, Some(sign)));
        let [left, top, right, bottom] =
            player
                .lock()
                .unwrap()
                .mutate_with_update_context(|context| {
                    let root = context.stage.root_clip().unwrap();
                    let clip = child(child(root, "window").unwrap(), "mc_alignment").unwrap();
                    let parts = clip.as_container().unwrap();
                    // The sheet below the sign is larger and does not count.
                    let sign = parts.iter_render_list().last().unwrap();
                    edges(sign, Matrix::IDENTITY)
                });
        let (x, y) = ((left + right) / 2.0, (top + bottom) / 2.0);
        let hollow = (500.0 + HOLLOW[0] * 138.0, 600.0 + HOLLOW[1] * 124.0);
        assert!((x - hollow.0).hypot(y - hollow.1) < 0.1, "{x}, {y}");
    }
}
