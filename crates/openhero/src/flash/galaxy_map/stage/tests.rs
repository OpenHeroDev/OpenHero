use bevy::math::Affine2;
use swf::{PlaceObject, Tag};

use super::super::movie::testing::*;
use super::super::types::{Blend, DrawOp};
use super::*;

fn stage(tags: &[Tag]) -> Stage {
    Stage::new(library(tags), 7)
}

/// Put the exported clip `a` of the test movie on the root.
fn with_a(stage: &mut Stage) -> ClipId {
    let symbol = stage.shared.library.symbol("test", "a").unwrap();
    let root = stage.root();
    stage.attach(root, &symbol, "a")
}

/// A stage whose clip `a` has these tags. The shapes 1 to 3 are blocks of 10
/// pixels.
fn clip(tags: Vec<Tag<'static>>) -> (Stage, ClipId) {
    let mut stage = stage(&[unit(1), unit(2), unit(3), sprite(10, tags), export(10, "a")]);
    let a = with_a(&mut stage);
    (stage, a)
}

fn moved_to(depth: u16, x: f64) -> Tag<'static> {
    tag(PlaceObject {
        matrix: at(x, 0.0),
        ..change(depth)
    })
}

fn ops(stage: &mut Stage) -> Vec<DrawOp> {
    stage.draw(&Fonts::blocks()).ops
}

fn x_of(stage: &Stage, a: ClipId, name: &str) -> f32 {
    stage.position(stage.find(a, name).unwrap()).x
}

fn close(a: Vec2, b: Vec2) -> bool {
    a.abs_diff_eq(b, 1e-2)
}

fn number(frame: u16) -> Frame<'static> {
    Frame::Number(frame)
}

#[test]
fn a_clip_plays_and_starts_again_after_its_last_frame() {
    let (mut stage, a) = clip(vec![
        tag(named(1, 1, "box")),
        Tag::ShowFrame,
        moved_to(1, 20.0),
        Tag::ShowFrame,
        moved_to(1, 40.0),
        Tag::ShowFrame,
    ]);
    let block = stage.find(a, "box").unwrap();
    let mut seen = vec![x_of(&stage, a, "box")];
    for _ in 0..4 {
        stage.tick();
        seen.push(x_of(&stage, a, "box"));
    }
    assert_eq!(seen, [0.0, 20.0, 40.0, 0.0, 20.0]);
    // It is the same clip all the time.
    assert!(stage.exists(block));
    stage.stop(a);
    stage.tick();
    assert_eq!(x_of(&stage, a, "box"), 20.0);
    stage.play(a);
    stage.tick();
    assert_eq!(x_of(&stage, a, "box"), 40.0);
}

#[test]
fn a_goto_finds_frames_by_label_and_number() {
    let (mut stage, a) = clip(vec![
        tag(named(1, 1, "box")),
        Tag::ShowFrame,
        label("There"),
        moved_to(1, 20.0),
        Tag::ShowFrame,
        moved_to(1, 40.0),
        Tag::ShowFrame,
    ]);
    stage.goto_and_stop(a, Frame::Label("there"));
    stage.tick();
    assert_eq!(x_of(&stage, a, "box"), 20.0);
    stage.goto_and_stop(a, number(1));
    assert_eq!(x_of(&stage, a, "box"), 0.0);
    stage.goto_and_stop(a, Frame::Label("nowhere"));
    assert_eq!(x_of(&stage, a, "box"), 0.0);
    // A number past the end shows the last frame.
    stage.goto_and_stop(a, number(99));
    assert_eq!(x_of(&stage, a, "box"), 40.0);
    stage.goto_and_play(a, number(2));
    stage.tick();
    assert_eq!(x_of(&stage, a, "box"), 40.0);
}

#[test]
fn a_clip_lives_as_long_as_the_timeline_keeps_it() {
    let (mut stage, a) = clip(vec![
        tag(named(1, 1, "first")),
        Tag::ShowFrame,
        tag(named(2, 2, "second")),
        Tag::ShowFrame,
        remove(1),
        remove(2),
        tag(named(2, 2, "second")),
        Tag::ShowFrame,
    ]);
    stage.stop(a);
    let first = stage.find(a, "first").unwrap();
    stage.goto_and_stop(a, number(2));
    let second = stage.find(a, "second").unwrap();
    assert_eq!(stage.find(a, "first"), Some(first));
    // The third frame places the second clip again, so it is a new one.
    stage.goto_and_stop(a, number(3));
    assert!(!stage.exists(first) && !stage.exists(second));
    assert!(stage.find(a, "second").is_some());
    stage.goto_and_stop(a, number(1));
    assert!(stage.find(a, "second").is_none());
    assert_ne!(stage.find(a, "first"), Some(first));
}

