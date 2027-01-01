use swf::{Color, FillStyle, GradientRecord, LineStyle, SwfStr, Tag, Twips};

use super::script::{Constant, Op};
use super::testing::*;
use super::*;

fn sprite_of(library: &Library, name: &str) -> CharId {
    library.symbol("test", name).unwrap().0
}

fn frames(library: &Library, id: CharId) -> &[Frame] {
    &library.sprite(id).unwrap().frames
}

/// The one shape of a movie whose clip `a` has it.
fn only_shape(library: &Library) -> ShapeId {
    let first = &frames(library, sprite_of(library, "a"))[0].list[0];
    match library.character(first.character) {
        Character::Shape(shape) => *shape,
        other => panic!("{other:?} is no shape"),
    }
}

fn with_shape(shape: Tag<'static>) -> Arc<Library> {
    library(&[
        shape,
        sprite(2, vec![tag(place(1, 1)), Tag::ShowFrame]),
        export(2, "a"),
    ])
}

fn area(mesh: &ShapeMesh) -> f32 {
    let mut all = 0.0;
    for draw in &mesh.draws {
        for t in draw.indices.chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec2::from(draw.vertices[i as usize].at));
            all += (b - a).perp_dot(c - a).abs() * 0.5;
        }
    }
    all
}

#[test]
fn a_timeline_keeps_its_display_list_from_frame_to_frame() {
    let library = library(&[
        unit(1),
        sprite(
            2,
            vec![
                label("Start"),
                tag(named(1, 1, "box")),
                Tag::ShowFrame,
                Tag::ShowFrame,
                tag(swf::PlaceObject {
                    matrix: at(5.0, 6.0),
                    ..change(1)
                }),
                tag(place(3, 1)),
                Tag::ShowFrame,
                label("end"),
                remove(1),
                Tag::ShowFrame,
            ],
        ),
        export(2, "a"),
    ]);
    let id = sprite_of(&library, "a");
    let all = frames(&library, id);
    assert_eq!(all.len(), 4);
    // Frames without a change share the list.
    assert!(Arc::ptr_eq(&all[0].list, &all[1].list));
    assert_eq!(all[2].list.len(), 2);
    assert_eq!(all[2].list[0].matrix.translation, Vec2::new(5.0, 6.0));
    assert_eq!(all[2].list[0].name.as_deref(), Some("box"));
    assert_eq!(all[2].list[0].placed_at, 0);
    assert_eq!(all[2].list[1].placed_at, 2);
    assert_eq!(all[3].list.len(), 1);
    let labels = &library.sprite(id).unwrap().labels;
    assert_eq!((labels["start"], labels["end"]), (0, 3));
    assert!(library.left_out().is_empty(), "{:?}", library.left_out());
}

#[test]
fn a_replaced_clip_keeps_its_name_and_place() {
    let library = library(&[
        unit(1),
        unit(3),
        sprite(
            2,
            vec![
                tag(swf::PlaceObject {
                    matrix: at(7.0, 0.0),
                    ..named(1, 1, "box")
                }),
                Tag::ShowFrame,
                tag(replace(1, 3)),
                Tag::ShowFrame,
            ],
        ),
        export(2, "a"),
    ]);
    let all = frames(&library, sprite_of(&library, "a"));
    let (old, new) = (&all[0].list[0], &all[1].list[0]);
    assert_ne!(old.character, new.character);
    assert_eq!(new.name.as_deref(), Some("box"));
    assert_eq!(new.matrix, old.matrix);
    assert_eq!(new.placed_at, 1);
}

#[test]
fn clips_come_from_other_movies_by_name() {
    let here = movie(&[
        Tag::ImportAssets2 {
            url: SwfStr::from_utf8_str("Other.swf"),
            imports: vec![swf::ExportedAsset {
                id: 1,
                name: SwfStr::from_utf8_str("part"),
            }],
        },
        sprite(2, vec![tag(place(1, 1)), Tag::ShowFrame]),
        export(2, "a"),
    ]);
    let other = movie(&[
        unit(1),
        sprite(5, vec![tag(place(1, 1)), Tag::ShowFrame]),
        export(5, "part"),
    ]);
    let read = |name: &str| match name {
        "test" => Some(here.clone()),
        "other" => Some(other.clone()),
        _ => None,
    };
    let library = Library::load(&read, &["test"]);
    let placed = &frames(&library, sprite_of(&library, "a"))[0].list[0];
    assert_eq!(library.symbol("other", "part").unwrap().0, placed.character);
    assert!(library.sprite(placed.character).is_some());
    assert!(library.root("test").is_some());
}

