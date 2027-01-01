//! Checks that a frame is drawn when the picture changed, and only then, on a
//! small movie made here. They need a GPU, a software one will do, and say so
//! and pass without one.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ruffle_core::tag_utils::SwfMovieData;
use ruffle_core::{FloatDuration, Player, PlayerBuilder, swf};
use ruffle_render::quality::StageQuality;
use ruffle_render_wgpu::{backend::WgpuRenderBackend, target::TextureTarget, wgpu};

use crate::draw_quality::MotionQuality;
use crate::gpu_blit::{DrawTarget, GpuBlitter};
use crate::{SharedGpu, build_renderer, draw_into_target};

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
    assert!(!motion.settled(at(last + 900)));
    assert!(motion.settled(at(last + 1000)));
    // The one frame drawn at full quality does not start it again.
    assert!(!motion.drawn(at(last + 1010), true));
    assert!(!motion.settled(at(last + 3000)));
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
        let renderer = crate::hud_renderer(&mut player).unwrap();
        clock.start(renderer, StageQuality::High, wanted);
        // The CPU being busy meanwhile must not count.
        std::thread::sleep(Duration::from_millis(100));
        player.request_render();
        assert!(draw_into_target(&mut player, &mut blitter, &image, false).is_some());
        clock.stop(crate::hud_renderer(&mut player).unwrap());
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        // The next one is measured only after a pause, a longer one when it
        // is just for the log.
        std::thread::sleep(Duration::from_millis(if wanted { 61 } else { 251 }));
    };
    for _ in 0..6 {
        draw(&mut clock, false);
    }
    assert_eq!(clock.typical(), None, "nothing was asked for");
    assert_eq!(clock.take_measured().len(), 6, "the log gets them all");
    for _ in 0..6 {
        draw(&mut clock, true);
    }
    let took = clock.typical().expect("five draws were timed");
    assert!(took > Duration::ZERO, "{took:?}");
    assert!(took < Duration::from_millis(100), "{took:?}");
    clock.reset();
    assert!(!clock.is_slow());

    // A frame left out has no time, and does not upset the next one.
    let renderer = crate::hud_renderer(&mut player).unwrap();
    clock.start(renderer, StageQuality::High, true);
    assert!(!player.render());
    clock.stop(crate::hud_renderer(&mut player).unwrap());
    assert_eq!(clock.typical(), None);
}