#[test]
fn attached_clips_stay_through_every_frame() {
    let (mut stage, a) = clip(vec![
        tag(place(1, 1)),
        Tag::ShowFrame,
        remove(1),
        tag(place(5, 1)),
        Tag::ShowFrame,
    ]);
    let holder = stage.attach_empty(a, "mine");
    let above = stage.attach_empty(a, "above");
    stage.tick();
    stage.tick();
    assert_eq!(stage.find(a, "mine"), Some(holder));
    assert_eq!(stage.find(holder, "_parent"), Some(a));
    stage.remove(holder);
    assert!(!stage.exists(holder) && stage.exists(above));
    // A place that is used again has another id.
    let other = stage.attach_empty(a, "other");
    assert_ne!(other, holder);
    assert!(!stage.exists(holder));
    // Calls on a clip that is gone do nothing.
    stage.set_alpha(holder, 10.0);
    let lost = stage.attach_empty(holder, "lost");
    assert!(!stage.exists(lost));
}

#[test]
fn a_child_without_a_name_is_found_by_its_depth() {
    let (mut stage, a) = clip(vec![
        tag(place(1, 1)),
        tag(named(4, 2, "box")),
        Tag::ShowFrame,
        remove(1),
        Tag::ShowFrame,
    ]);
    // A clip from code has no depth on the timeline.
    stage.attach_empty(a, "mine");
    let child = stage.child_at_depth(a, 1).unwrap();
    assert!(close(stage.size(child), Vec2::splat(10.0)));
    assert_eq!(stage.child_at_depth(a, 4), stage.find(a, "box"));
    assert_eq!(stage.child_at_depth(a, 0), None);
    stage.goto_and_stop(a, number(2));
    assert_eq!(stage.child_at_depth(a, 1), None);
    assert!(stage.child_at_depth(a, 4).is_some());
}

#[test]
fn code_takes_a_clip_off_the_timeline() {
    let (mut stage, a) = clip(vec![
        tag(named(1, 1, "box")),
        tag(named(2, 1, "free")),
        Tag::ShowFrame,
        moved_to(1, 20.0),
        moved_to(2, 20.0),
        Tag::ShowFrame,
    ]);
    let block = stage.find(a, "box").unwrap();
    stage.set_alpha(block, 50.0);
    // Hiding a clip does not stop the timeline from moving it.
    let free = stage.find(a, "free").unwrap();
    stage.set_visible(free, false);
    stage.tick();
    assert_eq!(x_of(&stage, a, "box"), 0.0);
    assert_eq!(x_of(&stage, a, "free"), 20.0);
    assert!((stage.alpha(block) - 50.0).abs() < 1e-4);
}

#[test]
fn a_script_stops_its_clip_and_runs_within_the_goto() {
    let (mut stage, a) = clip(vec![
        tag(named(1, 1, "box")),
        code::script(&[code::STOP]),
        Tag::ShowFrame,
        moved_to(1, 20.0),
        code::script(&[&code::goto(3)]),
        Tag::ShowFrame,
        moved_to(1, 40.0),
        Tag::ShowFrame,
        moved_to(1, 60.0),
        Tag::ShowFrame,
        moved_to(1, 80.0),
        label("loop"),
        Tag::ShowFrame,
        // The label's frame has no script, so the clip goes on from it.
        code::script(&[&code::goto_label("loop"), code::PLAY]),
        Tag::ShowFrame,
    ]);
    stage.tick();
    assert_eq!(x_of(&stage, a, "box"), 0.0);
    stage.goto_and_play(a, number(2));
    assert_eq!(x_of(&stage, a, "box"), 60.0);
    stage.goto_and_play(a, number(6));
    assert_eq!(x_of(&stage, a, "box"), 80.0);
    for _ in 0..5 {
        stage.tick();
        assert_eq!(x_of(&stage, a, "box"), 80.0);
    }
}

#[test]
fn scripts_that_chase_each_other_come_to_an_end() {
    let (mut stage, a) = clip(vec![
        tag(place(1, 1)),
        Tag::ShowFrame,
        code::script(&[&code::goto(2)]),
        Tag::ShowFrame,
        code::script(&[&code::goto(1)]),
        Tag::ShowFrame,
    ]);
    stage.goto_and_stop(a, number(2));
    assert!(stage.exists(a));
}

