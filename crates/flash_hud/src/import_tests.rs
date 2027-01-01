//! Checks that movies importing one library share its bytes and nothing else,
//! on small movies made here.

use std::sync::Arc;

use ruffle_core::backend::navigator::{NullExecutor, NullNavigatorBackend};
use ruffle_core::string::AvmString;
use ruffle_core::tag_utils::SwfMovieData;
use ruffle_core::{PlayerBuilder, swf};
use ruffle_render_wgpu::{backend::WgpuRenderBackend, target::TextureTarget};

const SIDE: u32 = 64;
const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];

fn write(tags: &[swf::Tag]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut header = swf::Header::default_with_swf_version(8);
    let side = swf::Twips::from_pixels_i32(SIDE as i32);
    header.stage_size = swf::Rectangle {
        x_min: swf::Twips::ZERO,
        x_max: side,
        y_min: swf::Twips::ZERO,
        y_max: side,
    };
    header.num_frames = 1;
    swf::write_swf(&header, tags, &mut out).expect("the movie is written");
    out
}

/// A library with one exported clip of three frames, `icon`.
fn library() -> Vec<u8> {
    use swf::*;
    write(&[
        Tag::DefineSprite(Sprite {
            id: 1,
            num_frames: 3,
            tags: vec![Tag::ShowFrame, Tag::ShowFrame, Tag::ShowFrame],
        }),
        Tag::ExportAssets(vec![ExportedAsset {
            id: 1,
            name: "icon".into(),
        }]),
        Tag::ShowFrame,
    ])
}

/// A movie that imports `icon` from each of `files`.
fn importer(files: &[&'static str]) -> Vec<u8> {
    use swf::*;
    let mut tags: Vec<_> = files
        .iter()
        .zip(1..)
        .map(|(file, id)| Tag::ImportAssets2 {
            url: (*file).into(),
            imports: vec![ExportedAsset {
                id,
                name: "icon".into(),
            }],
        })
        .collect();
    tags.push(Tag::ShowFrame);
    write(&tags)
}

#[test]
fn imports_of_one_file_share_its_bytes_but_not_its_movie() {
    let shared = Arc::new(library());
    let provider = move |path: &std::path::Path| {
        let name = path.file_name()?.to_str()?;
        Some(match name {
            "one.swf" => Arc::new(importer(&["icons.swf"])),
            "two.swf" => Arc::new(importer(&["iCons.swf"])),
            _ if name.eq_ignore_ascii_case("icons.swf") => shared.clone(),
            _ => return None,
        })
    };
    let executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(&std::env::temp_dir(), &executor)
        .expect("navigator")
        .with_local_files(Arc::new(provider));
    let root = importer(&["one.swf", "two.swf", "icons.swf"]);
    let root = SwfMovieData::from_data(&root, "file:///root.swf".into(), None, None).unwrap();
    let player = PlayerBuilder::new()
        .with_navigator(navigator)
        .with_movie(root)
        .build();
    let mut player = player.lock().unwrap();
    player.preload(&mut ruffle_core::limits::ExecutionLimit::none());

    player.mutate_with_update_context(|ctx| {
        let stats = ctx.library.import_cache().stats();
        assert_eq!(stats.imports, 5, "one, two and the library three times");
        assert_eq!(stats.reused, 2);

        let named = |name: &str| -> Vec<_> {
            ctx.library
                .known_movies(ctx.gc())
                .filter(|m| m.url().to_ascii_lowercase().ends_with(name))
                .collect()
        };
        let icons = named("icons.swf");
        assert_eq!(icons.len(), 3, "each import keeps a movie of its own");
        assert!(
            icons
                .iter()
                .all(|m| m.data().as_ptr() == icons[0].data().as_ptr())
        );

        // Each importer still finds the whole clip through its own import.
        let icon = AvmString::new_utf8(ctx.gc(), "icon");
        for origin in icons
            .iter()
            .chain(&named("one.swf"))
            .chain(&named("two.swf"))
        {
            let found = if origin.url().to_ascii_lowercase().ends_with("icons.swf") {
                ctx.library
                    .library_for_movie(*origin)
                    .and_then(|l| l.instantiate_by_export_name(&icon, ctx.gc()))
            } else {
                ctx.library
                    .instantiate_by_export_name_in_imports(*origin, &icon, ctx.gc())
            };
            let clip = found.and_then(|c| c.as_movie_clip()).expect("the clip");
            assert_eq!(clip.header_frames(), 3, "{}", origin.url());
        }
    });
}

/// A library whose clip `icon` is a square filled with the picture `fill`. The
/// library's own picture is 2, two pixels wide.
fn picture_library(fill: u16) -> Vec<u8> {
    use swf::*;
    let px = Twips::from_pixels_i32;
    let bounds = Rectangle {
        x_min: px(0),
        x_max: px(20),
        y_min: px(0),
        y_max: px(20),
    };
    let edge = |dx, dy| ShapeRecord::StraightEdge {
        delta: PointDelta::new(px(dx), px(dy)),
    };
    let pixels = pixels(RED);
    write(&[
        picture(2, &pixels),
        Tag::DefineShape(Box::new(Shape {
            version: 1,
            id: 3,
            shape_bounds: bounds,
            edge_bounds: bounds,
            flags: ShapeFlag::empty(),
            styles: ShapeStyles {
                fill_styles: vec![FillStyle::Bitmap {
                    id: fill,
                    matrix: Matrix::IDENTITY,
                    is_smoothed: false,
                    is_repeating: true,
                }],
                line_styles: vec![],
            },
            shape: vec![
                ShapeRecord::StyleChange(Box::new(StyleChangeData {
                    move_to: Some(Point::new(px(0), px(0))),
                    fill_style_0: None,
                    fill_style_1: Some(1),
                    line_style: None,
                    new_styles: None,
                })),
                edge(20, 0),
                edge(0, 20),
                edge(-20, 0),
                edge(0, -20),
            ],
        })),
        Tag::DefineSprite(Sprite {
            id: 1,
            num_frames: 1,
            tags: vec![place(3, 1), Tag::ShowFrame],
        }),
        export(1, "icon"),
        Tag::ShowFrame,
    ])
}

/// Two pixels of `colour`, packed.
fn pixels([r, g, b]: [u8; 3]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(&[255, r, g, b, 255, r, g, b], 0)
}

fn picture(id: u16, packed: &[u8]) -> swf::Tag<'_> {
    use swf::*;
    Tag::DefineBitsLossless(DefineBitsLossless {
        version: 2,
        id,
        format: BitmapFormat::Rgb32,
        width: 2,
        height: 1,
        data: packed,
    })
}

