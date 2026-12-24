//! Action Mode layered UI: dynamic multi-state reticle, diegetic contextual
//! interact prompt, and optional minimal ESO-style Action HUD (Health and
//! Class Resource bars with OOC fade, Dual 5+1 bar, Target Bar with
//! Off-Balance/debuffs/cast bar, and top Compass).
//!
//! All nodes stay `Visibility::Hidden` whenever Classic Mode is active so
//! toggling back to Classic leaves zero lingering Action Mode UI elements.

use bevy::prelude::*;
use input::Action;
use play::camera::Mode;
use viewer::options::{KEYBOARD, PAD, bound};
use viewer::tune::Tunable;
use viewer::{Game, PLAYER};

use crate::combat_input::{Pick, hovered, npc_opens_vendor};
use crate::hud_bridge::{npc_class_label, short_name, unit_name};

/// Reticle target allegiance and weapon-reach state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReticleAllegiance {
    Empty,
    Friendly,
    Interactable,
    HostileInRange,
    HostileOutOfRange,
}

/// ESO-style stealth detection eye state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StealthEyeState {
    /// Completely hidden: narrow closed slit.
    Hidden,
    /// An enemy is suspicious: half-open amber eye.
    Suspicious,
    /// Detected / in combat: wide open crimson eye.
    Detected,
}

/// Per-frame snapshot driving the layered Action Mode reticle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ReticleState {
    pub visible: bool,
    pub allegiance: ReticleAllegiance,
    pub opacity: f32,
    pub soft_targeted: bool,
    pub hard_focused: bool,
    pub light_pulse: f32,
    pub heavy_charge: Option<f32>,
    pub stealth_eye: Option<StealthEyeState>,
}

/// Per-frame snapshot for the diegetic contextual interact prompt below the reticle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InteractPromptState {
    pub text: String,
    pub greyed: bool,
}

/// Returns the reticle RGBA color for `allegiance` with `opacity`.
pub(crate) fn reticle_color(allegiance: ReticleAllegiance, opacity: f32) -> Color {
    let a = opacity.clamp(0.1, 1.0);
    match allegiance {
        ReticleAllegiance::Empty => Color::srgba(1.0, 1.0, 1.0, a),
        ReticleAllegiance::Friendly => Color::srgba(0.35, 0.88, 0.72, a),
        ReticleAllegiance::Interactable => Color::srgba(1.0, 0.84, 0.25, a),
        ReticleAllegiance::HostileInRange => Color::srgba(1.0, 0.20, 0.16, a),
        ReticleAllegiance::HostileOutOfRange => Color::srgba(0.58, 0.18, 0.18, a),
    }
}

/// Evaluates the current frame's [`ReticleState`] from [`Game`].
pub(crate) fn compute_reticle_state(g: &Game) -> ReticleState {
    let visible = g.rig.mode == Mode::Action
        && g.world.rules.action
        && !crate::charselect::active()
        && !g.rig.cursor_free
        && !g.menu.open
        && !g.flash_prefs_open
        && !g.flash_window_open
        && !g.creating
        && g.talk.is_none();

    let opacity = g.menu.gameplay.action_reticle_opacity.clamp(0.1, 1.0);
    let me = g.world.unit(PLAYER);
    let reach_cm = g.world.ability(g.basic).map_or(400, |d| d.range.max(400)) as f32;

    let mut allegiance = ReticleAllegiance::Empty;
    if let Some(pick) = hovered() {
        match pick {
            Pick::Unit(id) if id != PLAYER => {
                if let Some(u) = g.world.unit(id).filter(|u| u.alive()) {
                    if u.hostile {
                        let dist_cm = me.map_or(f32::MAX, |m| {
                            let dx = (u.position[0] - m.position[0]) as f32;
                            let dy = (u.position[1] - m.position[1]) as f32;
                            let dz = (u.position[2] - m.position[2]) as f32;
                            (dx * dx + dy * dy + dz * dz).sqrt()
                        });
                        allegiance = if dist_cm <= reach_cm {
                            ReticleAllegiance::HostileInRange
                        } else {
                            ReticleAllegiance::HostileOutOfRange
                        };
                    } else {
                        allegiance = ReticleAllegiance::Friendly;
                    }
                }
            }
            Pick::Corpse(_) | Pick::Interactable(_) => {
                allegiance = ReticleAllegiance::Interactable;
            }
            Pick::Npc(i) => {
                let foe = g
                    .npcs
                    .get(i)
                    .is_some_and(|n| crate::combat_input::is_unarmed_foe(g, n));
                allegiance = if foe {
                    ReticleAllegiance::HostileOutOfRange
                } else {
                    ReticleAllegiance::Friendly
                };
            }
            _ => {}
        }
    } else if let Some(tid) = g.soft.current
        && let Some(u) = g.world.unit(tid).filter(|u| u.alive() && u.hostile)
    {
        let dist_cm = me.map_or(f32::MAX, |m| {
            let dx = (u.position[0] - m.position[0]) as f32;
            let dy = (u.position[1] - m.position[1]) as f32;
            let dz = (u.position[2] - m.position[2]) as f32;
            (dx * dx + dy * dy + dz * dz).sqrt()
        });
        allegiance = if dist_cm <= reach_cm {
            ReticleAllegiance::HostileInRange
        } else {
            ReticleAllegiance::HostileOutOfRange
        };
    }

    let soft_targeted = g.soft.current.is_some();
    let hard_focused = g.soft.focus.is_some() || g.soft.locked;
    let heavy_charge = g.attack_charge.charge_progress(g.world.now);

    let stealth_eye = me.filter(|m| m.stealthed).map(|m| {
        let in_combat = m.in_combat
            || g.world
                .units
                .iter()
                .any(|u| u.hostile && u.alive() && u.target == Some(PLAYER));
        if in_combat {
            StealthEyeState::Detected
        } else if g.action_suspicious_until > g.world.now {
            StealthEyeState::Suspicious
        } else {
            StealthEyeState::Hidden
        }
    });

    ReticleState {
        visible,
        allegiance,
        opacity,
        soft_targeted,
        hard_focused,
        light_pulse: g.action_reticle_pulse.clamp(0.0, 1.0),
        heavy_charge,
        stealth_eye,
    }
}

