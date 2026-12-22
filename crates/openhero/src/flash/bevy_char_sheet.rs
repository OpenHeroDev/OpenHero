//! Docked Bevy 3D character model viewport for SWTOR's Character Sheet.
//!
//! Renders `VirtualRoomState.picture` (`PreviewPicture`) natively in Bevy UI
//! directly over `SWTORVirtualRoom`'s `container` bounds
//! (`PrefsDockState::char_sheet_rect`), leaving Flash mouse drag-to-rotate and
//! scroll-zoom events active on `container`.

use bevy::prelude::*;

use crate::portrait::{PreviewPicture, VirtualRoomState};

use super::Overlay;

/// Cached material handle and render dimensions for the docked Character Sheet
/// 3D preview viewport.
#[derive(Resource, Debug, Default)]
pub struct BevyCharSheetState {
    last_picture: Option<Handle<PreviewPicture>>,
    last_size: (u32, u32),
}

#[derive(Component)]
pub struct BevyCharSheetRoot;

pub fn setup_dock(commands: &mut Commands) {
    commands.spawn((
        BevyCharSheetRoot,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(0.0),
            top: Val::Percent(0.0),
            width: Val::Percent(0.0),
            height: Val::Percent(0.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            overflow: Overflow::clip(),
            ..default()
        },
        GlobalZIndex(20),
        Visibility::Hidden,
    ));
}

pub fn update_dock(
    mut commands: Commands,
    overlay: Res<Overlay>,
    mut state: ResMut<BevyCharSheetState>,
    mut virtual_room: Option<ResMut<VirtualRoomState>>,
    mut dock_q: Query<(Entity, &mut Node, &mut Visibility), With<BevyCharSheetRoot>>,
) {
    let Ok((dock_entity, mut dock_node, mut dock_vis)) = dock_q.single_mut() else {
        return;
    };

    let active = overlay.shown
        && !overlay.modal_open()
        && !overlay.wardrobe_open
        && overlay.frame_dock.char_sheet_open
        && overlay.frame_dock.char_sheet_rect.is_some();

    if !active {
        state.last_picture = None;
        state.last_size = (0, 0);
        if *dock_vis != Visibility::Hidden {
            *dock_vis = Visibility::Hidden;
        }
        return;
    }

    let rect = overlay.frame_dock.char_sheet_rect.unwrap();
    let hud_w = overlay.frame_size.0.max(1) as f32;
    let hud_h = overlay.frame_size.1.max(1) as f32;
    let w = (rect[2] - rect[0]).max(1.0);
    let h = (rect[3] - rect[1]).max(1.0);

    dock_node.left = Val::Percent(rect[0] / hud_w * 100.0);
    dock_node.top = Val::Percent(rect[1] / hud_h * 100.0);
    dock_node.width = Val::Percent(w / hud_w * 100.0);
    dock_node.height = Val::Percent(h / hud_h * 100.0);

    if let Some(ref mut vr) = virtual_room {
        let target_h = h.round().max(240.0);
        let target_w = (target_h * 0.56).round().max(240.0);
        let desired = crate::portrait::virtual_room_size(target_w, target_h, 1.0);
        if !vr.active || (vr.width, vr.height) != desired {
            vr.activate("rtt_csheet_pc", Some((target_w, target_h)), 1.0);
        }
        let next_picture = vr.picture.clone();
        let next_size = (vr.width, vr.height);
        if state.last_picture != next_picture || state.last_size != next_size {
            state.last_picture = next_picture.clone();
            state.last_size = next_size;
            commands.entity(dock_entity).despawn_children();
            if let Some(picture) = next_picture {
                commands.entity(dock_entity).with_child((
                    Node {
                        height: Val::Percent(100.0),
                        max_width: Val::Percent(100.0),
                        aspect_ratio: Some(vr.width as f32 / vr.height.max(1) as f32),
                        ..default()
                    },
                    MaterialNode(picture),
                ));
            }
        }
    }

    if *dock_vis != Visibility::Inherited {
        *dock_vis = Visibility::Inherited;
    }
}