/// `cargo test --release -p flash_hud -- --ignored --nocapture frame_cost`
#[test]
#[ignore = "prints timings"]
fn frame_cost_of_changed_and_unchanged_pictures() {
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

/// Draws the same lists of commands with two renderers and compares every
/// pixel. One renderer draws as little as it can. The other one draws the whole
/// picture each time, into textures of the size of the stage.
mod compared {
    use std::sync::Arc;

    use ruffle_core::swf::{self, BlendMode, Color, Twips};
    use ruffle_render::backend::{RenderBackend, ShapeHandle, ViewportDimensions};
    use ruffle_render::bitmap::{
        Bitmap, BitmapFormat, BitmapHandle, BitmapSize, BitmapSource, PixelRegion, PixelSnapping,
    };
    use ruffle_render::commands::{Command, CommandHandler, CommandList, RenderBlendMode};
    use ruffle_render::matrix::Matrix;
    use ruffle_render::quality::StageQuality;
    use ruffle_render::shape_utils::DistilledShape;
    use ruffle_render::transform::Transform;
    use ruffle_render_wgpu::backend::{DrawnFrame, WgpuRenderBackend};
    use ruffle_render_wgpu::target::TextureTarget;

    /// The sides of the stage. The smallest texture for a part of it has sides
    /// of 64 pixels.
    pub const STAGE: u32 = 512;

    /// The size of the picture that the tests draw and write.
    pub const PICTURE: (u32, u32) = (24, 16);

    type Backend = WgpuRenderBackend<TextureTarget>;

    pub struct Compared {
        pub part: Backend,
        whole: Backend,
        pub clear: Color,
        pub quality: StageQuality,
        seen: Vec<u8>,
        wanted: Vec<u8>,
    }

    impl Compared {
        /// `None` without a GPU. Both renderers use the same device, so either
        /// one can draw the pictures and shapes that the other one made.
        pub fn new(quality: StageQuality) -> Option<Self> {
            let Some(gpu) = super::shared_gpu() else {
                eprintln!("not tested: no GPU");
                return None;
            };
            let descriptors = crate::shared_descriptors(&gpu);
            let backend = |full| {
                let target = TextureTarget::new(&descriptors.device, (STAGE, STAGE)).unwrap();
                let mut backend = Backend::new(Arc::clone(&descriptors), target).unwrap();
                backend.set_quality(quality);
                backend.set_full_redraw(full);
                backend
            };
            Some(Self {
                part: backend(false),
                whole: backend(true),
                clear: Color::from_rgb(0x20_30_40, 255),
                quality,
                seen: Vec::new(),
                wanted: Vec::new(),
            })
        }

        /// Draws the list with both and compares the pictures. Answers what the
        /// economical renderer drew.
        #[track_caller]
        pub fn draw(&mut self, what: &str, commands: &CommandList) -> Option<DrawnFrame> {
            self.part
                .submit_frame(self.clear, commands.clone(), Vec::new());
            let drawn = self.part.take_drawn_frame();
            assert_eq!(drawn.is_some(), self.part.frame_was_drawn(), "{what}");
            self.whole.invalidate_frame();
            self.whole
                .submit_frame(self.clear, commands.clone(), Vec::new());
            assert_eq!(
                self.whole.take_drawn_frame(),
                Some(DrawnFrame::Full),
                "{what}"
            );
            let (width, _) = self.part.capture_frame_into(&mut self.seen, true).unwrap();
            self.whole
                .capture_frame_into(&mut self.wanted, true)
                .unwrap();
            let mut corners = Vec::new();
            if self.quality != StageQuality::Low {
                outline_corners(commands, &mut corners);
            }
            self.compare(what, width as usize, drawn, &corners);
            drawn
        }

        #[track_caller]
        fn compare(
            &self,
            what: &str,
            width: usize,
            drawn: Option<DrawnFrame>,
            corners: &[(f64, f64)],
        ) {
            assert_eq!(self.seen.len(), self.wanted.len(), "{what}");
            if self.seen == self.wanted {
                return;
            }
            let wrong: Vec<usize> = self
                .seen
                .chunks_exact(4)
                .zip(self.wanted.chunks_exact(4))
                .enumerate()
                .filter(|(_, (seen, wanted))| {
                    seen.iter().zip(*wanted).any(|(a, b)| a.abs_diff(*b) > 1)
                })
                .map(|(at, _)| at)
                .filter(|at| {
                    let (x, y) = ((at % width) as f64, (at / width) as f64);
                    !corners
                        .iter()
                        .any(|corner| (corner.0 - x).abs() <= 1.0 && (corner.1 - y).abs() <= 1.0)
                })
                .collect();
            let Some(first) = wrong.first() else {
                return;
            };
            let xs = || wrong.iter().map(move |at| at % width);
            let ys = || wrong.iter().map(move |at| at / width);
            let colour = |picture: &[u8]| picture[first * 4..first * 4 + 4].to_vec();
            panic!(
                "{what}, at {} quality: {} pixels are wrong. They lie between ({}, {}) and \
                 ({}, {}). The first one is ({}, {}). It is {:?} and should be {:?}. The renderer \
                 drew {drawn:?}.",
                self.quality,
                wrong.len(),
                xs().min().unwrap(),
                ys().min().unwrap(),
                xs().max().unwrap(),
                ys().max().unwrap(),
                first % width,
                first / width,
                colour(&self.seen),
                colour(&self.wanted),
            );
        }

        /// Draws the list and expects that only a part of the stage was drawn.
        /// Answers the rectangle around everything that was drawn.
        #[track_caller]
        pub fn draw_part(&mut self, what: &str, commands: &CommandList) -> [u32; 4] {
            match self.draw(what, commands) {
                Some(DrawnFrame::Part(parts)) => parts.bounds(),
                other => panic!("{what}: expected a part of the stage, but {other:?} was drawn"),
            }
        }

        /// Draws the list and expects that the whole stage was drawn.
        #[track_caller]
        pub fn draw_full(&mut self, what: &str, commands: &CommandList) {
            assert_eq!(self.draw(what, commands), Some(DrawnFrame::Full), "{what}");
        }

        /// The picture after the last `draw`.
        pub fn picture(&self) -> Vec<u8> {
            self.seen.clone()
        }

        pub fn set_add_keeps_alpha(&mut self, keep: bool) {
            for backend in [&mut self.part, &mut self.whole] {
                backend.set_scaleform_add_keeps_alpha(keep);
            }
        }

        pub fn resize(&mut self, width: u32, height: u32) {
            for backend in [&mut self.part, &mut self.whole] {
                backend.set_viewport_dimensions(ViewportDimensions {
                    width,
                    height,
                    scale_factor: 1.0,
                });
            }
        }

        pub fn change_quality(&mut self, quality: StageQuality) {
            self.quality = quality;
            for backend in [&mut self.part, &mut self.whole] {
                backend.set_quality(quality);
            }
        }

        /// A picture whose pixels all differ from their neighbours.
        pub fn new_picture(&mut self, seed: u32) -> BitmapHandle {
            self.part.register_bitmap(pattern(seed)).unwrap()
        }

        /// Writes new pixels into the picture, as a movie does. The economical
        /// renderer is told, and the other one always draws everything.
        pub fn write_picture(&mut self, handle: &BitmapHandle, seed: u32) {
            let whole = PixelRegion::for_whole_size(PICTURE.0, PICTURE.1);
            self.part
                .update_texture(handle, pattern(seed), whole)
                .unwrap();
        }

        /// A shape whose bitmap fill is `picture`.
        pub fn new_shape(&mut self, shape: &swf::Shape, picture: &BitmapHandle) -> ShapeHandle {
            self.part
                .register_shape(DistilledShape::from(shape), &Fill(picture.clone()))
        }
    }

    /// The corners of every line rectangle and the ends of every line in the
    /// list, at any depth. With more than one sample a pixel, a line ends there
    /// on the edge of a sample. The GPU may count that sample or not, depending
    /// on the size of the target, so these pixels are not compared.
    fn outline_corners(commands: &CommandList, out: &mut Vec<(f64, f64)>) {
        for command in &commands.commands {
            match command {
                Command::DrawLine { matrix, .. } => {
                    let (x, y) = (matrix.tx.to_pixels(), matrix.ty.to_pixels());
                    out.extend([(x, y), (x + f64::from(matrix.a), y + f64::from(matrix.d))]);
                }
                Command::DrawLineRect { matrix, .. } => {
                    let (x, y) = (matrix.tx.to_pixels(), matrix.ty.to_pixels());
                    let (right, below) = (x + f64::from(matrix.a), y + f64::from(matrix.d));
                    out.extend([(x, y), (right, y), (x, below), (right, below)]);
                }
                Command::Blend(layer, _) => outline_corners(layer, out),
                Command::RenderAlphaMask {
                    maskee_commands,
                    mask_commands,
                } => {
                    outline_corners(maskee_commands, out);
                    outline_corners(mask_commands, out);
                }
                _ => {}
            }
        }
    }

    /// Gives a shape its bitmap.
    struct Fill(BitmapHandle);

    impl BitmapSource for Fill {
        fn bitmap_size(&self, _: u16) -> Option<BitmapSize> {
            Some(BitmapSize {
                width: PICTURE.0,
                height: PICTURE.1,
            })
        }

        fn bitmap_handle(&self, _: u16, _: &mut dyn RenderBackend) -> Option<BitmapHandle> {
            Some(self.0.clone())
        }
    }

    /// Runs a test with 1 and with 4 samples a pixel.
    pub fn at_each_quality(test: impl Fn(&mut Compared)) {
        for quality in [StageQuality::Low, StageQuality::High] {
            let Some(mut compared) = Compared::new(quality) else {
                return;
            };
            test(&mut compared);
        }
    }

    fn pattern(seed: u32) -> Bitmap<'static> {
        let pixels = PICTURE.0 * PICTURE.1;
        let data: Vec<u8> = (0..pixels)
            .flat_map(|at| {
                let Color { r, g, b, .. } = tint(seed * pixels + at, 255);
                [r, g, b, 255]
            })
            .collect();
        Bitmap::new(PICTURE.0, PICTURE.1, BitmapFormat::Rgba, data)
    }

    /// A colour that has little to do with the one for the next number.
    pub fn tint(number: u32, alpha: u8) -> Color {
        Color::from_rgb(number.wrapping_add(1).wrapping_mul(0x9E37_79B1) >> 8, alpha)
    }

    /// Rounds to a twentieth of a pixel, which is as fine as Flash places
    /// things.
    fn twips(pixels: f64) -> Twips {
        Twips::new((pixels * 20.0).round() as i32)
    }

    pub fn box_matrix([x, y, width, height]: [f64; 4]) -> Matrix {
        Matrix::create_box(width as f32, height as f32, twips(x), twips(y))
    }

    pub fn moved(x: f64, y: f64) -> Transform {
        Transform {
            matrix: Matrix::translate(twips(x), twips(y)),
            ..Default::default()
        }
    }

    pub fn list(build: impl FnOnce(&mut CommandList)) -> CommandList {
        let mut commands = CommandList::new();
        build(&mut commands);
        commands
    }

    /// A rectangle given by its left and top edge, its width and its height.
    pub fn rect(commands: &mut CommandList, colour: Color, place: [f64; 4]) {
        commands.draw_rect(colour, box_matrix(place));
    }

    pub fn layer(
        commands: &mut CommandList,
        mode: BlendMode,
        build: impl FnOnce(&mut CommandList),
    ) {
        commands.blend(list(build), RenderBlendMode::Builtin(mode));
    }

    /// What `content` draws, seen through what `shape` draws.
    pub fn masked(
        commands: &mut CommandList,
        shape: impl Fn(&mut CommandList),
        content: impl FnOnce(&mut CommandList),
    ) {
        commands.push_mask();
        shape(commands);
        commands.activate_mask();
        content(commands);
        commands.deactivate_mask();
        shape(commands);
        commands.pop_mask();
    }

    pub fn picture_at(commands: &mut CommandList, picture: &BitmapHandle, x: f64, y: f64) {
        commands.render_bitmap(
            picture.clone(),
            moved(x, y),
            false,
            PixelSnapping::Never,
            PixelRegion::for_whole_size(PICTURE.0, PICTURE.1),
        );
    }

    /// Fills the stage with 64 squares of different colours, so that a pixel
    /// drawn in the wrong place shows.
    pub fn backdrop(commands: &mut CommandList) {
        for at in 0..64 {
            let place = [f64::from(at % 8) * 64.0, f64::from(at / 8) * 64.0];
            rect(commands, tint(at, 255), [place[0], place[1], 64.0, 64.0]);
        }
    }

    /// The backdrop, a square that changes with `step`, and `build` over it. The
    /// square covers (200, 200) to (260, 260).
    pub fn over_a_change(step: u32, build: impl FnOnce(&mut CommandList)) -> CommandList {
        list(|c| {
            backdrop(c);
            rect(c, tint(100 + step, 200), [200.0, 200.0, 60.0, 60.0]);
            build(c);
        })
    }

    /// An outline through `points`, in pixels.
    pub fn outline(
        fill: Option<swf::FillStyle>,
        line: Option<swf::LineStyle>,
        points: &[(i32, i32)],
    ) -> swf::Shape {
        let px = Twips::from_pixels_i32;
        let xs = || points.iter().map(move |point| px(point.0));
        let ys = || points.iter().map(move |point| px(point.1));
        let bounds = swf::Rectangle {
            x_min: xs().min().unwrap(),
            x_max: xs().max().unwrap(),
            y_min: ys().min().unwrap(),
            y_max: ys().max().unwrap(),
        };
        let mut shape = vec![swf::ShapeRecord::StyleChange(Box::new(
            swf::StyleChangeData {
                move_to: Some(swf::Point::new(px(points[0].0), px(points[0].1))),
                fill_style_0: None,
                fill_style_1: fill.is_some().then_some(1),
                line_style: line.is_some().then_some(1),
                new_styles: None,
            },
        ))];
        shape.extend(
            points
                .windows(2)
                .map(|pair| swf::ShapeRecord::StraightEdge {
                    delta: swf::PointDelta::new(
                        px(pair[1].0 - pair[0].0),
                        px(pair[1].1 - pair[0].1),
                    ),
                }),
        );
        swf::Shape {
            version: 4,
            id: 1,
            shape_bounds: bounds,
            edge_bounds: bounds,
            flags: swf::ShapeFlag::empty(),
            styles: swf::ShapeStyles {
                fill_styles: fill.into_iter().collect(),
                line_styles: line.into_iter().collect(),
            },
            shape,
        }
    }

    /// A rectangle of the size of the test picture, filled with it.
    pub fn filled_with_picture() -> swf::Shape {
        let (w, h) = (PICTURE.0 as i32, PICTURE.1 as i32);
        let scale = swf::Fixed16::from_f32(20.0);
        outline(
            Some(swf::FillStyle::Bitmap {
                id: 1,
                matrix: swf::Matrix::scale(scale, scale),
                is_smoothed: false,
                is_repeating: false,
            }),
            None,
            &[(0, 0), (w, 0), (w, h), (0, h), (0, 0)],
        )
    }

    pub const BLEND_MODES: [BlendMode; 14] = [
        BlendMode::Normal,
        BlendMode::Layer,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Lighten,
        BlendMode::Darken,
        BlendMode::Difference,
        BlendMode::Add,
        BlendMode::Subtract,
        BlendMode::Invert,
        BlendMode::Alpha,
        BlendMode::Erase,
        BlendMode::Overlay,
        BlendMode::HardLight,
    ];

    /// Numbers that look random and are the same in every run (SplitMix64).
    pub struct Numbers(pub u64);

    impl Numbers {
        /// A number from 0 up to but not including `end`.
        pub fn below(&mut self, end: u32) -> u32 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) % u64::from(end)) as u32
        }

        pub fn one_in(&mut self, end: u32) -> bool {
            self.below(end) == 0
        }
    }
}