/// Evaluates the diegetic contextual interact prompt for the entity under the
/// center-screen reticle within 6.0 metres.
pub(crate) fn compute_interact_prompt(g: &Game) -> Option<InteractPromptState> {
    if g.rig.mode != Mode::Action
        || !g.world.rules.action
        || crate::charselect::active()
        || g.rig.cursor_free
        || !g.menu.gameplay.action_interact_prompt
        || g.menu.open
        || g.flash_prefs_open
        || g.flash_window_open
        || g.creating
        || g.talk.is_some()
    {
        return None;
    }
    let pick = hovered()?;
    let hover = g.hover?;
    let max_reach = viewer::tune::ActionMode::current().interact_reach.max(4.0);
    let near_reach = viewer::tune::ActionMode::current()
        .interact_near_reach
        .min(max_reach);
    if hover.distance_m > max_reach {
        return None;
    }
    let pad = g.frame.last_device == input::Device::Gamepad;
    let profile = if pad { PAD } else { KEYBOARD };
    let key = bound(&g.mapper.profiles[profile], Action::Interact)
        .split(',')
        .next()
        .unwrap_or("E")
        .trim()
        .trim_start_matches("Key")
        .to_string();

    let (verb, target_name, restricted) = match pick {
        Pick::Npc(i) => {
            let npc = g
                .npcs
                .get(i)
                .filter(|n| !crate::combat_input::is_unarmed_foe(g, n))?;
            let name = npc.screen_name.as_deref().unwrap_or(&npc.name);
            let verb = if crate::combat_input::is_taxi_droid(npc) {
                "Travel"
            } else if npc_opens_vendor(g, npc) {
                "Shop with"
            } else {
                "Talk to"
            };
            (verb, name.to_string(), false)
        }
        Pick::Corpse(id) => {
            let name = g
                .foe_names
                .get(&id)
                .cloned()
                .unwrap_or_else(|| format!("Corpse #{}", id.0));
            ("Loot", name, false)
        }
        Pick::Interactable(i) => {
            let item = g.interactables.get(i)?;
            let verb = match item.kind {
                play::interact::InteractableKind::Door => {
                    if item.closed {
                        "Open"
                    } else {
                        "Close"
                    }
                }
                play::interact::InteractableKind::LootChest => "Loot",
                play::interact::InteractableKind::Taxi => "Use Taxi",
                play::interact::InteractableKind::AreaExit => "Enter",
                _ => "Use",
            };
            let restricted = hover.state == play::interact::CursorState::Restricted;
            (verb, item.name.clone(), restricted)
        }
        Pick::Unit(_) => return None,
    };

    let greyed = restricted || hover.distance_m > near_reach;
    Some(InteractPromptState {
        text: format!("[{key}] {verb} {target_name}"),
        greyed,
    })
}

/// Computes target opacity for minimal Action HUD resource bars: low opacity
/// (`0.18`) when out of combat with Health and Class Resource rested/full, `1.0` otherwise.
pub(crate) fn ooc_fade_target(
    in_combat: bool,
    hp: i64,
    max_hp: i64,
    res: i64,
    max_res: i64,
    res_inverted: bool,
) -> f32 {
    if in_combat {
        return 1.0;
    }
    let hp_full = max_hp <= 0 || hp >= max_hp;
    let res_full = if max_res <= 0 {
        true
    } else if res_inverted {
        res <= 0
    } else {
        res >= max_res
    };
    if hp_full && res_full { 0.18 } else { 1.0 }
}

/// Projects a world bearing (radians, sim yaw convention where 0 is +Y / North
/// and +pi/2 is +X / East) relative to camera `cam_yaw` into normalized compass
/// position `0.0..=1.0` across a `±90°` field of view. Returns `None` if behind.
pub(crate) fn compass_x_fraction(bearing_rad: f32, cam_yaw: f32) -> Option<f32> {
    use std::f32::consts::{FRAC_PI_2, PI, TAU};
    let rel = (bearing_rad - cam_yaw + PI).rem_euclid(TAU) - PI;
    if rel.abs() > FRAC_PI_2 {
        return None;
    }
    Some(0.5 + (rel / FRAC_PI_2) * 0.48)
}

// ---------------------------------------------------------------------------
// Marker components for Action Mode UI entities
// ---------------------------------------------------------------------------

#[derive(Component)]
struct ActionReticleRoot;

#[derive(Component)]
struct ReticleDot;

