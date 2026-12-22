//! GPU readback bridge feeding `crate::portrait::Portraits` (isolated
//! transparent motionless busts) into SWTOR's `img://rtt_1` (player),
//! `img://rtt_uitarget` (target), and `img://rtt_c_1` (companion) Flash HUD
//! portraits.

use std::sync::atomic::Ordering;

use bevy::prelude::*;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};

use crate::flash::{Overlay, PLAYER_ID};
use crate::portrait::{Portraits, VirtualRoomState};

const PORTRAIT_SIZE: u32 = 192;

#[derive(Resource, Default)]
pub struct PortraitState {
    player_gen: u64,
    target_gen: u64,
    companion_gen: u64,
    /// The preview's reader: one readback kept on its texture while the
    /// preview shows, which hands back a picture every frame (a one-shot
    /// copy took about three frames to arrive), with the texture's size it
    /// was made for.
    virtual_room_reader: Option<(Entity, u32, u32)>,
}

/// Extract tightly packed RGBA rows from a GPU texture readback buffer,
/// stripping any `wgpu` 256-byte row-pitch padding.
fn unpack_readback_rgba(data: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let row_bytes = (width as usize) * 4;
    let h = height as usize;
    let tight = row_bytes * h;
    if data.len() == tight {
        return Some(data.to_vec());
    }
    let padded_row = row_bytes.next_multiple_of(256);
    if data.len() >= padded_row * h {
        let mut out = Vec::with_capacity(tight);
        for y in 0..h {
            let start = y * padded_row;
            out.extend_from_slice(&data[start..start + row_bytes]);
        }
        return Some(out);
    }
    None
}

/// Marks every drawn texel as covered. The cameras clear to transparent
/// black, but the character shaders write their own channel data into alpha
/// (an opaque body's alpha is a packed normal or mask, often near 0), so
/// alpha alone does not say where the character is: any texel that is not
/// the clear colour is.
fn cover_drawn(rgba: &mut [u8]) {
    for p in rgba.chunks_exact_mut(4) {
        if p[0] != 0 || p[1] != 0 || p[2] != 0 {
            p[3] = 255;
        }
    }
}

/// Apply a soft circular alpha mask so the bust stays cleanly inside SWTOR's
/// circular portrait ring without square corners poking past the bezel.
/// Lays the face over the dark blue backdrop SWTOR's portrait discs have
/// (lighter at the top), instead of the world showing through around it.
fn backdrop(rgba: &mut [u8], size: u32) {
    const TOP: [f32; 3] = [22.0, 36.0, 52.0];
    const BOTTOM: [f32; 3] = [5.0, 9.0, 15.0];
    for (i, p) in rgba.chunks_exact_mut(4).enumerate() {
        let t = (i as u32 / size) as f32 / size.max(1) as f32;
        let a = f32::from(p[3]) / 255.0;
        for c in 0..3 {
            let back = TOP[c] + (BOTTOM[c] - TOP[c]) * t;
            p[c] = (f32::from(p[c]) * a + back * (1.0 - a)).round() as u8;
        }
        p[3] = 255;
    }
}

fn mask_circle(rgba: &mut [u8], size: u32) {
    let half = size as f32 * 0.5;
    let radius = half - 6.0;
    let feather = 2.0;
    for y in 0..size {
        let dy = (y as f32 + 0.5) - half;
        for x in 0..size {
            let dx = (x as f32 + 0.5) - half;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist >= radius {
                let idx = ((y * size + x) * 4 + 3) as usize;
                rgba[idx] = 0;
            } else if dist > radius - feather {
                let t = (radius - dist) / feather;
                let idx = ((y * size + x) * 4 + 3) as usize;
                rgba[idx] = ((rgba[idx] as f32) * t).round() as u8;
            }
        }
    }
}

/// No-op startup hook kept for plugin schedule compatibility; readbacks attach
/// once `PortraitPlugin` has created `Portraits`.
pub fn setup_portraits() {}

