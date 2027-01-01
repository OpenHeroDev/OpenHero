//! World-projected floating combat and status text (`SF_GFx_TextRenderer` / `RSS_GUIFlyText`).
//!
//! Consumes live `sim::Event` combat outcomes into [`flash_hud::flytext::FlytextQueue`],
//! projects each active entry's 3D world anchor onto the viewport, and renders
//! it through a fixed pool of Bevy UI text nodes layered above floating
//! nameplates (`GlobalZIndex(-3)`) and behind the main Flash HUD
//! (`GlobalZIndex(-1)`).

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use flash_hud::flytext::{FlytextKind, FlytextQueue, FlytextSettings};
use sim::Event;

use super::{GameUiFont, Overlay};

/// Maximum number of simultaneous floating combat text labels rendered on screen.
const MAX_FLYTEXT_SLOTS: usize = 32;

/// Fixed width of each centered flytext label container in logical pixels.
const SLOT_WIDTH: f32 = 280.0;

/// World-space vertical offset above a unit's feet where combat text spawns.
const FLYTEXT_HEIGHT_OFFSET: f32 = 1.9;

/// Experience awarded on defeating a hostile NPC (matches `flash.rs`).
const KILL_XP_REWARD: u32 = 150;

/// Runtime state and queue for floating combat text.
#[derive(Resource, Debug)]
pub(crate) struct FlytextState {
    pub queue: FlytextQueue,
    pub enabled: bool,
    pub scale: f32,
    pub settings: FlytextSettings,
    last_sim_now: Option<u64>,
}

impl Default for FlytextState {
    fn default() -> Self {
        Self {
            queue: FlytextQueue::new(),
            enabled: true,
            scale: 1.0,
            settings: FlytextSettings::default(),
            last_sim_now: None,
        }
    }
}

impl FlytextState {
    /// Returns the effective settings combining legacy `enabled`/`scale` fields
    /// with per-category preference toggles.
    pub(crate) fn effective_settings(&self) -> FlytextSettings {
        let mut s = self.settings.clone();
        s.enabled = s.enabled && self.enabled;
        s.scale = self.scale.clamp(0.5, 2.0);
        s
    }
}

/// Marker for the full-screen non-interactive container holding flytext slots.
#[derive(Component)]
pub(crate) struct FlytextRoot;

/// Marker for one pooled flytext text node, indexed `0..MAX_FLYTEXT_SLOTS`.
#[derive(Component)]
pub(crate) struct FlytextSlot(usize);

/// Spawn the flytext overlay root and its fixed pool of hidden text nodes.
pub(crate) fn setup_flytext(
    mut commands: Commands,
    ui_font: Res<GameUiFont>,
    bold_font: Res<super::render::GameUiFontBold>,
) {
    // Combat numbers are drawn in the bold face, as SWTOR's are.
    let font = bold_font
        .0
        .clone()
        .or_else(|| ui_font.0.clone())
        .map(bevy::text::FontSource::Handle)
        .unwrap_or_default();
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            },
            // Above floating nameplates (-3) and behind the main Flash HUD (-1).
            GlobalZIndex(-2),
            FlytextRoot,
        ))
        .with_children(|parent| {
            for idx in 0..MAX_FLYTEXT_SLOTS {
                parent.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Px(SLOT_WIDTH),
                        ..default()
                    },
                    Text::new(""),
                    TextFont {
                        font: font.clone(),
                        font_size: FontSize::Px(22.0),
                        ..default()
                    },
                    TextLayout::justify(Justify::Center),
                    TextColor(Color::NONE),
                    TextShadow {
                        offset: Vec2::new(1.5, 1.5),
                        color: Color::NONE,
                    },
                    UiTransform::IDENTITY,
                    Visibility::Hidden,
                    FlytextSlot(idx),
                ));
            }
        });
}

/// Format a centi-HP amount (hundredths of a hit point) as a whole-number display value.
fn display_amount(centi: i64) -> i64 {
    if centi <= 0 { 0 } else { (centi / 100).max(1) }
}

