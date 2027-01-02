//! Interface cursor loader using Bevy's native OS cursor (`CursorIcon::Custom`).
//!
//! Reads standard Windows `RT_GROUP_CURSOR` and `RT_CURSOR` resources directly
//! from the installed game executable (`swtor/retailclient/swtor.exe`) at
//! startup, decodes their 32-bit BGRA bitmaps and hotspots into Bevy `Image`
//! assets, and swaps the primary window's native `CursorIcon` based on the
//! current world hover action and range state.

use std::collections::HashMap;
use std::path::Path;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::window::{ClosingWindow, CursorIcon, CustomCursor, CustomCursorImage};
use play::interact::{CursorAction, CursorState, HoverResult};

/// Default gold pointer cursor group ID.
pub(crate) const DEFAULT_CURSOR_ID: u16 = 201;
/// Ground-targeted AoE placement cursor group ID (valid range).
pub(crate) const GROUND_AOE_VALID_CURSOR_ID: u16 = 235;
/// Ground-targeted AoE / attack restricted or out-of-range cursor group ID.
pub(crate) const RESTRICTED_CURSOR_ID: u16 = 232;
/// Ability / item drag cursor group ID (valid drop target).
pub(crate) const DRAG_VALID_CURSOR_ID: u16 = 213;
/// Disabled / invalid ability-drag cursor group ID.
pub(crate) const DRAG_INVALID_CURSOR_ID: u16 = 221;
/// Out-of-range hostile attack cursor group ID.
pub(crate) const ATTACK_OUT_OF_RANGE_CURSOR_ID: u16 = 203;

/// Extra combat/UI cursor mode that takes precedence over passive world hover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum CursorContext {
    /// Normal world hover resolution.
    #[default]
    Normal,
    /// Player is aiming a ground-targeted AoE reticle.
    GroundAoE { in_range: bool },
    /// Player is dragging an ability or inventory icon.
    #[allow(dead_code)]
    AbilityDrag { valid_target: bool },
    /// Hovered hostile target is outside active attack range.
    #[allow(dead_code)]
    AttackOutOfRange,
}

/// One decoded cursor bitmap and hotspot from a Windows PE resource table.
#[derive(Debug, Clone)]
pub(crate) struct DecodedCursor {
    pub width: u32,
    pub height: u32,
    pub hotspot: (u16, u16),
    pub rgba: Vec<u8>,
}

/// Cursor texture and hotspot for Bevy's native `CustomCursorImage`.
#[derive(Clone)]
pub(crate) struct LoadedCursor {
    pub image: Handle<Image>,
    pub hotspot: (u16, u16),
}

/// All interface cursors loaded from the local game install.
#[derive(Resource, Default)]
pub(crate) struct SwtorCursors {
    pub entries: HashMap<u16, LoadedCursor>,
    pub current_id: Option<u16>,
}

impl SwtorCursors {
    pub(crate) fn is_loaded(&self) -> bool {
        self.entries.contains_key(&DEFAULT_CURSOR_ID)
    }

    pub(crate) fn get(&self, id: u16) -> Option<&LoadedCursor> {
        self.entries
            .get(&id)
            .or_else(|| self.entries.get(&DEFAULT_CURSOR_ID))
    }
}

/// Startup system: load cursor resources from the local install into Bevy
/// `Image` assets for native OS cursor rendering.
pub(crate) fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let mut resource = SwtorCursors::default();
    if let Some(root) = tor_vfs::Install::find() {
        let candidates = [
            root.join("swtor").join("retailclient").join("swtor.exe"),
            root.join("swtor")
                .join("retailclient")
                .join("swtor_RC2.exe"),
        ];
        for path in candidates {
            if !path.is_file() {
                continue;
            }
            match load_cursors_from_pe(&path) {
                Ok(decoded) if !decoded.is_empty() => {
                    for (id, cur) in decoded {
                        let img = Image::new(
                            Extent3d {
                                width: cur.width,
                                height: cur.height,
                                depth_or_array_layers: 1,
                            },
                            TextureDimension::D2,
                            cur.rgba,
                            TextureFormat::Rgba8UnormSrgb,
                            RenderAssetUsages::MAIN_WORLD,
                        );
                        let handle = images.add(img);
                        resource.entries.insert(
                            id,
                            LoadedCursor {
                                image: handle,
                                hotspot: cur.hotspot,
                            },
                        );
                    }
                    info!(
                        "cursors: loaded {} interface cursors from {}",
                        resource.entries.len(),
                        path.display()
                    );
                    break;
                }
                Ok(_) => {}
                Err(err) => {
                    warn!("cursors: could not read {}: {err}", path.display());
                }
            }
        }
    }

    commands.insert_resource(resource);
}

