//! Checks that a frame is drawn when the picture changed, and only then, on a
//! small movie made here. They need a GPU, a software one will do, and say so
//! and pass without one.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ruffle_core::tag_utils::SwfMovieData;
use ruffle_core::{FloatDuration, Player, PlayerBuilder, swf};
use ruffle_render::quality::StageQuality;
use ruffle_render_wgpu::{backend::WgpuRenderBackend, target::TextureTarget, wgpu};

use crate::gpu_blit::{DrawTarget, GpuBlitter};
use crate::{MotionQuality, SharedGpu, build_renderer, draw_into_target};

const SIDE: u32 = 64;
const FRAME: Duration = Duration::from_millis(100);

/// A red square, still for frames 1 to 3 and 20 pixels to the right in frame 4,
/// after which the movie starts over.
fn movie() -> Vec<u8> {
    use swf::*;
    let px = |v: i32| Twips::from_pixels_i32(v);
    let edge = |dx, dy| ShapeRecord::StraightEdge {
        delta: PointDelta::new(px(dx), px(dy)),
    };
    let bounds = Rectangle {
        x_min: px(0),
        x_max: px(20),
        y_min: px(0),
        y_max: px(20),
    };
    let shape = Shape {
        version: 1,
        id: 1,
        shape_bounds: bounds,
        edge_bounds: bounds,
        flags: ShapeFlag::empty(),
        styles: ShapeStyles {
            fill_styles: vec![FillStyle::Color(Color::from_rgb(0xff_00_00, 255))],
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
    };
    let place = |action, x| {
        Tag::PlaceObject(Box::new(PlaceObject {
            version: 2,
            action,
            depth: 1,
            matrix: Some(Matrix::translate(px(x), px(0))),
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
    let mut header = Header::default_with_swf_version(8);
    header.stage_size = Rectangle {
        x_min: px(0),
        x_max: px(SIDE as i32),
        y_min: px(0),
        y_max: px(SIDE as i32),
    };
    header.frame_rate = Fixed8::from_f32(10.0);
    header.num_frames = 4;
    let tags = [
        Tag::DefineShape(Box::new(shape)),
        place(PlaceObjectAction::Place(1), 0),
        Tag::ShowFrame,
        Tag::ShowFrame,
        Tag::ShowFrame,
        place(PlaceObjectAction::Modify, 20),
        Tag::ShowFrame,
    ];
    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).expect("the movie is written");
    out
}

fn player(gpu: Option<SharedGpu>, side: u32) -> Option<(Arc<Mutex<Player>>, Option<GpuBlitter>)> {
    let (renderer, blitter) = match build_renderer(side, side, gpu, "test") {
        Ok(made) => made,
        Err(error) => {
            eprintln!("not tested: {error}");
            return None;
        }
    };
    let data = SwfMovieData::from_data(&movie(), "file:///test.swf".into(), None, None).unwrap();
    let player = PlayerBuilder::new()
        .with_renderer(renderer)
        .with_movie(data)
        .with_viewport_dimensions(side, side, 1.0)
        .with_quality(StageQuality::High)
        .with_autoplay(true)
        .build();
    // The first tick shows frame 1.
    player.lock().unwrap().tick(FloatDuration::from_std(FRAME));
    Some((player, blitter))
}

fn picture(player: &mut Player) -> Vec<u8> {
    let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
        player.renderer_mut(),
    )
    .unwrap();
    let mut out = Vec::new();
    renderer.capture_frame_into(&mut out, true).unwrap();
    out
}

#[test]
fn only_a_changed_picture_is_drawn() {
    let _turn = gpu_turn();
    let Some((player, _)) = player(None, SIDE) else {
        return;
    };
    let mut player = player.lock().unwrap();
    assert!(player.render(), "the first frame");
    let first = picture(&mut player);

    let mut drawn = Vec::new();
    let mut pictures = Vec::new();
    for _ in 0..8 {
        player.tick(FloatDuration::from_std(FRAME));
        assert!(player.needs_render(), "a step always asks for a frame");
        drawn.push(player.render());
        pictures.push(picture(&mut player));
    }
    // Frames 2, 3, 4, 1, 2, 3, 4, 1.
    assert_eq!(
        drawn,
        [false, false, true, true, false, false, true, true],
        "drawn frames"
    );
    assert!(pictures[0] == first && pictures[3] == first);
    assert!(pictures[2] != first);

    player.request_render();
    assert!(player.render(), "a frame the host asked for");
    assert!(picture(&mut player) == first);
    assert!(!player.render());

    player.set_quality(StageQuality::Low);
    assert!(player.render(), "another quality");
}

/// Held by a test for as long as it uses a GPU, so only one does at a time.
/// Most make their own Vulkan instance, and with several at once the Vulkan
/// loader on Linux can crash. Take it first in a test, so it is let go of last.
pub(crate) fn gpu_turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    // A test that failed while holding it must not fail the others.
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One for every test, as in the game: `shared_descriptors` keeps the first.
fn shared_gpu() -> Option<SharedGpu> {
    static GPU: std::sync::OnceLock<Option<SharedGpu>> = std::sync::OnceLock::new();
    GPU.get_or_init(new_gpu).clone()
}

fn new_gpu() -> Option<SharedGpu> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        futures::executor::block_on(instance.request_adapter(&Default::default())).ok()?;
    let (device, queue) =
        futures::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: adapter.features()
                & (wgpu::Features::TIMESTAMP_QUERY
                    | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .ok()?;
    Some(SharedGpu {
        instance,
        adapter,
        device,
        queue,
    })
}

fn target(gpu: &SharedGpu, generation: u64) -> DrawTarget {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
        usage: wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING,
    });
    DrawTarget {
        view: texture.create_view(&Default::default()),
        texture,
        width: SIDE,
        height: SIDE,
        generation,
    }
}

/// The colour of the pixel at (10, 10), which the square covers in frame 1.
fn pixel(gpu: &SharedGpu, target: &DrawTarget) -> [u8; 4] {
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(SIDE * 4 * SIDE),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        target.texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIDE * 4),
                rows_per_image: None,
            },
        },
        target.texture.size(),
    );
    gpu.queue.submit(Some(encoder.finish()));
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let bytes = buffer.slice(..).get_mapped_range();
    let at = ((10 * SIDE + 10) * 4) as usize;
    [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]
}