/// The picture is the same when targets only cover a part of the stage.
mod small_targets {
    use ruffle_core::swf::{self, BlendMode, Color, Twips};
    use ruffle_render::backend::RenderBackend;
    use ruffle_render::bitmap::{PixelRegion, PixelSnapping};
    use ruffle_render::commands::{Command, CommandHandler, CommandList};
    use ruffle_render::matrix::Matrix;
    use ruffle_render::quality::StageQuality;
    use ruffle_render_wgpu::backend::DrawnFrame;

    use super::compared::*;

    #[test]
    fn small_changes_at_the_corners_and_in_the_middle() {
        const SPOTS: [(f64, f64); 6] = [
            (0.0, 0.0),
            (500.0, 0.0),
            (0.0, 500.0),
            (500.0, 500.0),
            (250.0, 250.0),
            (-6.0, 300.0),
        ];
        at_each_quality(|compared| {
            let scene = |changed: usize| {
                list(|c| {
                    backdrop(c);
                    for (at, (x, y)) in SPOTS.into_iter().enumerate() {
                        let colour = tint(at as u32 + u32::from(at < changed) * 50, 180);
                        rect(c, colour, [x, y, 12.0, 12.0]);
                    }
                })
            };
            compared.draw_full("the first frame", &scene(0));
            for changed in 1..=SPOTS.len() {
                let what = format!("spot {changed}");
                let [_, _, w, h] = compared.draw_part(&what, &scene(changed));
                assert!(w <= 20 && h <= 20, "{what}: {w} by {h}");
            }
            compared.draw("all the spots at once", &scene(0));
        });
    }

    #[test]
    fn a_given_rectangle_partly_off_the_stage() {
        at_each_quality(|compared| {
            let scene = |step| {
                list(|c| {
                    backdrop(c);
                    rect(c, tint(step, 180), [485.0, 495.0, 60.0, 60.0]);
                })
            };
            compared.draw_full("the first frame", &scene(1));
            compared.part.set_damage_rect(Some([480, 490, 200, 200]));
            let part = compared.draw_part("a given rectangle", &scene(2));
            assert_eq!(part, [480, 490, 32, 22]);
            compared.part.set_damage_rect(Some([600, 0, 10, 10]));
            compared.draw_full("a rectangle off the stage", &scene(3));
        });
    }

    #[test]
    fn a_moving_square_leaves_nothing_behind() {
        at_each_quality(|compared| {
            let scene = |step: u32| {
                list(|c| {
                    backdrop(c);
                    let at = f64::from(step);
                    rect(
                        c,
                        tint(7, 170),
                        [at * 9.35 - 20.0, at * 7.3 - 10.0, 21.0, 15.0],
                    );
                })
            };
            compared.draw_full("the first frame", &scene(0));
            for step in 1..55 {
                compared.draw_part(&format!("step {step}"), &scene(step));
            }
        });
    }

    #[test]
    fn every_blend_mode_around_a_change() {
        at_each_quality(|compared| {
            for mode in BLEND_MODES {
                let scene = |under, over| {
                    over_a_change(under, |c| {
                        // Inside the change, across its edge and outside of it.
                        for (at, place) in [
                            [210.0, 210.0, 30.0, 30.0],
                            [240.0, 180.0, 100.0, 45.0],
                            [400.0, 400.0, 50.0, 50.0],
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            layer(c, mode, |c| {
                                rect(c, tint(200 + at as u32 + over, 255), place);
                                let [x, y, w, h] = place;
                                rect(c, tint(210, 120), [x + 10.3, y + 5.0, w, h]);
                            });
                        }
                        layer(c, mode, |_| {});
                    })
                };
                compared.part.invalidate_frame();
                compared.draw_full(&format!("{mode:?}"), &scene(0, 0));
                compared.draw_part(&format!("{mode:?} over a change"), &scene(1, 0));
                compared.draw_part(&format!("{mode:?} with other layers"), &scene(1, 20));
            }
        });
    }

    #[test]
    fn alpha_and_erase_find_their_layer() {
        /// Draws an Alpha or Erase layer somewhere.
        type Place = fn(&mut CommandList, BlendMode);
        fn cut(c: &mut CommandList, mode: BlendMode) {
            layer(c, mode, |c| {
                rect(c, Color::from_rgb(0, 130), [220.0, 190.0, 70.0, 50.0]);
            });
        }
        let places: [(&str, Place); 4] = [
            ("directly in a Layer", |c, mode| {
                layer(c, BlendMode::Layer, |c| {
                    rect(c, tint(1, 220), [180.0, 180.0, 150.0, 150.0]);
                    cut(c, mode);
                });
            }),
            ("one level deeper", |c, mode| {
                layer(c, BlendMode::Layer, |c| {
                    rect(c, tint(1, 220), [150.0, 150.0, 200.0, 200.0]);
                    layer(c, BlendMode::Normal, |c| {
                        rect(c, tint(2, 220), [230.0, 210.0, 90.0, 20.0]);
                        cut(c, mode);
                    });
                });
            }),
            ("deeper, in a layer that draws nothing else", |c, mode| {
                layer(c, BlendMode::Layer, |c| {
                    rect(c, tint(1, 220), [150.0, 150.0, 200.0, 200.0]);
                    layer(c, BlendMode::Multiply, |c| cut(c, mode));
                });
            }),
            ("without a Layer", |c, mode| {
                rect(c, tint(1, 220), [180.0, 180.0, 150.0, 150.0]);
                cut(c, mode);
            }),
        ];
        at_each_quality(|compared| {
            for mode in [BlendMode::Alpha, BlendMode::Erase] {
                for (name, place) in places {
                    compared.part.invalidate_frame();
                    for step in 0..3 {
                        let what = format!("{mode:?} {name}, step {step}");
                        let scene = over_a_change(step, |c| place(c, mode));
                        if step == 0 {
                            compared.draw_full(&what, &scene);
                        } else {
                            compared.draw_part(&what, &scene);
                        }
                    }
                }
            }
        });
    }

    #[test]
    fn nested_blends_of_different_sizes() {
        at_each_quality(|compared| {
            for outer in BLEND_MODES {
                for inner in [BlendMode::Multiply, BlendMode::Add, BlendMode::Difference] {
                    let scene = |step: u32, deep: u32| {
                        over_a_change(step, |c| {
                            layer(c, outer, |c| {
                                rect(c, tint(1, 200), [100.0, 120.0, 300.0, 260.0]);
                                layer(c, inner, |c| {
                                    rect(c, tint(2, 200), [190.0, 230.0, 90.0, 40.0]);
                                    layer(c, BlendMode::Invert, |c| {
                                        rect(c, tint(3 + deep, 200), [250.0, 240.0, 9.0, 9.0]);
                                    });
                                    layer(c, BlendMode::HardLight, |c| {
                                        rect(c, tint(4 + deep, 200), [20.0, 20.0, 9.0, 9.0]);
                                    });
                                });
                            });
                        })
                    };
                    let what = format!("{inner:?} in {outer:?}");
                    compared.part.invalidate_frame();
                    compared.draw_full(&what, &scene(0, 0));
                    compared.draw_part(&format!("{what} over a change"), &scene(1, 0));
                    compared.draw_part(&format!("{what} with other layers"), &scene(1, 9));
                }
            }
        });
    }