#[derive(Component)]
struct ReticleTick(u8); // 0=Top, 1=Bottom, 2=Left, 3=Right

#[derive(Component)]
struct ReticleBracket(u8); // 0=TL, 1=TR, 2=BL, 3=BR

#[derive(Component)]
struct ReticleFocusDiamond;

#[derive(Component)]
struct ReticleChargeRing;

#[derive(Component)]
struct ReticleStealthEye;

#[derive(Component)]
struct ReticleStealthEyeText;

#[derive(Component)]
struct InteractPromptRoot;

#[derive(Component)]
struct InteractPromptText;

#[derive(Component)]
struct MinimalHudRoot;

#[derive(Component)]
struct MinimalHpFill;

#[derive(Component)]
struct MinimalResourceFill;

#[derive(Component)]
struct MinimalBarSideText;

#[derive(Component)]
struct MinimalBarSlotText(usize);

#[derive(Component)]
struct MinimalTargetRoot;

#[derive(Component)]
struct MinimalTargetName;

#[derive(Component)]
struct MinimalTargetHpFill;

#[derive(Component)]
struct MinimalTargetDebuffs;

#[derive(Component)]
struct MinimalTargetCastRoot;

#[derive(Component)]
struct MinimalTargetCastFill;

#[derive(Component)]
struct MinimalTargetCastText;

#[derive(Component)]
struct CompassRoot;

#[derive(Component)]
struct CompassCardinal(usize);

#[derive(Component)]
struct CompassMarker(usize);

const CARDINALS: [(&str, f32); 8] = [
    ("N", 0.0),
    ("NE", std::f32::consts::FRAC_PI_4),
    ("E", std::f32::consts::FRAC_PI_2),
    ("SE", 3.0 * std::f32::consts::FRAC_PI_4),
    ("S", std::f32::consts::PI),
    ("SW", -3.0 * std::f32::consts::FRAC_PI_4),
    ("W", -std::f32::consts::FRAC_PI_2),
    ("NW", -std::f32::consts::FRAC_PI_4),
];

const COMPASS_MARKER_SLOTS: usize = 8;

#[derive(Resource, Default)]
struct ActionHudAnim {
    ooc_alpha: f32,
}

pub struct ActionHudPlugin;

impl Plugin for ActionHudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ActionHudAnim>()
            .add_systems(Startup, setup_action_hud)
            .add_systems(
                Update,
                (
                    update_reticle_and_prompt,
                    update_minimal_hud,
                    update_compass,
                )
                    .in_set(viewer::Stage::Hud)
                    .after(crate::hud_bridge::hud),
            );
    }
}