#[test]
fn a_script_picks_a_random_frame() {
    let tags = || {
        let mut tags = vec![
            tag(named(1, 1, "box")),
            code::script(&[
                &code::number(3),
                code::RANDOM,
                &code::number(2),
                code::ADD,
                code::GOTO_VALUE,
            ]),
            Tag::ShowFrame,
        ];
        for x in [20.0, 40.0, 60.0, 80.0] {
            tags.extend([moved_to(1, x), Tag::ShowFrame]);
        }
        tags
    };
    let run = |seed| {
        let library = library(&[unit(1), sprite(10, tags()), export(10, "a")]);
        let mut stage = Stage::new(library, seed);
        (0..40)
            .map(|_| {
                let a = with_a(&mut stage);
                x_of(&stage, a, "box")
            })
            .collect::<Vec<f32>>()
    };
    let first = run(1);
    for x in [20.0, 40.0, 60.0] {
        assert!(first.contains(&x), "{first:?}");
    }
    assert!(first.iter().all(|x| [20.0, 40.0, 60.0].contains(x)));
    assert_eq!(first, run(1));
    assert_ne!(first, run(2));
}

#[test]
fn a_script_changes_a_named_clip() {
    let (stage, a) = clip(vec![
        tag(named(1, 1, "square")),
        code::script(&[
            &code::text("square"),
            code::GET,
            &code::text("_xscale"),
            &code::number(4),
            &code::number(50),
            code::MULTIPLY,
            code::SET_MEMBER,
            &code::text("square"),
            code::GET,
            &code::text("_yscale"),
            &code::text("square"),
            code::GET,
            &code::text("_xscale"),
            code::GET_MEMBER,
            code::SET_MEMBER,
            // This calls square.stop() and then lets its result lie.
            &code::number(0),
            &code::text("square"),
            code::GET,
            &code::text("stop"),
            code::CALL_METHOD,
            code::STOP,
        ]),
        Tag::ShowFrame,
    ]);
    let square = stage.find(a, "square").unwrap();
    assert!(close(stage.scale(square), Vec2::splat(200.0)));
    assert!(close(stage.size(square), Vec2::splat(20.0)));
}

#[test]
fn a_clip_can_start_at_a_frame() {
    let start = |image: &str| {
        let code = code::bytes(&[
            &code::text("image"),
            &code::text(image),
            code::SET,
            &code::text("path"),
            &code::text("gotoAndStop"),
            code::SET,
        ]);
        let events = swf::ClipEventFlag::CONSTRUCT;
        let mut stage = stage(&[
            unit(1),
            sprite(
                5,
                vec![
                    tag(named(1, 1, "box")),
                    Tag::ShowFrame,
                    label("icon"),
                    moved_to(1, 20.0),
                    Tag::ShowFrame,
                    moved_to(1, 40.0),
                    Tag::ShowFrame,
                ],
            ),
            sprite(
                10,
                vec![
                    tag(PlaceObject {
                        clip_actions: Some(swf::ClipActions {
                            all_event_flags: events,
                            records: vec![swf::ClipAction {
                                events,
                                key_code: None,
                                action_data: code,
                            }],
                        }),
                        ..named(1, 5, "icon")
                    }),
                    Tag::ShowFrame,
                ],
            ),
            export(10, "a"),
        ]);
        let a = with_a(&mut stage);
        stage.tick();
        stage.tick();
        x_of(&stage, a, "icon.box")
    };
    assert_eq!(start("icon"), 20.0);
    // Without a frame's name the clip plays as usual.
    assert_eq!(start(""), 40.0);
    assert_eq!(start("unknown"), 40.0);
}

#[test]
fn colour_changes_multiply_on_the_way_to_a_shape() {
    let half = swf::ColorTransform {
        a_multiply: swf::Fixed8::from_f32(0.5),
        r_add: 51,
        ..swf::ColorTransform::IDENTITY
    };
    let (mut stage, a) = clip(vec![
        tag(PlaceObject {
            color_transform: Some(half),
            ..place(1, 1)
        }),
        Tag::ShowFrame,
    ]);
    stage.set_alpha(a, 50.0);
    let ops = ops(&mut stage);
    let [DrawOp::Shape { colour, .. }] = &ops[..] else {
        panic!("{ops:?}");
    };
    assert!((colour.mul[3] - 0.25).abs() < 1e-5);
    assert!((colour.add[0] - 0.2).abs() < 1e-5);
}

#[test]
fn hidden_and_clear_clips_are_not_drawn() {
    let (mut stage, a) = clip(vec![tag(place(1, 1)), Tag::ShowFrame]);
    assert_eq!(ops(&mut stage).len(), 1);
    stage.set_alpha(a, 0.0);
    assert!(ops(&mut stage).is_empty());
    stage.set_alpha(a, 100.0);
    stage.set_visible(a, false);
    assert!(ops(&mut stage).is_empty());
}