    #[test]
    fn masks_and_blends_around_a_change() {
        type Place = fn(&mut CommandList);
        let wide = |c: &mut CommandList| rect(c, tint(5, 210), [150.0, 150.0, 200.0, 200.0]);
        let places: [(&str, Place); 7] = [
            ("a blend inside a mask", |c| {
                masked(
                    c,
                    |c| rect(c, Color::WHITE, [220.0, 180.0, 100.0, 60.0]),
                    |c| {
                        layer(c, BlendMode::Multiply, |c| {
                            rect(c, tint(1, 230), [210.0, 200.0, 60.0, 100.0]);
                        });
                        layer(c, BlendMode::Screen, |c| {
                            rect(c, tint(2, 230), [240.0, 170.0, 60.0, 100.0]);
                        });
                    },
                );
            }),
            ("a mask inside a blend", |c| {
                layer(c, BlendMode::Difference, |c| {
                    masked(
                        c,
                        |c| rect(c, Color::WHITE, [220.0, 180.0, 100.0, 60.0]),
                        |c| rect(c, tint(5, 210), [150.0, 150.0, 200.0, 200.0]),
                    );
                    rect(c, tint(3, 230), [205.0, 205.0, 10.0, 10.0]);
                });
            }),
            ("nested masks", |c| {
                masked(
                    c,
                    |c| rect(c, Color::WHITE, [180.0, 180.0, 100.0, 60.0]),
                    |c| {
                        masked(
                            c,
                            |c| rect(c, Color::WHITE, [220.0, 210.0, 100.0, 100.0]),
                            |c| rect(c, tint(5, 210), [150.0, 150.0, 200.0, 200.0]),
                        );
                        rect(c, tint(6, 120), [190.0, 150.0, 200.0, 65.0]);
                    },
                );
            }),
            ("a mask of two shapes, one of them outside", |c| {
                masked(
                    c,
                    |c| {
                        rect(c, Color::WHITE, [250.0, 250.0, 50.0, 50.0]);
                        rect(c, Color::WHITE, [400.0, 20.0, 50.0, 50.0]);
                    },
                    |c| rect(c, tint(5, 210), [0.0, 0.0, 512.0, 512.0]),
                );
            }),
            ("a mask outside of the change", |c| {
                masked(
                    c,
                    |c| rect(c, Color::WHITE, [400.0, 20.0, 50.0, 50.0]),
                    |c| rect(c, tint(5, 210), [0.0, 0.0, 512.0, 512.0]),
                );
            }),
            ("an empty mask", |c| {
                masked(
                    c,
                    |_| {},
                    |c| rect(c, tint(5, 210), [0.0, 0.0, 512.0, 512.0]),
                );
            }),
            ("an empty mask inside another", |c| {
                masked(
                    c,
                    |c| rect(c, Color::WHITE, [180.0, 180.0, 100.0, 60.0]),
                    |c| {
                        masked(
                            c,
                            |_| {},
                            |c| rect(c, tint(5, 210), [0.0, 0.0, 512.0, 512.0]),
                        );
                        rect(c, tint(6, 210), [190.0, 200.0, 40.0, 40.0]);
                    },
                );
            }),
        ];
        at_each_quality(|compared| {
            for (name, place) in places {
                let scene = |step| {
                    over_a_change(step, |c| {
                        place(c);
                        // What follows is no longer masked.
                        layer(c, BlendMode::Overlay, wide);
                    })
                };
                compared.part.invalidate_frame();
                compared.draw_full(name, &scene(0));
                compared.draw_part(name, &scene(1));
            }
        });
    }

    /// Ruffle draws such a layer into the stencil as a rectangle that is as
    /// large as the stage. The mask then hides nothing.
    #[test]
    fn a_layer_as_the_shape_of_a_mask() {
        at_each_quality(|compared| {
            for mode in [BlendMode::Layer, BlendMode::Add, BlendMode::Multiply] {
                let scene = |step| {
                    over_a_change(step, |c| {
                        masked(
                            c,
                            |c| {
                                layer(c, mode, |c| {
                                    rect(c, Color::WHITE, [220.0, 180.0, 100.0, 60.0]);
                                });
                            },
                            |c| rect(c, tint(5, 210), [100.0, 100.0, 300.0, 300.0]),
                        );
                    })
                };
                let what = format!("a mask of a {mode:?} layer");
                compared.part.invalidate_frame();
                compared.draw_full(&what, &scene(0));
                compared.draw_part(&what, &scene(1));
            }
        });
    }

    #[test]
    fn alpha_masks_that_overlap_or_not() {
        let places: [(&str, [f64; 4], [f64; 4]); 5] = [
            (
                "partly",
                [180.0, 180.0, 60.0, 60.0],
                [210.0, 220.0, 90.0, 90.0],
            ),
            (
                "not at all",
                [180.0, 180.0, 40.0, 40.0],
                [230.0, 230.0, 40.0, 40.0],
            ),
            (
                "outside of the change",
                [20.0, 20.0, 60.0, 60.0],
                [50.0, 50.0, 60.0, 60.0],
            ),
            ("with an empty maskee", [0.0; 4], [210.0, 220.0, 90.0, 90.0]),
            ("with an empty mask", [180.0, 180.0, 60.0, 60.0], [0.0; 4]),
        ];
        at_each_quality(|compared| {
            for (name, maskee, mask) in places {
                let half = |number, place: [f64; 4]| {
                    list(|c| {
                        if place != [0.0; 4] {
                            rect(c, tint(number, 160), place);
                        }
                    })
                };
                let scene = |step| {
                    over_a_change(step, |c| {
                        c.render_alpha_mask(half(1, maskee), half(2, mask));
                    })
                };
                let what = format!("alpha masks that overlap {name}");
                compared.part.invalidate_frame();
                compared.draw_full(&what, &scene(0));
                compared.draw_part(&what, &scene(1));
            }
        });
    }

    #[test]
    fn add_with_and_without_its_alpha() {
        at_each_quality(|compared| {
            // The difference only shows where nothing solid lies below.
            compared.clear = Color::from_rgba(0);
            let scene = |step| {
                list(|c| {
                    rect(c, tint(step, 120), [200.0, 200.0, 60.0, 60.0]);
                    layer(c, BlendMode::Add, |c| {
                        rect(c, tint(5, 150), [180.0, 230.0, 200.0, 50.0]);
                    });
                    layer(c, BlendMode::Layer, |c| {
                        layer(c, BlendMode::Add, |c| {
                            rect(c, tint(6, 150), [220.0, 180.0, 20.0, 200.0]);
                        });
                    });
                })
            };
            let mut pictures = Vec::new();
            for keep in [false, true] {
                compared.set_add_keeps_alpha(keep);
                compared.draw_full(&format!("alpha kept: {keep}"), &scene(0));
                compared.draw_part(&format!("alpha kept: {keep}"), &scene(1));
                pictures.push(compared.picture());
            }
            assert!(pictures[0] != pictures[1], "the setting does nothing");
        });
    }