/// A hit's flytext: the amount (taken, with a minus), a star on a critical
/// as SWTOR marks it, then a shield roll and what an absorb took.
fn hit_label(pts: i64, incoming: bool, critical: bool, shielded: bool, absorbed: i64) -> String {
    let mut label = if incoming {
        format!("-{pts}")
    } else {
        pts.to_string()
    };
    if critical {
        label.push('*');
    }
    if shielded {
        label.push_str(" (Shielded)");
    }
    let absorbed = display_amount(absorbed);
    if absorbed > 0 {
        label.push_str(&format!(" ({absorbed} absorbed)"));
    }
    label
}

/// Convert a batch of `sim::Event` combat outcomes into `FlytextQueue` entries
/// using default (all-enabled) category settings.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn ingest_combat_events(
    queue: &mut FlytextQueue,
    events: &[Event],
    unit_pos: impl Fn(play::EntityId) -> Option<[f32; 3]>,
    is_hostile: impl Fn(play::EntityId) -> bool,
    player_id: play::EntityId,
) {
    ingest_combat_events_with_settings(
        queue,
        events,
        unit_pos,
        is_hostile,
        player_id,
        &FlytextSettings::default(),
    );
}

/// Convert a batch of `sim::Event` combat outcomes into `FlytextQueue` entries,
/// respecting per-category SWTOR `FlyText_*` preference toggles.
pub(crate) fn ingest_combat_events_with_settings(
    queue: &mut FlytextQueue,
    events: &[Event],
    unit_pos: impl Fn(play::EntityId) -> Option<[f32; 3]>,
    is_hostile: impl Fn(play::EntityId) -> bool,
    player_id: play::EntityId,
    settings: &FlytextSettings,
) {
    for event in events {
        match *event {
            Event::Hit {
                on,
                amount,
                critical,
                shielded,
                absorbed,
                ..
            } => {
                let pts = display_amount(amount);
                if pts <= 0 {
                    continue;
                }
                let Some(pos) = unit_pos(on) else {
                    continue;
                };
                let is_incoming = on == player_id;
                let kind = if is_incoming {
                    FlytextKind::IncomingDamage
                } else if critical {
                    FlytextKind::CriticalDamage
                } else {
                    FlytextKind::Damage
                };
                let label = hit_label(pts, is_incoming, critical, shielded, absorbed);
                queue.spawn_filtered(label, kind, pos, settings);
            }
            Event::Healed {
                on,
                amount,
                critical,
                ..
            } => {
                let pts = display_amount(amount);
                if pts <= 0 {
                    continue;
                }
                let Some(pos) = unit_pos(on) else {
                    continue;
                };
                let label = if critical {
                    format!("+{pts}*")
                } else {
                    format!("+{pts}")
                };
                queue.spawn_filtered(label, FlytextKind::Heal, pos, settings);
            }
            Event::Defended { on, how, .. } => {
                if let Some(pos) = unit_pos(on) {
                    let label = match how {
                        sim::Avoided::Miss => "Miss",
                        sim::Avoided::Parry => "Parry",
                        sim::Avoided::Deflect => "Deflect",
                        sim::Avoided::Dodge => "Dodge",
                    };
                    queue.spawn_filtered(label, FlytextKind::Mitigated, pos, settings);
                }
            }
            Event::Resisted { on, .. } => {
                if let Some(pos) = unit_pos(on) {
                    queue.spawn_filtered("Resist", FlytextKind::Mitigated, pos, settings);
                }
            }
            Event::Blocked { on, amount, .. } => {
                if let Some(pos) = unit_pos(on) {
                    let pts = display_amount(amount);
                    let label = if pts > 0 {
                        format!("{pts} (Blocked)")
                    } else {
                        "Blocked".to_string()
                    };
                    queue.spawn_filtered(label, FlytextKind::Mitigated, pos, settings);
                }
            }
            Event::Interrupted { who, .. } => {
                if let Some(pos) = unit_pos(who) {
                    queue.spawn_filtered("Interrupted!", FlytextKind::Status, pos, settings);
                }
            }
            Event::Stunned { who, .. } => {
                if let Some(pos) = unit_pos(who) {
                    queue.spawn_filtered("Stunned", FlytextKind::Status, pos, settings);
                }
            }
            Event::KnockedDown { who, .. } => {
                if let Some(pos) = unit_pos(who) {
                    queue.spawn_filtered("Knocked Down", FlytextKind::Status, pos, settings);
                }
            }
            Event::Silenced { who, .. } => {
                if let Some(pos) = unit_pos(who) {
                    queue.spawn_filtered("Silenced", FlytextKind::Status, pos, settings);
                }
            }
            Event::Slowed { who, .. } => {
                if let Some(pos) = unit_pos(who) {
                    queue.spawn_filtered("Slowed", FlytextKind::Status, pos, settings);
                }
            }
            Event::Taunted { who, .. } => {
                if let Some(pos) = unit_pos(who) {
                    queue.spawn_filtered("Taunted", FlytextKind::Status, pos, settings);
                }
            }
            Event::ResolveFull { who, .. } => {
                if let Some(pos) = unit_pos(who) {
                    queue.spawn_filtered("Resolve Full", FlytextKind::Status, pos, settings);
                }
            }
            Event::StealthChanged { who, stealthed } => {
                if let Some(pos) = unit_pos(who) {
                    let label = if stealthed { "Stealth" } else { "Revealed" };
                    queue.spawn_filtered(label, FlytextKind::Status, pos, settings);
                }
            }
            Event::CoverChanged { who, in_cover } => {
                if in_cover && let Some(pos) = unit_pos(who) {
                    queue.spawn_filtered("In Cover", FlytextKind::Status, pos, settings);
                }
            }
            Event::Died { who } => {
                if who != player_id
                    && is_hostile(who)
                    && let Some(pos) = unit_pos(player_id)
                {
                    queue.spawn_filtered(
                        format!("+{KILL_XP_REWARD} XP"),
                        FlytextKind::Experience,
                        pos,
                        settings,
                    );
                }
            }
            _ => {}
        }
    }
}