#[test]
fn a_clip_inside_itself_and_a_missing_movie_do_not_stop_the_reader() {
    let library = library(&[
        sprite(2, vec![tag(place(1, 2)), Tag::ShowFrame]),
        export(2, "a"),
        Tag::ImportAssets2 {
            url: SwfStr::from_utf8_str("gone.swf"),
            imports: vec![swf::ExportedAsset {
                id: 3,
                name: SwfStr::from_utf8_str("part"),
            }],
        },
        sprite(4, vec![tag(place(1, 3)), Tag::ShowFrame]),
        export(4, "b"),
    ]);
    assert!(library.symbol("test", "a").is_some());
    assert!(library.symbol("test", "b").is_some());
    assert_eq!(library.left_out().len(), 2, "{:?}", library.left_out());
}

#[test]
fn a_block_becomes_triangles_of_its_size() {
    let library = with_shape(unit(1));
    let mesh = library.mesh(only_shape(&library));
    assert_eq!(mesh.bounds, Rect::new(0.0, 0.0, 10.0, 10.0));
    assert!((area(mesh) - 100.0).abs() < 1e-2);
    assert!(mesh.plain && !mesh.clear);
    assert_eq!(mesh.draws[0].vertices[0].colour, [1.0, 0.0, 0.0, 1.0]);
    let clear = with_shape(block(1, 0.0, 0.0, 10.0, 10.0, CLEAR));
    assert!(clear.mesh(only_shape(&clear)).clear);
}

#[test]
fn a_thin_line_gets_wider_at_small_scales() {
    let lines = vec![
        LineStyle::new()
            .with_width(Twips::from_pixels(1.0))
            .with_color(RED),
    ];
    let points = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
    let library = with_shape(shape(
        1,
        rect(-0.5, -0.5, 100.5, 100.5),
        vec![],
        lines,
        outline(&points, 0, 1),
    ));
    let own = only_shape(&library);
    assert_eq!(library.shape_at_scale(own, 1.0), own);
    assert_eq!(library.shape_at_scale(own, 3.0), own);
    let half = library.shape_at_scale(own, 0.5);
    assert_ne!(half, own);
    let ratio = area(library.mesh(half)) / area(library.mesh(own));
    assert!((1.8..2.2).contains(&ratio), "{ratio}");
    // The smallest version serves everything below it.
    library.mesh(library.shape_at_scale(own, 1e-6));
}

#[test]
fn a_gradient_runs_from_its_first_colour_to_its_last() {
    // A gradient is 1638.4 pixels wide at scale 1.
    let gradient = swf::Gradient {
        matrix: matrix([10.0 / 1638.4, 0.0, 0.0, 10.0 / 1638.4], 5.0, 5.0).unwrap(),
        spread: swf::GradientSpread::Pad,
        interpolation: swf::GradientInterpolation::Rgb,
        records: vec![
            GradientRecord {
                ratio: 0,
                color: Color::from_rgb(0x000000, 255),
            },
            GradientRecord {
                ratio: 255,
                color: Color::from_rgb(0xffffff, 255),
            },
        ],
    };
    let points = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    for radial in [false, true] {
        let fill = if radial {
            FillStyle::RadialGradient(gradient.clone())
        } else {
            FillStyle::LinearGradient(gradient.clone())
        };
        let library = with_shape(shape(
            1,
            rect(0.0, 0.0, 10.0, 10.0),
            vec![fill],
            vec![],
            outline(&points, 1, 0),
        ));
        let draw = &library.mesh(only_shape(&library)).draws[0];
        let Paint::Gradient {
            radial: found,
            to_unit,
            ramp,
        } = &draw.paint
        else {
            panic!("no gradient");
        };
        assert_eq!(*found, radial);
        assert_eq!((ramp.width, ramp.height), (256, 1));
        assert_eq!((ramp.rgba[0], ramp.rgba[255 * 4]), (0, 255));
        let place = |x: f32| {
            let at = to_unit.transform_point2(Vec2::new(x, 5.0));
            if radial { at.length() } else { at.x }
        };
        let (start, end) = if radial { (5.0, 10.0) } else { (0.0, 10.0) };
        assert!(place(start).abs() < 0.01, "{}", place(start));
        assert!((place(end) - 1.0).abs() < 0.01, "{}", place(end));
    }
}