fn export(id: u16, name: &'static str) -> swf::Tag<'static> {
    swf::Tag::ExportAssets(vec![swf::ExportedAsset {
        id,
        name: name.into(),
    }])
}

fn import(id: u16, url: &'static str) -> swf::Tag<'static> {
    swf::Tag::ImportAssets2 {
        url: url.into(),
        imports: vec![swf::ExportedAsset {
            id,
            name: "icon".into(),
        }],
    }
}

/// Places `id` 20 pixels further right for each depth, from 0 at depth 1.
fn place(id: u16, depth: u16) -> swf::Tag<'static> {
    use swf::*;
    let x = Twips::from_pixels_i32((i32::from(depth) - 1) * 20);
    Tag::PlaceObject(Box::new(PlaceObject {
        version: 2,
        action: PlaceObjectAction::Place(id),
        depth,
        matrix: Some(Matrix::translate(x, Twips::ZERO)),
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
}

/// Draws a frame of a movie with the `icon` of each of `files` on it. Reports
/// what its imports prepared, and the colour each icon shows, or `None`
/// without a GPU, a software one will do.
fn draw_icons(
    files: [&'static str; 2],
    provide: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static,
) -> Option<(ruffle_core::shared_art::ArtStats, [[u8; 3]; 2])> {
    let (renderer, _) = crate::build_renderer(SIDE, SIDE, None, "test")
        .inspect_err(|error| eprintln!("not tested: {error}"))
        .ok()?;
    let provider = move |path: &std::path::Path| provide(path.file_name()?.to_str()?).map(Arc::new);
    let executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(&std::env::temp_dir(), &executor)
        .expect("navigator")
        .with_local_files(Arc::new(provider));
    let root = write(&[
        import(1, files[0]),
        import(2, files[1]),
        place(1, 1),
        place(2, 2),
        swf::Tag::ShowFrame,
    ]);
    let root = SwfMovieData::from_data(&root, "file:///root.swf".into(), None, None).unwrap();
    let player = PlayerBuilder::new()
        .with_renderer(renderer)
        .with_navigator(navigator)
        .with_movie(root)
        .with_viewport_dimensions(SIDE, SIDE, 1.0)
        .with_autoplay(true)
        .build();
    let mut player = player.lock().unwrap();
    player.preload(&mut ruffle_core::limits::ExecutionLimit::none());
    player.run_frame();
    player.render();
    let stats = player.mutate_with_update_context(|ctx| ctx.library.import_cache().art_stats());
    let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
        player.renderer_mut(),
    )
    .unwrap();
    let mut frame = Vec::new();
    renderer.capture_frame_into(&mut frame, true).unwrap();
    let pixel = |x: u32| {
        let at = ((10 * SIDE + x) * 4) as usize;
        [frame[at], frame[at + 1], frame[at + 2]]
    };
    Some((stats, [pixel(10), pixel(30)]))
}

#[test]
fn imports_of_one_file_share_its_pictures_and_shapes() {
    let Some((stats, colours)) = draw_icons(["icons.swf", "icons.swf"], |name| {
        (name == "icons.swf").then(|| picture_library(2))
    }) else {
        return;
    };
    assert_eq!(colours, [RED, RED]);
    assert_eq!((stats.pictures, stats.pictures_reused), (1, 1));
    assert_eq!(stats.picture_bytes_reused, 8);
    assert_eq!((stats.shapes, stats.shapes_reused), (1, 1));
}

/// The library's shape is filled with picture 9, which it lacks. Each importer
/// exports one of its own by that number, and the shape must show that one.
#[test]
fn a_shape_filled_by_its_importer_is_not_shared() {
    let Some((stats, colours)) = draw_icons(["one.swf", "two.swf"], |name| {
        let pixels = pixels(if name == "one.swf" { RED } else { BLUE });
        Some(match name {
            "one.swf" | "two.swf" => write(&[
                picture(9, &pixels),
                export(9, "fill"),
                import(1, "icons.swf"),
                export(1, "icon"),
                swf::Tag::ShowFrame,
            ]),
            "icons.swf" => picture_library(9),
            _ => return None,
        })
    }) else {
        return;
    };
    assert_eq!(colours, [RED, BLUE]);
    assert_eq!((stats.pictures, stats.pictures_reused), (2, 0));
    assert_eq!((stats.shapes, stats.shapes_reused), (2, 0));
}

/// A name two files export is found in the one loaded first, every time.
#[test]
fn the_first_movie_to_export_a_name_provides_it() {
    let clip = |frames: u16| {
        write(&[
            swf::Tag::DefineSprite(swf::Sprite {
                id: 1,
                num_frames: frames,
                tags: (0..frames).map(|_| swf::Tag::ShowFrame).collect(),
            }),
            export(1, "both"),
            swf::Tag::ShowFrame,
        ])
    };
    let provider = move |path: &std::path::Path| {
        let name = path.file_name()?.to_str()?;
        Some(Arc::new(clip(name.strip_suffix(".swf")?.parse().ok()?)))
    };
    let executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(&std::env::temp_dir(), &executor)
        .expect("navigator")
        .with_local_files(Arc::new(provider));
    let files = ["7.swf", "1.swf", "2.swf", "3.swf", "4.swf", "5.swf"];
    let root = write(&files.map(|file| import(1, file)));
    let root = SwfMovieData::from_data(&root, "file:///root.swf".into(), None, None).unwrap();
    let player = PlayerBuilder::new()
        .with_navigator(navigator)
        .with_movie(root)
        .build();
    let mut player = player.lock().unwrap();
    player.preload(&mut ruffle_core::limits::ExecutionLimit::none());
    player.mutate_with_update_context(|ctx| {
        let find = |name| {
            let name = AvmString::new_utf8(ctx.gc(), name);
            ctx.library.instantiate_by_export_name_any(&name, ctx.gc())
        };
        let clip = find("BOTH").and_then(|c| c.as_movie_clip());
        assert_eq!(clip.expect("the clip").header_frames(), 7);
        assert!(find("neither").is_none());
    });
}

/// A player with a clip `holder` that windows are loaded into, as SWTOR's HUD
/// does, and what runs its loads.
fn window_player(
    provide: impl Fn(&str) -> Option<Arc<Vec<u8>>> + Send + Sync + 'static,
) -> (Arc<std::sync::Mutex<ruffle_core::Player>>, NullExecutor) {
    let provider = move |path: &std::path::Path| provide(path.file_name()?.to_str()?);
    let executor = NullExecutor::new();
    let navigator = NullNavigatorBackend::with_base_path(&std::env::temp_dir(), &executor)
        .expect("navigator")
        .with_local_files(Arc::new(provider));
    let root = write(&[swf::Tag::ShowFrame]);
    let root = SwfMovieData::from_data(&root, "file:///root.swf".into(), None, None).unwrap();
    let player = PlayerBuilder::new()
        .with_navigator(navigator)
        .with_movie(root)
        .with_autoplay(true)
        .build();
    {
        let mut player = player.lock().unwrap();
        player.preload(&mut ruffle_core::limits::ExecutionLimit::none());
        player.run_frame();
        on_clip(
            &mut player,
            "_root",
            "createEmptyMovieClip",
            vec!["holder".into(), 1.into()],
        );
    }
    (player, executor)
}

/// Calls a method of a clip, as a script would.
fn on_clip(
    player: &mut ruffle_core::Player,
    clip: &str,
    method: &str,
    args: Vec<ruffle_core::external::Value>,
) {
    player.mutate_with_update_context(|ctx| {
        ruffle_core::external::call_avm1_path(ctx, clip, method, args)
    });
}

/// The movies of `file` that are still in memory.
fn kept(player: &mut ruffle_core::Player, file: &str) -> usize {
    player.mutate_with_update_context(|ctx| {
        ctx.library
            .known_movies(ctx.gc())
            .filter(|movie| movie.url().ends_with(file))
            .count()
    })
}

/// The map's window loads its movie each time it opens, and that movie imports
/// others. When it closes they must all go, or each opening costs memory until
/// the area changes.
#[test]
fn a_window_that_closes_takes_its_imports_with_it() {
    let icons = Arc::new(library());
    let (player, mut executor) = window_player(move |name| {
        Some(match name {
            "window.swf" => Arc::new(importer(&["panel.swf", "icons.swf"])),
            "panel.swf" => Arc::new(importer(&["icons.swf"])),
            "icons.swf" => icons.clone(),
            _ => return None,
        })
    });
    let imports = |player: &mut ruffle_core::Player| {
        player.mutate_with_update_context(|ctx| ctx.library.import_cache().stats().imports)
    };

    const OPENED: usize = 60;
    for opened in 1..=OPENED {
        on_clip(
            &mut player.lock().unwrap(),
            "_root.holder",
            "loadMovie",
            vec!["window.swf".into()],
        );
        executor.run();
        let mut player = player.lock().unwrap();
        player.run_frame();
        assert_eq!(imports(&mut player) as usize, 3 * opened, "it loads anew");
        on_clip(&mut player, "_root.holder", "unloadMovie", vec![]);
        player.run_frame();
    }

    let mut player = player.lock().unwrap();
    // The cleanup waits until no window is loading.
    std::thread::sleep(std::time::Duration::from_millis(800));
    for _ in 0..100 {
        player.run_frame();
    }
    let left = ["window.swf", "panel.swf", "icons.swf"].map(|file| kept(&mut player, file));
    // The first movie to export a name stays, for `attachMovie` to find, and
    // the window that closed last may stay until another one does.
    assert!(
        left[0] <= 1 && left.iter().sum::<usize>() <= 5,
        "{left:?} of {OPENED} openings are left"
    );
    player.mutate_with_update_context(|ctx| {
        let icon = AvmString::new_utf8(ctx.gc(), "icon");
        let clip = ctx
            .library
            .instantiate_by_export_name_any(&icon, ctx.gc())
            .and_then(|c| c.as_movie_clip())
            .expect("the name still has its clip");
        assert_eq!(clip.header_frames(), 3);
    });
}

/// A window that stays open keeps everything it imported, however often the
/// cleanup runs while others open and close.
#[test]
fn an_open_window_keeps_its_imports() {
    let icons = Arc::new(library());
    let (player, mut executor) = window_player(move |name| {
        Some(match name {
            "open.swf" | "other.swf" => Arc::new(importer(&["icons.swf"])),
            "icons.swf" => icons.clone(),
            _ => return None,
        })
    });
    let load = |clip: &str, file: &str, executor: &mut NullExecutor| {
        on_clip(
            &mut player.lock().unwrap(),
            clip,
            "loadMovie",
            vec![file.to_string().into()],
        );
        executor.run();
        player.lock().unwrap().run_frame();
    };
    // Loaded and closed first, so that the open window's own import is not the
    // first to export the name.
    load("_root.holder", "other.swf", &mut executor);
    on_clip(
        &mut player.lock().unwrap(),
        "_root",
        "createEmptyMovieClip",
        vec!["stays".into(), 2.into()],
    );
    load("_root.stays", "open.swf", &mut executor);
    for _ in 0..3 {
        for _ in 0..60 {
            load("_root.holder", "other.swf", &mut executor);
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
        let mut player = player.lock().unwrap();
        for _ in 0..100 {
            player.run_frame();
        }
        assert_eq!(kept(&mut player, "open.swf"), 1);
        assert!(kept(&mut player, "other.swf") <= 2);
        // Its symbols can still be put on the stage.
        on_clip(
            &mut player,
            "_root.stays",
            "attachMovie",
            vec!["icon".into(), "badge".into(), 5.into()],
        );
        let frames = player.mutate_with_update_context(|ctx| {
            ruffle_core::external::get_avm1_path(ctx, "_root.stays.badge", "_totalframes")
        });
        assert_eq!(frames.as_deref(), Some("Number(3.0)"));
    }
}