    /// Letters are parts of one texture, side by side, and share a draw call.
    /// They look the same as when each one has its own, which it gets when it is
    /// enlarged by a ten-millionth.
    #[test]
    fn letters_that_share_a_draw_call() {
        use ruffle_core::swf::ColorTransform;
        use ruffle_render::transform::Transform;
        at_each_quality(|compared| {
            let (one, other) = (compared.new_picture(1), compared.new_picture(2));
            let page = |step: u32, scale: f32| {
                list(|c| {
                    backdrop(c);
                    for at in 0..1500 {
                        let picture = if at % 400 < 390 { &one } else { &other };
                        let part = PixelRegion::for_region(at % 13, at % 7, 9, 8);
                        // Some of them lie between pixels.
                        let shift = if at % 97 == 0 { 0.35 } else { 0.0 };
                        let place = moved(
                            f64::from(at % 55) * 9.0 + shift,
                            f64::from(at / 55) * 18.0 + shift,
                        );
                        c.render_bitmap(
                            picture.clone(),
                            Transform {
                                matrix: Matrix {
                                    a: scale,
                                    ..place.matrix
                                },
                                color_transform: ColorTransform::multiply_from(tint(at / 90, 200)),
                                ..place
                            },
                            false,
                            PixelSnapping::Never,
                            part,
                        );
                        if at % 300 == 299 {
                            rect(
                                c,
                                tint(at + step, 120),
                                [f64::from(at) / 4.0, 90.0, 60.0, 200.0],
                            );
                        }
                    }
                })
            };
            compared.draw_full("one call each", &page(0, 1.0 + f32::EPSILON));
            let wanted = compared.picture();
            compared.draw("shared calls", &page(0, 1.0));
            assert!(wanted == compared.picture(), "the letters look different");
            for step in 1..4 {
                compared.draw_part(&format!("step {step}"), &page(step, 1.0));
            }
        });
    }

    #[test]
    fn bitmaps_between_pixels() {
        at_each_quality(|compared| {
            let picture = compared.new_picture(1);
            for snapping in [
                PixelSnapping::Always,
                PixelSnapping::Auto,
                PixelSnapping::Never,
            ] {
                let scene = |step: u32| {
                    over_a_change(step, |c| {
                        // They cross each edge of the change, and one moves.
                        for (at, (x, y)) in [
                            (190.3, 210.65),
                            (250.65, 220.3),
                            (215.3, 195.3),
                            (220.65, 252.65),
                            (300.3 + f64::from(step) * 0.35, 220.3),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            c.render_bitmap(
                                picture.clone(),
                                moved(x, y),
                                at % 2 == 0,
                                snapping,
                                PixelRegion::for_whole_size(PICTURE.0, PICTURE.1),
                            );
                        }
                    })
                };
                compared.part.invalidate_frame();
                compared.draw_full(&format!("{snapping:?}"), &scene(0));
                for step in 1..5 {
                    compared.draw_part(&format!("{snapping:?}, step {step}"), &scene(step));
                }
            }
        });
    }

    #[test]
    fn strokes_and_lines_across_the_edges_of_a_target() {
        at_each_quality(|compared| {
            let picture = compared.new_picture(1);
            let line = swf::LineStyle::new()
                .with_width(Twips::from_pixels_i32(10))
                .with_color(tint(3, 200))
                .with_start_cap(swf::LineCapStyle::None)
                .with_end_cap(swf::LineCapStyle::None);
            // The corners of this stroke lie on whole pixels, because its sides
            // are as 3 to 4 to 5.
            let slanted = outline(None, Some(line.clone()), &[(60, 60), (360, 460)]);
            let slanted = compared.new_shape(&slanted, &picture);
            let bent = line.with_join_style(swf::LineJoinStyle::Bevel);
            let bent = outline(None, Some(bent), &[(40, 300), (300, 300), (300, 40)]);
            let bent = compared.new_shape(&bent, &picture);
            let scene = |x: u32, y: u32, step: u32| {
                list(|c| {
                    backdrop(c);
                    c.render_shape(slanted.clone(), moved(0.0, 0.0));
                    c.render_shape(bent.clone(), moved(0.0, 0.0));
                    c.draw_line(tint(8, 255), box_matrix([30.0, 150.0, 400.0, 1.0]));
                    c.draw_line(
                        tint(9, 255),
                        Matrix {
                            a: 0.0,
                            b: 400.0,
                            c: -1.0,
                            d: 0.0,
                            tx: Twips::from_pixels_i32(150),
                            ty: Twips::from_pixels_i32(30),
                        },
                    );
                    c.draw_line_rect(tint(10, 255), box_matrix([90.0, 90.0, 230.0, 220.0]));
                    let place = [f64::from(x), f64::from(y), 9.0, 9.0];
                    rect(c, tint(20 + step, 140), place);
                })
            };
            for y in (30..480).step_by(75) {
                for x in (30..480).step_by(75) {
                    let what = format!("a change at ({x}, {y})");
                    compared.part.invalidate_frame();
                    compared.draw_full(&what, &scene(x, y, 0));
                    compared.draw_part(&what, &scene(x, y, 1));
                }
            }
        });
    }

    /// Lines that lie between two pixels, or are slanted.
    #[test]
    fn uneven_lines_across_the_edges_of_a_target() {
        at_each_quality(|compared| {
            let scene = |x: u32, y: u32, step: u32| {
                list(|c| {
                    backdrop(c);
                    for i in 0..12 {
                        let at = 20.3 + f64::from(i) * 40.0;
                        c.draw_line(tint(8, 255), box_matrix([10.5, at, 480.0, 1.0]));
                        c.draw_line(
                            tint(9, 255),
                            Matrix {
                                a: 450.0,
                                b: 130.0,
                                c: 0.0,
                                d: 1.0,
                                tx: Twips::from_pixels(12.35),
                                ty: Twips::from_pixels(at),
                            },
                        );
                    }
                    c.draw_line_rect(tint(10, 255), box_matrix([90.5, 90.5, 230.0, 220.0]));
                    let place = [f64::from(x), f64::from(y), 9.0, 9.0];
                    rect(c, tint(20 + step, 140), place);
                })
            };
            for y in (30..480).step_by(37) {
                for x in (30..480).step_by(75) {
                    let what = format!("a change at ({x}, {y})");
                    compared.part.invalidate_frame();
                    compared.draw_full(&what, &scene(x, y, 0));
                    compared.draw_part(&what, &scene(x, y, 1));
                }
            }
        });
    }

    /// Such a transform needs a target of the whole stage. The damage still
    /// limits what is copied from it.
    #[test]
    fn a_transform_with_depth() {
        at_each_quality(|compared| {
            let picture = compared.new_picture(1);
            let shape = compared.new_shape(&filled_with_picture(), &picture);
            let scene = |step, depth| {
                over_a_change(step, |c| {
                    let mut transform = moved(215.0, 215.0);
                    transform.tz = depth;
                    c.render_shape(shape.clone(), transform);
                    layer(c, BlendMode::Multiply, |c| {
                        rect(c, tint(5, 210), [190.0, 190.0, 40.0, 40.0]);
                    });
                })
            };
            compared.draw_full("the first frame", &scene(0, 40.0));
            compared.draw_part("a change below", &scene(1, 40.0));
            compared.draw_full("a change of the depth", &scene(1, 60.0));
        });
    }

    #[test]
    fn another_size_or_quality_between_changes() {
        at_each_quality(|compared| {
            let scene = |step| {
                over_a_change(step, |c| {
                    layer(c, BlendMode::HardLight, |c| {
                        rect(c, tint(5, 210), [190.0, 190.0, 400.0, 40.0]);
                    });
                })
            };
            let quality = compared.quality;
            let mut step = 0;
            compared.draw_full("the first frame", &scene(step));
            for (width, height) in [(700, 530), (512, 600), (STAGE, STAGE)] {
                compared.resize(width, height);
                compared.draw_full(&format!("{width} by {height}"), &scene(step));
                for quality in [StageQuality::Low, StageQuality::High, quality] {
                    step += 1;
                    compared.draw_part(&format!("{width} by {height}"), &scene(step));
                    compared.change_quality(quality);
                    compared.draw_full("another quality", &scene(step));
                }
            }
        });
    }

    /// Everything the random lists draw with.
    struct Art {
        picture: ruffle_render::bitmap::BitmapHandle,
        shape: ruffle_render::backend::ShapeHandle,
    }

    /// Mostly something small, and mostly on the stage. The fractions are never
    /// a half, because the edge of a texel would then lie on the middle of a
    /// pixel and could count for either side.
    fn random_place(numbers: &mut Numbers) -> [f64; 4] {
        let mut start = || {
            let fraction = [0.0, 0.3, 0.65][numbers.below(3) as usize];
            f64::from(numbers.below(560)) - 40.0 + fraction
        };
        let (x, y) = (start(), start());
        let largest = if numbers.one_in(8) { 300 } else { 70 };
        let mut side = || f64::from(1 + numbers.below(largest));
        [x, y, side(), side()]
    }

    fn random_colour(numbers: &mut Numbers) -> Color {
        let alpha = [255, 255, 160, 90][numbers.below(4) as usize];
        tint(numbers.below(1000), alpha)
    }

