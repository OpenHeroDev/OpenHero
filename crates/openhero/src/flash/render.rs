//! Flash HUD startup, GPU texture blitting, font loading, resize, and presentation.

use std::sync::{Arc, Mutex};

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    AsBindGroup, BlendState, Extent3d, RenderPipelineDescriptor, TextureDimension, TextureFormat,
    TextureUsages, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::shader::ShaderRef;
use bevy::window::PrimaryWindow;
use flash_hud::HudThread;

/// Premultiplied UI material for shared-GPU Ruffle HUD and nameplate overlays.
/// Composites Ruffle's premultiplied `Rgba8UnormSrgb` output with
/// `(One, OneMinusSrcAlpha)` so additive glow lines stay bright without
/// dimming the 3D scene and no un-premultiply render pass is needed.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub(crate) struct PremultipliedHudMaterial {
    #[texture(0)]
    #[sampler(1)]
    pub(super) texture: Handle<Image>,
}

impl UiMaterial for PremultipliedHudMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://openhero/flash/premultiplied_hud.wgsl".into()
    }

    fn specialize(descriptor: &mut RenderPipelineDescriptor, _key: UiMaterialKey<Self>) {
        if let Some(fragment) = descriptor.fragment.as_mut()
            && let Some(Some(target)) = fragment.targets.first_mut()
        {
            target.blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        }
    }
}

use super::maps::{MINIMAP_SIZE, MINIMAP_ZOOM_DEFAULT, SMALLMAP_SIZE, WORLDMAP_SIZE};
use super::{Feed, Overlay, SavedProfiles, menubar_ui};

#[derive(Component)]
pub(super) struct OverlayNode;

#[derive(Component)]
pub(super) struct NameplateOverlayNode;

#[derive(Resource, Default)]
pub(crate) struct GameUiFont(pub(crate) Option<Handle<Font>>);

/// SWTOREuro Bold, the face SWTOR's headers and combat numbers use.
#[derive(Resource, Default)]
pub(crate) struct GameUiFontBold(pub(crate) Option<Handle<Font>>);

#[derive(Resource, Default)]
pub(super) struct FontLibrarySwf(pub(super) Option<Vec<u8>>);

/// Shared `wgpu` handles borrowed from Bevy's `RenderApp` during `Plugin::finish`
/// so Ruffle renders directly on Bevy's GPU device without CPU readback.
#[derive(Resource, Default)]
pub(super) struct SharedRenderGpu(pub(super) Option<flash_hud::SharedGpu>);

#[derive(Default)]
pub(super) struct SharedHudGpuState {
    pub(super) image_id: Option<AssetId<Image>>,
    pub(super) nameplates_image_id: Option<AssetId<Image>>,
    /// Current target physical size `(width, height)` requested by the window.
    /// `swap_hud_gpu_texture` only publishes `draw_target` once the `GpuImage`
    /// matches this size so a stale pre-resize texture is never published.
    pub(super) expected_size: (u32, u32),
    /// The exact `GpuFrame` promoted by `show()` during this frame's `Update`,
    /// waiting for `extract_hud_frame`.
    pub(super) pending_frame: Option<flash_hud::GpuFrame>,
    /// The frame the docked panels being drawn were laid out from, waiting for
    /// `swap_hud_gpu_texture` to copy it in `RenderSystems::Prepare`. Apart
    /// from `pending_frame`, which `show()` may already have set for the next
    /// frame while the render world draws this one.
    pub(super) extracted_frame: Option<flash_hud::GpuFrame>,
    pub(super) pending_nameplates_frame: Option<flash_hud::GpuFrame>,
    /// The number of the last frame the HUD thread drew into the image itself.
    pub(super) last_in_image: Option<Arc<Mutex<u64>>>,
    /// The nameplate thread's own frame slot, so a frame it finished drawing
    /// after `show_nameplates` ran is still copied into the frame being drawn.
    pub(super) nameplate_frames: Option<Arc<Mutex<Option<flash_hud::GpuFrame>>>>,
    /// Where the HUD thread draws: the HUD image itself, once the render
    /// world has it.
    pub(super) draw_target: Option<Arc<Mutex<Option<flash_hud::gpu_blit::DrawTarget>>>>,
    /// Where the nameplates thread draws: the nameplates image itself, once
    /// the render world has it.
    pub(super) nameplates_draw_target: Option<Arc<Mutex<Option<flash_hud::gpu_blit::DrawTarget>>>>,
    /// The 3D preview's image and the addresses it shows at, while it
    /// shows; the render world hands its texture to the HUD thread.
    pub(super) live_preview: Option<(AssetId<Image>, Vec<String>)>,
    /// Where the HUD thread takes the live pictures from.
    pub(super) live_slot: Option<flash_hud::thread::LiveSlot>,
    /// Last published `(AssetId<Image>, width, height)` for the main HUD
    /// `DrawTarget` so `swap_hud_gpu_texture` skips redundant clones.
    pub(super) published_hud_target: Option<(AssetId<Image>, u32, u32)>,
    /// Last published `(AssetId<Image>, width, height)` for the nameplates
    /// `DrawTarget`.
    pub(super) published_nameplates_target: Option<(AssetId<Image>, u32, u32)>,
    /// Last published `(AssetId<Image>, width, height, addresses)` for the 3D live preview.
    pub(super) published_live_preview: Option<(AssetId<Image>, u32, u32, Vec<String>)>,
    /// Monotonic generation counters for `DrawTarget`s so stale frames
    /// rendered into a pre-resize target are never presented.
    pub(super) hud_target_generation: u64,
    pub(super) nameplates_target_generation: u64,
}