fn setup_action_hud(mut commands: Commands) {
    // 1. Layered Dynamic Reticle centered on viewport.
    commands
        .spawn((
            ActionReticleRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Percent(50.0),
                width: Val::Px(0.0),
                height: Val::Px(0.0),
                ..default()
            },
            GlobalZIndex(20),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|root| {
            // Center dot
            root.spawn((
                ReticleDot,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-2.0),
                    top: Val::Px(-2.0),
                    width: Val::Px(4.0),
                    height: Val::Px(4.0),
                    ..default()
                },
                BackgroundColor(Color::WHITE),
            ));
            // 4 directional ticks (Top, Bottom, Left, Right)
            for idx in 0..4u8 {
                let (w, h) = if idx < 2 { (2.0, 7.0) } else { (7.0, 2.0) };
                root.spawn((
                    ReticleTick(idx),
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Px(w),
                        height: Val::Px(h),
                        ..default()
                    },
                    BackgroundColor(Color::WHITE),
                ));
            }
            // 4 corner brackets for soft-target & hard Target Focus
            for idx in 0..4u8 {
                let border = match idx {
                    0 => UiRect {
                        left: Val::Px(2.0),
                        top: Val::Px(2.0),
                        ..default()
                    },
                    1 => UiRect {
                        right: Val::Px(2.0),
                        top: Val::Px(2.0),
                        ..default()
                    },
                    2 => UiRect {
                        left: Val::Px(2.0),
                        bottom: Val::Px(2.0),
                        ..default()
                    },
                    _ => UiRect {
                        right: Val::Px(2.0),
                        bottom: Val::Px(2.0),
                        ..default()
                    },
                };
                root.spawn((
                    ReticleBracket(idx),
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Px(7.0),
                        height: Val::Px(7.0),
                        border,
                        ..default()
                    },
                    BorderColor::all(Color::WHITE),
                    Visibility::Hidden,
                ));
            }
            // Target Focus crisp white diamond accent
            root.spawn((
                ReticleFocusDiamond,
                Text::new("<>"),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(Color::WHITE),
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-8.0),
                    top: Val::Px(-26.0),
                    ..default()
                },
                Visibility::Hidden,
            ));
            // Heavy-charge converging ring
            root.spawn((
                ReticleChargeRing,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-24.0),
                    top: Val::Px(-24.0),
                    width: Val::Px(48.0),
                    height: Val::Px(48.0),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BorderColor::all(Color::srgba(1.0, 0.85, 0.25, 0.9)),
                Visibility::Hidden,
            ));
            // Stealth detection eye container
            root.spawn((
                ReticleStealthEye,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-22.0),
                    top: Val::Px(-10.0),
                    width: Val::Px(44.0),
                    height: Val::Px(20.0),
                    border: UiRect::all(Val::Px(1.5)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BorderColor::all(Color::srgba(0.85, 0.9, 1.0, 0.85)),
                BackgroundColor(Color::srgba(0.05, 0.08, 0.14, 0.55)),
                Visibility::Hidden,
            ))
            .with_children(|eye| {
                eye.spawn((
                    ReticleStealthEyeText,
                    Text::new("---"),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                ));
            });
        });

    // 2. Diegetic contextual interact prompt below the reticle.
    commands
        .spawn((
            InteractPromptRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Percent(50.0),
                margin: UiRect {
                    left: Val::Px(-120.0),
                    top: Val::Px(28.0),
                    ..default()
                },
                width: Val::Px(240.0),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.06, 0.10, 0.78)),
            BorderColor::all(Color::srgba(0.95, 0.82, 0.35, 0.65)),
            GlobalZIndex(21),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|p| {
            p.spawn((
                InteractPromptText,
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                TextColor(Color::srgb(0.98, 0.94, 0.80)),
            ));
        });

    // 3. Minimal ESO-style bottom-center resource bars + 5+1 Action Bar.
    commands
        .spawn((
            MinimalHudRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                bottom: Val::Px(24.0),
                margin: UiRect {
                    left: Val::Px(-220.0),
                    ..default()
                },
                width: Val::Px(440.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(5.0),
                align_items: AlignItems::Center,
                ..default()
            },
            GlobalZIndex(18),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|root| {
            // Two sleek horizontal bars above the 5+1 bar: Health and Class Resource.
            root.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(10.0),
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|row| {
                // Health (left)
                row.spawn((
                    Node {
                        width: Val::Percent(52.0),
                        height: Val::Px(12.0),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.04, 0.04, 0.85)),
                    BorderColor::all(Color::srgba(0.90, 0.25, 0.22, 0.7)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        MinimalHpFill,
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.84, 0.18, 0.16, 0.95)),
                    ));
                });
                // Class Resource (right)
                row.spawn((
                    Node {
                        width: Val::Percent(48.0),
                        height: Val::Px(10.0),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.05, 0.06, 0.10, 0.80)),
                    BorderColor::all(Color::srgba(0.35, 0.55, 0.95, 0.6)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        MinimalResourceFill,
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.22, 0.52, 0.95, 0.92)),
                    ));
                });
            });

            // Compact Dual 5+1 Action Bar row.
            root.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(5.0),
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|bar_row| {
                bar_row.spawn((
                    MinimalBarSideText,
                    Text::new("[F]"),
                    TextFont {
                        font_size: FontSize::Px(12.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.95, 0.82, 0.35)),
                ));
                for slot in 0..play::bar::SLOTS_PER_BAR {
                    bar_row
                        .spawn((
                            Node {
                                width: Val::Px(62.0),
                                height: Val::Px(34.0),
                                border: UiRect::all(Val::Px(1.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                padding: UiRect::all(Val::Px(2.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.05, 0.07, 0.11, 0.82)),
                            BorderColor::all(if slot == 5 {
                                Color::srgba(0.95, 0.78, 0.25, 0.85)
                            } else {
                                Color::srgba(0.55, 0.65, 0.78, 0.55)
                            }),
                        ))
                        .with_children(|cell| {
                            cell.spawn((
                                MinimalBarSlotText(slot),
                                Text::new(""),
                                TextFont {
                                    font_size: FontSize::Px(10.0),
                                    ..default()
                                },
                                TextColor(Color::WHITE),
                            ));
                        });
                }
            });
        });

    // 4. Top-center Compass Bar.
    commands
        .spawn((
            CompassRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Px(10.0),
                margin: UiRect {
                    left: Val::Px(-210.0),
                    ..default()
                },
                width: Val::Px(420.0),
                height: Val::Px(22.0),
                border: UiRect::bottom(Val::Px(1.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.09, 0.62)),
            BorderColor::all(Color::srgba(0.75, 0.80, 0.90, 0.45)),
            GlobalZIndex(18),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|compass| {
            for (idx, (label, _)) in CARDINALS.iter().enumerate() {
                compass.spawn((
                    CompassCardinal(idx),
                    Text::new(*label),
                    TextFont {
                        font_size: FontSize::Px(12.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.88, 0.90, 0.95)),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(3.0),
                        left: Val::Percent(50.0),
                        ..default()
                    },
                    Visibility::Hidden,
                ));
            }
            for idx in 0..COMPASS_MARKER_SLOTS {
                compass.spawn((
                    CompassMarker(idx),
                    Text::new("*"),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::srgb(1.0, 0.85, 0.25)),
                    Node {
                        position_type: PositionType::Absolute,
                        top: Val::Px(2.0),
                        left: Val::Percent(50.0),
                        ..default()
                    },
                    Visibility::Hidden,
                ));
            }
        });

    // 5. Top-center Target Bar (underneath Compass).
    commands
        .spawn((
            MinimalTargetRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Px(38.0),
                margin: UiRect {
                    left: Val::Px(-170.0),
                    ..default()
                },
                width: Val::Px(340.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                align_items: AlignItems::Center,
                ..default()
            },
            GlobalZIndex(18),
            bevy::ui::FocusPolicy::Pass,
            Visibility::Hidden,
        ))
        .with_children(|root| {
            root.spawn((
                MinimalTargetName,
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(13.0),
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
            root.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(11.0),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.08, 0.04, 0.04, 0.82)),
                BorderColor::all(Color::srgba(0.95, 0.25, 0.22, 0.7)),
            ))
            .with_children(|bar| {
                bar.spawn((
                    MinimalTargetHpFill,
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.86, 0.20, 0.16, 0.94)),
                ));
            });
            root.spawn((
                MinimalTargetDebuffs,
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(11.0),
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.85, 0.25)),
            ));
            root.spawn((
                MinimalTargetCastRoot,
                Node {
                    width: Val::Percent(82.0),
                    height: Val::Px(14.0),
                    border: UiRect::all(Val::Px(1.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(Color::srgba(0.06, 0.05, 0.08, 0.85)),
                BorderColor::all(Color::srgba(1.0, 0.65, 0.15, 0.8)),
                Visibility::Hidden,
            ))
            .with_children(|cast| {
                cast.spawn((
                    MinimalTargetCastFill,
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Percent(0.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(1.0, 0.55, 0.10, 0.78)),
                ));
                cast.spawn((
                    MinimalTargetCastText,
                    Text::new(""),
                    TextFont {
                        font_size: FontSize::Px(10.0),
                        ..default()
                    },
                    TextColor(Color::WHITE),
                ));
            });
        });
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_reticle_and_prompt(
    game: Res<Game>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut vis_set: ParamSet<(
        Query<&mut Visibility, With<ActionReticleRoot>>,
        Query<&mut Visibility, With<InteractPromptRoot>>,
        Query<(&mut BackgroundColor, &mut Visibility), With<ReticleDot>>,
        Query<(
            &ReticleTick,
            &mut Node,
            &mut BackgroundColor,
            &mut Visibility,
        )>,
        Query<(
            &ReticleBracket,
            &mut Node,
            &mut BorderColor,
            &mut Visibility,
        )>,
        Query<&mut Visibility, With<ReticleFocusDiamond>>,
        Query<(&mut Node, &mut BorderColor, &mut Visibility), With<ReticleChargeRing>>,
        Query<(&mut Node, &mut BorderColor, &mut Visibility), With<ReticleStealthEye>>,
    )>,
    mut stealth_text: Query<(&mut Text, &mut TextColor), With<ReticleStealthEyeText>>,
    mut prompt_text: Query<
        (&mut Text, &mut TextColor),
        (With<InteractPromptText>, Without<ReticleStealthEyeText>),
    >,
) {
    let g = &*game;
    let is_loading = !loading.is_empty();

    // 1. Reticle
    let mut rs = compute_reticle_state(g);
    if is_loading {
        rs.visible = false;
    }
    if let Ok(mut vis) = vis_set.p0().single_mut() {
        let want = if rs.visible {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *vis != want {
            *vis = want;
        }
    }
    if rs.visible {
        let col = reticle_color(rs.allegiance, rs.opacity);
        let stealthed = rs.stealth_eye.is_some();
        if let Ok((mut bg, mut vis)) = vis_set.p2().single_mut() {
            bg.0 = col;
            *vis = if stealthed {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            };
        }
        let spread = 6.0 + rs.light_pulse * 7.0;
        for (tick, mut node, mut bg, mut vis) in &mut vis_set.p3() {
            bg.0 = col;
            *vis = if stealthed {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            };
            match tick.0 {
                0 => {
                    node.left = Val::Px(-1.0);
                    node.top = Val::Px(-spread - 7.0);
                }
                1 => {
                    node.left = Val::Px(-1.0);
                    node.top = Val::Px(spread);
                }
                2 => {
                    node.left = Val::Px(-spread - 7.0);
                    node.top = Val::Px(-1.0);
                }
                _ => {
                    node.left = Val::Px(spread);
                    node.top = Val::Px(-1.0);
                }
            }
        }
        let b_off = if rs.hard_focused { 11.0 } else { 15.0 };
        let b_col = if rs.hard_focused {
            Color::srgba(1.0, 1.0, 1.0, rs.opacity)
        } else {
            col
        };
        for (br, mut node, mut border, mut vis) in &mut vis_set.p4() {
            *border = BorderColor::all(b_col);
            *vis = if rs.soft_targeted && !stealthed {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            match br.0 {
                0 => {
                    node.left = Val::Px(-b_off - 7.0);
                    node.top = Val::Px(-b_off - 7.0);
                }
                1 => {
                    node.left = Val::Px(b_off);
                    node.top = Val::Px(-b_off - 7.0);
                }
                2 => {
                    node.left = Val::Px(-b_off - 7.0);
                    node.top = Val::Px(b_off);
                }
                _ => {
                    node.left = Val::Px(b_off);
                    node.top = Val::Px(b_off);
                }
            }
        }
        if let Ok(mut vis) = vis_set.p5().single_mut() {
            *vis = if rs.hard_focused && !stealthed {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
        }
        if let Ok((mut node, mut border, mut vis)) = vis_set.p6().single_mut() {
            if let Some(p) = rs.heavy_charge {
                let size = 56.0 - 42.0 * p.clamp(0.0, 1.0);
                let half = size * 0.5;
                node.width = Val::Px(size);
                node.height = Val::Px(size);
                node.left = Val::Px(-half);
                node.top = Val::Px(-half);
                *border = BorderColor::all(if p >= 0.99 {
                    Color::srgba(1.0, 0.95, 0.35, rs.opacity)
                } else {
                    Color::srgba(1.0, 0.72, 0.20, rs.opacity * 0.9)
                });
                *vis = Visibility::Inherited;
            } else {
                *vis = Visibility::Hidden;
            }
        }
        if let Ok((mut node, mut border, mut vis)) = vis_set.p7().single_mut() {
            if let Some(eye) = rs.stealth_eye {
                let (h, col, glyph) = match eye {
                    StealthEyeState::Hidden => {
                        (8.0, Color::srgba(0.80, 0.88, 1.0, rs.opacity), "---")
                    }
                    StealthEyeState::Suspicious => {
                        (16.0, Color::srgba(1.0, 0.78, 0.22, rs.opacity), "< o >")
                    }
                    StealthEyeState::Detected => {
                        (22.0, Color::srgba(1.0, 0.22, 0.18, rs.opacity), "< (O) >")
                    }
                };
                node.height = Val::Px(h);
                node.top = Val::Px(-h * 0.5);
                *border = BorderColor::all(col);
                *vis = Visibility::Inherited;
                if let Ok((mut txt, mut tc)) = stealth_text.single_mut() {
                    txt.0 = glyph.into();
                    tc.0 = col;
                }
            } else {
                *vis = Visibility::Hidden;
            }
        }
    }

    // 2. Diegetic contextual interact prompt
    let prompt = if is_loading {
        None
    } else {
        compute_interact_prompt(g)
    };
    if let Ok(mut vis) = vis_set.p1().single_mut() {
        let want = if prompt.is_some() {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *vis != want {
            *vis = want;
        }
    }
    if let Some(prompt) = prompt
        && let Ok((mut txt, mut col)) = prompt_text.single_mut()
    {
        if txt.0 != prompt.text {
            txt.0 = prompt.text;
        }
        col.0 = if prompt.greyed {
            Color::srgb(0.62, 0.62, 0.66)
        } else {
            Color::srgb(0.98, 0.94, 0.80)
        };
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_minimal_hud(
    game: Res<Game>,
    time: Res<Time>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut anim: ResMut<ActionHudAnim>,
    mut roots: ParamSet<(
        Query<&mut Visibility, With<MinimalHudRoot>>,
        Query<&mut Visibility, With<MinimalTargetRoot>>,
        Query<&mut Visibility, With<MinimalTargetCastRoot>>,
    )>,
    mut fills: ParamSet<(
        Query<(&mut Node, &mut BackgroundColor), With<MinimalHpFill>>,
        Query<(&mut Node, &mut BackgroundColor), With<MinimalResourceFill>>,
        Query<&mut Node, With<MinimalTargetHpFill>>,
        Query<(&mut Node, &mut BackgroundColor), With<MinimalTargetCastFill>>,
    )>,
    mut texts: ParamSet<(
        Query<&mut Text, With<MinimalBarSideText>>,
        Query<(&MinimalBarSlotText, &mut Text)>,
        Query<&mut Text, With<MinimalTargetName>>,
        Query<&mut Text, With<MinimalTargetDebuffs>>,
        Query<&mut Text, With<MinimalTargetCastText>>,
    )>,
) {
    let g = &*game;
    let action_active = g.rig.mode == Mode::Action
        && g.world.rules.action
        && !crate::charselect::active()
        && loading.is_empty()
        && !g.menu.open
        && !g.flash_prefs_open
        && !g.creating
        && g.talk.is_none();

    let show_minimal = action_active && g.menu.gameplay.action_minimal_hud && !g.flash_window_open;

    if let Ok(mut vis) = roots.p0().single_mut() {
        *vis = if show_minimal {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }

    if show_minimal && let Some(me) = g.world.unit(PLAYER) {
        let target_alpha = ooc_fade_target(
            me.in_combat,
            me.hp,
            me.max_hp,
            me.resource.current,
            me.resource.max,
            me.resource.inverted,
        );
        if target_alpha >= 0.99 {
            anim.ooc_alpha = 1.0;
        } else {
            let k = (time.delta_secs() * 3.0).clamp(0.0, 1.0);
            anim.ooc_alpha += (target_alpha - anim.ooc_alpha) * k;
        }
        let a = anim.ooc_alpha.clamp(0.15, 1.0);
        let hp_pct = if me.max_hp > 0 {
            ((me.hp as f32 / me.max_hp as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let res_pct = if me.resource.max > 0 {
            ((me.resource.current as f32 / me.resource.max as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        if let Ok((mut node, mut bg)) = fills.p0().single_mut() {
            node.width = Val::Percent(hp_pct);
            bg.0 = Color::srgba(0.84, 0.18, 0.16, 0.95 * a);
        }
        if let Ok((mut node, mut bg)) = fills.p1().single_mut() {
            node.width = Val::Percent(res_pct);
            bg.0 = Color::srgba(0.22, 0.52, 0.95, 0.92 * a);
        }
        if let Ok(mut side) = texts.p0().single_mut() {
            side.0 = match g.action_bars.active {
                play::bar::BarSide::Front => "[F]".into(),
                play::bar::BarSide::Back => "[B]".into(),
            };
        }
        let active_slots = g.action_bars.active_slots();
        for (slot_tag, mut txt) in &mut texts.p1() {
            let i = slot_tag.0;
            let key_lbl = if i == 5 {
                "R".to_string()
            } else {
                (i + 1).to_string()
            };
            let label = match active_slots.get(i).copied().unwrap_or_default() {
                play::bar::BarSlot::Ability(id) => {
                    let name = short_name(&crate::armory::name_of(id));
                    let short: String = name.chars().take(7).collect();
                    format!("{key_lbl}:{short}")
                }
                play::bar::BarSlot::Umbrella(role) => format!("{key_lbl}:{role:?}"),
                play::bar::BarSlot::Empty => format!("{key_lbl}:-"),
            };
            if txt.0 != label {
                txt.0 = label;
            }
        }
    }

    // Top-center Target Bar (when minimal Action HUD is active)
    let target_unit = g
        .world
        .unit(PLAYER)
        .and_then(|me| me.target)
        .or(g.soft.focus)
        .and_then(|tid| g.world.unit(tid))
        .filter(|u| u.alive());
    let show_target = show_minimal && target_unit.is_some();
    if let Ok(mut vis) = roots.p1().single_mut() {
        *vis = if show_target {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    if show_target && let Some(tu) = target_unit {
        let name = unit_name(tu, &g.foe_names);
        let rank = npc_class_label(tu, g.foe_toughness.get(&tu.id).copied());
        let focus_tag = if g.soft.focus == Some(tu.id) {
            " [FOCUS]"
        } else {
            ""
        };
        let header = if rank.is_empty() {
            format!("{name}{focus_tag}")
        } else {
            format!("{name} ({rank}){focus_tag}")
        };
        if let Ok(mut txt) = texts.p2().single_mut()
            && txt.0 != header
        {
            txt.0 = header;
        }
        let hp_pct = if tu.max_hp > 0 {
            ((tu.hp as f32 / tu.max_hp as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        if let Ok(mut node) = fills.p2().single_mut() {
            node.width = Val::Percent(hp_pct);
        }
        let mut debuffs = Vec::new();
        if tu.off_balance_until > g.world.now {
            let secs = tu.off_balance_until.saturating_sub(g.world.now) as f32 / 1000.0;
            debuffs.push(format!("[OFF-BALANCE {secs:.1}s]"));
        }
        if tu.staggered_until > g.world.now {
            debuffs.push("[STAGGERED]".into());
        }
        if tu.knocked_down_until > g.world.now {
            debuffs.push("[KNOCKED DOWN]".into());
        }
        if tu.stunned_until > g.world.now {
            debuffs.push("[STUNNED]".into());
        }
        let debuff_line = debuffs.join("  ");
        if let Ok(mut txt) = texts.p3().single_mut()
            && txt.0 != debuff_line
        {
            txt.0 = debuff_line;
        }
        if let Ok(mut cvis) = roots.p2().single_mut() {
            if let Some(act) = tu.caster.activating
                && let Some(def) = g.world.abilities.get(act.ability as usize)
            {
                *cvis = Visibility::Visible;
                let total = act.ends.saturating_sub(act.started).max(1);
                let elapsed = g.world.now.saturating_sub(act.started).min(total);
                let pct = (elapsed as f32 / total as f32) * 100.0;
                if let Ok((mut node, mut bg)) = fills.p3().single_mut() {
                    node.width = Val::Percent(pct);
                    bg.0 = if def.interruptible {
                        Color::srgba(1.0, 0.28, 0.16, 0.85)
                    } else if def.defence == sim::Defence::Staggers {
                        Color::srgba(1.0, 0.82, 0.15, 0.85)
                    } else {
                        Color::srgba(0.85, 0.25, 0.65, 0.80)
                    };
                }
                if let Ok(mut txt) = texts.p4().single_mut() {
                    txt.0 = short_name(&crate::armory::name_of(def.id));
                }
            } else {
                *cvis = Visibility::Hidden;
            }
        }
    }
}

#[allow(clippy::type_complexity)]
fn update_compass(
    game: Res<Game>,
    loading: Query<(), With<crate::LoadingScreen>>,
    mut compass_root: Query<
        &mut Visibility,
        (
            With<CompassRoot>,
            Without<CompassCardinal>,
            Without<CompassMarker>,
        ),
    >,
    mut cardinals: Query<
        (&CompassCardinal, &mut Node, &mut Visibility),
        (Without<CompassRoot>, Without<CompassMarker>),
    >,
    mut markers: Query<
        (
            &CompassMarker,
            &mut Node,
            &mut Text,
            &mut TextColor,
            &mut Visibility,
        ),
        (Without<CompassRoot>, Without<CompassCardinal>),
    >,
) {
    let g = &*game;
    let action_active = g.rig.mode == Mode::Action
        && g.world.rules.action
        && !crate::charselect::active()
        && loading.is_empty()
        && !g.menu.open
        && !g.flash_prefs_open
        && !g.creating
        && g.talk.is_none();
    let show_compass = action_active && g.menu.gameplay.action_top_compass && !g.flash_window_open;
    if let Ok(mut vis) = compass_root.single_mut() {
        *vis = if show_compass {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    if !show_compass {
        return;
    }
    let cam_yaw = g.rig.yaw;
    for (c, mut node, mut vis) in &mut cardinals {
        let (_, bearing) = CARDINALS[c.0];
        if let Some(frac) = compass_x_fraction(bearing, cam_yaw) {
            node.left = Val::Percent(frac * 100.0);
            *vis = Visibility::Visible;
        } else {
            *vis = Visibility::Hidden;
        }
    }
    let me_pos = g.world.unit(PLAYER).map_or([0, 0, 0], |u| u.position);
    let mut pts: Vec<(f32, &'static str, Color)> = Vec::new();
    let posts = crate::combat_input::fought_posts(&g);
    for npc in g.npcs.iter().filter(|n| {
        !n.phased_out
            && !crate::combat_input::is_fought(&posts, n)
            && !crate::combat_input::is_unarmed_foe(&g, n)
    }) {
        let dx = (npc.position[0] - me_pos[0]) as f32;
        let dy = (npc.position[1] - me_pos[1]) as f32;
        let dist_m = (dx * dx + dy * dy).sqrt() / 100.0;
        if dist_m > 80.0 || dist_m < 0.5 {
            continue;
        }
        let bearing = dx.atan2(dy);
        if let Some(frac) = compass_x_fraction(bearing, cam_yaw) {
            let (glyph, col) = if crate::combat_input::is_taxi_droid(npc) {
                ("T", Color::srgb(0.35, 0.85, 1.0))
            } else if !npc.vendor_packages.is_empty() {
                ("$", Color::srgb(1.0, 0.85, 0.25))
            } else {
                ("!", Color::srgb(0.95, 0.92, 0.45))
            };
            pts.push((frac, glyph, col));
        }
        if pts.len() >= COMPASS_MARKER_SLOTS {
            break;
        }
    }
    let target_unit = g
        .world
        .unit(PLAYER)
        .and_then(|me| me.target)
        .or(g.soft.focus)
        .and_then(|tid| g.world.unit(tid))
        .filter(|u| u.alive());
    if pts.len() < COMPASS_MARKER_SLOTS
        && let Some(tu) = target_unit
    {
        let dx = (tu.position[0] - me_pos[0]) as f32;
        let dy = (tu.position[1] - me_pos[1]) as f32;
        if let Some(frac) = compass_x_fraction(dx.atan2(dy), cam_yaw) {
            pts.push((frac, "X", Color::srgb(1.0, 0.25, 0.20)));
        }
    }
    for (m, mut node, mut txt, mut col, mut vis) in &mut markers {
        if let Some(&(frac, glyph, color)) = pts.get(m.0) {
            node.left = Val::Percent(frac * 100.0);
            txt.0 = glyph.into();
            col.0 = color;
            *vis = Visibility::Visible;
        } else {
            *vis = Visibility::Hidden;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reticle_hides_when_cursor_free_or_classic_mode() {
        let mut g = crate::config::new_game(false);
        g.world.rules.action = false;
        g.rig.mode = Mode::Classic;
        assert!(!compute_reticle_state(&g).visible);

        g.world.rules.action = true;
        g.rig.mode = Mode::Action;
        g.rig.cursor_free = false;
        assert!(compute_reticle_state(&g).visible);

        // Freeing the cursor (AltLeft / FreeCursor) must immediately hide the reticle.
        g.rig.cursor_free = true;
        assert!(!compute_reticle_state(&g).visible);
    }

    #[test]
    fn ooc_fade_drops_only_when_ooc_and_all_pools_full() {
        assert!((ooc_fade_target(false, 100, 100, 100, 100, false) - 0.18).abs() < 1e-6);
        assert!((ooc_fade_target(true, 100, 100, 100, 100, false) - 1.0).abs() < 1e-6);
        assert!((ooc_fade_target(false, 90, 100, 100, 100, false) - 1.0).abs() < 1e-6);
        assert!((ooc_fade_target(false, 100, 100, 70, 100, false) - 1.0).abs() < 1e-6);
        // Inverted Heat pool is "full/rested" at 0 heat.
        assert!((ooc_fade_target(false, 100, 100, 0, 100, true) - 0.18).abs() < 1e-6);
        assert!((ooc_fade_target(false, 100, 100, 20, 100, true) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn action_hud_systems_initialize_and_run_without_b0001_conflicts() {
        let mut app = App::new();
        app.insert_resource(crate::config::new_game(false));
        app.insert_resource(Time::<()>::default());
        app.init_resource::<ActionHudAnim>();
        app.add_systems(Startup, setup_action_hud);
        app.add_systems(
            Update,
            (
                update_reticle_and_prompt,
                update_minimal_hud,
                update_compass,
            ),
        );
        // Runs Startup + first Update frame; any Bevy B0001 query conflict panics here.
        app.update();
        // Flip into Action Mode and run a second Update frame.
        {
            let mut g = app.world_mut().resource_mut::<Game>();
            g.world.rules.action = true;
            g.rig.mode = Mode::Action;
            g.rig.cursor_free = false;
            g.menu.gameplay.action_minimal_hud = true;
            g.menu.gameplay.action_top_compass = true;
        }
        app.update();
    }

    #[test]
    fn compass_projection_centers_ahead_and_culls_behind() {
        assert!((compass_x_fraction(0.0, 0.0).unwrap() - 0.5).abs() < 1e-5);
        assert!(compass_x_fraction(std::f32::consts::PI, 0.0).is_none());
        let right = compass_x_fraction(0.5, 0.0).unwrap();
        let left = compass_x_fraction(-0.5, 0.0).unwrap();
        assert!(right > 0.5 && left < 0.5);
    }
}