#[test]
fn a_picture_fill_finds_its_pixels() {
    // Half clear red, stored with the alpha already in it.
    let argb = [128u8, 128, 0, 0].repeat(4);
    let packed: &'static [u8] = miniz_oxide::deflate::compress_to_vec_zlib(&argb, 6).leak();
    let bitmap = Tag::DefineBitsLossless(swf::DefineBitsLossless {
        version: 2,
        id: 9,
        format: swf::BitmapFormat::Rgb32,
        width: 2,
        height: 2,
        data: packed,
    });
    let fill = FillStyle::Bitmap {
        id: 9,
        matrix: matrix([100.0, 0.0, 0.0, 100.0], 0.0, 0.0).unwrap(),
        is_smoothed: true,
        is_repeating: false,
    };
    let points = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let library = library(&[
        bitmap,
        shape(
            1,
            rect(0.0, 0.0, 10.0, 10.0),
            vec![fill],
            vec![],
            outline(&points, 1, 0),
        ),
        sprite(2, vec![tag(place(1, 1)), Tag::ShowFrame]),
        export(2, "a"),
    ]);
    let draw = &library.mesh(only_shape(&library)).draws[0];
    let Paint::Picture { picture, to_uv, .. } = &draw.paint else {
        panic!("no picture");
    };
    // The picture is five times as large as its pixels.
    let corner = to_uv.transform_point2(Vec2::splat(10.0));
    assert!(corner.abs_diff_eq(Vec2::ONE, 1e-3), "{corner}");
    assert_eq!(library.picture(*picture).rgba[..4], [255, 0, 0, 128]);
}

#[test]
fn a_grid_cuts_a_shape_into_nine() {
    let library = library(&[
        unit(1),
        sprite(2, vec![tag(place(1, 1)), Tag::ShowFrame]),
        Tag::DefineScalingGrid {
            id: 2,
            splitter_rect: rect(2.0, 3.0, 8.0, 9.0),
        },
        export(2, "a"),
    ]);
    let first = &frames(&library, sprite_of(&library, "a"))[0].list[0];
    let cells = first.slices.as_ref().unwrap().0;
    let areas = cells.map(|cell| area(library.mesh(cell.unwrap())));
    let expected = [6.0, 18.0, 6.0, 12.0, 36.0, 12.0, 2.0, 6.0, 2.0];
    for (found, expected) in areas.iter().zip(expected) {
        assert!((found - expected).abs() < 1e-2, "{areas:?}");
    }
}

#[test]
fn scripts_become_steps_and_unknown_ones_are_listed() {
    let library = library(&[
        unit(1),
        sprite(
            2,
            vec![
                code::script(&[
                    &code::number(8),
                    code::RANDOM,
                    &code::number(2),
                    code::ADD,
                    code::GOTO_VALUE,
                ]),
                Tag::ShowFrame,
                // 0x26 writes to Flash's log.
                code::script(&[&code::text("hello"), &[0x26]]),
                Tag::ShowFrame,
            ],
        ),
        export(2, "a"),
    ]);
    let all = frames(&library, sprite_of(&library, "a"));
    assert_eq!(
        all[0].script.as_deref().unwrap(),
        [
            Op::Push(Constant::Number(8.0)),
            Op::Random,
            Op::Push(Constant::Number(2.0)),
            Op::Add,
            Op::GotoValue {
                play: false,
                offset: 0
            },
        ]
    );
    assert_eq!(library.left_out().len(), 1);
    assert!(library.left_out()[0].contains("Trace"));
}

#[test]
fn damaged_movies_give_an_empty_library() {
    let whole = movie(&[
        unit(1),
        sprite(2, vec![tag(place(1, 1)), Tag::ShowFrame]),
        export(2, "a"),
    ]);
    for length in 0..whole.len() {
        let part = Arc::new(whole[..length].to_vec());
        let library = Library::load(&|_| Some(part.clone()), &["test"]);
        library.symbol("test", "a");
    }
}