#[test]
fn a_new_host_image_gets_the_unchanged_picture() {
    let _turn = gpu_turn();
    let Some(gpu) = shared_gpu() else {
        eprintln!("not tested: no GPU");
        return;
    };
    let Some((player, blitter)) = player(Some(gpu.clone()), SIDE) else {
        return;
    };
    let (mut player, mut blitter) = (player.lock().unwrap(), blitter.unwrap());
    let first = target(&gpu, 1);
    assert!(draw_into_target(&mut player, &mut blitter, &first, false).is_some());
    assert_eq!(pixel(&gpu, &first), [255, 0, 0, 255]);

    player.tick(FloatDuration::from_std(FRAME));
    assert!(draw_into_target(&mut player, &mut blitter, &first, false).is_none());

    // The window was resized or the image made anew: nothing on the stage
    // changed, but the host's image is empty.
    let second = target(&gpu, 2);
    assert!(draw_into_target(&mut player, &mut blitter, &second, false).is_some());
    assert_eq!(pixel(&gpu, &second), [255, 0, 0, 255]);
    assert!(draw_into_target(&mut player, &mut blitter, &second, false).is_none());
}

#[test]
fn quality_drops_only_in_sustained_motion() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut motion = MotionQuality::default();
    // A hover that fades for a third of a second.
    assert!((0..10).all(|i| !motion.drawn(at(i * 33), true)));
    assert!(!motion.settled(at(600)));
    // Two seconds of changes: once, half a second in.
    let lowered: Vec<_> = (0..60)
        .map(|i| 1000 + i * 33)
        .filter(|ms| motion.drawn(at(*ms), true))
        .collect();
    assert_eq!(lowered, [1528]);
    let last = 1000 + 59 * 33;
    assert!(!motion.settled(at(last + 100)));
    assert!(motion.settled(at(last + 150)));
    // The one frame drawn at full quality does not start it again.
    assert!(!motion.drawn(at(last + 160), true));
    assert!(!motion.settled(at(last + 400)));
}

#[test]
fn quality_stays_while_drawing_is_fast() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut motion = MotionQuality::default();
    assert!((0..300).all(|i| !motion.drawn(at(i * 33), false)));
    assert!(!motion.settled(at(300 * 33 + 200)), "it never dropped");
    // The same picture getting slow in the middle of it.
    assert!(motion.drawn(at(300 * 33), true));
}

/// The clock on a real device, a software one will do.
#[test]
fn the_gpu_says_how_long_a_draw_takes() {
    let _turn = gpu_turn();
    let Some(gpu) = shared_gpu() else {
        eprintln!("not tested: no GPU");
        return;
    };
    let Some((player, Some(mut blitter))) = player(Some(gpu.clone()), SIDE) else {
        return;
    };
    let Some(mut clock) = blitter.clock() else {
        eprintln!("not tested: no timestamps");
        return;
    };
    let mut player = player.lock().unwrap();
    let image = target(&gpu, 1);
    let mut draw = |clock: &mut crate::gpu_clock::GpuClock, wanted| {
        clock.start(crate::hud_renderer(&mut player).unwrap(), wanted);
        // The CPU being busy meanwhile must not count.
        std::thread::sleep(Duration::from_millis(100));
        player.request_render();
        assert!(draw_into_target(&mut player, &mut blitter, &image, false).is_some());
        clock.stop(crate::hud_renderer(&mut player).unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        // The next one is measured only after a pause.
        std::thread::sleep(Duration::from_millis(61));
    };
    for _ in 0..6 {
        draw(&mut clock, false);
    }
    assert_eq!(clock.typical(), None, "nothing was asked for");
    for _ in 0..6 {
        draw(&mut clock, true);
    }
    let took = clock.typical().expect("five draws were timed");
    assert!(took > Duration::ZERO, "{took:?}");
    assert!(took < Duration::from_millis(100), "{took:?}");
    clock.reset();
    assert!(!clock.is_slow());

    // A frame left out has no time, and does not upset the next one.
    clock.start(crate::hud_renderer(&mut player).unwrap(), true);
    assert!(!player.render());
    clock.stop(crate::hud_renderer(&mut player).unwrap());
    assert_eq!(clock.typical(), None);
}

/// `cargo test --release -p flash_hud -- --ignored --nocapture frame_cost`
#[test]
#[ignore = "prints timings"]
fn frame_cost_of_changed_and_unchanged_pictures() {
    let _turn = gpu_turn();
    let Some((player, _)) = player(None, 2048) else {
        return;
    };
    let mut player = player.lock().unwrap();
    player.render();
    for (label, force) in [("drawn again", true), ("left out", false)] {
        let started = Instant::now();
        for _ in 0..20 {
            if force {
                player.request_render();
            }
            player.render();
            picture_ready(&mut player);
        }
        println!("{label}: {:?} a frame", started.elapsed() / 20);
    }
}

fn picture_ready(player: &mut Player) {
    let renderer = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
        player.renderer_mut(),
    )
    .unwrap();
    renderer
        .device()
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
}