/// Shared bridge between `HudThread`, Bevy's main world (`start`/`show`), and
/// Bevy's `RenderApp` (`swap_hud_gpu_texture`).
#[derive(Resource, Clone, Default)]
pub(super) struct SharedHudGpuBridge {
    /// The image ids, the frame slots and the frames being handed over. Taken
    /// once a frame by the render world and once by `show`.
    pub(super) state: Arc<Mutex<SharedHudGpuState>>,
    /// Whether the HUD draws on Bevy's GPU. Systems that only ask this read
    /// the flag without taking the bridge lock.
    pub(super) active: Arc<std::sync::atomic::AtomicBool>,
    /// Whether a 3D live preview texture is currently active.
    pub(super) live_preview_active: Arc<std::sync::atomic::AtomicBool>,
}

pub(super) fn flash_hud_disabled() -> bool {
    std::env::var("OPENHERO_FLASH_HUD").is_ok_and(|v| v == "0" || v.eq_ignore_ascii_case("false"))
}

pub(super) fn force_cpu_readback() -> bool {
    std::env::var("OPENHERO_FLASH_CPU_READBACK")
        .is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// Takes the HUD frame `show()` promoted along with the UI laid out from it.
pub(super) fn extract_hud_frame(bridge: Res<SharedHudGpuBridge>) {
    if let Ok(mut guard) = bridge.state.lock()
        && let Some(frame) = guard.pending_frame.take()
    {
        guard.extracted_frame = Some(frame);
    }
}

/// Copies the extracted HUD frame into the HUD's own image, keeping
/// Bevy UI's cached bind groups valid and locking docked Bevy panels to the
/// same VSync frame as the Flash window.
pub(super) fn swap_hud_gpu_texture(
    bridge: Res<SharedHudGpuBridge>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    gpu_images: Res<RenderAssets<GpuImage>>,
) {
    // One lock for the whole promote: the ids, the draw targets, the frame
    // slot and both waiting frames.
    let Ok(mut guard) = bridge.state.lock() else {
        return;
    };
    let image_id = guard.image_id;
    let np_image_id = guard.nameplates_image_id;
    let expected = guard.expected_size;
    // Publish the HUD image for the blit to draw into, so a frame lands in the
    // texture the UI samples and nothing has to be copied into it afterwards.
    if let Some(slot) = guard.draw_target.clone()
        && let Some(id) = image_id
        && let Some(gpu_image) = gpu_images.get(id)
    {
        let size = gpu_image.texture_descriptor.size;
        let key = (id, size.width, size.height);
        if (expected == (0, 0) || (size.width, size.height) == expected)
            && guard.published_hud_target != Some(key)
            && let Ok(mut target) = slot.lock()
        {
            let first = target.is_none();
            guard.hud_target_generation = guard.hud_target_generation.wrapping_add(1).max(1);
            *target = Some(flash_hud::gpu_blit::DrawTarget {
                texture: (*gpu_image.texture).clone(),
                view: (*gpu_image.texture_view).clone(),
                width: size.width,
                height: size.height,
                generation: guard.hud_target_generation,
            });
            guard.published_hud_target = Some(key);
            if first {
                info!(
                    "SWTOR HUD draws straight into its own image ({} by {}), with no copy",
                    size.width, size.height
                );
            }
        }
    }
    // Publish the nameplates image for the nameplates blit to draw into directly.
    if let Some(slot) = guard.nameplates_draw_target.clone()
        && let Some(id) = np_image_id
        && let Some(gpu_image) = gpu_images.get(id)
    {
        let size = gpu_image.texture_descriptor.size;
        let key = (id, size.width, size.height);
        if (expected == (0, 0) || (size.width, size.height) == expected)
            && guard.published_nameplates_target != Some(key)
            && let Ok(mut target) = slot.lock()
        {
            let first = target.is_none();
            guard.nameplates_target_generation =
                guard.nameplates_target_generation.wrapping_add(1).max(1);
            *target = Some(flash_hud::gpu_blit::DrawTarget {
                texture: (*gpu_image.texture).clone(),
                view: (*gpu_image.texture_view).clone(),
                width: size.width,
                height: size.height,
                generation: guard.nameplates_target_generation,
            });
            guard.published_nameplates_target = Some(key);
            if first {
                info!(
                    "SWTOR nameplates draw straight into their own image ({} by {}), with no copy",
                    size.width, size.height
                );
            }
        }
    }
    // The 3D preview's texture, for the HUD thread to write into the
    // movie's bitmaps itself each frame it draws: no copy back to the CPU.
    let next_live = guard.live_preview.as_ref().and_then(|(id, addresses)| {
        gpu_images.get(*id).map(|gpu_image| {
            let size = gpu_image.texture_descriptor.size;
            (*id, size.width, size.height, gpu_image, addresses)
        })
    });
    let live_changed = match (&next_live, &guard.published_live_preview) {
        (None, None) => false,
        (Some((id, w, h, _, addrs)), Some((pid, pw, ph, paddrs))) => {
            *id != *pid || *w != *pw || *h != *ph || *addrs != paddrs
        }
        _ => true,
    };
    if live_changed || next_live.is_some() {
        if let Some(slot) = guard.live_slot.as_ref()
            && let Ok(mut live) = slot.lock()
        {
            if let Some((_, w, h, gpu_image, addresses)) = next_live {
                // Only rebuild if the asset, size, or addresses changed, or if
                // the HUD thread consumed the previous frame's entries.
                if live_changed || live.is_empty() {
                    live.clear();
                    for address in addresses {
                        live.push(flash_hud::live_image::LiveImage {
                            address: address.clone(),
                            texture: (*gpu_image.texture).clone(),
                            width: w,
                            height: h,
                        });
                    }
                }
            } else {
                live.clear();
            }
        }
        guard.published_live_preview =
            next_live.map(|(id, w, h, _, addrs)| (id, w, h, addrs.clone()));
    }
    // A frame only goes into a texture of its own size. A waiting frame that
    // no longer fits is dropped, which is what the old size check did.
    let fits = |id: Option<AssetId<Image>>, w: u32, h: u32| {
        id.and_then(|id| gpu_images.get(id)).is_some_and(|g| {
            let sz = g.texture_descriptor.size;
            sz.width == w && sz.height == h
        })
    };
    let hud_gen = guard.hud_target_generation;
    let np_gen = guard.nameplates_target_generation;
    let hud_taken = match guard.extracted_frame.as_ref() {
        Some(peek)
            if fits(image_id, peek.width, peek.height)
                && (!peek.in_image || peek.target_generation == hud_gen) =>
        {
            guard.extracted_frame.take()
        }
        _ => None,
    };
    let np_pending = guard.pending_nameplates_frame.is_some();
    let np_taken = match guard.pending_nameplates_frame.as_ref() {
        Some(peek)
            if fits(np_image_id, peek.width, peek.height)
                && (!peek.in_image || peek.target_generation == np_gen) =>
        {
            guard.pending_nameplates_frame.take()
        }
        _ => None,
    };
    // The nameplate thread's own slot, for a frame it finished drawing after
    // `show_nameplates` took its last one. That belongs to this frame, not the
    // next. A late HUD frame does wait for the next: the panels docked in its
    // windows are laid out from the frame `show` took.
    let last_in_image = guard.last_in_image.clone();
    let nameplate_frames = guard.nameplate_frames.clone();
    drop(guard);
    let hud_copy = hud_taken.and_then(|frame| Some((gpu_images.get(image_id?)?, frame)));
    let np_copy = if let Some(frame) = np_taken {
        np_image_id
            .and_then(|id| gpu_images.get(id))
            .map(|gpu_image| (gpu_image, frame))
    } else if np_pending {
        None
    } else {
        np_image_id
            .and_then(|id| gpu_images.get(id))
            .and_then(|gpu_image| {
                let sz = gpu_image.texture_descriptor.size;
                let slot = nameplate_frames.clone()?;
                let mut slot = slot.lock().ok()?;
                let peek = slot.as_ref()?;
                if sz.width != peek.width
                    || sz.height != peek.height
                    || (peek.in_image && peek.target_generation != np_gen)
                {
                    return None;
                }
                Some((gpu_image, slot.take()?))
            })
    };
    // A frame drawn straight into its target image needs no copy at all. Nor
    // does one the HUD thread has since drawn a newer frame over; the lock is
    // held until the copy is submitted so it cannot do that in between.
    let last_in_image = hud_copy
        .as_ref()
        .filter(|(_, frame)| !frame.in_image)
        .and(last_in_image.as_ref())
        .map(|last| last.lock().unwrap_or_else(|e| e.into_inner()));
    let hud_copy = hud_copy.filter(|(_, frame)| {
        !frame.in_image
            && last_in_image
                .as_ref()
                .is_none_or(|last| frame.number > **last)
    });
    let hud_needs_copy = hud_copy.is_some();
    let np_needs_copy = np_copy.as_ref().is_some_and(|(_, frame)| !frame.in_image);
    if !hud_needs_copy && !np_needs_copy {
        return;
    }
    let mut encoder = render_device.create_command_encoder(
        &bevy::render::render_resource::CommandEncoderDescriptor {
            label: Some("flash_hud_gpu_copy"),
        },
    );
    // Kept until the copy is submitted: its lease holds the texture.
    if let Some((gpu_image, frame)) = &hud_copy {
        encoder.copy_texture_to_texture(
            frame.texture.as_image_copy(),
            gpu_image.texture.as_image_copy(),
            Extent3d {
                width: frame.width,
                height: frame.height,
                depth_or_array_layers: 1,
            },
        );
    }
    if let Some((gpu_image, frame)) = np_copy
        && !frame.in_image
    {
        encoder.copy_texture_to_texture(
            frame.texture.as_image_copy(),
            gpu_image.texture.as_image_copy(),
            Extent3d {
                width: frame.width,
                height: frame.height,
                depth_or_array_layers: 1,
            },
        );
    }
    render_queue.submit(Some(encoder.finish()));
}

/// Load `SWTOREuro` from `/resources/gfx/fonts/swtor_fonts.gfx` into Bevy's
/// font assets so the viewer's own panels match the game's typography.
pub(super) fn load_game_ui_font(
    shared: Option<Res<viewer::SharedInstall>>,
    mut ui_font: ResMut<GameUiFont>,
    mut bold_font: ResMut<GameUiFontBold>,
    mut font_swf: ResMut<FontLibrarySwf>,
    mut fonts: ResMut<Assets<Font>>,
) {
    let owned;
    let install: &tor_vfs::Install = if let Some(shared) = shared.as_deref() {
        &shared.0
    } else {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let Ok(opened) = tor_vfs::Install::open(&root) else {
            return;
        };
        owned = opened;
        &owned
    };
    match flash_hud::load_game_ttf_pair_and_swf(install, "SWTOREuro") {
        Ok((regular, bold, swf)) => {
            ui_font.0 = Some(fonts.add(Font::from_bytes(regular)));
            bold_font.0 = Some(fonts.add(Font::from_bytes(bold)));
            font_swf.0 = Some(swf);
            info!("loaded SWTOREuro Regular and Bold from swtor_fonts.gfx for UI text");
        }
        Err(error) => warn!("could not extract SWTOREuro for UI text: {error}"),
    }
}

/// Apply the game's UI font to every newly spawned Bevy `TextFont` that uses
/// the default font source.
pub(super) fn apply_game_ui_font(
    ui_font: Res<GameUiFont>,
    mut query: Query<&mut TextFont, Added<TextFont>>,
) {
    let Some(handle) = &ui_font.0 else {
        return;
    };
    for mut tf in &mut query {
        if tf.font == FontSource::default() {
            tf.font = FontSource::Handle(handle.clone());
        }
    }
}

pub(super) fn window_size_and_scale(
    windows: &Query<&Window, With<PrimaryWindow>>,
) -> ((u32, u32), f64) {
    windows
        .single()
        .map(|w| {
            (
                (w.physical_width().max(1), w.physical_height().max(1)),
                f64::from(w.scale_factor()),
            )
        })
        .unwrap_or(((1920, 1080), 1.0))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn start(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut hud_materials: ResMut<Assets<PremultipliedHudMaterial>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut game: ResMut<crate::Game>,
    mut font_swf: ResMut<FontLibrarySwf>,
    mut shared_gpu: ResMut<SharedRenderGpu>,
    gpu_bridge: Res<SharedHudGpuBridge>,
    shared_install: Option<Res<viewer::SharedInstall>>,
) {
    game.flash_hud = true;
    let (size, scale_factor) = window_size_and_scale(&windows);
    let shared = shared_gpu.0.take();
    let using_shared_gpu = shared.is_some();
    let swf = font_swf.0.take();
    let thread = if let Some(install) = shared_install.as_deref() {
        HudThread::start_with_install(
            Arc::clone(&install.0),
            size.0,
            size.1,
            scale_factor,
            swf,
            shared,
        )
    } else {
        HudThread::start_with_shared_gpu_and_scale(
            || {
                let root = tor_vfs::Install::find().ok_or("no SWTOR install found")?;
                tor_vfs::Install::open(&root).map_err(|e| e.to_string())
            },
            size.0,
            size.1,
            scale_factor,
            swf,
            shared,
        )
    };
    prime(&thread, &game, size);
    let image = images.add(blank(size.0, size.1, !using_shared_gpu));
    let nameplates_image = images.add(blank(size.0, size.1, !using_shared_gpu));
    if using_shared_gpu {
        gpu_bridge
            .active
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if using_shared_gpu && let Ok(mut guard) = gpu_bridge.state.lock() {
        guard.image_id = Some(image.id());
        guard.nameplates_image_id = Some(nameplates_image.id());
        guard.expected_size = size;
        guard.last_in_image = Some(thread.last_in_image_slot());
        guard.nameplate_frames = Some(thread.nameplate_gpu_frame_slot());
        guard.draw_target = Some(thread.draw_target_slot());
        guard.nameplates_draw_target = Some(thread.nameplates_draw_target_slot());
        guard.live_slot = Some(thread.live_image_slot());
    }
    let (hud_material, nameplates_material) = if using_shared_gpu {
        let np_mat = hud_materials.add(PremultipliedHudMaterial {
            texture: nameplates_image.clone(),
        });
        let hud_mat = hud_materials.add(PremultipliedHudMaterial {
            texture: image.clone(),
        });
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            MaterialNode(np_mat.clone()),
            // Behind floating combat text (-2) and the main Flash HUD (-1) so
            // damage numbers and HUD windows stay on top of floating nameplates.
            GlobalZIndex(-3),
            Visibility::Hidden,
            NameplateOverlayNode,
        ));
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            MaterialNode(hud_mat.clone()),
            // Behind the viewer's own panels, which stay on top.
            GlobalZIndex(-1),
            Visibility::Hidden,
            OverlayNode,
        ));
        (Some(hud_mat), Some(np_mat))
    } else {
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            ImageNode::new(nameplates_image.clone()),
            // Behind floating combat text (-2) and the main Flash HUD (-1) so
            // damage numbers and HUD windows stay on top of floating nameplates.
            GlobalZIndex(-3),
            Visibility::Hidden,
            NameplateOverlayNode,
        ));
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            ImageNode::new(image.clone()),
            // Behind the viewer's own panels, which stay on top.
            GlobalZIndex(-1),
            Visibility::Hidden,
            OverlayNode,
        ));
        (None, None)
    };
    let saved = tor_vfs::Install::find()
        .map(|root| flash_hud::game::discover_profiles(&root))
        .unwrap_or_default();
    commands.insert_resource(SavedProfiles(saved.0));
    menubar_ui::setup_dock(&mut commands);
    super::docks::setup_char_select_dock(&mut commands, None);
    commands.insert_resource(Overlay::fresh(
        thread,
        image,
        nameplates_image,
        hud_material,
        nameplates_material,
        size,
        scale_factor,
    ));
}