#[test]
fn only_a_blend_mode_over_several_shapes_needs_a_layer() {
    let blended = |inner: Vec<Tag<'static>>| {
        let mut stage = stage(&[
            unit(1),
            sprite(5, inner),
            sprite(
                10,
                vec![
                    tag(PlaceObject {
                        blend_mode: Some(swf::BlendMode::Add),
                        ..place(1, 5)
                    }),
                    Tag::ShowFrame,
                ],
            ),
            export(10, "a"),
        ]);
        with_a(&mut stage);
        ops(&mut stage)
    };
    let one = blended(vec![tag(place(1, 1)), Tag::ShowFrame]);
    assert!(
        matches!(
            one[..],
            [DrawOp::Shape {
                blend: Blend::Add,
                ..
            }]
        ),
        "{one:?}"
    );
    let two = blended(vec![tag(place(1, 1)), tag(place(2, 1)), Tag::ShowFrame]);
    assert!(
        matches!(
            two[..],
            [
                DrawOp::BeginLayer { .. },
                DrawOp::Shape {
                    blend: Blend::Normal,
                    ..
                },
                DrawOp::Shape { .. },
                DrawOp::EndLayer {
                    blend: Blend::Add,
                    ..
                }
            ]
        ),
        "{two:?}"
    );
}

#[test]
fn a_filter_gets_a_layer_with_room_around_it() {
    let blur = swf::Filter::BlurFilter(Box::new(swf::BlurFilter {
        blur_x: swf::Fixed16::from_f32(8.0),
        blur_y: swf::Fixed16::from_f32(8.0),
        flags: swf::BlurFilterFlags::from_passes(1),
    }));
    let (mut stage, a) = clip(vec![
        tag(PlaceObject {
            filters: Some(vec![blur]),
            ..place(1, 1)
        }),
        Tag::ShowFrame,
    ]);
    // The filter grows with the window.
    stage.set_scale(a, Vec2::splat(200.0));
    let ops = ops(&mut stage);
    let [
        DrawOp::BeginLayer { area },
        DrawOp::Shape { .. },
        DrawOp::EndLayer { filters, scale, .. },
    ] = &ops[..]
    else {
        panic!("{ops:?}");
    };
    assert_eq!(filters.len(), 1);
    assert!(close(*scale, Vec2::splat(2.0)));
    assert!(area.min.x <= -8.0 && area.max.x >= 28.0, "{area:?}");
}

fn masked() -> (Stage, ClipId) {
    clip(vec![
        tag(PlaceObject {
            clip_depth: Some(2),
            ..named(1, 1, "mask")
        }),
        tag(PlaceObject {
            matrix: at(5.0, 0.0),
            ..named(2, 2, "cut")
        }),
        tag(PlaceObject {
            matrix: at(30.0, 0.0),
            ..named(3, 3, "free")
        }),
        Tag::ShowFrame,
    ])
}

#[test]
fn a_mask_cuts_the_clips_up_to_its_depth() {
    let (mut stage, _) = masked();
    let ops = ops(&mut stage);
    assert!(
        matches!(
            ops[..],
            [
                DrawOp::BeginMask,
                DrawOp::Shape { .. },
                DrawOp::UseMask,
                DrawOp::Shape { .. },
                DrawOp::EndMask,
                DrawOp::Shape { .. },
            ]
        ),
        "{ops:?}"
    );
}

#[test]
fn the_mouse_meets_a_masked_clip_only_inside_the_mask() {
    let (stage, a) = masked();
    let cut = stage.find(a, "cut").unwrap();
    let mask = stage.find(a, "mask").unwrap();
    let targets = [cut, mask];
    assert_eq!(stage.hit(Vec2::new(7.0, 5.0), &targets), Some(cut));
    assert_eq!(stage.hit(Vec2::new(12.0, 5.0), &targets), None);
    // A mask does not take the mouse itself.
    assert_eq!(stage.hit(Vec2::new(2.0, 5.0), &targets), None);
}