/// While a panel is docked the host copies the frames itself, so afterwards
/// its image gets the picture again even if that did not change.
#[test]
fn the_image_is_right_after_the_host_presented_frames() {
    let _turn = gpu_turn();
    let Some(gpu) = shared_gpu() else {
        eprintln!("not tested: no GPU");
        return;
    };
    let Some((player, Some(mut blitter))) = player(Some(gpu.clone()), SIDE) else {
        return;
    };
    let mut player = player.lock().unwrap();
    let image = target(&gpu, 1);
    assert!(draw_into_target(&mut player, &mut blitter, &image, false).is_some());
    let red = pixel(&gpu, &image);

    // Frame 4, the moved square, goes out through an output slot.
    for _ in 0..3 {
        player.tick(FloatDuration::from_std(FRAME));
    }
    assert!(player.render());
    let source = <dyn std::any::Any>::downcast_mut::<WgpuRenderBackend<TextureTarget>>(
        player.renderer_mut(),
    )
    .unwrap()
    .target()
    .texture
    .clone();
    let _frame = blitter.blit(&source, SIDE, SIDE);
    assert_eq!(pixel(&gpu, &image), red, "the host has not copied it");

    assert!(draw_into_target(&mut player, &mut blitter, &image, false).is_some());
    assert_ne!(pixel(&gpu, &image), red);
    assert!(draw_into_target(&mut player, &mut blitter, &image, false).is_none());
}

/// A host's picture is drawn from its own pixels at its size, from the extra
/// ones when enlarged, and from its own again once the movie changed it.
#[test]
fn an_enlarged_picture_is_drawn_from_its_extra_pixels() {
    let _turn = gpu_turn();
    use ruffle_core::bitmap::bitmap_data::{BitmapData, Color};
    use ruffle_core::display_object::{Bitmap, TDisplayObject, TDisplayObjectContainer};
    use ruffle_core::external::HostImage;

    let Some((player, _)) = player(None, SIDE) else {
        return;
    };
    let mut player = player.lock().unwrap();
    let plain = |side: u32, colour: [u8; 4]| HostImage {
        width: side,
        height: side,
        rgba: colour.repeat((side * side) as usize).into(),
        detail: None,
    };
    let asked = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let count = asked.clone();
    let image = HostImage {
        detail: Some(Arc::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Some(plain(20, [0, 255, 0, 255]))
        })),
        ..plain(10, [0, 0, 255, 255])
    };
    let mut show = |scale: f32, change: bool| {
        player.mutate_with_update_context(|ctx| {
            let root = ctx.stage.root_clip().unwrap();
            let data = BitmapData::from_host_image(ctx.gc(), image.clone());
            if change {
                let yellow = vec![Color::rgba(255, 255, 0, 255); 100];
                data.replace_pixels(ctx.gc(), 10, 10, yellow);
            }
            let bitmap = Bitmap::new_with_bitmap_data(ctx.gc(), 0, data, false, root.movie());
            bitmap.set_matrix(ruffle_render::matrix::Matrix::scale(scale, scale));
            let root = root.as_container().unwrap();
            root.replace_at_depth(ctx, bitmap.into(), 100);
        });
        player.request_render();
        player.render();
        let frame = picture(&mut player);
        let at = |x: u32| {
            let at = ((5 * SIDE + x) * 4) as usize;
            [frame[at], frame[at + 1], frame[at + 2]]
        };
        // Well inside it, and the last pixel an enlarged one reaches.
        [at(5), at(14)]
    };
    assert_eq!(show(1.0, false)[0], [0, 0, 255]);
    assert_eq!(asked.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(show(1.5, false), [[0, 255, 0]; 2], "as large as before");
    assert_eq!(asked.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(show(1.5, true), [[255, 255, 0]; 2]);
}