    fn random_drawing(numbers: &mut Numbers, art: &Art, c: &mut CommandList) {
        let place = random_place(numbers);
        let colour = random_colour(numbers);
        match numbers.below(8) {
            0 if numbers.one_in(2) => picture_at(c, &art.picture, place[0], place[1]),
            0 => c.render_bitmap(
                art.picture.clone(),
                moved(place[0], place[1]),
                false,
                PixelSnapping::Never,
                PixelRegion::for_region(3, 2, 1 + numbers.below(20), 1 + numbers.below(12)),
            ),
            1 => {
                let mut transform = moved(place[0], place[1]);
                if numbers.one_in(20) {
                    transform.tz = 30.0;
                }
                c.render_shape(art.shape.clone(), transform);
            }
            2 => c.draw_line(colour, box_matrix(place.map(f64::floor))),
            3 => c.draw_line_rect(colour, box_matrix(place.map(f64::floor))),
            _ => rect(c, colour, place),
        }
    }

    fn random_list(numbers: &mut Numbers, art: &Art, depth: u32, most: u32) -> CommandList {
        list(|c| {
            for _ in 0..numbers.below(most + 1) {
                random_command(numbers, art, depth, c);
            }
        })
    }

    fn random_command(numbers: &mut Numbers, art: &Art, depth: u32, c: &mut CommandList) {
        let kind = if depth == 0 { 9 } else { numbers.below(10) };
        match kind {
            0..=2 => {
                let mode = BLEND_MODES[numbers.below(BLEND_MODES.len() as u32) as usize];
                let content = random_list(numbers, art, depth - 1, 3);
                layer(c, mode, |c| *c = content);
            }
            3 | 4 => {
                let shape = list(|c| {
                    for _ in 0..numbers.below(3) {
                        random_drawing(numbers, art, c);
                    }
                    if numbers.one_in(20) {
                        layer(c, BlendMode::Layer, |c| random_drawing(numbers, art, c));
                    }
                });
                let content = random_list(numbers, art, depth - 1, 3);
                let add = |c: &mut CommandList, more: &CommandList| {
                    c.commands.extend(more.commands.iter().cloned());
                };
                masked(c, |c| add(c, &shape), |c| add(c, &content));
            }
            5 => {
                let maskee = random_list(numbers, art, depth - 1, 2);
                let mask = random_list(numbers, art, depth - 1, 2);
                c.render_alpha_mask(maskee, mask);
            }
            _ => random_drawing(numbers, art, c),
        }
    }

    /// Changes one drawing command somewhere in the list, if it meets one.
    fn change_one(numbers: &mut Numbers, commands: &mut [Command]) {
        if commands.is_empty() {
            return;
        }
        let at = numbers.below(commands.len() as u32) as usize;
        match &mut commands[at] {
            Command::Blend(layer, _) => change_one(numbers, &mut layer.commands),
            Command::RenderAlphaMask {
                maskee_commands,
                mask_commands,
            } => {
                let half = if numbers.one_in(2) {
                    maskee_commands
                } else {
                    mask_commands
                };
                change_one(numbers, &mut half.commands);
            }
            Command::DrawRect { color, matrix } => {
                if numbers.one_in(2) {
                    *color = random_colour(numbers);
                } else {
                    *matrix = box_matrix(random_place(numbers));
                }
            }
            Command::RenderBitmap { transform, .. } | Command::RenderShape { transform, .. } => {
                transform.matrix.tx += Twips::from_pixels_i32(5);
            }
            _ => {}
        }
    }

    #[test]
    fn random_lists_changed_at_random() {
        random_lists(0..120, 1);
    }

    /// Between two frames a list changes in up to four places, which then are
    /// drawn as several parts.
    #[test]
    fn random_lists_changed_in_several_places() {
        random_lists(1000..1120, 4);
    }

    /// Draws random lists, each changed a few times at random, in up to
    /// `at_once` places between two frames. The time limit only matters for a
    /// very slow GPU.
    fn random_lists(seeds: std::ops::Range<u32>, at_once: u32) {
        const STEPS: u32 = 8;
        const TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(40);
        let started = std::time::Instant::now();
        let Some(mut low) = Compared::new(StageQuality::Low) else {
            return;
        };
        let mut high = Compared::new(StageQuality::High).unwrap();
        let (mut frames, mut parts, mut several) = (0, 0, 0);
        let mut all = true;
        for seed in seeds {
            if started.elapsed() > TIME_LIMIT {
                println!("stopped before seed {seed} because of the time");
                all = false;
                break;
            }
            let compared = if seed % 2 == 0 { &mut low } else { &mut high };
            let mut numbers = Numbers(u64::from(seed));
            compared.clear = if numbers.one_in(3) {
                Color::from_rgba(0)
            } else {
                random_colour(&mut numbers)
            };
            compared.part.invalidate_frame();
            let picture = compared.new_picture(seed);
            let shape = compared.new_shape(&filled_with_picture(), &picture);
            let art = Art { picture, shape };
            // Each item is one command, or all the commands of one mask.
            let mut items: Vec<CommandList> = (0..3 + numbers.below(8))
                .map(|_| list(|c| random_command(&mut numbers, &art, 3, c)))
                .collect();
            for step in 0..STEPS {
                let changes = match step {
                    0 => 0,
                    _ if at_once == 1 => 1,
                    _ => 1 + numbers.below(at_once),
                };
                for _ in 0..changes {
                    let at = numbers.below(items.len() as u32) as usize;
                    let new = list(|c| random_command(&mut numbers, &art, 3, c));
                    match numbers.below(8) {
                        0 => items.insert(at, new),
                        1 if items.len() > 1 => drop(items.remove(at)),
                        2 => items[at] = new,
                        3 => {
                            let other = numbers.below(items.len() as u32) as usize;
                            items.swap(at, other);
                        }
                        4 => compared.write_picture(&art.picture, seed * STEPS + step + 1000),
                        _ => change_one(&mut numbers, &mut items[at].commands),
                    }
                }
                let commands = list(|c| {
                    for item in &items {
                        c.commands.extend(item.commands.iter().cloned());
                    }
                });
                let drawn = compared.draw(&format!("seed {seed}, step {step}"), &commands);
                frames += u32::from(drawn.is_some());
                if let Some(DrawnFrame::Part(drawn)) = drawn {
                    parts += 1;
                    several += u32::from(drawn.as_slice().len() > 1);
                }
            }
        }
        println!(
            "{parts} of {frames} random frames drew a part and {several} of them several, in {:?}",
            started.elapsed()
        );
        // They are rare, so a slow GPU may not get to that many in time.
        if at_once > 1 && all {
            assert!(several > 20, "only {several} frames drew several parts");
        }
        assert!(frames > 100, "only {frames} frames were compared");
        assert!(parts * 4 > frames, "only {parts} of {frames} drew a part");
    }
}

/// A written texture and a change inside a mask only redraw what they change.
mod small_damage {
    use ruffle_core::swf::{self, BlendMode, Color};
    use ruffle_render::backend::{RenderBackend, ShapeHandle};
    use ruffle_render::bitmap::{BitmapHandle, PixelRegion};
    use ruffle_render::commands::{CommandHandler, CommandList};
    use ruffle_render::filters::Filter;
    use ruffle_render::quality::StageQuality;
    use ruffle_render_wgpu::backend::{DrawnFrame, DrawnParts, FullReason};

    use super::compared::*;