#[test]
fn the_mouse_meets_the_real_shape_of_the_topmost_target() {
    let triangle = shape(
        4,
        rect(0.0, 0.0, 10.0, 10.0),
        vec![swf::FillStyle::Color(CLEAR)],
        vec![],
        outline(&[(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)], 1, 0),
    );
    let mut stage = stage(&[
        unit(1),
        triangle,
        sprite(
            10,
            vec![
                tag(named(1, 1, "below")),
                tag(named(2, 4, "above")),
                Tag::ShowFrame,
            ],
        ),
        export(10, "a"),
    ]);
    let a = with_a(&mut stage);
    stage.set_scale(a, Vec2::splat(200.0));
    let below = stage.find(a, "below").unwrap();
    let above = stage.find(a, "above").unwrap();
    let corner = Vec2::new(4.0, 4.0);
    let far = Vec2::new(16.0, 16.0);
    // The triangle is fully clear and takes the mouse all the same.
    assert_eq!(stage.hit(corner, &[below, above]), Some(above));
    assert_eq!(stage.hit(far, &[below, above]), Some(below));
    // What is no target lets the mouse through.
    assert_eq!(stage.hit(corner, &[below]), Some(below));
    // The clip around both takes what its own targets leave.
    assert_eq!(stage.hit(far, &[a, above]), Some(a));
    stage.set_hit_test_disabled(above, true);
    assert_eq!(stage.hit(corner, &[below, above]), Some(below));
    stage.set_visible(below, false);
    assert_eq!(stage.hit(corner, &[below, above]), None);
    assert_eq!(stage.hit(Vec2::new(50.0, 50.0), &[a]), None);
}

#[test]
fn a_width_changes_the_scale_along_its_own_side() {
    let (mut stage, a) = clip(vec![tag(named(1, 1, "box")), Tag::ShowFrame]);
    stage.set_size(a, Vec2::new(30.0, 5.0));
    assert!(close(stage.scale(a), Vec2::new(300.0, 50.0)));
    assert!(close(stage.size(a), Vec2::new(30.0, 5.0)));
    // A scale of 0 can be undone.
    stage.set_size(a, Vec2::ZERO);
    assert!(close(stage.size(a), Vec2::ZERO));
    stage.set_size(a, Vec2::splat(20.0));
    assert!(close(stage.scale(a), Vec2::splat(200.0)));
}

#[test]
fn the_size_of_a_turned_clip_is_the_box_around_it() {
    let (sin, cos) = 45f32.to_radians().sin_cos();
    let (mut stage, a) = clip(vec![
        tag(PlaceObject {
            matrix: matrix([cos, sin, -sin, cos], 0.0, 0.0),
            ..named(1, 1, "box")
        }),
        Tag::ShowFrame,
    ]);
    let block = stage.find(a, "box").unwrap();
    let side = 200f32.sqrt();
    assert!(close(stage.size(block), Vec2::splat(side)));
    assert!(close(stage.size(a), Vec2::splat(side)));
    // The scale is the length of the axes, and setting it keeps the turn.
    assert!(close(stage.scale(block), Vec2::splat(100.0)));
    stage.set_scale(block, Vec2::splat(200.0));
    assert!(close(stage.size(block), Vec2::splat(side * 2.0)));
}

#[test]
fn points_go_to_the_window_and_back() {
    let (mut stage, a) = clip(vec![tag(named(1, 1, "box")), Tag::ShowFrame]);
    let block = stage.find(a, "box").unwrap();
    stage.set_position(a, Vec2::new(100.0, 50.0));
    stage.set_scale(a, Vec2::splat(200.0));
    stage.set_position(block, Vec2::new(5.0, 0.0));
    let there = stage.to_stage(block, Vec2::ONE);
    assert!(close(there, Vec2::new(112.0, 52.0)));
    assert!(close(stage.from_stage(block, there), Vec2::ONE));
    let bounds = stage.bounds(block, stage.root()).unwrap();
    assert!(close(bounds.min, Vec2::new(110.0, 50.0)));
    assert!(close(bounds.max, Vec2::new(130.0, 70.0)));
    let inside = stage.bounds(block, a).unwrap();
    assert!(close(inside.size(), Vec2::splat(10.0)));
}

#[test]
fn sizes_follow_the_clips_inside() {
    let (mut stage, a) = clip(vec![
        tag(named(1, 1, "box")),
        Tag::ShowFrame,
        moved_to(1, 20.0),
        tag(place(2, 1)),
        Tag::ShowFrame,
    ]);
    assert!(close(stage.size(a), Vec2::splat(10.0)));
    stage.goto_and_stop(a, number(2));
    assert!(close(stage.size(a), Vec2::new(30.0, 10.0)));
    let block = stage.find(a, "box").unwrap();
    stage.set_position(block, Vec2::new(0.0, 20.0));
    assert!(close(stage.size(a), Vec2::new(10.0, 30.0)));
}