/// Below this alpha (of 255) a HUD pixel counts as see-through, so a click
/// there reaches the world.
pub(super) const SOLID_ALPHA: u8 = 16;

/// An empty HUD image. `keep_pixels` says whether the CPU copy is needed: on
/// the shared GPU path nothing reads it back, so dropping it releases 33 MB
/// for every full-window image at 4K, and storing it as `Rgba8Unorm` with an
/// `Rgba8UnormSrgb` view allows direct `copy_texture_to_texture` from Ruffle.
pub(super) fn blank(width: u32, height: u32, keep_pixels: bool) -> Image {
    let usage = if keep_pixels {
        RenderAssetUsages::default()
    } else {
        RenderAssetUsages::RENDER_WORLD
    };
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![0; (width * height * 4) as usize],
        if keep_pixels {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        },
        usage,
    );
    if !keep_pixels {
        image.texture_descriptor.view_formats =
            &[TextureFormat::Rgba8Unorm, TextureFormat::Rgba8UnormSrgb];
        image.texture_view_descriptor = Some(TextureViewDescriptor {
            format: Some(TextureFormat::Rgba8UnormSrgb),
            ..default()
        });
    }
    // The HUD image is also the blit's target, so the HUD thread copies into
    // it directly instead of into a texture that is copied here.
    image.texture_descriptor.usage |= TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_DST;
    image
}