/// Maps the current world hover state to the matching SWTOR cursor group ID.
pub(crate) fn cursor_id_for_hover(hover: Option<&HoverResult>) -> u16 {
    let Some(h) = hover else {
        return DEFAULT_CURSOR_ID;
    };
    let in_range = h.state == CursorState::Valid;
    match h.action {
        CursorAction::None => DEFAULT_CURSOR_ID,
        CursorAction::Attack => match h.state {
            CursorState::Valid => 202,
            CursorState::OutOfRange => 203,
            CursorState::Restricted => 232,
        },
        CursorAction::Talk => {
            if in_range {
                209
            } else {
                210
            }
        }
        CursorAction::Interact | CursorAction::Open => match h.state {
            CursorState::Valid => 204,
            CursorState::OutOfRange => 205,
            CursorState::Restricted => 221,
        },
        CursorAction::Loot => {
            if in_range {
                206
            } else {
                207
            }
        }
        CursorAction::Vendor => {
            if in_range {
                218
            } else {
                219
            }
        }
        CursorAction::Taxi => {
            if in_range {
                226
            } else {
                227
            }
        }
        CursorAction::Mail => {
            if in_range {
                223
            } else {
                224
            }
        }
        CursorAction::Bank | CursorAction::GuildBank => {
            if in_range {
                214
            } else {
                215
            }
        }
        CursorAction::Revive => {
            if in_range {
                216
            } else {
                217
            }
        }
        CursorAction::ZoomIn => {
            if in_range {
                226
            } else {
                227
            }
        }
        CursorAction::Drag => 213,
        CursorAction::Disassemble | CursorAction::ReverseEngineer => 225,
        CursorAction::Cast | CursorAction::SelfCast | CursorAction::Focus => 235,
    }
}

/// Resolves the hardware cursor group ID taking UI blocking, ground-AoE
/// targeting, ability dragging, and hover range state into account.
pub(crate) fn cursor_id_for_context(
    ui_blocking: bool,
    hover: Option<&HoverResult>,
    context: CursorContext,
) -> u16 {
    match context {
        CursorContext::AbilityDrag { valid_target } => {
            if valid_target {
                DRAG_VALID_CURSOR_ID
            } else {
                DRAG_INVALID_CURSOR_ID
            }
        }
        CursorContext::GroundAoE { in_range } if !ui_blocking => {
            if in_range {
                GROUND_AOE_VALID_CURSOR_ID
            } else {
                RESTRICTED_CURSOR_ID
            }
        }
        CursorContext::AttackOutOfRange if !ui_blocking => ATTACK_OUT_OF_RANGE_CURSOR_ID,
        _ if ui_blocking => DEFAULT_CURSOR_ID,
        _ => cursor_id_for_hover(hover),
    }
}

/// Update the primary window's native OS cursor icon when the contextual
/// cursor changes.
#[allow(dead_code)]
pub(crate) fn sync_native_cursor(
    ui_blocking: bool,
    hover: Option<&HoverResult>,
    window_entity: Entity,
    cursors: &mut SwtorCursors,
    commands: &mut Commands,
) {
    sync_native_cursor_with_context(
        ui_blocking,
        hover,
        CursorContext::Normal,
        window_entity,
        cursors,
        commands,
    );
}

