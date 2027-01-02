//! Makes textures on the graphics card, several at a time, and checks that
//! every one of them holds what its image held. It opens no window.
//!
//! `cargo test -p viewer --test image_uploads -- --ignored`

use std::sync::mpsc::channel;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    BufferDescriptor, BufferUsages, Extent3d, MapMode, Origin3d, PollType, TexelCopyBufferInfo,
    TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect, TextureDescriptor,
    TextureDimension, TextureFormat, TextureUsages,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as u32 % limit
    }
}

/// The size of a mip, in blocks of the format.
fn blocks(format: TextureFormat, side: u32, mip: u32) -> u32 {
    (side >> mip).max(1).div_ceil(format.block_dimensions().0)
}

/// An image of a random size and format, with all of its mips, full of random
/// bytes.
fn random_image(random: &mut Random) -> Image {
    let format = [
        TextureFormat::Rgba8UnormSrgb,
        TextureFormat::R8Unorm,
        TextureFormat::Bc1RgbaUnormSrgb,
        TextureFormat::Bc3RgbaUnorm,
        TextureFormat::Bc7RgbaUnormSrgb,
    ][random.below(5) as usize];
    let side: u32 = 4 << random.below(8);
    let layers = [1, 1, 1, 6][random.below(4) as usize];
    let mips = if random.below(4) == 0 {
        1
    } else {
        side.ilog2() + 1
    };
    let bytes: u32 = (0..mips)
        .map(|mip| blocks(format, side, mip).pow(2) * format.block_copy_size(None).unwrap())
        .sum();
    Image {
        data: Some(
            (0..bytes * layers)
                .map(|_| random.below(256) as u8)
                .collect(),
        ),
        texture_descriptor: TextureDescriptor {
            label: None,
            size: Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: layers,
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_DST
                | TextureUsages::COPY_SRC,
            view_formats: &[],
        },
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        ..default()
    }
}

/// What the texture of `image` holds, in the order in which an [`Image`] holds
/// it.
fn read_back(app: &App, image: &Handle<Image>) -> Vec<u8> {
    let world = app.sub_app(RenderApp).world();
    let device = world.resource::<RenderDevice>();
    let queue = world.resource::<RenderQueue>();
    let made = world
        .resource::<RenderAssets<GpuImage>>()
        .get(image)
        .expect("a texture was made");
    let (format, size) = (made.texture_descriptor.format, made.texture_descriptor.size);
    let mut all = Vec::new();
    for layer in 0..size.depth_or_array_layers {
        for mip in 0..made.texture_descriptor.mip_level_count {
            let rows = blocks(format, size.width, mip);
            let row = rows * format.block_copy_size(None).unwrap();
            let pitch = row.next_multiple_of(256);
            let buffer = device.create_buffer(&BufferDescriptor {
                label: None,
                size: u64::from(pitch * rows),
                usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let side = rows * format.block_dimensions().0;
            let mut commands = device.create_command_encoder(&default());
            commands.copy_texture_to_buffer(
                TexelCopyTextureInfo {
                    texture: &made.texture,
                    mip_level: mip,
                    origin: Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: TextureAspect::All,
                },
                TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(pitch),
                        rows_per_image: None,
                    },
                },
                Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([commands.finish()]);
            let (send, wait) = channel();
            buffer
                .slice(..)
                .map_async(MapMode::Read, move |done| send.send(done).unwrap());
            device.poll(PollType::wait_indefinitely()).unwrap();
            wait.recv().unwrap().unwrap();
            let bytes = buffer.slice(..).get_mapped_range();
            for line in bytes.chunks_exact(pitch as usize) {
                all.extend_from_slice(&line[..row as usize]);
            }
        }
    }
    all
}

#[test]
#[ignore = "needs a graphics card"]
fn every_texture_holds_what_its_image_held() {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        bevy::window::WindowPlugin {
            primary_window: None,
            exit_condition: bevy::window::ExitCondition::DontExit,
            ..default()
        },
        bevy::mesh::MeshPlugin,
        bevy::camera::CameraPlugin,
        ImagePlugin::default(),
        bevy::render::RenderPlugin::default(),
        viewer::image_uploads::ImageUploadsPlugin,
    ));
    app.finish();
    app.cleanup();
    app.update();

    let mut random = Random(0x5EED);
    let mut kept: Vec<(Handle<Image>, Vec<u8>)> = Vec::new();
    for _ in 0..4 {
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        // Some images change, and most of these get another size and format.
        for (handle, bytes) in &mut kept {
            let mut new = match random.below(8) {
                0 => random_image(&mut random),
                1 => Image {
                    data: Some(bytes.iter().map(|byte| !byte).collect()),
                    ..images.get(&*handle).unwrap().clone()
                },
                _ => continue,
            };
            // Bevy writes only the first mip of an image that keeps its texture.
            let old = images.get(&*handle).unwrap().texture_descriptor.clone();
            while new.texture_descriptor == old
                && (old.mip_level_count > 1 || old.size.depth_or_array_layers > 1)
            {
                new = random_image(&mut random);
            }
            *bytes = new.data.clone().unwrap();
            images.insert(&*handle, new).unwrap();
        }
        for _ in 0..60 {
            let image = random_image(&mut random);
            let bytes = image.data.clone().unwrap();
            kept.push((images.add(image), bytes));
        }
        app.update();
        for (n, (handle, bytes)) in kept.iter().enumerate() {
            assert!(read_back(&app, handle) == *bytes, "image {n}");
        }
    }
}