/// Marks a [`PremultipliedHudMaterial`] modified so Bevy 0.19's `RenderAssetPlugin`
/// rebuilds its GPU bind group after the underlying `Image` is reallocated.
/// Note: `Assets::get_mut` returns an `AssetMut` with `changed = false` until
/// `DerefMut` is invoked, so `let _ = hud_materials.get_mut(mat)` alone is a no-op.
pub(super) fn mark_hud_material_changed(
    hud_materials: &mut Assets<PremultipliedHudMaterial>,
    handle: Option<&Handle<PremultipliedHudMaterial>>,
) {
    if let Some(mut mat) = handle.and_then(|h| hud_materials.get_mut(h)) {
        let _ = &mut *mat;
    }
}

pub(super) fn resize(
    mut overlay: ResMut<Overlay>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut images: ResMut<Assets<Image>>,
    mut hud_materials: ResMut<Assets<PremultipliedHudMaterial>>,
    gpu_bridge: Res<SharedHudGpuBridge>,
) {
    let (size, scale_factor) = window_size_and_scale(&windows);
    let changed = size != overlay.size || (scale_factor - overlay.scale_factor).abs() >= 1e-4;
    if changed {
        let now = std::time::Instant::now();
        match overlay.pending_resize {
            Some((pending, pending_sf, since))
                if pending == size && (pending_sf - scale_factor).abs() < 1e-4 =>
            {
                // Wait 120 ms for windowed -> fullscreen transitions to settle
                // before reallocating Ruffle and nameplate GPU render targets.
                if now.duration_since(since) >= std::time::Duration::from_millis(120) {
                    overlay.pending_resize = None;
                    overlay.size = size;
                    overlay.scale_factor = scale_factor;
                    let using_shared_gpu =
                        gpu_bridge.active.load(std::sync::atomic::Ordering::Relaxed);
                    let _ = images.insert(&overlay.image, blank(size.0, size.1, !using_shared_gpu));
                    let _ = images.insert(
                        &overlay.nameplates_image,
                        blank(size.0, size.1, !using_shared_gpu),
                    );
                    mark_hud_material_changed(&mut hud_materials, overlay.hud_material.as_ref());
                    mark_hud_material_changed(
                        &mut hud_materials,
                        overlay.nameplates_material.as_ref(),
                    );
                    if let Ok(mut guard) = gpu_bridge.state.lock() {
                        guard.expected_size = size;
                        guard.pending_frame = None;
                        guard.extracted_frame = None;
                        guard.pending_nameplates_frame = None;
                        guard.published_hud_target = None;
                        guard.published_nameplates_target = None;
                        guard.hud_target_generation =
                            guard.hud_target_generation.wrapping_add(1).max(1);
                        guard.nameplates_target_generation =
                            guard.nameplates_target_generation.wrapping_add(1).max(1);
                        if let Some(slot) = guard.draw_target.as_ref()
                            && let Ok(mut target) = slot.lock()
                        {
                            *target = None;
                        }
                        if let Some(slot) = guard.nameplates_draw_target.as_ref()
                            && let Ok(mut target) = slot.lock()
                        {
                            *target = None;
                        }
                    }
                    overlay
                        .thread
                        .resize_with_scale(size.0, size.1, scale_factor);
                }
            }
            _ => {
                overlay.pending_resize = Some((size, scale_factor, now));
            }
        }
    } else {
        overlay.pending_resize = None;
    }
}