/// Update the primary window's native OS cursor icon with full combat context
/// (ground-AoE placement, ability drag, and hover range state).
pub(crate) fn sync_native_cursor_with_context(
    ui_blocking: bool,
    hover: Option<&HoverResult>,
    context: CursorContext,
    window_entity: Entity,
    cursors: &mut SwtorCursors,
    commands: &mut Commands,
) {
    if !cursors.is_loaded() {
        return;
    }
    let wanted_id = cursor_id_for_context(ui_blocking, hover, context);
    if cursors.current_id == Some(wanted_id) {
        return;
    }
    let Some(cur) = cursors.get(wanted_id).cloned() else {
        return;
    };
    cursors.current_id = Some(wanted_id);
    let icon = CursorIcon::Custom(CustomCursor::Image(CustomCursorImage {
        handle: cur.image,
        hotspot: cur.hotspot,
        ..default()
    }));
    // Bevy gives a new pointer to the window later in the same frame, and it
    // stops the game with an error when the window is gone by then.
    commands
        .entity(window_entity)
        .queue_silenced(move |mut window: EntityWorldMut| {
            if !window.contains::<ClosingWindow>() {
                window.insert(icon);
            }
        });
}

/// Parse standard Windows `RT_GROUP_CURSOR` (12) and `RT_CURSOR` (1) resources
/// from a PE binary and decode every 32-bpp DIB cursor into RGBA8 pixels.
pub(crate) fn load_cursors_from_pe(path: &Path) -> Result<HashMap<u16, DecodedCursor>, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    parse_pe_cursors(&data)
}