#[test]
fn corners_keep_their_size_in_a_stretched_clip() {
    let mut stage = stage(&[
        unit(1),
        sprite(10, vec![tag(place(1, 1)), Tag::ShowFrame]),
        Tag::DefineScalingGrid {
            id: 10,
            splitter_rect: rect(2.0, 3.0, 8.0, 9.0),
        },
        export(10, "a"),
    ]);
    let a = with_a(&mut stage);
    assert_eq!(ops(&mut stage).len(), 1);
    stage.set_size(a, Vec2::new(50.0, 10.0));
    let library = stage.shared.library.clone();
    let areas: Vec<Rect> = ops(&mut stage)
        .iter()
        .map(|op| match op {
            DrawOp::Shape { shape, at, .. } => world::moved(*at, library.mesh(*shape).bounds),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(areas.len(), 9);
    assert!(close(areas[0].min, Vec2::ZERO));
    assert!(close(areas[0].max, Vec2::new(2.0, 3.0)));
    assert!(close(areas[4].min, Vec2::new(2.0, 3.0)));
    assert!(close(areas[4].max, Vec2::new(48.0, 9.0)));
    assert!(close(areas[8].max, Vec2::new(50.0, 10.0)));
    assert_eq!(stage.hit(Vec2::new(49.0, 5.0), &[a]), Some(a));
}

#[test]
fn a_clip_smaller_than_its_corners_presses_them_together() {
    let bend = world::Bend::new(0.0, 10.0, [2.0, 8.0], 0.2).unwrap();
    let place = |cell: usize, at: f32| (bend.cells[cell].0 * at + bend.cells[cell].1) * 0.2;
    assert!((place(0, 2.0) - 1.0).abs() < 1e-4);
    assert!((place(2, 8.0) - 1.0).abs() < 1e-4);
    assert!((place(2, 10.0) - 2.0).abs() < 1e-4);
}

/// A clip with a text field of 100 by 20 pixels.
fn with_field() -> (Stage, ClipId, ClipId) {
    let field = swf::EditText::new()
        .with_id(1)
        .with_bounds(rect(-2.0, -2.0, 98.0, 18.0))
        .with_color(Some(RED))
        .with_initial_text(Some(swf::SwfStr::from_utf8_str("abc")));
    let mut stage = stage(&[
        Tag::DefineEditText(Box::new(field)),
        sprite(10, vec![tag(named(1, 1, "field")), Tag::ShowFrame]),
        export(10, "a"),
    ]);
    stage.set_fonts(Arc::new(Fonts::blocks()));
    let a = with_a(&mut stage);
    let field = stage.find(a, "field").unwrap();
    (stage, a, field)
}

#[test]
fn a_text_field_keeps_the_movies_look() {
    let (mut stage, a, field) = with_field();
    let look = stage.field_look(field);
    assert_eq!((look.width, look.height), (100.0, 20.0));
    assert_eq!(look.colour, [255, 0, 0, 255]);
    // The field stands where the corner of its box is.
    assert!(close(stage.position(field), Vec2::splat(-2.0)));
    let before = stage.text_size(field);
    assert!(before.x > 0.0);
    let mut wide = look.clone();
    wide.size *= 2.0;
    // The clip around a field passes the text on to it.
    stage.set_field(
        a,
        TextContent {
            look: wide,
            html: false,
            text: "abcdef".into(),
        },
    );
    assert!(stage.text_size(field).x > before.x * 2.0);
    assert_eq!(stage.field_look(field), look);
    stage.set_size(field, Vec2::new(50.0, 30.0));
    assert!(close(stage.size(field), Vec2::new(50.0, 30.0)));
    assert!(close(stage.scale(field), Vec2::splat(100.0)));
}

#[test]
fn a_text_is_drawn_once_for_each_scale() {
    let (mut stage, a, field) = with_field();
    stage.set_position(field, Vec2::ZERO);
    let pixels = |stage: &mut Stage| match &ops(stage)[..] {
        [DrawOp::Pixels { pixels, .. }] => pixels.clone(),
        other => panic!("{other:?}"),
    };
    let first = pixels(&mut stage);
    stage.set_position(a, Vec2::new(5.0, 5.0));
    assert!(Arc::ptr_eq(&first, &pixels(&mut stage)));
    // A small step keeps the letters for the moment. They are drawn again when
    // the scale rests.
    stage.set_scale(a, Vec2::splat(105.0));
    assert!(Arc::ptr_eq(&first, &pixels(&mut stage)));
    let rested = pixels(&mut stage);
    assert!(!Arc::ptr_eq(&first, &rested));
    assert!(Arc::ptr_eq(&rested, &pixels(&mut stage)));
    stage.set_scale(a, Vec2::splat(200.0));
    assert!(!Arc::ptr_eq(&rested, &pixels(&mut stage)));
}

#[test]
fn a_text_scrolls_as_far_as_it_has_lines() {
    let (mut stage, _, field) = with_field();
    assert_eq!(stage.text_scroll_max(field), 0);
    let look = TextLook {
        multiline: true,
        wrap: true,
        ..stage.field_look(field)
    };
    stage.set_field(
        field,
        TextContent {
            look,
            html: true,
            text: "a<br>b<br>c<br>d".into(),
        },
    );
    let last = stage.text_scroll_max(field);
    assert!(last > 0);
    let before = stage.draw(&Fonts::blocks()).revision;
    stage.set_text_scroll(field, 99);
    assert!(stage.draw(&Fonts::blocks()).revision > before);
}

#[test]
fn the_list_changes_its_number_only_when_something_changes() {
    let (mut stage, a) = clip(vec![tag(place(1, 1)), Tag::ShowFrame]);
    let fonts = Fonts::blocks();
    let first = stage.draw(&fonts).revision;
    stage.tick();
    stage.set_visible(a, true);
    assert_eq!(stage.draw(&fonts).revision, first);
    stage.set_position(a, Vec2::ONE);
    assert_ne!(stage.draw(&fonts).revision, first);
}

#[test]
fn parts_outside_the_window_are_left_out() {
    let (mut stage, a) = clip(vec![tag(place(1, 1)), Tag::ShowFrame]);
    stage.set_view(Vec2::splat(100.0));
    assert_eq!(ops(&mut stage).len(), 1);
    stage.set_position(a, Vec2::new(200.0, 0.0));
    assert!(ops(&mut stage).is_empty());
}

#[test]
fn a_picture_fills_the_size_it_gets() {
    let mut stage = stage(&[]);
    let root = stage.root();
    let pixels = Arc::new(Pixels {
        key: 1,
        width: 1,
        height: 1,
        rgba: vec![255; 4],
    });
    let size = Vec2::new(30.0, 20.0);
    let clip = stage.attach_pixels(root, "picture", pixels, size);
    assert!(close(stage.size(clip), size));
    stage.set_position(clip, Vec2::ONE);
    let ops = ops(&mut stage);
    let [DrawOp::Pixels { at, .. }] = &ops[..] else {
        panic!("{ops:?}");
    };
    let expected = Affine2::from_scale_angle_translation(size, 0.0, Vec2::ONE);
    assert!(at.abs_diff_eq(expected, 1e-4));
    assert_eq!(stage.hit(Vec2::new(29.0, 19.0), &[clip]), Some(clip));
}

// The tests below read the installed game.

fn live(movies: &[&str]) -> Option<(Arc<Library>, Arc<Fonts>)> {
    let Some(dir) = tor_vfs::Install::find() else {
        eprintln!("skipped: no game is installed");
        return None;
    };
    let install = tor_vfs::Install::open(&dir).unwrap();
    let game = flash_hud::GameData::new(install);
    let library = Library::load(&|name| game.movie(name), movies);
    let fonts = Fonts::read(&game.font_library_arc().unwrap()).unwrap();
    Some((Arc::new(library), Arc::new(fonts)))
}

fn show(library: &Arc<Library>, fonts: &Arc<Fonts>, movie: &str) -> Stage {
    let mut stage = Stage::new(library.clone(), 1);
    stage.set_fonts(fonts.clone());
    let root = stage.root();
    let main = library.root(movie).unwrap();
    stage.attach(root, &main, "main");
    stage
}

fn need(stage: &Stage, from: ClipId, path: &str) -> ClipId {
    stage
        .find(from, path)
        .unwrap_or_else(|| panic!("there is no {path}"))
}

/// Check that the list has every layer and mask closed, and that every shape
/// has its triangles and pictures.
fn check(library: &Library, ops: &[DrawOp]) {
    let (mut layers, mut masks) = (0, 0);
    for op in ops {
        match op {
            // The map never cuts.
            DrawOp::BeginCut { .. } | DrawOp::EndCut => unreachable!(),
            DrawOp::BeginLayer { .. } => layers += 1,
            DrawOp::EndLayer { .. } => layers -= 1,
            DrawOp::BeginMask => masks += 1,
            DrawOp::EndMask => masks -= 1,
            DrawOp::Shape { shape, at, .. } => {
                assert!(at.is_finite());
                assert!(!library.mesh(*shape).draws.is_empty());
            }
            DrawOp::Pixels { at, .. } => assert!(at.is_finite()),
            DrawOp::UseMask => {}
        }
        assert!(layers >= 0 && masks >= 0);
    }
    assert_eq!((layers, masks), (0, 0));
}

#[test]
fn the_galaxy_view_has_its_clips() {
    let Some((library, fonts)) = live(&["bwaui_galaxymap"]) else {
        return;
    };
    assert!(library.left_out().is_empty(), "{:#?}", library.left_out());
    let mut stage = show(&library, &fonts, "bwaui_galaxymap");
    let window = need(&stage, stage.root(), "main.GalaxyMapWindow");
    for name in [
        "mc_bgMC",
        "mc_mouseWheelMC",
        "mc_overlayFX",
        "mc_btnWorldMap",
        "mc_btnPlayerShip",
        "btnExit",
        "btnBack",
        "mc_combatFlashMC",
    ] {
        need(&stage, window, name);
    }
    // The ship button's icon has no name.
    let ship = need(&stage, window, "mc_btnPlayerShip");
    assert!(stage.child_at_depth(ship, 1).is_some());
    let map = need(&stage, window, "mc_galaxymap.mc_mapMC");
    need(&stage, map, "mc_mousePanMC");
    let regions = need(&stage, map, "mc_regionsMC");
    for name in [
        "mc_regionDistantOuterRim",
        "mc_regionWildSpace",
        "mc_regionCorewardWorlds",
        "mc_regionUnknownRegions",
        "mc_regionSeatOfTheEmpire",
        "mc_regionHuttSpace",
    ] {
        let region = need(&stage, regions, name);
        need(&stage, region, "m_hotspot");
        need(&stage, region, "m_buttonMC");
    }
    let icons = need(&stage, map, "mc_iconsContainerMC");
    for number in 0..80 {
        need(&stage, icons, &format!("mc_btnLoc{number}"));
    }
    for name in [
        "lzIconButton",
        "locationButton",
        "eventItemRenderer",
        "TextArea",
        "cntCodex",
        "cntEvents",
        "locationDisplayHUDOverlay",
    ] {
        let found = library.symbol("bwaui_galaxymap_shared", name);
        assert!(found.is_some(), "there is no {name}");
    }
    assert!(library.symbol("bwaui_tooltip", "tooltipObject").is_some());

    for _ in 0..120 {
        stage.tick();
        let list = stage.draw(&fonts);
        assert!(!list.ops.is_empty());
        check(&library, &list.ops);
    }
    let clips = stage.world.clips.iter().filter(|clip| clip.alive).count();
    assert!((3000..8000).contains(&clips), "{clips} clips");
}

#[test]
fn the_close_view_has_its_clips() {
    let movies = ["bwaui_gmpoi_test", "bwaui_gmpoi_test2"];
    let Some((library, fonts)) = live(&movies) else {
        return;
    };
    assert!(library.left_out().is_empty(), "{:#?}", library.left_out());
    let parts: [&[&str]; 2] = [
        &[
            "mc_bgMC",
            "mc_locContainerMC.mc_lzAndImageContainerMC.mc_imageContainerMC",
            "mc_locContainerMC.mc_lzAndImageContainerMC.mc_lzIconContainerMC",
            "mc_locContainerMC.mc_locHUD.mc_btnTravel",
        ],
        &[
            "mc_bgMC",
            "mc_locContainerMC.mc_imageContainerMC",
            "mc_locContainerMC.mc_lzIconContainerMC",
            "mc_locContainerMC.mc_btnTravel",
        ],
    ];
    for (movie, paths) in movies.iter().zip(parts) {
        let mut stage = show(&library, &fonts, movie);
        let base = need(&stage, stage.root(), "main.LocationDisplayBase");
        for path in paths {
            need(&stage, base, path);
        }
        for _ in 0..120 {
            stage.tick();
            check(&library, &stage.draw(&fonts).ops);
        }
    }
}

/// Every exported clip plays through without a missing label or a damaged
/// list.
#[test]
fn every_clip_of_the_game_plays() {
    let Some((library, fonts)) = live(&["bwaui_galaxymap", "bwaui_gmpoi_test"]) else {
        return;
    };
    for movie in [
        "bwaui_galaxymap",
        "bwaui_galaxymap_shared",
        "bwaui_gmpoi_test",
    ] {
        for name in library.names(movie) {
            let mut stage = Stage::new(library.clone(), 3);
            let root = stage.root();
            let symbol = library.symbol(movie, name).unwrap();
            stage.attach(root, &symbol, "clip");
            for _ in 0..60 {
                stage.tick();
            }
            check(&library, &stage.draw(&fonts).ops);
        }
    }
}