    #[test]
    fn a_written_picture_is_drawn_again_where_it_is_used() {
        type Place = fn(&mut CommandList, &BitmapHandle, &ShapeHandle);
        fn window(c: &mut CommandList) {
            rect(c, Color::WHITE, [220.0, 180.0, 20.0, 60.0]);
        }
        let places: [(&str, Place); 7] = [
            ("a bitmap", |c, picture, _| {
                picture_at(c, picture, 210.0, 210.0)
            }),
            ("a filled shape", |c, _, shape| {
                c.render_shape(shape.clone(), moved(210.3, 210.0))
            }),
            ("in a blend", |c, picture, _| {
                layer(c, BlendMode::Multiply, |c| {
                    picture_at(c, picture, 210.0, 210.0)
                });
            }),
            ("a shape in two blends", |c, _, shape| {
                layer(c, BlendMode::Layer, |c| {
                    rect(c, tint(5, 200), [100.0, 100.0, 300.0, 300.0]);
                    layer(c, BlendMode::Screen, |c| {
                        c.render_shape(shape.clone(), moved(210.0, 210.0));
                    });
                });
            }),
            ("in a mask", |c, picture, _| {
                masked(c, window, |c| picture_at(c, picture, 210.0, 210.0));
            }),
            ("in a blend in a mask", |c, picture, _| {
                masked(c, window, |c| {
                    layer(c, BlendMode::Add, |c| picture_at(c, picture, 210.0, 210.0));
                });
            }),
            ("in an alpha mask", |c, picture, _| {
                c.render_alpha_mask(
                    list(|c| picture_at(c, picture, 210.0, 210.0)),
                    list(|c| rect(c, tint(1, 130), [220.0, 180.0, 60.0, 60.0])),
                );
            }),
        ];
        at_each_quality(|compared| {
            let picture = compared.new_picture(0);
            let shape = compared.new_shape(&filled_with_picture(), &picture);
            for (name, place) in places {
                let scene = |step| {
                    over_a_change(step, |c| {
                        place(c, &picture, &shape);
                        rect(c, tint(9, 100), [0.0, 205.0, 512.0, 10.0]);
                    })
                };
                compared.part.invalidate_frame();
                compared.draw_full(name, &scene(0));
                for seed in 1..4 {
                    let before = compared.picture();
                    compared.write_picture(&picture, seed);
                    let [x, y, w, h] = compared.draw_part(name, &scene(0));
                    assert!(before != compared.picture(), "{name}: nothing changed");
                    assert!(x >= 200 && y >= 200 && w <= 40 && h <= 30, "{name}");
                    assert_eq!(compared.part.take_full_reason(), None);
                    assert_eq!(compared.draw(name, &scene(0)), None, "{name}: drawn again");
                }
                // Together with another change.
                compared.write_picture(&picture, 4);
                compared.draw_part(name, &scene(1));
            }
        });
    }

    #[test]
    fn a_written_picture_that_is_not_shown_changes_nothing() {
        at_each_quality(|compared| {
            let picture = compared.new_picture(0);
            let scene = |shown: bool| {
                over_a_change(0, |c| {
                    if shown {
                        picture_at(c, &picture, 210.0, 210.0);
                    }
                })
            };
            compared.draw_full("the first frame", &scene(false));
            compared.write_picture(&picture, 1);
            assert_eq!(compared.draw("not shown", &scene(false)), None);
            compared.draw_part("shown at last", &scene(true));
            // Written in the frame that stops showing it.
            compared.write_picture(&picture, 2);
            compared.draw_part("no longer shown", &scene(false));
        });
    }

    #[test]
    fn a_picture_that_the_renderer_draws_into() {
        at_each_quality(|compared| {
            let picture = compared.new_picture(0);
            let other = compared.new_picture(1);
            let scene = over_a_change(0, |c| picture_at(c, &picture, 210.0, 210.0));
            compared.draw_full("the first frame", &scene);
            for step in 0..3 {
                let commands = list(|c| rect(c, tint(step, 255), [3.0, 3.0, 9.0, 9.0]));
                let _ = compared.part.render_offscreen(
                    picture.clone(),
                    commands,
                    StageQuality::Low,
                    PixelRegion::for_whole_size(PICTURE.0, PICTURE.1),
                );
                compared.draw_part("drawn into", &scene);
            }
            let blur = Filter::BlurFilter(swf::BlurFilter {
                blur_x: swf::Fixed16::from_f32(4.0),
                blur_y: swf::Fixed16::from_f32(4.0),
                flags: swf::BlurFilterFlags::from_passes(1),
            });
            let before = compared.picture();
            let _ =
                compared
                    .part
                    .apply_filter(other, (0, 0), PICTURE, picture.clone(), (0, 0), blur);
            compared.draw_part("filtered into", &scene);
            assert!(before != compared.picture(), "the filter did nothing");
        });
    }

    /// A cached or filtered picture that changes comes along with the frame.
    #[test]
    fn a_cached_picture_is_drawn_again_where_it_is_shown() {
        use ruffle_render::backend::BitmapCacheEntry;
        at_each_quality(|compared| {
            let picture = compared.new_picture(0);
            let blur = Filter::BlurFilter(swf::BlurFilter {
                blur_x: swf::Fixed16::from_f32(4.0),
                blur_y: swf::Fixed16::from_f32(4.0),
                flags: swf::BlurFilterFlags::from_passes(1),
            });
            let entry = |step: u32, filters: Vec<Filter>| BitmapCacheEntry {
                handle: picture.clone(),
                commands: list(|c| rect(c, tint(step, 255), [3.0, 3.0, 9.0, 9.0])),
                clear: Color::from_rgba(0),
                filters,
            };
            let shown = over_a_change(0, |c| picture_at(c, &picture, 210.0, 210.0));
            let hidden = over_a_change(0, |_| {});
            compared.draw_full("the first frame", &shown);
            for (step, filters) in [(1, vec![]), (2, vec![blur.clone()]), (3, vec![blur.clone()])] {
                let before = compared.picture();
                // The renderer of the reference reads the same texture.
                compared.part.submit_frame(
                    compared.clear,
                    shown.clone(),
                    vec![entry(step, filters)],
                );
                let drawn = compared.part.take_drawn_frame();
                let Some(DrawnFrame::Part(parts)) = drawn else {
                    panic!("step {step} drew {drawn:?}");
                };
                let [_, _, width, height] = parts.bounds();
                assert!(width < 64 && height < 64, "{width} by {height}");
                assert_eq!(compared.draw("shown", &shown), None);
                assert!(before != compared.picture(), "step {step} changed nothing");
            }
            // It is drawn while nothing shows it, and is right once it is shown.
            compared.draw("taken away", &hidden);
            compared
                .part
                .submit_frame(compared.clear, hidden.clone(), vec![entry(9, vec![blur])]);
            assert_eq!(
                compared.part.take_drawn_frame(),
                Some(DrawnFrame::Part(DrawnParts::one([0, 0, 1, 1])))
            );
            compared.draw("still away", &hidden);
            compared.draw_part("shown again", &shown);
        });
    }

    #[test]
    fn the_host_and_a_given_rectangle_still_draw_everything() {
        at_each_quality(|compared| {
            let picture = compared.new_picture(0);
            let scene = |step| over_a_change(step, |c| picture_at(c, &picture, 400.0, 400.0));
            compared.draw_full("the first frame", &scene(0));

            compared.part.invalidate_frame();
            compared.draw_full("asked for by the host", &scene(0));
            let reason = compared.part.take_full_reason();
            assert_eq!(reason, Some(FullReason::HostRequest));

            // The rectangle leaves out the picture that was written.
            compared.write_picture(&picture, 1);
            compared.part.set_damage_rect(Some([190, 190, 80, 80]));
            compared.draw_full("a given rectangle", &scene(1));
            let reason = compared.part.take_full_reason();
            assert_eq!(reason, Some(FullReason::GivenRect));
        });
    }

    #[test]
    fn changes_inside_masks() {
        at_each_quality(|compared| {
            // Two letters in a text field, which lies in a window.
            let scene = |letter, field: f64, windows: u32| {
                list(|c| {
                    backdrop(c);
                    for window in 0..windows {
                        let left = 100.0 + 90.0 * f64::from(window);
                        masked(
                            c,
                            |c| rect(c, Color::WHITE, [left, 100.0, 80.0, 60.0]),
                            |c| {
                                rect(c, tint(1, 180), [0.0, 0.0, 512.0, 512.0]);
                                masked(
                                    c,
                                    |c| {
                                        rect(c, Color::WHITE, [left + 10.0, 110.0, field, 20.0]);
                                    },
                                    |c| {
                                        rect(c, tint(2, 255), [left + 12.0, 112.0, 9.0, 15.0]);
                                        let place = [left + 32.0, 112.0, 9.3, 25.0];
                                        rect(c, tint(letter, 255), place);
                                    },
                                );
                            },
                        );
                    }
                    rect(c, tint(3, 120), [130.0, 90.0, 20.0, 90.0]);
                })
            };
            compared.draw_full("the first frame", &scene(10, 60.0, 1));

            let before = compared.picture();
            let [_, _, w, h] = compared.draw_part("another letter", &scene(11, 60.0, 1));
            assert!(before != compared.picture(), "the letter does not show");
            assert!(w <= 20 && h <= 34, "{w} by {h}");

            for field in [25.0, 5.0, 35.65, 70.0] {
                let [_, _, w, h] = compared.draw_part("another field", &scene(11, field, 1));
                assert!(w <= 80 && h <= 40, "{w} by {h}");
            }
            for windows in [2, 4, 3, 0, 1, 0] {
                let what = format!("{windows} windows");
                // Each window also holds a square of the size of the stage.
                compared.draw(&what, &scene(11, 60.0, windows));
            }
        });
    }