/// Ingest combat events, advance flytext animations, and position pooled UI labels.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_flytext(
    time: Res<Time>,
    mut state: ResMut<FlytextState>,
    mut held: Option<ResMut<viewer_bodies::held_hits::HeldHits>>,
    game: Res<crate::Game>,
    overlay: Option<Res<Overlay>>,
    walk: Option<Res<viewer::Walk>>,
    creating: Option<Res<crate::creator::CreatorScreen>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    // The player's view: portraits and the character sheet film with 3D
    // cameras of their own, so "the one 3D camera" would find none.
    cameras: Query<(&Camera, &GlobalTransform), With<viewer::MainCamera>>,
    mut slots: Query<(
        &FlytextSlot,
        &mut Node,
        &mut Text,
        &mut TextFont,
        &mut TextColor,
        &mut TextShadow,
        &mut UiTransform,
        &mut Visibility,
    )>,
) {
    let options = &game.menu.gameplay;
    (state.enabled, state.scale) = (options.flytext, options.flytext_scale);
    let suppressed = !state.enabled
        || creating.is_some()
        || game.talk.is_some()
        || overlay.as_ref().is_some_and(|o| o.last_dialog_active)
        || game.menu.open;

    if suppressed {
        if !state.queue.is_empty() {
            state.queue.clear();
        }
        if let Some(ref mut h) = held {
            let _ = h.drain_released_events();
        }
        state.last_sim_now = Some(game.world.now);
        for (_, _, _, _, _, _, _, mut vis) in &mut slots {
            *vis = Visibility::Hidden;
        }
        return;
    }

    // Clear stale world-space numbers if the simulation clock reset (for example on area load).
    if state.last_sim_now.is_some_and(|prev| game.world.now < prev) {
        state.queue.clear();
    }

    let unit_pos = |id: play::EntityId| -> Option<[f32; 3]> {
        let feet = if id != crate::PLAYER {
            walk.as_deref()
                .and_then(|w| w.foes.get(&id))
                .map(|fw| viewer::area_to_bevy(fw.motion.feet))
                .or_else(|| game.world.unit(id).map(|u| crate::to_bevy(u.position)))
        } else {
            game.world.unit(id).map(|u| crate::to_bevy(u.position))
        }?;
        let p = feet + Vec3::Y * FLYTEXT_HEIGHT_OFFSET;
        Some([p.x, p.y, p.z])
    };

    // Only ingest `game.world.events` when the simulation clock actually moved
    // so paused frames never duplicate the previous tick's events. A landing
    // carried by a projectile is held until the projectile lands, and its
    // numbers show when it is released.
    let settings = state.effective_settings();
    if state.last_sim_now != Some(game.world.now) {
        state.last_sim_now = Some(game.world.now);
        let world = &game.world;
        let shown: Vec<Event> = world
            .events
            .iter()
            .filter(|e| !held.as_ref().is_some_and(|h| h.is_held(world.now, e)))
            .cloned()
            .collect();
        ingest_combat_events_with_settings(
            &mut state.queue,
            &shown,
            unit_pos,
            |id| world.unit(id).is_some_and(|u| u.hostile),
            crate::PLAYER,
            &settings,
        );
    }
    if let Some(ref mut h) = held {
        let released = h.drain_released_events();
        if !released.is_empty() {
            let world = &game.world;
            ingest_combat_events_with_settings(
                &mut state.queue,
                &released,
                unit_pos,
                |id| world.unit(id).is_some_and(|u| u.hostile),
                crate::PLAYER,
                &settings,
            );
        }
    }

    let dt = time.delta_secs();
    state.queue.tick(dt);

    if state.queue.is_empty() {
        for (_, _, _, _, _, _, _, mut vis) in &mut slots {
            *vis = Visibility::Hidden;
        }
        return;
    }

    let Ok((camera, cam_gt)) = cameras.single() else {
        for (_, _, _, _, _, _, _, mut vis) in &mut slots {
            *vis = Visibility::Hidden;
        }
        return;
    };

    let (win_w, win_h) = windows
        .single()
        .map(|w| (w.width(), w.height()))
        .unwrap_or((1920.0, 1080.0));
    let inv_ui_scale = 1.0 / ui_scale.0.max(0.01);

    let scale = state.scale.clamp(0.5, 2.0);
    let evaluated = state.queue.evaluate();
    let mut visible_items = Vec::with_capacity(evaluated.len().min(MAX_FLYTEXT_SLOTS));
    // Iterate newest-first when more than MAX_FLYTEXT_SLOTS exist so fresh hits stay visible.
    let start = evaluated.len().saturating_sub(MAX_FLYTEXT_SLOTS);
    for item in &evaluated[start..] {
        let Ok(vp) = camera.world_to_viewport(cam_gt, Vec3::from_array(item.world_pos)) else {
            continue;
        };
        if !vp.x.is_finite() || !vp.y.is_finite() {
            continue;
        }
        if vp.x < -SLOT_WIDTH || vp.x > win_w + SLOT_WIDTH || vp.y < -80.0 || vp.y > win_h + 80.0 {
            continue;
        }
        // `world_to_viewport` returns logical window coordinates, while Bevy UI
        // multiplies `Val::Px` by `UiScale`. Divide by `UiScale` so labels
        // project onto the exact enemy world position at any UI scale.
        let sx = vp.x * inv_ui_scale + item.screen_offset_x;
        let sy = vp.y * inv_ui_scale + item.screen_offset_y;
        visible_items.push((item, sx, sy));
    }

    for (slot, mut node, mut text, mut font, mut color, mut shadow, mut ui_tf, mut vis) in
        &mut slots
    {
        if let Some((item, sx, sy)) = visible_items.get(slot.0) {
            node.left = Val::Px(sx - SLOT_WIDTH * 0.5);
            node.top = Val::Px(*sy);
            if text.0 != item.text {
                text.0.clone_from(&item.text);
            }
            let target_size = FontSize::Px((item.base_font_size * scale).round().max(10.0));
            if font.font_size != target_size {
                font.font_size = target_size;
            }
            ui_tf.scale = Vec2::splat(item.pop_scale);
            let [r, g, b, a] = item.color;
            color.0 = Color::srgba(r, g, b, a);
            shadow.offset = Vec2::splat((1.5 * scale).clamp(1.0, 3.0));
            shadow.color = Color::srgba(0.0, 0.0, 0.0, item.outline_alpha);
            *vis = Visibility::Inherited;
        } else {
            *vis = Visibility::Hidden;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use play::{AbilityId, EntityId};

    fn fake_pos(id: EntityId) -> Option<[f32; 3]> {
        Some([id.0 as f32, 1.9, 0.0])
    }

    #[test]
    fn ingests_hits_heals_mitigation_status_and_xp() {
        let player = EntityId(1);
        let enemy = EntityId(2);
        let ab = AbilityId(10);
        let events = vec![
            Event::Hit {
                by: player,
                on: enemy,
                ability: ab,
                amount: 12_500,
                critical: false,
                shielded: false,
                absorbed: 0,
                periodic: false,
            },
            Event::Hit {
                by: player,
                on: enemy,
                ability: ab,
                amount: 25_000,
                critical: true,
                shielded: true,
                absorbed: 0,
                periodic: false,
            },
            Event::Hit {
                by: enemy,
                on: player,
                ability: ab,
                amount: 8_000,
                critical: false,
                shielded: false,
                absorbed: 0,
                periodic: false,
            },
            Event::Healed {
                by: player,
                on: player,
                ability: ab,
                amount: 15_000,
                critical: true,
            },
            Event::Defended {
                by: enemy,
                on: player,
                ability: ab,
                how: sim::Avoided::Deflect,
            },
            Event::Resisted {
                by: player,
                on: enemy,
                ability: ab,
            },
            Event::Blocked {
                by: enemy,
                on: player,
                ability: ab,
                amount: 3_000,
                perfect: false,
            },
            Event::Interrupted {
                who: enemy,
                ability: ab,
                by: player,
            },
            Event::Stunned {
                who: enemy,
                by: player,
                ability: ab,
                until: 4_000,
            },
            Event::Slowed {
                who: enemy,
                by: player,
                ability: ab,
                percent: 50,
                until: 4_000,
            },
            Event::Died { who: enemy },
        ];

        let mut q = FlytextQueue::new();
        ingest_combat_events(&mut q, &events, fake_pos, |id| id == enemy, player);
        let eval = q.evaluate();
        let texts: Vec<&str> = eval.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "125",
                "250* (Shielded)",
                "-80",
                "+150*",
                "Deflect",
                "Resist",
                "30 (Blocked)",
                "Interrupted!",
                "Stunned",
                "Slowed",
                "+150 XP",
            ]
        );
        // XP flytext spawns at the player's anchor position.
        assert_eq!(eval.last().unwrap().world_pos, [1.0, 1.9, 0.0]);
    }

    #[test]
    fn skips_zero_amount_hits_and_player_death_xp() {
        let player = EntityId(1);
        let enemy = EntityId(2);
        let ab = AbilityId(10);
        let friendly = EntityId(3);
        let events = vec![
            Event::Hit {
                by: player,
                on: enemy,
                ability: ab,
                amount: 0,
                critical: false,
                shielded: false,
                absorbed: 0,
                periodic: false,
            },
            Event::Healed {
                by: player,
                on: player,
                ability: ab,
                amount: 0,
                critical: false,
            },
            Event::Died { who: player },
            Event::Died { who: friendly },
        ];

        let mut q = FlytextQueue::new();
        ingest_combat_events(&mut q, &events, fake_pos, |id| id == enemy, player);
        assert!(q.is_empty());
    }

    #[test]
    fn category_toggles_and_resolve_full_status_are_respected() {
        let player = EntityId(1);
        let enemy = EntityId(2);
        let ab = AbilityId(10);
        let events = vec![
            Event::Hit {
                by: player,
                on: enemy,
                ability: ab,
                amount: 10_000,
                critical: false,
                shielded: false,
                absorbed: 0,
                periodic: false,
            },
            Event::Healed {
                by: player,
                on: player,
                ability: ab,
                amount: 5_000,
                critical: false,
            },
            Event::ResolveFull {
                who: player,
                until: 8_000,
            },
        ];

        let mut settings = FlytextSettings::default();
        settings.show_healing = false;
        let mut q = FlytextQueue::new();
        ingest_combat_events_with_settings(
            &mut q,
            &events,
            fake_pos,
            |id| id == enemy,
            player,
            &settings,
        );
        let texts: Vec<String> = q.evaluate().iter().map(|e| e.text.clone()).collect();
        assert_eq!(texts, vec!["100", "Resolve Full"]);
    }
}
