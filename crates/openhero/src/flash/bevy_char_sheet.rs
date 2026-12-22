//! Optional native Bevy replacement for SWTOR's Character Sheet interior.
//!
//! When enabled in Settings (`Preferences -> OpenHero -> Testing -> Bevy Character Sheet`),
//! this panel docks directly inside SWTOR's live Character Sheet window bounds
//! (`PrefsDockState::char_sheet_rect`) inset just inside the outer glowing blue
//! greebled frame, preserving SWTOR's window chrome, drag bar, and close button
//! while rendering the entire Character Sheet interior natively in Bevy UI.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::portrait::VirtualRoomState;

use flash_hud::hsl_enums::{
    EQUIP_SLOT_CHEST, EQUIP_SLOT_FEET, EQUIP_SLOT_HANDS, EQUIP_SLOT_HEAD, EQUIP_SLOT_LEGS,
    EQUIP_SLOT_MAIN_HAND, EQUIP_SLOT_OFFHAND, EQUIP_SLOT_WAIST, EQUIP_SLOT_WRISTS,
};

use super::inventory_ui::PlayerInventory;
use super::{GameUiFont, Overlay};

/// Resource tracking whether the native Bevy Character Sheet replacement is enabled
/// and caching its last rendered layout fingerprint so children are rebuilt only on changes.
#[derive(Resource, Debug, Default)]
pub struct BevyCharSheetState {
    pub last_fingerprint: u64,
    /// The preview's picture the sheet was built with.
    last_picture: Option<Handle<crate::portrait::PreviewPicture>>,
    pub last_scale: f32,
    pub dragging_model: bool,
    pub last_cursor_x: f32,
    pub last_cursor_y: f32,
}

#[derive(Component)]
pub struct BevyCharSheetRoot;

#[derive(Component)]
pub struct BevyCharSheetViewport;

#[derive(Component, Clone, Copy)]
pub enum CharSheetAction {
    SpinLeft,
    SpinRight,
    ZoomIn,
    ZoomOut,
    ResetView,
    ToggleHideHelmet,
    UnequipSlot(u8),
    EquipBagSlot(u32),
}

/// Compute the inner docked rect inside SWTOR's Character Sheet `window.content`
/// in HUD pixel coordinates `[left, top, right, bottom]`.
pub fn inset_char_sheet_rect(rect: [f32; 4]) -> [f32; 4] {
    [rect[0] + 4.0, rect[1] + 4.0, rect[2] - 4.0, rect[3] - 4.0]
}

pub fn setup_dock(commands: &mut Commands) {
    commands.spawn((
        BevyCharSheetRoot,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(0.0),
            top: Val::Percent(0.0),
            width: Val::Percent(0.0),
            height: Val::Percent(0.0),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(12.0)),
            row_gap: Val::Px(10.0),
            border: UiRect::all(Val::Px(1.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(Color::srgba(0.025, 0.075, 0.135, 0.985)),
        BorderColor::all(Color::srgba(0.18, 0.58, 0.85, 0.55)),
        GlobalZIndex(20),
        Visibility::Hidden,
    ));
}

fn quality_color(quality: u32) -> Color {
    match quality {
        4 => Color::srgb(0.95, 0.75, 0.20), // Legendary / Gold
        3 => Color::srgb(0.68, 0.36, 0.95), // Artifact / Purple
        2 => Color::srgb(0.24, 0.62, 0.98), // Prototype / Blue
        1 => Color::srgb(0.28, 0.86, 0.34), // Premium / Green
        _ => Color::srgb(0.75, 0.80, 0.86), // Standard
    }
}

fn slot_label(slot: u8) -> &'static str {
    match slot {
        EQUIP_SLOT_MAIN_HAND => "Main Hand",
        EQUIP_SLOT_OFFHAND => "Off Hand",
        EQUIP_SLOT_HEAD => "Head",
        EQUIP_SLOT_CHEST => "Chest",
        EQUIP_SLOT_HANDS => "Hands",
        EQUIP_SLOT_WAIST => "Waist",
        EQUIP_SLOT_LEGS => "Legs",
        EQUIP_SLOT_FEET => "Feet",
        EQUIP_SLOT_WRISTS => "Wrists",
        _ => "Gear",
    }
}

fn text_font(handle: &Option<Handle<Font>>, size: f32) -> TextFont {
    let mut tf = TextFont {
        font_size: FontSize::Px(size),
        ..default()
    };
    if let Some(h) = handle {
        tf.font = FontSource::Handle(h.clone());
    }
    tf
}