fn read_u16(data: &[u8], off: usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_u32(data: &[u8], off: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_i32(data: &[u8], off: usize) -> Option<i32> {
    let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(i32::from_le_bytes(bytes))
}

fn parse_pe_cursors(data: &[u8]) -> Result<HashMap<u16, DecodedCursor>, String> {
    if data.get(0..2) != Some(b"MZ") {
        return Err("missing MZ header".into());
    }
    let pe_off = read_u32(data, 0x3c).ok_or("missing PE offset")? as usize;
    if data.get(pe_off..pe_off + 4) != Some(b"PE\0\0") {
        return Err("missing PE signature".into());
    }
    let num_sections = read_u16(data, pe_off + 6).ok_or("missing section count")? as usize;
    let opt_size = read_u16(data, pe_off + 20).ok_or("missing optional header size")? as usize;
    let opt_off = pe_off + 24;
    let opt_magic = read_u16(data, opt_off).ok_or("missing optional header magic")?;
    let dd_off = match opt_magic {
        0x10b => opt_off + 96,  // PE32
        0x20b => opt_off + 112, // PE32+
        _ => return Err(format!("unknown PE optional magic {opt_magic:#x}")),
    };
    // Data directory entry 2 is the resource table.
    let rsrc_rva = read_u32(data, dd_off + 16).ok_or("missing resource RVA")? as usize;
    if rsrc_rva == 0 {
        return Ok(HashMap::new());
    }

    let sect_off = opt_off + opt_size;
    let mut sections = Vec::with_capacity(num_sections);
    for i in 0..num_sections {
        let s = sect_off + i * 40;
        let vsize = read_u32(data, s + 8).ok_or("truncated section")? as usize;
        let va = read_u32(data, s + 12).ok_or("truncated section")? as usize;
        let rsize = read_u32(data, s + 16).ok_or("truncated section")? as usize;
        let rptr = read_u32(data, s + 20).ok_or("truncated section")? as usize;
        sections.push((va, vsize.max(rsize), rptr));
    }

    let rva_to_raw = |rva: usize| -> Option<usize> {
        sections
            .iter()
            .find(|&&(va, sz, _)| rva >= va && rva < va + sz)
            .map(|&(va, _, rptr)| rptr + (rva - va))
    };

    let rsrc_raw = rva_to_raw(rsrc_rva).ok_or("resource section not mapped")?;

    let list_dir = |dir_off: usize| -> Vec<(u32, u32)> {
        let Some(n_named) = read_u16(data, dir_off + 12) else {
            return Vec::new();
        };
        let Some(n_id) = read_u16(data, dir_off + 14) else {
            return Vec::new();
        };
        let count = usize::from(n_named) + usize::from(n_id);
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let e = dir_off + 16 + i * 8;
            if let (Some(id), Some(off)) = (read_u32(data, e), read_u32(data, e + 4)) {
                out.push((id, off));
            }
        }
        out
    };

    let first_leaf = |sub_off: u32| -> Option<&[u8]> {
        let lang_dir = rsrc_raw + (sub_off & 0x7fff_ffff) as usize;
        for (_, leaf_off) in list_dir(lang_dir) {
            if leaf_off & 0x8000_0000 != 0 {
                continue;
            }
            let entry = rsrc_raw + leaf_off as usize;
            let drva = read_u32(data, entry)? as usize;
            let dsz = read_u32(data, entry + 4)? as usize;
            let raw = rva_to_raw(drva)?;
            return data.get(raw..raw + dsz);
        }
        None
    };

    let mut raw_cursors: HashMap<u16, &[u8]> = HashMap::new();
    let mut raw_groups: HashMap<u16, &[u8]> = HashMap::new();
    for (type_id, type_off) in list_dir(rsrc_raw) {
        if type_off & 0x8000_0000 == 0 {
            continue;
        }
        let sub = rsrc_raw + (type_off & 0x7fff_ffff) as usize;
        match type_id {
            1 => {
                // RT_CURSOR
                for (cid, coff) in list_dir(sub) {
                    if cid & 0x8000_0000 == 0
                        && let Some(leaf) = first_leaf(coff)
                    {
                        raw_cursors.insert(cid as u16, leaf);
                    }
                }
            }
            12 => {
                // RT_GROUP_CURSOR
                for (gid, goff) in list_dir(sub) {
                    if gid & 0x8000_0000 == 0
                        && let Some(leaf) = first_leaf(goff)
                    {
                        raw_groups.insert(gid as u16, leaf);
                    }
                }
            }
            _ => {}
        }
    }

    let mut out = HashMap::new();
    for (gid, group_bytes) in raw_groups {
        let Some(count) = read_u16(group_bytes, 4) else {
            continue;
        };
        if count == 0 {
            continue;
        }
        // First GRPCURSORDIRENTRY (14 bytes, resource ID at offset 12).
        let Some(cid) = read_u16(group_bytes, 6 + 12) else {
            continue;
        };
        let Some(&cur_bytes) = raw_cursors.get(&cid) else {
            continue;
        };
        if let Some(decoded) = decode_rt_cursor_dib(cur_bytes) {
            out.insert(gid, decoded);
        }
    }
    Ok(out)
}

/// Decode one `RT_CURSOR` resource blob (`u16 hotspot_x, u16 hotspot_y`
/// followed by a 32-bpp `BITMAPINFOHEADER` + bottom-up BGRA pixels).
fn decode_rt_cursor_dib(blob: &[u8]) -> Option<DecodedCursor> {
    let hx = read_u16(blob, 0)?;
    let hy = read_u16(blob, 2)?;
    let dib = blob.get(4..)?;
    let bi_size = read_u32(dib, 0)? as usize;
    if bi_size < 40 {
        return None;
    }
    let bi_width = read_i32(dib, 4)?;
    let bi_height = read_i32(dib, 8)?;
    let bi_bpp = read_u16(dib, 14)?;
    if bi_width <= 0 || bi_height == 0 || bi_bpp != 32 {
        return None;
    }
    let width = bi_width as u32;
    // Cursor DIBs store XOR + AND mask heights combined (2 * height).
    let height = (bi_height.unsigned_abs() / 2).max(1);
    let top_down = bi_height < 0;
    let pixel_bytes = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    let src = dib.get(bi_size..bi_size + pixel_bytes)?;

    let mut rgba = vec![0u8; pixel_bytes];
    let row_bytes = width as usize * 4;
    for y in 0..height as usize {
        let src_y = if top_down { y } else { height as usize - 1 - y };
        let src_row = &src[src_y * row_bytes..(src_y + 1) * row_bytes];
        let dst_row = &mut rgba[y * row_bytes..(y + 1) * row_bytes];
        for x in 0..width as usize {
            let s = x * 4;
            dst_row[s] = src_row[s + 2]; // R
            dst_row[s + 1] = src_row[s + 1]; // G
            dst_row[s + 2] = src_row[s]; // B
            dst_row[s + 3] = src_row[s + 3]; // A
        }
    }

    Some(DecodedCursor {
        width,
        height,
        hotspot: (hx, hy),
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_maps_to_expected_swtor_cursor_ids() {
        assert_eq!(cursor_id_for_hover(None), 201);
        let mk = |action, state| HoverResult {
            id: 1,
            action,
            state,
            distance_m: 3.0,
        };
        assert_eq!(
            cursor_id_for_hover(Some(&mk(CursorAction::Attack, CursorState::Valid))),
            202
        );
        assert_eq!(
            cursor_id_for_hover(Some(&mk(CursorAction::Attack, CursorState::OutOfRange))),
            203
        );
        assert_eq!(
            cursor_id_for_hover(Some(&mk(CursorAction::Talk, CursorState::Valid))),
            209
        );
        assert_eq!(
            cursor_id_for_hover(Some(&mk(CursorAction::Talk, CursorState::OutOfRange))),
            210
        );
        assert_eq!(
            cursor_id_for_hover(Some(&mk(CursorAction::Loot, CursorState::Valid))),
            206
        );
        assert_eq!(
            cursor_id_for_hover(Some(&mk(CursorAction::Interact, CursorState::Restricted))),
            221
        );
    }

    #[test]
    fn context_cursors_cover_ground_aoe_ability_drag_and_out_of_range() {
        let valid_attack = HoverResult {
            id: 1,
            action: CursorAction::Attack,
            state: CursorState::Valid,
            distance_m: 3.0,
        };
        assert_eq!(
            cursor_id_for_context(false, None, CursorContext::GroundAoE { in_range: true }),
            GROUND_AOE_VALID_CURSOR_ID
        );
        assert_eq!(
            cursor_id_for_context(false, None, CursorContext::GroundAoE { in_range: false }),
            RESTRICTED_CURSOR_ID
        );
        assert_eq!(
            cursor_id_for_context(true, None, CursorContext::GroundAoE { in_range: true }),
            DEFAULT_CURSOR_ID
        );
        assert_eq!(
            cursor_id_for_context(
                true,
                None,
                CursorContext::AbilityDrag { valid_target: true }
            ),
            DRAG_VALID_CURSOR_ID
        );
        assert_eq!(
            cursor_id_for_context(
                true,
                None,
                CursorContext::AbilityDrag {
                    valid_target: false
                }
            ),
            DRAG_INVALID_CURSOR_ID
        );
        assert_eq!(
            cursor_id_for_context(false, Some(&valid_attack), CursorContext::AttackOutOfRange),
            ATTACK_OUT_OF_RANGE_CURSOR_ID
        );
    }

    #[test]
    fn decodes_bottom_up_bgra_cursor_dib() {
        let mut blob = Vec::new();
        // hotspot (3, 1)
        blob.extend_from_slice(&3u16.to_le_bytes());
        blob.extend_from_slice(&1u16.to_le_bytes());
        // BITMAPINFOHEADER (40 bytes): 2x2 cursor -> biHeight = 4, 32bpp
        blob.extend_from_slice(&40u32.to_le_bytes());
        blob.extend_from_slice(&2i32.to_le_bytes());
        blob.extend_from_slice(&4i32.to_le_bytes());
        blob.extend_from_slice(&1u16.to_le_bytes());
        blob.extend_from_slice(&32u16.to_le_bytes());
        blob.extend_from_slice(&[0u8; 24]);
        // Bottom row (y=1): blue, green in BGRA
        blob.extend_from_slice(&[255, 0, 0, 255, 0, 255, 0, 128]);
        // Top row (y=0): red, white in BGRA
        blob.extend_from_slice(&[0, 0, 255, 255, 255, 255, 255, 255]);

        let decoded = decode_rt_cursor_dib(&blob).expect("decode DIB");
        assert_eq!((decoded.width, decoded.height), (2, 2));
        assert_eq!(decoded.hotspot, (3, 1));
        // Top row (y=0) in RGBA: red, white
        assert_eq!(&decoded.rgba[0..8], &[255, 0, 0, 255, 255, 255, 255, 255]);
        // Bottom row (y=1) in RGBA: blue, green
        assert_eq!(&decoded.rgba[8..16], &[0, 0, 255, 255, 0, 255, 0, 128]);
    }
}