/// The nameplates drawn from the places `sync::sync_nameplates` sent this
/// frame. When `sync_nameplates` pushed updated entries this frame, waits up
/// to 3 ms for the nameplate thread to finish rendering so nameplates track
/// moving NPCs and the camera without 1-2 frames of lag.
pub(super) fn show_nameplates(
    mut overlay: ResMut<Overlay>,
    mut images: ResMut<Assets<Image>>,
    mut hud_materials: ResMut<Assets<PremultipliedHudMaterial>>,
    gpu_bridge: Res<SharedHudGpuBridge>,
) {
    let sent_this_frame = std::mem::take(&mut overlay.nameplates_sent_this_frame);
    let wait_deadline =
        sent_this_frame.then(|| std::time::Instant::now() + std::time::Duration::from_millis(3));
    let using_shared_gpu = gpu_bridge.active.load(std::sync::atomic::Ordering::Relaxed);
    if using_shared_gpu {
        let mut frame = overlay.thread.take_nameplates_gpu_frame();
        if frame.is_none()
            && let Some(deadline) = wait_deadline
        {
            while std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_micros(200));
                frame = overlay.thread.take_nameplates_gpu_frame();
                if frame.is_some() {
                    break;
                }
            }
        }
        if let Some(np_frame) = frame {
            let (w, h) = (np_frame.width, np_frame.height);
            // Drop stale pre-resize nameplate frames so they never shrink
            // `nameplates_image` back to the previous window size.
            if (w, h) != overlay.size {
                return;
            }
            let handle = overlay.nameplates_image.clone();
            let fits = images
                .get(&handle)
                .is_some_and(|i| i.width() == w && i.height() == h);
            if !fits {
                let _ = images.insert(&handle, blank(w, h, false));
                mark_hud_material_changed(&mut hud_materials, overlay.nameplates_material.as_ref());
            }
            if !np_frame.in_image
                && let Ok(mut guard) = gpu_bridge.state.lock()
            {
                guard.pending_nameplates_frame = Some(np_frame);
            }
            overlay.nameplates_shown = true;
        }
    } else {
        let mut frame = overlay.thread.take_nameplates_frame();
        if frame.is_none()
            && let Some(deadline) = wait_deadline
        {
            while std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_micros(200));
                frame = overlay.thread.take_nameplates_frame();
                if frame.is_some() {
                    break;
                }
            }
        }
        if let Some(np_frame) = frame {
            let handle = overlay.nameplates_image.clone();
            let mut image = blank(np_frame.width, np_frame.height, true);
            image.data = Some(np_frame.rgba);
            let _ = images.insert(&handle, image);
            overlay.nameplates_shown = true;
        }
    }
}