    /// Two corners of the stage change at the same time. Between them in the list
    /// stand a blend and a mask that reach into both corners.
    #[test]
    fn changes_far_apart_are_drawn_apart() {
        at_each_quality(|compared| {
            let scene = |near: u32, far: u32, extra: bool, swapped: bool| {
                list(|c| {
                    backdrop(c);
                    rect(c, tint(near, 180), [20.0, 20.0, 30.0, 30.0]);
                    if extra {
                        rect(c, tint(70, 180), [30.0, 5.0, 12.3, 60.0]);
                    }
                    layer(c, BlendMode::Multiply, |c| {
                        rect(c, tint(5, 255), [40.0, 40.0, 430.0, 430.0]);
                    });
                    masked(
                        c,
                        |c| rect(c, Color::WHITE, [35.0, 35.0, 440.0, 440.0]),
                        |c| {
                            rect(c, tint(6, 90), [0.0, 0.0, 512.0, 512.0]);
                            rect(c, tint(far, 180), [460.0, 460.0, 30.3, 30.0]);
                        },
                    );
                    let mut pair = [
                        (tint(8, 255), [455.0, 470.0, 20.0, 9.0]),
                        (tint(9, 255), [465.0, 465.0, 9.0, 20.0]),
                    ];
                    if swapped {
                        pair.reverse();
                    }
                    for (colour, place) in pair {
                        rect(c, colour, place);
                    }
                })
            };
            compared.draw_full("the first frame", &scene(100, 200, false, false));
            for (step, (near, far, extra, swapped)) in [
                (101, 201, false, false),
                (102, 202, true, false),
                (102, 202, false, true),
                (103, 203, true, true),
                (104, 204, false, false),
            ]
            .into_iter()
            .enumerate()
            {
                let commands = scene(near, far, extra, swapped);
                let drawn = compared.draw(&format!("step {step}"), &commands);
                let Some(DrawnFrame::Part(parts)) = drawn else {
                    panic!("step {step} drew {drawn:?}");
                };
                assert_eq!(parts.as_slice().len(), 2, "step {step} drew {parts:?}");
                assert!(parts.pixels() < 20_000, "step {step} drew {parts:?}");
            }
        });
    }

    #[test]
    fn a_mask_that_comes_and_goes() {
        at_each_quality(|compared| {
            let scene = |has_mask: bool, x: f64| {
                over_a_change(0, |c| {
                    let content = |c: &mut CommandList| {
                        rect(c, tint(5, 200), [210.0, 210.0, 90.0, 30.0]);
                    };
                    let shape = |c: &mut CommandList| {
                        rect(c, Color::WHITE, [x, 200.0, 40.0, 20.0]);
                    };
                    if has_mask {
                        masked(c, shape, content);
                    } else {
                        content(c);
                    }
                    masked(c, shape, |c| {
                        rect(c, tint(6, 200), [200.0, 190.0, 90.0, 20.0]);
                    });
                })
            };
            compared.draw_full("the first frame", &scene(false, 230.0));
            for (step, (has_mask, x)) in [
                (true, 230.0),
                (true, 250.3),
                (false, 250.3),
                (false, 215.0),
                (true, 240.0),
            ]
            .into_iter()
            .enumerate()
            {
                compared.draw_part(&format!("step {step}"), &scene(has_mask, x));
            }
        });
    }

    #[test]
    fn a_change_off_the_stage_draws_nothing() {
        at_each_quality(|compared| {
            let scene = |step: u32| {
                over_a_change(0, |c| {
                    let x = 600.0 + f64::from(step);
                    rect(c, tint(step, 255), [x, 20.0, 50.0, 50.0]);
                })
            };
            compared.draw_full("the first frame", &scene(0));
            assert_eq!(compared.draw("off the stage", &scene(1)), None);
            // What was left out is remembered.
            let shown = over_a_change(0, |c| rect(c, tint(1, 255), [20.0, 20.0, 50.0, 50.0]));
            compared.draw_part("on the stage", &shown);
        });
    }
}

/// Draws the movie `OPENHERO_TEXT_SWF` with its letters as shapes and from
/// pictures, at each quality, and writes the pixels next to it.
#[test]
#[ignore = "writes pictures to look at"]
fn text_both_ways() {
    let Some(path) = std::env::var_os("OPENHERO_TEXT_SWF").map(std::path::PathBuf::from) else {
        return;
    };
    let bytes = std::fs::read(&path).unwrap();
    let data = SwfMovieData::from_data(&bytes, "file:///text.swf".into(), None, None).unwrap();
    let (w, h) = (
        data.width().to_pixels() as u32,
        data.height().to_pixels() as u32,
    );
    for (name, quality) in [("2x", StageQuality::Medium), ("4x", StageQuality::High)] {
        for pictures in [false, true] {
            let (renderer, _) = build_renderer(w, h, None, "text").unwrap();
            let player = PlayerBuilder::new()
                .with_renderer(renderer)
                .with_movie(data.clone())
                .with_viewport_dimensions(w, h, 1.0)
                .with_quality(quality)
                .with_autoplay(true)
                .build();
            let mut player = player.lock().unwrap();
            player.set_window_mode("transparent");
            player.mutate_with_update_context(|ctx| ctx.library.small_text().turn(pictures));
            player.tick(FloatDuration::from_std(FRAME));
            let started = Instant::now();
            assert!(player.render());
            let took = started.elapsed();
            let way = if pictures { "pictures" } else { "shapes" };
            eprintln!("{name} {way}: {took:?}");
            let out = path.with_file_name(format!("{name}-{way}-{w}x{h}.rgba"));
            std::fs::write(out, picture(&mut player)).unwrap();
        }
    }
}

/// Plays the movie `OPENHERO_BUSY_SWF`, a page of still text on which little
/// moves, and prints what a frame costs the processor.
#[test]
#[ignore = "prints timings"]
fn frame_cost_of_small_changes_on_a_page_of_text() {
    use ruffle_render::backend::RenderBackend as _;
    let Some(path) = std::env::var_os("OPENHERO_BUSY_SWF") else {
        return;
    };
    let bytes = std::fs::read(&path).unwrap();
    let data = SwfMovieData::from_data(&bytes, "file:///busy.swf".into(), None, None).unwrap();
    let (w, h) = (1280, 800);
    for pictures in [false, true] {
        for whole in [true, false] {
            let (renderer, _) = build_renderer(w, h, None, "busy").unwrap();
            let player = PlayerBuilder::new()
                .with_renderer(renderer)
                .with_movie(data.clone())
                .with_viewport_dimensions(w, h, 1.0)
                .with_quality(StageQuality::High)
                .with_autoplay(true)
                .build();
            let mut player = player.lock().unwrap();
            player.set_window_mode("transparent");
            player.mutate_with_update_context(|ctx| ctx.library.small_text().turn(pictures));
            let (mut took, mut pixels) = (Vec::new(), 0);
            for frame in 0..34 {
                player.tick(FloatDuration::from_std(FRAME));
                if whole {
                    crate::hud_renderer(&mut player).unwrap().invalidate_frame();
                }
                let started = Instant::now();
                assert!(player.render());
                let spent = started.elapsed();
                picture_ready(&mut player);
                let drawn = match crate::hud_renderer(&mut player).unwrap().take_drawn_frame() {
                    Some(ruffle_render_wgpu::backend::DrawnFrame::Part(parts)) => parts.pixels(),
                    Some(ruffle_render_wgpu::backend::DrawnFrame::Full) => u64::from(w * h),
                    None => 0,
                };
                if frame >= 4 {
                    took.push(spent);
                    pixels += drawn;
                }
            }
            took.sort();
            eprintln!(
                "letters as {}, {}: {:?} a frame (median), {:?} at worst, {:.1}% of the pixels",
                if pictures { "pictures" } else { "shapes" },
                if whole { "all drawn" } else { "small parts" },
                took[took.len() / 2],
                took[took.len() - 1],
                100.0 * pixels as f64 / (30.0 * f64::from(w * h)),
            );
        }
    }
}