/// Spawn one-shot GPU readbacks for `Portraits.player`, `Portraits.target`,
/// and `VirtualRoomState.image` when their cameras finish rendering.
pub(super) fn update_portraits(
    mut commands: Commands,
    mut state: ResMut<PortraitState>,
    portraits: Option<Res<Portraits>>,
    virtual_room: Option<Res<VirtualRoomState>>,
    overlay: Option<Res<Overlay>>,
    gpu_bridge: Option<Res<super::render::SharedHudGpuBridge>>,
) {
    if let Some(portraits) = portraits {
        if portraits.player_capture_gen != state.player_gen
            && let Some(player_tex) = portraits.player.clone()
        {
            state.player_gen = portraits.player_capture_gen;
            let player_addr = format!("img://rtt_{}", PLAYER_ID as u64);
            commands.spawn(Readback::texture(player_tex)).observe(
                move |trigger: On<ReadbackComplete>,
                      mut commands: Commands,
                      overlay: Option<Res<Overlay>>| {
                    commands.entity(trigger.entity).try_despawn();
                    let Some(overlay) = overlay else { return };
                    let Some(mut rgba) =
                        unpack_readback_rgba(&trigger.event().data, PORTRAIT_SIZE, PORTRAIT_SIZE)
                    else {
                        return;
                    };
                    cover_drawn(&mut rgba);
                    if !rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0) {
                        crate::portrait::player_came_back_empty();
                        return;
                    }
                    backdrop(&mut rgba, PORTRAIT_SIZE);
                    mask_circle(&mut rgba, PORTRAIT_SIZE);
                    overlay.thread.set_dynamic_image(
                        &player_addr,
                        flash_hud::game::Image {
                            width: PORTRAIT_SIZE,
                            height: PORTRAIT_SIZE,
                            rgba,
                        },
                    );
                },
            );
        }

        if portraits.target_capture_gen != state.target_gen
            && let Some(target_tex) = portraits.target.clone()
        {
            state.target_gen = portraits.target_capture_gen;
            commands.spawn(Readback::texture(target_tex)).observe(
                move |trigger: On<ReadbackComplete>,
                      mut commands: Commands,
                      overlay: Option<Res<Overlay>>| {
                    commands.entity(trigger.entity).try_despawn();
                    let Some(overlay) = overlay else { return };
                    let Some(mut rgba) =
                        unpack_readback_rgba(&trigger.event().data, PORTRAIT_SIZE, PORTRAIT_SIZE)
                    else {
                        return;
                    };
                    cover_drawn(&mut rgba);
                    if !rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0) {
                        crate::portrait::target_came_back_empty();
                        return;
                    }
                    backdrop(&mut rgba, PORTRAIT_SIZE);
                    mask_circle(&mut rgba, PORTRAIT_SIZE);
                    overlay.thread.set_dynamic_image(
                        "img://rtt_uitarget",
                        flash_hud::game::Image {
                            width: PORTRAIT_SIZE,
                            height: PORTRAIT_SIZE,
                            rgba,
                        },
                    );
                },
            );
        }

        if portraits.companion_capture_gen != state.companion_gen
            && let Some(companion_tex) = portraits.companion.clone()
        {
            state.companion_gen = portraits.companion_capture_gen;
            let companion_addr = format!("img://rtt_c_{}", PLAYER_ID as u64);
            commands.spawn(Readback::texture(companion_tex)).observe(
                move |trigger: On<ReadbackComplete>,
                      mut commands: Commands,
                      overlay: Option<Res<Overlay>>| {
                    commands.entity(trigger.entity).try_despawn();
                    let Some(overlay) = overlay else { return };
                    let Some(mut rgba) =
                        unpack_readback_rgba(&trigger.event().data, PORTRAIT_SIZE, PORTRAIT_SIZE)
                    else {
                        return;
                    };
                    cover_drawn(&mut rgba);
                    if !rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0) {
                        crate::portrait::companion_came_back_empty();
                        return;
                    }
                    backdrop(&mut rgba, PORTRAIT_SIZE);
                    mask_circle(&mut rgba, PORTRAIT_SIZE);
                    overlay.thread.set_dynamic_image(
                        &companion_addr,
                        flash_hud::game::Image {
                            width: PORTRAIT_SIZE,
                            height: PORTRAIT_SIZE,
                            rgba,
                        },
                    );
                },
            );
        }
    }

    let bevy_cs_active = overlay
        .as_deref()
        .is_some_and(|o| o.bevy_char_sheet_enabled || o.wardrobe_open);
    let preview = virtual_room
        .as_deref()
        .filter(|vr| !bevy_cs_active && vr.active)
        .and_then(|vr| Some((vr.image.clone()?, vr.width, vr.height, vr.rtt_name.clone())));
    // With the HUD on Bevy's GPU, the render world hands the preview's
    // texture to the HUD thread, which writes it into the movie's bitmaps on
    // the GPU every frame it draws: no copy back, at the game's frame rate.
    let preview = match gpu_bridge.as_deref() {
        Some(bridge) if bridge.active.load(Ordering::Relaxed) => {
            let live = preview.as_ref().map(|(image, _, _, rtt_name)| {
                let mut addresses = vec![format!("img://{rtt_name}")];
                if rtt_name != "rtt_csheet_pc" {
                    addresses.push("img://rtt_csheet_pc".to_string());
                }
                (image.id(), addresses)
            });
            bridge
                .live_preview_active
                .store(live.is_some(), Ordering::Relaxed);
            if let Ok(mut guard) = bridge.state.lock()
                && guard.live_preview != live
            {
                guard.live_preview = live;
            }
            None
        }
        _ => preview,
    };
    match (preview, state.virtual_room_reader) {
        (Some((_, w, h, _)), Some((_, rw, rh))) if (w, h) == (rw, rh) => {}
        (preview, reader) => {
            if let Some((entity, _, _)) = reader {
                commands.entity(entity).try_despawn();
                state.virtual_room_reader = None;
            }
            if let Some((vr_tex, vr_w, vr_h, rtt_name)) = preview {
                let rtt_addr = format!("img://{rtt_name}");
                let entity = commands
                    .spawn(Readback::texture(vr_tex))
                    .observe(
                        move |trigger: On<ReadbackComplete>, overlay: Option<Res<Overlay>>| {
                            crate::portrait::PREVIEW_READBACKS.fetch_add(1, Ordering::Relaxed);
                            let Some(overlay) = overlay else { return };
                            let Some(mut rgba) =
                                unpack_readback_rgba(&trigger.event().data, vr_w, vr_h)
                            else {
                                return;
                            };
                            cover_drawn(&mut rgba);
                            if !rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0) {
                                return;
                            }
                            if rtt_addr != "img://rtt_csheet_pc" {
                                overlay.thread.set_dynamic_image(
                                    "img://rtt_csheet_pc",
                                    flash_hud::game::Image {
                                        width: vr_w,
                                        height: vr_h,
                                        rgba: rgba.clone(),
                                    },
                                );
                            }
                            overlay.thread.set_dynamic_image(
                                &rtt_addr,
                                flash_hud::game::Image {
                                    width: vr_w,
                                    height: vr_h,
                                    rgba,
                                },
                            );
                        },
                    )
                    .id();
                state.virtual_room_reader = Some((entity, vr_w, vr_h));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawn_texel_counts_whatever_alpha_its_shader_wrote() {
        // Clear colour, a body texel whose shader wrote alpha 0, and a
        // texel already opaque.
        let mut rgba = vec![0, 0, 0, 0, 120, 80, 60, 0, 10, 10, 10, 255];
        cover_drawn(&mut rgba);
        assert_eq!(rgba[3], 0);
        assert_eq!(rgba[7], 255);
        assert_eq!(rgba[11], 255);
    }
}