pub(super) fn show(
    mut overlay: ResMut<Overlay>,
    mut images: ResMut<Assets<Image>>,
    mut hud_materials: ResMut<Assets<PremultipliedHudMaterial>>,
    gpu_bridge: Res<SharedHudGpuBridge>,
) {
    // Only request an immediate draw when a live 3D GPU preview is active;
    // discrete inputs already wake the HUD thread directly.
    if gpu_bridge
        .live_preview_active
        .load(std::sync::atomic::Ordering::Relaxed)
    {
        overlay.thread.request_frame();
    }
    let status = overlay.thread.status();
    if let Some(error) = status.failed.as_ref()
        && !overlay.reported
    {
        warn!("SWTOR HUD did not start: {error}");
        overlay.reported = true;
    }
    // The HUD's cost, every 15 seconds, so a slow HUD shows in the log.
    if overlay.shown && overlay.logged.is_none_or(|t| t.elapsed().as_secs() >= 15) {
        let age = if overlay.frame_age_count > 0 {
            overlay.frame_age_ms / overlay.frame_age_count as f32
        } else {
            0.0
        };
        info!(
            "SWTOR HUD costs {:.1} ms a step and {:.1} ms a drawn frame, on its own thread. \
             A frame is drawn {:.1} ms after the input that caused it, and reaches the \
             window {:.1} ms after it was drawn",
            status.tick_ms, status.render_ms, status.input_to_draw_ms, age
        );
        overlay.frame_age_ms = 0.0;
        overlay.frame_age_count = 0;
        overlay.logged = Some(std::time::Instant::now());
    }
    // A frame the HUD thread draws straight into the image shows as soon as it
    // is done, ahead of the panels docked in its windows. While there are any,
    // the frame taken here is the one shown, and they are laid out from it.
    let dock = overlay.thread.prefs_dock();
    let docked =
        overlay.windows.any_docked_open() || dock.open || dock.char_select_play_rect.is_some();
    overlay.thread.set_host_presents(docked);
    let using_shared_gpu = gpu_bridge.active.load(std::sync::atomic::Ordering::Relaxed);
    if using_shared_gpu {
        let mut pending = None;
        if let Some(frame) = overlay.thread.take_gpu_frame() {
            let (w, h) = (frame.width, frame.height);
            // Drop stale pre-resize HUD frames so they never overwrite
            // `overlay.image` back to the previous window size right after `resize()`.
            if (w, h) != overlay.size {
                return;
            }
            overlay.frame_age_ms += frame.drawn_at.elapsed().as_secs_f32() * 1000.0;
            overlay.frame_age_count += 1;
            overlay.frame_dock = frame.dock;
            overlay.frame_rects = frame.rects.clone();
            overlay.frame_size = (w, h);
            let handle = overlay.image.clone();
            let fits = images
                .get(&handle)
                .is_some_and(|i| i.width() == w && i.height() == h);
            // The image is the blit's target, so a new frame size means a new
            // image. The frame that carried the new size was drawn into the
            // old texture and is dropped; the next publish draws into the new
            // one.
            if !fits {
                let _ = images.insert(&handle, blank(w, h, false));
                mark_hud_material_changed(&mut hud_materials, overlay.hud_material.as_ref());
            }
            pending = Some(frame);
            if !overlay.shown {
                overlay.shown = true;
                info!("SWTOR HUD is drawing ({w} by {h}, shared GPU)");
            }
        }
        // The nameplates come in through `show_nameplates`, on their own
        // thread's frames. No lock at all on a frame the HUD drew nothing for.
        if pending.is_some()
            && let Ok(mut guard) = gpu_bridge.state.lock()
        {
            guard.pending_frame = pending;
        }
        return;
    }
    let Some(frame) = overlay.thread.take_frame() else {
        return;
    };
    overlay.frame_age_ms += frame.drawn_at.elapsed().as_secs_f32() * 1000.0;
    overlay.frame_age_count += 1;
    overlay.frame_rects = frame.rects;
    overlay.frame_size = (frame.width, frame.height);
    let handle = overlay.image.clone();
    let fits = images
        .get(&handle)
        .is_some_and(|i| i.width() == frame.width && i.height() == frame.height);
    if fits {
        if let Some(mut image) = images.get_mut(&handle)
            && let Some(old) = image.data.replace(frame.rgba)
        {
            overlay.thread.recycle_buffer(old);
        }
    } else {
        let mut image = blank(frame.width, frame.height, true);
        image.data = Some(frame.rgba);
        let _ = images.insert(&handle, image);
    }
    if !overlay.shown {
        overlay.shown = true;
        info!("SWTOR HUD is drawing ({} by {})", frame.width, frame.height);
    }
}