fn fingerprint(
    inventory: &PlayerInventory,
    player_name: &str,
    class_name: &str,
    level: u32,
    hp: i64,
    max_hp: i64,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    inventory.hide_helmet.hash(&mut h);
    for (idx, opt) in inventory.equipped.iter().enumerate() {
        idx.hash(&mut h);
        if let Some(item) = opt {
            item.id.hash(&mut h);
            item.item_rating.hash(&mut h);
        }
    }
    for (idx, opt) in inventory.bag.iter().enumerate() {
        idx.hash(&mut h);
        if let Some(item) = opt {
            item.id.hash(&mut h);
        }
    }
    player_name.hash(&mut h);
    class_name.hash(&mut h);
    level.hash(&mut h);
    hp.hash(&mut h);
    max_hp.hash(&mut h);
    h.finish()
}

/// Update position, visibility, interactions, and contents of the docked Bevy Character Sheet.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_dock(
    mut commands: Commands,
    overlay: Res<Overlay>,
    game: Res<crate::Game>,
    mut state: ResMut<BevyCharSheetState>,
    mut inventory: ResMut<PlayerInventory>,
    mut virtual_room: Option<ResMut<VirtualRoomState>>,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut dock_q: Query<(Entity, &mut Node, &mut Visibility), With<BevyCharSheetRoot>>,
    actions_q: Query<(&Interaction, &CharSheetAction), Changed<Interaction>>,
    viewport_q: Query<&Interaction, With<BevyCharSheetViewport>>,
    ui_scale: Res<UiScale>,
    font: Option<Res<GameUiFont>>,
) {
    let Ok((dock_entity, mut dock_node, mut dock_vis)) = dock_q.single_mut() else {
        return;
    };

    let active = overlay.bevy_char_sheet_enabled
        && overlay.shown
        && !overlay.modal_open()
        && overlay.frame_dock.char_sheet_open
        && overlay.frame_dock.char_sheet_rect.is_some();

    if !active {
        state.dragging_model = false;
        if *dock_vis != Visibility::Hidden {
            *dock_vis = Visibility::Hidden;
        }
        return;
    }

    let raw_rect = overlay.frame_dock.char_sheet_rect.unwrap();
    let inner = inset_char_sheet_rect(raw_rect);

    let hud_w = overlay.frame_size.0.max(1) as f32;
    let hud_h = overlay.frame_size.1.max(1) as f32;
    dock_node.left = Val::Percent(inner[0] / hud_w * 100.0);
    dock_node.top = Val::Percent(inner[1] / hud_h * 100.0);
    dock_node.width = Val::Percent((inner[2] - inner[0]).max(1.0) / hud_w * 100.0);
    dock_node.height = Val::Percent((inner[3] - inner[1]).max(1.0) / hud_h * 100.0);

    let win_sf = windows.single().map(|w| w.scale_factor()).unwrap_or(1.0);
    let eff_w = (inner[2] - inner[0]).max(1.0) / win_sf.max(0.1) / ui_scale.0.max(0.1);
    let cur_scale = (eff_w / 1060.0).clamp(0.55, 1.45);

    // Keep VirtualRoomState active with a true portrait aspect ratio matching the
    // center 3D model column so the character is never stretched.
    if let Some(ref mut vr) = virtual_room {
        let model_w = ((inner[2] - inner[0]) * 0.36).round().max(240.0) as u32;
        let model_h = ((inner[3] - inner[1]) * 0.78).round().max(320.0) as u32;
        if !vr.active {
            vr.activate("rtt_csheet_pc", Some((model_w as f32, model_h as f32)), 1.0);
        }
    }

    // Handle click-drag rotation on the 3D model viewport.
    if let Ok(window) = windows.single()
        && let Some(pos) = window.cursor_position()
    {
        let hovering_viewport = viewport_q
            .single()
            .is_ok_and(|i| matches!(i, Interaction::Pressed | Interaction::Hovered));
        if mouse.just_pressed(MouseButton::Left) && hovering_viewport {
            state.dragging_model = true;
            state.last_cursor_x = pos.x;
            state.last_cursor_y = pos.y;
        }
        if !mouse.pressed(MouseButton::Left) {
            state.dragging_model = false;
        }
        if state.dragging_model {
            let dx = pos.x - state.last_cursor_x;
            let dy = pos.y - state.last_cursor_y;
            state.last_cursor_x = pos.x;
            state.last_cursor_y = pos.y;
            if (dx.abs() > 0.1 || dy.abs() > 0.1)
                && let Some(ref mut vr) = virtual_room
            {
                vr.drag(dx, -dy);
            }
        }
    }

    // Handle interactive button clicks.
    let mut dirty_from_click = false;
    for (interaction, action) in &actions_q {
        if *interaction != Interaction::Pressed {
            continue;
        }
        crate::ui_sound::request("play_gui_interface_buttonclick");
        match *action {
            CharSheetAction::SpinLeft => {
                if let Some(ref mut vr) = virtual_room {
                    vr.rotate(-0.35);
                }
            }
            CharSheetAction::SpinRight => {
                if let Some(ref mut vr) = virtual_room {
                    vr.rotate(0.35);
                }
            }
            CharSheetAction::ZoomIn => {
                if let Some(ref mut vr) = virtual_room {
                    vr.scroll_zoom(1.0);
                }
            }
            CharSheetAction::ZoomOut => {
                if let Some(ref mut vr) = virtual_room {
                    vr.scroll_zoom(-1.0);
                }
            }
            CharSheetAction::ResetView => {
                if let Some(ref mut vr) = virtual_room {
                    vr.reset();
                }
            }
            CharSheetAction::ToggleHideHelmet => {
                inventory.hide_helmet = !inventory.hide_helmet;
                inventory.dirty = true;
                dirty_from_click = true;
            }
            CharSheetAction::UnequipSlot(slot) => {
                if let Some(free_idx) = inventory.first_free()
                    && inventory.unequip_to_bag(u32::from(slot), (free_idx + 1) as u32)
                {
                    dirty_from_click = true;
                }
            }
            CharSheetAction::EquipBagSlot(bag_slot) => {
                if let Some(item) = inventory.find_bag(bag_slot).cloned()
                    && let Some(equip_slot) = item.equip_slot
                    && inventory.equip_from_bag(bag_slot, u32::from(equip_slot))
                {
                    dirty_from_click = true;
                }
            }
        }
    }

    let name = crate::story::player_name();
    let player_name = name.as_str();
    // The character's origin; the kit may be another class's combat style.
    let class_name = crate::charselect::origin_label().unwrap_or(game.menu.gameplay.loadout_name());
    let level = overlay.player_level;
    let (hp, max_hp) = game
        .world
        .unit(crate::PLAYER)
        .map(|u| (u.hp / 100, u.max_hp / 100))
        .unwrap_or_else(|| {
            crate::armory::player_sheet().map_or((0, 0), |(_, sheet)| {
                let h = sheet.max_health.round() as i64;
                (h, h)
            })
        });

    let vr_picture = virtual_room.as_ref().and_then(|vr| vr.picture.clone());
    let fp = fingerprint(&inventory, player_name, class_name, level, hp, max_hp);
    let need_rebuild = *dock_vis == Visibility::Hidden
        || dirty_from_click
        || fp != state.last_fingerprint
        || vr_picture != state.last_picture
        || (cur_scale - state.last_scale).abs() > 0.03;

    if *dock_vis != Visibility::Visible {
        *dock_vis = Visibility::Visible;
    }
    if !need_rebuild {
        return;
    }

    state.last_fingerprint = fp;
    state.last_picture = vr_picture.clone();
    state.last_scale = cur_scale;

    let font_handle = font.and_then(|f| f.0.clone());
    let vr_aspect = virtual_room.as_ref().map_or(338.0 / 480.0, |vr| {
        vr.width as f32 / vr.height.max(1) as f32
    });
    let item_rating = inventory.average_item_rating();
    let armor_rating = inventory.total_armor_rating();
    let equipped_count = inventory.equipped.iter().filter(|s| s.is_some()).count();
    let bag_count = inventory.bag.iter().filter(|s| s.is_some()).count();
    let (damage_stat, survivability_stat, support_stat) = game
        .world
        .unit(crate::PLAYER)
        .map(|me| {
            let mut inputs = super::char_stats::Inputs::from_unit(me, level);
            inputs.armour_rating = f64::from(armor_rating);
            if let Some((ratings, sheet)) = crate::armory::player_sheet() {
                inputs.ratings = ratings;
                inputs.alacrity = f64::from(sheet.alacrity_percent);
            }
            let rated = super::char_stats::numbers(&inputs);
            (
                super::char_stats::grouped(rated.damage),
                super::char_stats::grouped(rated.survivability),
                super::char_stats::grouped(rated.support),
            )
        })
        .unwrap_or_else(|| ("0".to_string(), "0".to_string(), "0".to_string()));

    let pad = 10.0 * cur_scale;
    dock_node.padding = UiRect::all(Val::Px(pad));
    dock_node.row_gap = Val::Px(8.0 * cur_scale);

    commands.entity(dock_entity).despawn_children();
    commands.entity(dock_entity).with_children(|root| {
        // 1. Header Bar
        root.spawn((
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(12.0 * cur_scale), Val::Px(8.0 * cur_scale)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                border: UiRect::bottom(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.13, 0.22, 0.95)),
            BorderColor::all(Color::srgba(0.22, 0.68, 0.95, 0.55)),
        ))
        .with_children(|hdr| {
            hdr.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0 * cur_scale),
                ..default()
            })
            .with_children(|left| {
                left.spawn((
                    Text::new(player_name),
                    text_font(&font_handle, 22.0 * cur_scale),
                    TextColor(Color::srgb(0.96, 0.98, 1.0)),
                ));
                left.spawn((
                    Text::new(format!("LEVEL {level} {}", class_name.to_ascii_uppercase())),
                    text_font(&font_handle, 13.0 * cur_scale),
                    TextColor(Color::srgb(0.55, 0.84, 1.0)),
                ));
                left.spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(8.0 * cur_scale), Val::Px(3.0 * cur_scale)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.22, 0.36, 0.9)),
                    BorderColor::all(Color::srgba(0.30, 0.72, 0.98, 0.7)),
                ))
                .with_children(|badge| {
                    badge.spawn((
                        Text::new("CLASS STORY  |  LOADOUT 1  |  BEVY UI"),
                        text_font(&font_handle, 11.0 * cur_scale),
                        TextColor(Color::srgb(0.82, 0.94, 1.0)),
                    ));
                });
            });

            hdr.spawn(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(12.0 * cur_scale),
                ..default()
            })
            .with_children(|right| {
                right.spawn((
                    Text::new("10,000 Credits"),
                    text_font(&font_handle, 13.0 * cur_scale),
                    TextColor(Color::srgb(0.95, 0.82, 0.35)),
                ));
                right
                    .spawn((
                        Button,
                        CharSheetAction::ToggleHideHelmet,
                        Node {
                            padding: UiRect::axes(
                                Val::Px(10.0 * cur_scale),
                                Val::Px(4.0 * cur_scale),
                            ),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(if inventory.hide_helmet {
                            Color::srgba(0.14, 0.38, 0.56, 0.95)
                        } else {
                            Color::srgba(0.07, 0.17, 0.28, 0.95)
                        }),
                        BorderColor::all(Color::srgba(0.32, 0.76, 1.0, 0.8)),
                    ))
                    .with_children(|btn| {
                        btn.spawn((
                            Text::new(if inventory.hide_helmet {
                                "HIDE HELMET: ON"
                            } else {
                                "HIDE HELMET: OFF"
                            }),
                            text_font(&font_handle, 11.5 * cur_scale),
                            TextColor(Color::srgb(0.92, 0.97, 1.0)),
                        ));
                    });
            });
        });

        // 2. Main 3-Column Body
        root.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(10.0 * cur_scale),
            overflow: Overflow::clip(),
            ..default()
        })
        .with_children(|body| {
            // Left Column: Stats
            body.spawn((
                Node {
                    width: Val::Percent(24.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(10.0 * cur_scale)),
                    row_gap: Val::Px(8.0 * cur_scale),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.035, 0.095, 0.17, 0.92)),
                BorderColor::all(Color::srgba(0.16, 0.48, 0.72, 0.45)),
            ))
            .with_children(|col| {
                col.spawn((
                    Text::new("CHARACTER STATS"),
                    text_font(&font_handle, 13.0 * cur_scale),
                    TextColor(Color::srgb(0.55, 0.85, 1.0)),
                ));

                for (label, value, color) in [
                    ("DAMAGE", format!("{damage_stat}"), Color::srgb(0.95, 0.98, 1.0)),
                    (
                        "SURVIVABILITY",
                        survivability_stat,
                        Color::srgb(0.95, 0.98, 1.0),
                    ),
                    ("SUPPORT", format!("{support_stat}"), Color::srgb(0.95, 0.98, 1.0)),
                    (
                        "ITEM RATING",
                        format!("{item_rating}"),
                        Color::srgb(0.98, 0.82, 0.32),
                    ),
                ] {
                    col.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            padding: UiRect::axes(
                                Val::Px(10.0 * cur_scale),
                                Val::Px(7.0 * cur_scale),
                            ),
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(2.0 * cur_scale),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.05, 0.14, 0.24, 0.85)),
                        BorderColor::all(Color::srgba(0.20, 0.56, 0.82, 0.45)),
                    ))
                    .with_children(|card| {
                        card.spawn((
                            Text::new(label),
                            text_font(&font_handle, 10.5 * cur_scale),
                            TextColor(Color::srgb(0.58, 0.80, 0.96)),
                        ));
                        card.spawn((
                            Text::new(value),
                            text_font(&font_handle, 19.0 * cur_scale),
                            TextColor(color),
                        ));
                    });
                }

                col.spawn((
                    Text::new(format!(
                        "Health: {hp} / {max_hp}\nArmor Rating: {armor_rating}\nEquipped Pieces: {equipped_count}"
                    )),
                    text_font(&font_handle, 12.0 * cur_scale),
                    TextColor(Color::srgb(0.76, 0.88, 0.96)),
                ));
            });

            // Center Column: Live 3D Player Turntable
            body.spawn((
                Node {
                    width: Val::Percent(38.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    padding: UiRect::all(Val::Px(8.0 * cur_scale)),
                    row_gap: Val::Px(6.0 * cur_scale),
                    border: UiRect::all(Val::Px(1.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.02, 0.06, 0.12, 0.92)),
                BorderColor::all(Color::srgba(0.18, 0.54, 0.82, 0.5)),
            ))
            .with_children(|center| {
                // 3D Render Target Image (direct GPU Handle<Image>, zero squishing)
                center
                    .spawn((
                        Button,
                        BevyCharSheetViewport,
                        Node {
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(Color::NONE),
                    ))
                    .with_children(|vp| {
                        if let Some(handle) = vr_picture.clone() {
                            vp.spawn((
                                Node {
                                    height: Val::Percent(100.0),
                                    max_width: Val::Percent(100.0),
                                    aspect_ratio: Some(vr_aspect),
                                    ..default()
                                },
                                MaterialNode(handle),
                            ));
                        } else {
                            vp.spawn((
                                Text::new("Loading 3D Preview..."),
                                text_font(&font_handle, 13.0 * cur_scale),
                                TextColor(Color::srgb(0.6, 0.8, 0.95)),
                            ));
                        }
                    });

                // Turntable Controls Bar
                center
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(6.0 * cur_scale),
                        ..default()
                    })
                    .with_children(|bar| {
                        for (label, action) in [
                            ("< SPIN", CharSheetAction::SpinLeft),
                            ("SPIN >", CharSheetAction::SpinRight),
                            ("+", CharSheetAction::ZoomIn),
                            ("-", CharSheetAction::ZoomOut),
                            ("RESET", CharSheetAction::ResetView),
                        ] {
                            bar.spawn((
                                Button,
                                action,
                                Node {
                                    padding: UiRect::axes(
                                        Val::Px(9.0 * cur_scale),
                                        Val::Px(4.0 * cur_scale),
                                    ),
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.07, 0.19, 0.32, 0.95)),
                                BorderColor::all(Color::srgba(0.30, 0.72, 0.98, 0.75)),
                            ))
                            .with_children(|b| {
                                b.spawn((
                                    Text::new(label),
                                    text_font(&font_handle, 11.0 * cur_scale),
                                    TextColor(Color::srgb(0.92, 0.97, 1.0)),
                                ));
                            });
                        }
                    });
            });

            // Right Column: Equipped Gear + Backpack Inventory
            body.spawn((
                Node {
                    width: Val::Percent(38.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(10.0 * cur_scale)),
                    row_gap: Val::Px(8.0 * cur_scale),
                    border: UiRect::all(Val::Px(1.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.035, 0.095, 0.17, 0.92)),
                BorderColor::all(Color::srgba(0.16, 0.48, 0.72, 0.45)),
            ))
            .with_children(|right| {
                right.spawn((
                    Text::new("EQUIPPED GEAR  (CLICK TO UNEQUIP)"),
                    text_font(&font_handle, 12.0 * cur_scale),
                    TextColor(Color::srgb(0.55, 0.85, 1.0)),
                ));

                right
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(3.0 * cur_scale),
                        ..default()
                    })
                    .with_children(|list| {
                        for slot in [
                            EQUIP_SLOT_MAIN_HAND,
                            EQUIP_SLOT_OFFHAND,
                            EQUIP_SLOT_HEAD,
                            EQUIP_SLOT_CHEST,
                            EQUIP_SLOT_HANDS,
                            EQUIP_SLOT_WAIST,
                            EQUIP_SLOT_LEGS,
                            EQUIP_SLOT_FEET,
                            EQUIP_SLOT_WRISTS,
                        ] {
                            let equipped = inventory
                                .equipped
                                .get(usize::from(slot.saturating_sub(1)))
                                .and_then(Option::as_ref);
                            let border_col = equipped
                                .map_or(Color::srgba(0.20, 0.42, 0.60, 0.4), |i| {
                                    quality_color(i.quality)
                                });
                            list.spawn((
                                Button,
                                CharSheetAction::UnequipSlot(slot),
                                Node {
                                    width: Val::Percent(100.0),
                                    padding: UiRect::axes(
                                        Val::Px(8.0 * cur_scale),
                                        Val::Px(3.5 * cur_scale),
                                    ),
                                    justify_content: JustifyContent::SpaceBetween,
                                    align_items: AlignItems::Center,
                                    border: UiRect::left(Val::Px(3.0)),
                                    ..default()
                                },
                                BackgroundColor(if equipped.is_some() {
                                    Color::srgba(0.06, 0.16, 0.28, 0.92)
                                } else {
                                    Color::srgba(0.03, 0.08, 0.14, 0.70)
                                }),
                                BorderColor::all(border_col),
                            ))
                            .with_children(|row| {
                                row.spawn((
                                    Text::new(slot_label(slot)),
                                    text_font(&font_handle, 11.0 * cur_scale),
                                    TextColor(Color::srgb(0.56, 0.76, 0.90)),
                                ));
                                let desc = equipped.map_or_else(
                                    || "Empty".to_string(),
                                    |i| format!("{} (iLvl {})", i.name, i.item_rating),
                                );
                                row.spawn((
                                    Text::new(desc),
                                    text_font(&font_handle, 11.0 * cur_scale),
                                    TextColor(if equipped.is_some() {
                                        Color::srgb(0.95, 0.98, 1.0)
                                    } else {
                                        Color::srgb(0.42, 0.54, 0.64)
                                    }),
                                ));
                            });
                        }
                    });

                right.spawn((
                    Text::new(format!(
                        "BACKPACK ({bag_count}/{})  (CLICK TO EQUIP)",
                        inventory.bag_capacity
                    )),
                    text_font(&font_handle, 12.0 * cur_scale),
                    TextColor(Color::srgb(0.95, 0.82, 0.35)),
                ));

                right
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(3.0 * cur_scale),
                        overflow: Overflow::clip(),
                        ..default()
                    })
                    .with_children(|bag_list| {
                        for (idx, opt) in inventory.bag.iter().enumerate() {
                            let Some(item) = opt else { continue };
                            let bag_slot = (idx + 1) as u32;
                            bag_list
                                .spawn((
                                    Button,
                                    CharSheetAction::EquipBagSlot(bag_slot),
                                    Node {
                                        width: Val::Percent(100.0),
                                        padding: UiRect::axes(
                                            Val::Px(8.0 * cur_scale),
                                            Val::Px(4.0 * cur_scale),
                                        ),
                                        justify_content: JustifyContent::SpaceBetween,
                                        align_items: AlignItems::Center,
                                        border: UiRect::left(Val::Px(3.0)),
                                        ..default()
                                    },
                                    BackgroundColor(Color::srgba(0.06, 0.15, 0.26, 0.92)),
                                    BorderColor::all(quality_color(item.quality)),
                                ))
                                .with_children(|row| {
                                    row.spawn((
                                        Text::new(format!("[{bag_slot}] {}", item.name)),
                                        text_font(&font_handle, 11.5 * cur_scale),
                                        TextColor(Color::srgb(0.96, 0.98, 1.0)),
                                    ));
                                    let slot_text = item
                                        .equip_slot
                                        .map_or("Item", slot_label);
                                    row.spawn((
                                        Text::new(format!("{slot_text}  |  {}", item.item_rating)),
                                        text_font(&font_handle, 11.0 * cur_scale),
                                        TextColor(Color::srgb(0.62, 0.84, 0.98)),
                                    ));
                                });
                        }
                    });
            });
        });
    });
}