impl Overlay {
    /// A HUD nothing has been sent to yet.
    fn fresh(
        thread: HudThread,
        image: Handle<Image>,
        nameplates_image: Handle<Image>,
        hud_material: Option<Handle<PremultipliedHudMaterial>>,
        nameplates_material: Option<Handle<PremultipliedHudMaterial>>,
        size: (u32, u32),
        scale_factor: f64,
    ) -> Self {
        Overlay {
            thread,
            image,
            nameplates_image,
            hud_material,
            nameplates_material,
            size,
            scale_factor,
            pending_resize: None,
            sent: Feed::default(),
            nameplates: Vec::new(),
            shown: false,
            applied_initial_scale: false,
            nameplates_shown: false,
            reported: false,
            logged: None,
            cursor: None,
            held: false,
            prefs_open: false,
            dock_open: false,
            frame_dock: flash_hud::PrefsDockState::default(),
            frame_rects: Arc::default(),
            frame_size: size,
            wardrobe_open: false,
            wardrobe_typing: false,
            last_options: None,
            last_options_hash: None,
            last_dialog: flash_hud::dialog::DialogState::default(),
            last_dialog_active: false,
            last_hotkeys: std::array::from_fn(|_| String::new()),
            hotkeys_dirty: true,
            last_missions_hash: None,
            last_combat_level: 0,
            last_char_sheet_key: None,
            last_origin_answer: None,
            last_name_answer: None,
            last_alignment: None,
            last_discipline: None,
            last_ability_tree: None,
            drag_source: None,
            press_at: None,
            drag_begun_at: None,
            world_drop_due: None,
            game_mouse_interest: false,
            untracked_quests: std::collections::HashSet::new(),
            player_xp: 0,
            player_level: 1,
            player_xp_needed: 0,
            player_rested_xp: 0,
            player_is_resting: false,
            last_missions: Vec::new(),
            reward_looks: Default::default(),
            last_map_info: flash_hud::panels::MapInfo::default(),
            last_pos: None,
            last_char_sheet: flash_hud::panels::CharacterSheetInfo::default(),
            last_companion: None,
            alliance_contacts: Vec::new(),
            alliance_open: false,
            char_sheet_open: false,
            inventory_open: false,
            sheet_typing: false,
            sheet_drag: false,
            sheet_styles_wanted: false,
            local_commands: Vec::new(),
            sheet_inputs: None,
            currencies: Vec::new(),
            mission_items: Vec::new(),
            mission_log_open: false,
            death_window_open: false,
            answer_call: None,
            loot_commands: Vec::new(),
            loot_window_items: Vec::new(),
            panel_typing: false,
            panel_drag: false,
            map_open: false,
            galaxy_map_open: false,
            layout_editor_open: false,
            ship_open: false,
            crew_skills_open: false,
            loot_open: false,
            inventory_init_sent: false,
            area_map: None,
            area_map_rx: None,
            map_page: None,
            world_map_page: None,
            minimap_zoom: MINIMAP_ZOOM_DEFAULT,
            last_minimap: None,
            panel_sync_due: None,
            panel_sync_follow_up: None,
            last_codex_area: None,
            last_discipline_loadout: None,
            last_map_notes_hash: 0,
            nameplates_sent_this_frame: false,
            synthetic_mouse_until: None,
            pending_panel_events: Vec::new(),
            windows: super::WindowRegistry::default(),
            frame_age_ms: 0.0,
            frame_age_count: 0,
        }
    }
}

/// What a new movie is given before anything else: the player's HUD scale
/// and the render targets at their full sizes.
fn prime(thread: &HudThread, game: &crate::Game, window: (u32, u32)) {
    let saved_scale = game.menu.hud_scale_value();
    thread.set_scale(f64::from(saved_scale));
    // Ruffle keeps a render target at the size it first had, and one the
    // HUD asks for before the host has drawn it is reserved at 64 by 64, so
    // every later picture would be squeezed into that. The map targets are
    // registered at their full sizes before the HUD's map windows load them:
    // the minimap (`Map`), the overlay map (`HudWorldMap`) and the World
    // Map's views (`WorldMap`, `ZoomMapContainer`, `WorldMapLeftPanel`).
    // The 3D previews take the size of their first picture as their
    // texture's for good: their on-screen size at the HUD's usual scale for
    // the window (it lays out 720 pixels high), so the first opening is
    // sharp too. Later pictures are drawn at the measured size.
    let (preview_w, preview_h) = crate::portrait::virtual_room_size(
        crate::portrait::SHEET_PREVIEW_UNITS.0,
        crate::portrait::SHEET_PREVIEW_UNITS.1,
        window.1 as f32 / 720.0,
    );
    for (address, width, height) in [
        ("img://rtt_minimap", MINIMAP_SIZE, MINIMAP_SIZE),
        ("img://rtt_worldmap", WORLDMAP_SIZE, WORLDMAP_SIZE),
        ("img://rtt_smallmap", SMALLMAP_SIZE, SMALLMAP_SIZE),
        ("img://rtt_csheet_pc", preview_w, preview_h),
        ("img://rtt_legacydressingroom", preview_w, preview_h),
    ] {
        thread.set_dynamic_image(
            address,
            flash_hud::game::Image {
                width,
                height,
                rgba: vec![0; (width * height * 4) as usize],
            },
        );
    }
}

/// Replaces the movie on screen with another of the game's root movies
/// while the game runs: character select, the creator, or the HUD. The
/// new movie starts from nothing, as at start-up, so everything the host
/// keeps about what it sent is forgotten and sent again.
pub(crate) fn change_root(world: &mut World, root: &'static str) {
    let Some(old) = world.remove_resource::<Overlay>() else {
        flash_hud::use_root(root);
        return;
    };
    let Overlay {
        thread,
        image,
        nameplates_image,
        hud_material,
        nameplates_material,
        size,
        scale_factor,
        ..
    } = old;
    if let Some(bridge) = world.get_resource::<SharedHudGpuBridge>()
        && let Ok(mut guard) = bridge.state.lock()
    {
        guard.pending_frame = None;
        guard.extracted_frame = None;
        guard.pending_nameplates_frame = None;
    }
    thread.change_root(root);
    if let Some(mut custom_menus) =
        world.get_resource_mut::<super::custom_menus::CustomMenusState>()
    {
        custom_menus.initialized = false;
    }
    if let Some(game) = world.get_resource::<crate::Game>() {
        prime(&thread, game, size);
    }
    world.insert_resource(Overlay::fresh(
        thread,
        image,
        nameplates_image,
        hud_material,
        nameplates_material,
        size,
        scale_factor,
    ));
    eprintln!("flash hud: now {root}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_hud_material_changed_emits_asset_modified_event() {
        let mut app = App::new();
        app.add_plugins(AssetPlugin::default());
        app.init_asset::<Image>();
        app.init_asset::<PremultipliedHudMaterial>();

        let image = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(blank(16, 16, false));
        let mat = app
            .world_mut()
            .resource_mut::<Assets<PremultipliedHudMaterial>>()
            .add(PremultipliedHudMaterial { texture: image });
        app.update();
        app.world_mut()
            .resource_mut::<Messages<AssetEvent<PremultipliedHudMaterial>>>()
            .drain()
            .for_each(drop);

        {
            let mut materials = app
                .world_mut()
                .resource_mut::<Assets<PremultipliedHudMaterial>>();
            mark_hud_material_changed(&mut materials, Some(&mat));
        }
        app.update();

        let modified = app
            .world_mut()
            .resource_mut::<Messages<AssetEvent<PremultipliedHudMaterial>>>()
            .drain()
            .filter(|e| e.is_modified(mat.id()))
            .count();
        assert_eq!(
            modified, 1,
            "mark_hud_material_changed must emit AssetEvent::Modified so Bevy rebuilds the GPU bind group"
        );
    }
}
