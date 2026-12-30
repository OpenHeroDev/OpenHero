//! Per-frame unit, quickbar, buff/debuff, and 3D nameplate sync to `HudThread`.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use flash_hud::{HudThread, Value};

use super::{
    CAST_STOPPED, Clock, EffectSlot, Feed, LayoutRequest, MAIN_BAR, Overlay, PLAYER_ID,
    SLOT_ABILITY, SLOT_EFFECT, SavedProfiles, ScaleRequest, Slot, TARGET_BASE,
    TIMER_ABILITY_CHARGE_RECHARGE, TIMER_ABILITY_COOLDOWN, Unit,
};

/// Send the HUD what changed since the last frame.
pub(super) fn send(
    mut commands: Commands,
    mut overlay: ResMut<Overlay>,
    feed: Res<Feed>,
    mut game: Option<ResMut<viewer::Game>>,
    profiles: Option<Res<SavedProfiles>>,
    layout_req: Option<Res<LayoutRequest>>,
    scale_req: Option<Res<ScaleRequest>>,
    active_comp: Option<Res<crate::companions::ActiveCompanion>>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    shared_catalog: Option<Res<viewer::SharedCatalog>>,
    area: Option<Res<viewer::AreaPlay>>,
    mut inventory: Option<ResMut<super::inventory_ui::PlayerInventory>>,
) {
    if crate::ccs::active() && !game.as_deref().is_some_and(|g| g.flash_prefs_open) {
        return;
    }
    if let (Some(g), Some(profiles)) = (game.as_deref_mut(), profiles.as_deref())
        && g.menu.hud_profiles.is_empty()
    {
        let mut names = vec!["Default".to_string()];
        names.extend(profiles.0.iter().map(|p| p.name.clone()));
        let active_idx = tor_vfs::Install::find()
            .and_then(|root| flash_hud::game::discover_profiles(&root).1)
            .and_then(|cur| names.iter().position(|n| n == &cur))
            .unwrap_or(0);
        g.menu.hud_profiles = names;
        g.menu.hud_profile = active_idx;
    }
    if let Some(req) = layout_req {
        commands.remove_resource::<LayoutRequest>();
        let xml = req
            .0
            .checked_sub(1)
            .and_then(|idx| profiles.as_deref().and_then(|p| p.0.get(idx)))
            .and_then(|p| std::fs::read_to_string(&p.path).ok());
        overlay.thread.set_profile(xml);
    }
    if overlay.shown && !overlay.applied_initial_scale {
        overlay.applied_initial_scale = true;
        if let Some(g) = game.as_deref() {
            overlay
                .thread
                .set_scale(f64::from(g.menu.hud_scale_value()));
        }
    }
    if let Some(req) = scale_req {
        commands.remove_resource::<ScaleRequest>();
        overlay.thread.set_scale(f64::from(req.0));
    }
    if let Some(g) = game.as_deref_mut() {
        super::companion_ui::sync_companion(&mut overlay, g, active_comp.as_deref());
        super::companion_ui::sync_alliance(
            &mut overlay,
            g,
            active_comp.as_deref(),
            shared_install.as_deref().map(|s| &*s.0),
            shared_catalog.as_deref().map(|c| &*c.0),
            area.as_deref().map(|a| a.id.as_str()),
        );
    }
    if let Some(g) = game.as_deref_mut() {
        super::discipline::apply_script_requests(
            &mut commands,
            &mut overlay,
            g,
            inventory.as_deref_mut(),
        );
    }
    for msg in crate::hydra_runner::take_system_messages() {
        if let Some(g) = game.as_deref_mut() {
            g.log.push(msg.clone());
        }
        for (method, args) in system_message_invokes(&msg) {
            overlay.thread.invoke(method, args);
        }
    }
    for cmd in crate::hydra_runner::take_gui_commands() {
        apply_hydra_gui_command(&mut overlay, game.as_deref_mut(), cmd);
    }
    let tactical = |g: &&mut crate::Game| g.style == input::options::CombatStyle::Tactical;
    overlay.tactical_layout.wanted =
        game.as_mut()
            .map(|g| &mut **g)
            .filter(tactical)
            .map(|g| super::tactical_layout::Wanted {
                quickbars: g.menu.gameplay.tactical_quickbars,
                swapped: g.menu.gameplay.tactical_swap_corners,
            });
    // Without a key for the wheel on the device in use, the quickbars are the only place that
    // shows the abilities.
    overlay.tactical_layout.wheel = game.as_deref().is_some_and(|g| {
        let device = match g.frame.last_device {
            input::Device::Gamepad => input::options::PAD,
            input::Device::KeyboardMouse => input::options::KEYBOARD,
        };
        let profile = g.mapper.profiles.get(device);
        g.menu.gameplay.ability_wheel
            && profile.is_some_and(|p| p.has_action(input::Action::AbilityWheel))
    });
    super::tactical_layout::sync(&mut overlay);
    // SWTOR's interface counts its timers down by itself, so a pause has to
    // hold them where they are.
    let paused = game.as_deref().is_some_and(|g| g.tactical.paused);
    if let Some(held) = overlay.timer_hold.tick(paused, std::time::Instant::now()) {
        for call in super::tactical_timers::held_calls(&overlay.sent, feed.clock, held) {
            call.send(&overlay.thread);
        }
    }
    // A key press is an event, not a state: the same press on two frames
    // in a row is two presses, so keys skip the comparison below.
    if feed.is_changed() {
        for &(slot, down) in &feed.keys {
            overlay.thread.invoke(
                "onPlayerQuickslotInputEvent",
                vec![
                    Value::Number(MAIN_BAR),
                    Value::Number(f64::from(slot)),
                    Value::Bool(down),
                ],
            );
        }
        for (color, text) in &feed.chat_lines {
            overlay.thread.invoke(
                "addChatMessage",
                vec![
                    Value::Number(f64::from(sim::combat_log::COMBAT_LOG_TAB_INDEX)),
                    Value::String(format!("{:06X}", *color)),
                    Value::String(text.clone()),
                ],
            );
        }
        for msg in &feed.refusal_banners {
            let (method, args) = refusal_banner_invoke(msg);
            overlay.thread.invoke(method, args);
        }
    }
    // The experience bar and level are the played character's
    // (`crate::experience`): sent whenever they change, after the HUD has
    // its player.
    if let Some(g) = game.as_deref()
        && overlay.sent.player.is_some()
    {
        let level = u32::from(g.player_level.max(1));
        let fights_at = u32::from(g.combat_level());
        let level_changed = overlay.player_level != level || overlay.player_fights_at != fights_at;
        if level_changed
            || overlay.player_xp != g.player_xp
            || overlay.player_xp_needed != g.player_xp_needed
            || overlay.player_rested_xp != g.player_rested_xp
            || overlay.player_is_resting != g.player_is_resting
        {
            if level_changed {
                overlay
                    .thread
                    .invoke_function("setPlayerLevel", player_level_args(level, fights_at));
                overlay.thread.invoke(
                    "setCharacterLevel",
                    vec![
                        Value::Number(PLAYER_ID),
                        Value::Number(f64::from(fights_at)),
                    ],
                );
            }
            overlay.thread.invoke_function(
                "setPlayerXpNeeded",
                vec![Value::Number(f64::from(g.player_xp_needed))],
            );
            overlay
                .thread
                .invoke_function("setPlayerXp", vec![Value::Number(f64::from(g.player_xp))]);
            overlay.thread.invoke_function(
                "setPlayerRestXp",
                vec![Value::Number(f64::from(g.player_rested_xp))],
            );
            if overlay.player_is_resting != g.player_is_resting {
                overlay
                    .thread
                    .invoke_function("setPlayerIsResting", vec![Value::Bool(g.player_is_resting)]);
            }
            overlay.player_level = level;
            overlay.player_fights_at = fights_at;
            overlay.player_xp = g.player_xp;
            overlay.player_xp_needed = g.player_xp_needed;
            overlay.player_rested_xp = g.player_rested_xp;
            overlay.player_is_resting = g.player_is_resting;
        }
    }
    if *feed == overlay.sent {
        return;
    }
    // The old feed is read in place instead of copied. Health changes every
    // frame in combat, so a copy here and another at the end were the two
    // largest allocations the game thread made each frame.
    let before = &overlay.sent;
    let thread = &overlay.thread;
    if let Some(player) = &feed.player {
        let style_changed = before
            .player
            .as_ref()
            .is_none_or(|old| (old.resource_style - player.resource_style).abs() > 0.01);
        if before.player.is_none() {
            thread.invoke_function("setPlayerId", vec![Value::Number(PLAYER_ID)]);
            thread.invoke_function(
                "onStaminaStatus",
                vec![
                    Value::Bool(true),
                    Value::Number(f64::from(sim::aura::resolve_bar::FULL)),
                    Value::Number(f64::from(sim::aura::resolve_bar::DRAIN_PER_SECOND)),
                ],
            );
        }
        if style_changed {
            let style = if player.resource_style > 0.0 {
                player.resource_style
            } else {
                flash_hud::hsl_enums::ENERGY_STYLE_ENERGY
            };
            thread.invoke("onChangedPlayerEnergyStyle", vec![Value::Number(style)]);
            thread.invoke(
                "setCharacterResourceStyle",
                vec![Value::Number(PLAYER_ID), Value::Number(style)],
            );
        }
        let rate_changed = before.player.as_ref().is_none_or(|old| {
            (old.energy_regen_tier - player.energy_regen_tier).abs() > 0.01
                || (old.energy_regen_rate - player.energy_regen_rate).abs() > 0.01
        });
        if rate_changed {
            thread.invoke(
                "onChangedPlayerCurrentEnergyRate",
                vec![
                    Value::Number(player.energy_regen_tier),
                    Value::Number(player.energy_regen_rate),
                ],
            );
            thread.invoke(
                "setCharacterResourceRate",
                vec![
                    Value::Number(PLAYER_ID),
                    Value::Number(player.energy_regen_tier),
                    Value::Number(player.energy_regen_rate),
                ],
            );
        }
        if before.player.is_none() || before.cover_bar_access != feed.cover_bar_access {
            thread.invoke(
                "onChangedCoverbarAccess",
                vec![Value::Bool(feed.cover_bar_access)],
            );
        }
        if before
            .player
            .as_ref()
            .is_none_or(|old| old.in_cover != player.in_cover)
        {
            thread.invoke("onChangedCoverStatus", vec![Value::Bool(player.in_cover)]);
        }
        if before
            .player
            .as_ref()
            .is_none_or(|old| (old.resolve - player.resolve).abs() > 0.5)
        {
            thread.invoke_function("onPlayerStaminaUpdate", vec![Value::Number(player.resolve)]);
            thread.invoke(
                "setCharacterStamina",
                vec![Value::Number(PLAYER_ID), Value::Number(player.resolve)],
            );
        }
        if before
            .player
            .as_ref()
            .is_none_or(|old| (old.resolve_immune_secs - player.resolve_immune_secs).abs() > 0.05)
        {
            let immune = player.resolve_immune_secs > 0.0;
            thread.invoke(
                "onPlayerStaminaImmunityUpdate",
                vec![Value::Number(player.resolve_immune_secs)],
            );
            thread.invoke(
                "setCharacterStaminaImmunity",
                vec![
                    Value::Number(PLAYER_ID),
                    Value::Number(player.resolve_immune_secs),
                ],
            );
            thread.invoke(
                "setCharacterStaminaImmunityEnabled",
                vec![Value::Number(PLAYER_ID), Value::Bool(immune)],
            );
        }
        send_unit(
            thread,
            PLAYER_ID,
            player,
            before.player.as_ref(),
            feed.clock,
        );
        if before.player.is_none() {
            thread.invoke_function(
                "setPlayerLevel",
                player_level_args(overlay.player_level, overlay.player_fights_at),
            );
            thread.invoke_function(
                "setPlayerXp",
                vec![Value::Number(f64::from(overlay.player_xp))],
            );
            thread.invoke_function(
                "setPlayerXpNeeded",
                vec![Value::Number(f64::from(overlay.player_xp_needed))],
            );
            thread.invoke_function(
                "setPlayerRestXp",
                vec![Value::Number(f64::from(overlay.player_rested_xp))],
            );
            thread.invoke_function(
                "setPlayerIsResting",
                vec![Value::Bool(overlay.player_is_resting)],
            );
        }
    }
    let target_id = |u: &Unit| {
        if u.sim_id == viewer::PLAYER.0 as u64 {
            PLAYER_ID
        } else {
            TARGET_BASE + u.sim_id as f64
        }
    };
    match (&feed.target, &before.target) {
        (Some(target), old) => {
            let changed_target = old.as_ref().is_none_or(|o| o.sim_id != target.sim_id);
            let tid = target_id(target);
            if changed_target {
                thread.invoke("onChangedTargetId", vec![Value::Number(tid)]);
            }
            let old = old.as_ref().filter(|_| !changed_target);
            if old.is_none_or(|o| (o.resource_style - target.resource_style).abs() > 0.01) {
                let style = if target.resource_style > 0.0 {
                    target.resource_style
                } else {
                    flash_hud::hsl_enums::ENERGY_STYLE_ENERGY
                };
                thread.invoke("onChangedTargetEnergyStyle", vec![Value::Number(style)]);
                thread.invoke(
                    "setCharacterResourceStyle",
                    vec![Value::Number(tid), Value::Number(style)],
                );
            }
            if old.is_none_or(|o| {
                (o.energy_regen_tier - target.energy_regen_tier).abs() > 0.01
                    || (o.energy_regen_rate - target.energy_regen_rate).abs() > 0.01
            }) {
                thread.invoke(
                    "onChangedTargetCurrentEnergyRate",
                    vec![
                        Value::Number(target.energy_regen_tier),
                        Value::Number(target.energy_regen_rate),
                    ],
                );
                thread.invoke(
                    "setCharacterResourceRate",
                    vec![
                        Value::Number(tid),
                        Value::Number(target.energy_regen_tier),
                        Value::Number(target.energy_regen_rate),
                    ],
                );
            }
            if old.is_none_or(|o| (o.resolve - target.resolve).abs() > 0.5) {
                thread.invoke("onTargetStaminaUpdate", vec![Value::Number(target.resolve)]);
                thread.invoke(
                    "setCharacterStamina",
                    vec![Value::Number(tid), Value::Number(target.resolve)],
                );
            }
            if old.is_none_or(|o| (o.resolve_immune_secs - target.resolve_immune_secs).abs() > 0.05)
            {
                let immune = target.resolve_immune_secs > 0.0;
                thread.invoke(
                    "onTargetStaminaImmunityUpdate",
                    vec![Value::Number(target.resolve_immune_secs)],
                );
                thread.invoke(
                    "setCharacterStaminaImmunity",
                    vec![
                        Value::Number(tid),
                        Value::Number(target.resolve_immune_secs),
                    ],
                );
                thread.invoke(
                    "setCharacterStaminaImmunityEnabled",
                    vec![Value::Number(tid), Value::Bool(immune)],
                );
            }
            send_unit(thread, tid, target, old, feed.clock);
            // The frame shows the level the target fights at, which only
            // this call carries.
            if old.is_none_or(|o| o.level != target.level) {
                thread.invoke("onChangedTargetLevel", target_level_args(target.level));
            }
            if let Some(d) = target.distance
                && old
                    .and_then(|o| o.distance)
                    .is_none_or(|o| (o - d).abs() >= 0.01)
            {
                thread.invoke("onChangedTargetRange", vec![Value::Number(d)]);
            }
        }
        (None, Some(_)) => {
            thread.invoke("onChangedTargetId", vec![Value::Number(0.0)]);
        }
        (None, None) => {}
    }
    match (&feed.target_of_target, &before.target_of_target) {
        (Some(tot), old) => {
            let changed = old.as_ref().is_none_or(|o| o.sim_id != tot.sim_id);
            let tid = target_id(tot);
            if changed {
                thread.invoke("onChangedTargetOfTargetId", vec![Value::Number(tid)]);
                thread.invoke("onChangedTargetOfTargetLevel", target_level_args(tot.level));
            }
            if tid != PLAYER_ID && feed.target.as_ref().is_none_or(|t| t.sim_id != tot.sim_id) {
                let old = old.as_ref().filter(|_| !changed);
                send_unit(thread, tid, tot, old, feed.clock);
            }
        }
        (None, Some(_)) => {
            thread.invoke("onChangedTargetOfTargetId", vec![Value::Number(0.0)]);
        }
        (None, None) => {}
    }
    match (&feed.focus_target, &before.focus_target) {
        (Some(focus), old) => {
            let changed = old.as_ref().is_none_or(|o| o.sim_id != focus.sim_id);
            let fid = target_id(focus);
            if changed {
                thread.invoke("onChangedFocusTargetId", vec![Value::Number(fid)]);
            }
            let old = old.as_ref().filter(|_| !changed);
            if old.is_none_or(|o| o.level != focus.level) {
                thread.invoke(
                    "onChangedFocusTargetLevel",
                    focus_target_level_args(focus.level),
                );
            }
            let already_sent = fid == PLAYER_ID
                || feed
                    .target
                    .as_ref()
                    .is_some_and(|t| t.sim_id == focus.sim_id)
                || feed
                    .target_of_target
                    .as_ref()
                    .is_some_and(|t| t.sim_id == focus.sim_id);
            if !already_sent {
                if old.is_none_or(|o| (o.resource_style - focus.resource_style).abs() > 0.01) {
                    let style = if focus.resource_style > 0.0 {
                        focus.resource_style
                    } else {
                        flash_hud::hsl_enums::ENERGY_STYLE_ENERGY
                    };
                    thread.invoke(
                        "setCharacterResourceStyle",
                        vec![Value::Number(fid), Value::Number(style)],
                    );
                }
                send_unit(thread, fid, focus, old, feed.clock);
            }
        }
        (None, Some(_)) => {
            thread.invoke("onChangedFocusTargetId", vec![Value::Number(0.0)]);
        }
        (None, None) => {}
    }
    let party_ids_changed = feed.party_members.len() != before.party_members.len()
        || feed
            .party_members
            .iter()
            .zip(&before.party_members)
            .any(|(a, b)| a.sim_id != b.sim_id);
    if party_ids_changed {
        if feed.party_members.is_empty() {
            thread.invoke("setGroupComposition", vec![Value::Number(0.0)]);
            thread.invoke("onGroupCompositionChanged", vec![Value::List(Vec::new())]);
        } else {
            let mut ids = Vec::with_capacity(feed.party_members.len() + 1);
            ids.push(PLAYER_ID);
            ids.extend(feed.party_members.iter().map(&target_id));
            thread.invoke(
                "setGroupComposition",
                flash_hud::build_group_composition_args(&ids),
            );
        }
    }
    for member in &feed.party_members {
        let mid = target_id(member);
        let already_sent = mid == PLAYER_ID
            || feed
                .target
                .as_ref()
                .is_some_and(|t| t.sim_id == member.sim_id)
            || feed
                .target_of_target
                .as_ref()
                .is_some_and(|t| t.sim_id == member.sim_id)
            || feed
                .focus_target
                .as_ref()
                .is_some_and(|t| t.sim_id == member.sim_id);
        if !already_sent {
            let prev = before
                .party_members
                .iter()
                .find(|m| m.sim_id == member.sim_id);
            if prev.is_none_or(|o| (o.resource_style - member.resource_style).abs() > 0.01) {
                let style = if member.resource_style > 0.0 {
                    member.resource_style
                } else {
                    flash_hud::hsl_enums::ENERGY_STYLE_ENERGY
                };
                thread.invoke(
                    "setCharacterResourceStyle",
                    vec![Value::Number(mid), Value::Number(style)],
                );
            }
            send_unit(thread, mid, member, prev, feed.clock);
        }
    }
    if feed.party_targets != before.party_targets {
        for &(member_sim_id, target_sim_id) in &feed.party_targets {
            if !before
                .party_targets
                .contains(&(member_sim_id, target_sim_id))
            {
                let mid = TARGET_BASE + member_sim_id as f64;
                let tid = if target_sim_id == viewer::PLAYER.0 as u64 {
                    PLAYER_ID
                } else {
                    TARGET_BASE + target_sim_id as f64
                };
                thread.invoke(
                    "onChangedPartyTargetId",
                    vec![Value::Number(mid), Value::Number(tid)],
                );
            }
        }
        for &(member_sim_id, _) in &before.party_targets {
            if !feed.party_targets.iter().any(|&(m, _)| m == member_sim_id) {
                let mid = TARGET_BASE + member_sim_id as f64;
                thread.invoke(
                    "onChangedPartyTargetId",
                    vec![Value::Number(mid), Value::Number(0.0)],
                );
            }
        }
    }
    if feed.bar != before.bar {
        send_bar(thread, &feed.bar, &before.bar);
    }
    // A sim time in ms turns into a wall-clock end, the sim running at
    // real speed.
    let timer = |ends: i64, length: i64| flash_hud::game::Timer {
        ends: std::time::Instant::now()
            + std::time::Duration::from_millis((ends - feed.clock.0).max(0) as u64),
        duration: length as f64 / 1000.0,
    };
    if feed.cooldowns != before.cooldowns {
        for &(id, ends, length) in &feed.cooldowns {
            if !before.cooldowns.contains(&(id, ends, length)) {
                let t = timer(ends, length);
                thread.set_timer(id, Some(t));
                // The HUD's timers learn of a cooldown from the game, which
                // calls this with the time left and the whole length.
                thread.invoke_function(
                    "updatePlayerAbilityTimers",
                    vec![
                        Value::Number(f64::from(id)),
                        Value::Number(TIMER_ABILITY_COOLDOWN),
                        Value::Number(t.remaining()),
                        Value::Number(t.duration),
                    ],
                );
            }
        }
        for &(id, _, length) in &before.cooldowns {
            if !feed.cooldowns.iter().any(|c| c.0 == id) {
                thread.set_timer(id, None);
                thread.invoke_function(
                    "updatePlayerAbilityTimers",
                    vec![
                        Value::Number(f64::from(id)),
                        Value::Number(TIMER_ABILITY_COOLDOWN),
                        Value::Number(0.0),
                        Value::Number(length as f64 / 1000.0),
                    ],
                );
            }
        }
    }
    if feed.charge_timers != before.charge_timers {
        for &(id, ends, length) in &feed.charge_timers {
            if !before.charge_timers.contains(&(id, ends, length)) {
                let t = timer(ends, length);
                thread.invoke_function(
                    "updatePlayerAbilityTimers",
                    vec![
                        Value::Number(f64::from(id)),
                        Value::Number(TIMER_ABILITY_CHARGE_RECHARGE),
                        Value::Number(t.remaining()),
                        Value::Number(t.duration),
                    ],
                );
            }
        }
        for &(id, _, length) in &before.charge_timers {
            if !feed.charge_timers.iter().any(|c| c.0 == id) {
                thread.invoke_function(
                    "updatePlayerAbilityTimers",
                    vec![
                        Value::Number(f64::from(id)),
                        Value::Number(TIMER_ABILITY_CHARGE_RECHARGE),
                        Value::Number(0.0),
                        Value::Number(length as f64 / 1000.0),
                    ],
                );
            }
        }
    }
    if feed.gcd != before.gcd {
        match feed.gcd {
            Some((ends, length)) => {
                thread.set_gcd(Some(timer(ends, length)));
                thread.invoke(
                    "setGlobalCooldownTime",
                    vec![Value::Number(length as f64 / 1000.0)],
                );
            }
            None => thread.set_gcd(None),
        }
    }
    if feed.procs != before.procs {
        send_procs(thread, &feed.procs, &before.procs);
    }
    // Field by field, so the strings `sent` already holds are reused.
    overlay.sent.copy_from(&feed);
}

/// `setPlayerLevel`'s arguments: the level, whether it was just gained and is
/// the last, the four levels that colour a target's (the HUD works the colour
/// out itself), and the level the player fights at, which is what the unit
/// frames show.
pub(super) fn player_level_args(level: u32, fights_at: u32) -> Vec<Value> {
    let n = Value::Number;
    vec![
        n(f64::from(level)),
        Value::Bool(false),
        Value::Bool(false),
        n(0.0),
        n(0.0),
        n(0.0),
        n(0.0),
        n(f64::from(fights_at)),
    ]
}

/// `onChangedFocusTargetLevel`'s arguments: `(level, shiftedLevel)`,
/// verified from `ui_hud.swf`.
fn focus_target_level_args(level: u32) -> Vec<Value> {
    let level = Value::Number(f64::from(level));
    vec![level.clone(), level]
}

/// Center-screen red refusal error banner via `as.SystemMessage.systemMessageInvoke`
/// `(message, x, y, bannerWidth, R, G, B)`, verified from `ui_hud.swf`.
pub(super) fn refusal_banner_invoke(text: &str) -> (&'static str, Vec<Value>) {
    (
        "systemMessage",
        vec![
            Value::String(text.to_string()),
            Value::Number(0.0),
            Value::Number(0.0),
            Value::Number(0.0),
            Value::Number(255.0),
            Value::Number(48.0),
            Value::Number(48.0),
        ],
    )
}

/// Computes cast pushback delta in seconds when an active cast's end timestamp
/// shifts without changing ability, returning `Some(delta_secs)` for
/// `CharacterDataManager.updateCharacterCastTime`.
fn cast_pushback_delta_secs(old: &super::Cast, now: &super::Cast) -> Option<f64> {
    if old.ability == now.ability && old.channel == now.channel && old.ends != now.ends {
        Some((now.ends - old.ends) as f64 / 1000.0)
    } else {
        None
    }
}

/// `onChangedTargetLevel`'s arguments: the level, the one it fights at and
/// whether that is the last.
fn target_level_args(level: u32) -> Vec<Value> {
    let level = Value::Number(f64::from(level));
    vec![level.clone(), level, Value::Bool(false)]
}

/// The bar's proc glows (`as.EffectProcs`): each call takes groups of an
/// effect's number, how many abilities it lights, and their numbers. The
/// ones that went out first, then the ones that came on.
fn send_procs(thread: &HudThread, now: &[(u32, u32)], old: &[(u32, u32)]) {
    let groups = |pairs: Vec<(u32, u32)>| {
        let mut out: Vec<Value> = vec![];
        let mut effects: Vec<u32> = pairs.iter().map(|p| p.0).collect();
        effects.dedup();
        for e in effects {
            let abilities: Vec<u32> = pairs.iter().filter(|p| p.0 == e).map(|p| p.1).collect();
            out.push(Value::Number(f64::from(e)));
            out.push(Value::Number(abilities.len() as f64));
            out.extend(abilities.into_iter().map(|a| Value::Number(f64::from(a))));
        }
        out
    };
    let gone: Vec<(u32, u32)> = old.iter().filter(|p| !now.contains(p)).copied().collect();
    let new: Vec<(u32, u32)> = now.iter().filter(|p| !old.contains(p)).copied().collect();
    if !gone.is_empty() {
        thread.invoke("setEffectProcVisualsInactive", groups(gone));
    }
    if !new.is_empty() {
        thread.invoke("setEffectProcVisualsActive", groups(new));
    }
}

fn send_bar(thread: &HudThread, bar: &[Slot], old: &[Slot]) {
    let n = Value::Number;
    let full_reset = old.is_empty() || bar.len() < old.len();
    if full_reset {
        // Slot 0, or no type, empties every slot of every bar.
        thread.invoke("onChangedQuickSlot", vec![n(0.0), Value::Null]);
    }
    for (i, slot) in bar.iter().enumerate() {
        let prev = if full_reset { None } else { old.get(i) };
        if prev == Some(slot) {
            continue;
        }
        if prev.is_none_or(|p| p.id != slot.id || *p.ability != *slot.ability) {
            thread.set_ability(slot.id, (*slot.ability).clone());
        }
        thread.invoke(
            "onChangedQuickSlot",
            vec![
                n(i as f64 + 1.0),
                n(SLOT_ABILITY),
                n(f64::from(slot.id)),                    // abilityID
                n(if slot.in_range { 0.0 } else { 1.0 }), // rangeEnum: 0 in range, 1 out of range
                Value::Bool(slot.is_in_use),              // isInUse
                n(f64::from(slot.id)),                    // timerID: the ability's own
                n(f64::from(slot.timer_charge_id)),       // timerChargeID
                n(f64::from(slot.quantity)),              // quantity
                n(f64::from(slot.max_quantity)),          // maxQuantity
                n(0.0),                                   // containerID
                n(1.0),                                   // rank
                Value::Bool(slot.is_queued),              // isQueued
                Value::Bool(false),                       // isAutoCastOn
                n(PLAYER_ID),                             // abilityOwner
            ],
        );
    }
}

/// One unit's fields, each sent only when it differs from `old`.
fn send_unit(thread: &HudThread, id: f64, unit: &Unit, old: Option<&Unit>, clock: Clock) {
    let n = Value::Number;
    let differs = |f: &dyn Fn(&Unit) -> f64| old.is_none_or(|o| f(o) != f(unit));
    if old.is_none_or(|o| o.name != unit.name) {
        thread.invoke(
            "setCharacterName",
            vec![n(id), Value::String(unit.name.clone())],
        );
    }
    if old.is_none_or(|o| o.class != unit.class) {
        thread.invoke(
            "setCharacterClass",
            vec![n(id), Value::String(unit.class.clone())],
        );
    }
    let old_cast = old.and_then(|o| o.cast.as_ref());
    if unit.cast.as_ref() != old_cast {
        if let (Some(prev), Some(curr)) = (old_cast, unit.cast.as_ref())
            && let Some(delta_secs) = cast_pushback_delta_secs(prev, curr)
        {
            let left_ms = (curr.ends - clock.0).clamp(0, curr.length.max(0)) as u64;
            thread.set_cast_timer(
                id as u32,
                Some(flash_hud::game::Timer {
                    ends: std::time::Instant::now() + std::time::Duration::from_millis(left_ms),
                    duration: curr.length as f64 / 1000.0,
                }),
            );
            thread.invoke(
                "updateCharacterCastTime",
                vec![n(id), Value::Number(delta_secs)],
            );
            if prev.interruptible != curr.interruptible {
                thread.set_cast_interruptible(id as u32, curr.interruptible);
            }
        } else {
            if let Some(c) = old_cast {
                let outcome = match unit.cast_end_outcome {
                    Some((ab, code)) if ab == c.ability => code,
                    _ => CAST_STOPPED,
                };
                thread.set_cast_timer(id as u32, None);
                thread.invoke(
                    "setCharacterCastState",
                    vec![n(id), n(f64::from(c.ability)), n(outcome)],
                );
            }
            if let Some(c) = &unit.cast {
                let left_ms = (c.ends - clock.0).clamp(0, c.length.max(0)) as u64;
                // The movie's cast data (`CharacterData.onCastTick`) counts a
                // cast's time up from what it is given to its length, and a
                // channel's down to 0: a cast gets the time it has run, not the
                // time it has left (given that, its bar ended at once).
                let shown_ms = if c.channel {
                    left_ms
                } else {
                    (c.length.max(0) as u64).saturating_sub(left_ms)
                };
                thread.set_cast_timer(
                    id as u32,
                    Some(flash_hud::game::Timer {
                        ends: std::time::Instant::now() + std::time::Duration::from_millis(left_ms),
                        duration: c.length as f64 / 1000.0,
                    }),
                );
                thread.invoke("setCharacterCast", character_cast_args(id, c, shown_ms));
                thread.set_cast_interruptible(id as u32, c.interruptible);
            }
        }
    }
    if old.is_none_or(|o| o.effects != unit.effects) {
        send_effects(
            thread,
            id,
            &unit.effects,
            old.map_or(&[], |o| o.effects.as_slice()),
            clock,
        );
    }
    if old.is_none_or(|o| o.npc != unit.npc) {
        thread.invoke("setCharacterIsNPC", vec![n(id), Value::Bool(unit.npc)]);
    }
    if old.is_none_or(|o| o.toughness != unit.toughness) {
        thread.invoke("setCharacterToughness", vec![n(id), n(unit.toughness)]);
    }
    let is_player = (id - PLAYER_ID).abs() < 0.5;
    if differs(&|u: &Unit| u.max_hp) {
        thread.invoke("setCharacterMaxHealth", vec![n(id), n(unit.max_hp)]);
        if is_player {
            thread.invoke_function("onChangedPlayerMaxHealth", vec![n(unit.max_hp)]);
        }
    }
    if differs(&|u: &Unit| u.hp) {
        thread.invoke("setCharacterHealth", vec![n(id), n(unit.hp)]);
        if is_player {
            thread.invoke("onChangedPlayerCurrentHealth", vec![n(unit.hp)]);
        }
    }
    for (event, get) in [
        (
            "setCharacterLevel",
            (&|u: &Unit| f64::from(u.level)) as &dyn Fn(&Unit) -> f64,
        ),
        ("setCharacterMaxResource", &|u: &Unit| u.max_resource),
        ("setCharacterResource", &|u: &Unit| u.resource),
    ] {
        if differs(get) {
            thread.invoke(event, vec![n(id), n(get(unit))]);
        }
    }
}

/// Populate the positive (buff) and negative (debuff) effect trays for `id`.
fn send_effects(
    thread: &HudThread,
    id: f64,
    effects: &[EffectSlot],
    old_effects: &[EffectSlot],
    clock: Clock,
) {
    let n = Value::Number;
    let is_player = (id - PLAYER_ID).abs() < 0.5;
    let pos_event = if is_player {
        "onChangedPlayerEffectPositiveSlot"
    } else {
        "onChangedTargetEffectPositiveSlot"
    };
    let neg_event = if is_player {
        "onChangedPlayerEffectNegativeSlot"
    } else {
        "onChangedTargetEffectNegativeSlot"
    };
    let pos_changed = old_effects.is_empty() && effects.is_empty()
        || !effects
            .iter()
            .filter(|e| e.positive)
            .eq(old_effects.iter().filter(|e| e.positive));
    let neg_changed = old_effects.is_empty() && effects.is_empty()
        || !effects
            .iter()
            .filter(|e| !e.positive)
            .eq(old_effects.iter().filter(|e| !e.positive));
    // Clear only the tray(s) whose slots actually changed.
    if pos_changed {
        thread.invoke(pos_event, vec![n(0.0), Value::Null, Value::Null, n(id)]);
    }
    if neg_changed {
        thread.invoke(neg_event, vec![n(0.0), Value::Null, Value::Null, n(id)]);
    }
    let mut pos_slot = 0u32;
    let mut neg_slot = 0u32;
    for eff in effects {
        let same_metadata = old_effects.iter().any(|o| {
            o.id == eff.id
                && o.icon == eff.icon
                && o.name == eff.name
                && o.description == eff.description
                && o.ends == eff.ends
                && o.length == eff.length
        });
        if !same_metadata {
            let remaining_ms = (eff.ends - clock.0).max(0) as u64;
            let duration_s = (eff.length.max(1) as f64) / 1000.0;
            let timer = flash_hud::game::Timer {
                ends: std::time::Instant::now() + std::time::Duration::from_millis(remaining_ms),
                duration: duration_s,
            };
            thread.set_effect(
                eff.id,
                Some(flash_hud::game::Effect {
                    icon: eff.icon.to_string(),
                    name: eff.name.to_string(),
                    description: eff.description.to_string(),
                    timer,
                }),
            );
        }
        let (event, slot_idx, tray_changed) = if eff.positive {
            let s = pos_slot;
            pos_slot += 1;
            (pos_event, s, pos_changed)
        } else {
            let s = neg_slot;
            neg_slot += 1;
            (neg_event, s, neg_changed)
        };
        if !tray_changed {
            continue;
        }
        let duration_s = (eff.length.max(1) as f64) / 1000.0;
        let caster_id = if eff.caster_is_player { PLAYER_ID } else { id };
        thread.invoke(
            event,
            vec![
                n(f64::from(slot_idx)),
                n(SLOT_EFFECT),
                n(f64::from(eff.id)),
                n(duration_s),
                n(f64::from(eff.quantity)),
                Value::Bool(false),
                n(id),
                n(caster_id),
                Value::Bool(!eff.positive),
                Value::Bool(eff.positive),
                Value::Bool(false),
            ],
        );
    }
}

#[derive(Default)]
pub(super) struct NameplateScratch {
    embodied: std::collections::HashSet<play::EntityId>,
    standing: std::collections::HashMap<String, (Vec3, f32)>,
    fighting: std::collections::HashSet<String>,
    plated: std::collections::HashSet<String>,
    name: String,
    los_cache: std::collections::HashMap<u64, NameplateLos>,
    /// The plates to check again this frame, as (last checked frame, id).
    los_refresh: Vec<(u64, u64)>,
    los_cam_pos: Option<Vec3>,
    /// The frame the camera last moved far enough to make old results due.
    los_moved_frame: u64,
    los_frame: u64,
}

const NAMEPLATE_LOS_TTL_FRAMES: u64 = 6;
const NAMEPLATE_LOS_MAX_RAYCASTS_PER_FRAME: usize = 6;
const NAMEPLATE_LOS_CAM_MOVE_SQ: f32 = 1.5 * 1.5;

/// One character's last line of sight check.
struct NameplateLos {
    visible: bool,
    /// The frame of the last ray cast.
    checked: u64,
    /// The last frame the plate asked for its line of sight.
    asked: u64,
}

/// Starts a frame of line of sight checks and picks the plates whose result is
/// checked again in it.
///
/// A result is due once it is [`NAMEPLATE_LOS_TTL_FRAMES`] old, or when the
/// camera has moved since. The oldest due results go first, at most
/// [`NAMEPLATE_LOS_MAX_RAYCASTS_PER_FRAME`] a frame, so every plate gets its
/// turn however many there are. The others keep their last result until then.
fn begin_nameplate_los_frame(scratch: &mut NameplateScratch, cam_pos: Vec3) {
    scratch.los_frame += 1;
    let now = scratch.los_frame;
    if scratch
        .los_cam_pos
        .is_none_or(|p| p.distance_squared(cam_pos) > NAMEPLATE_LOS_CAM_MOVE_SQ)
    {
        scratch.los_cam_pos = Some(cam_pos);
        scratch.los_moved_frame = now;
    }
    let moved = scratch.los_moved_frame;
    if scratch.los_cache.len() > 256 {
        scratch.los_cache.retain(|_, los| now - los.asked < 60);
    }
    scratch.los_refresh.clear();
    // Only a plate that asked last frame can be due, so characters that left
    // the screen do not use up the frame's ray casts.
    scratch.los_refresh.extend(
        scratch
            .los_cache
            .iter()
            .filter(|(_, los)| {
                los.asked + 1 == now
                    && (los.checked < moved || now - los.checked >= NAMEPLATE_LOS_TTL_FRAMES)
            })
            .map(|(id, los)| (los.checked, *id)),
    );
    scratch.los_refresh.sort_unstable();
    scratch
        .los_refresh
        .truncate(NAMEPLATE_LOS_MAX_RAYCASTS_PER_FRAME);
}

/// Whether the camera sees `head`. A character without a result yet is always
/// checked at once, so its plate never appears through a wall.
fn query_nameplate_los(
    id: u64,
    cam_pos: Vec3,
    head: Vec3,
    scratch: &mut NameplateScratch,
    segment_blocked: impl FnOnce(Vec3, Vec3) -> bool,
) -> bool {
    let now = scratch.los_frame;
    let refresh = scratch.los_refresh.iter().any(|&(_, due)| due == id);
    if let Some(los) = scratch.los_cache.get_mut(&id) {
        los.asked = now;
        if !refresh || los.checked == now {
            return los.visible;
        }
    }
    let visible = !segment_blocked(cam_pos, head);
    scratch.los_cache.insert(
        id,
        NameplateLos {
            visible,
            checked: now,
            asked: now,
        },
    );
    visible
}

/// Project live actors onto the screen and feed SWTOR's `bwaui_nameplates.gfx`
/// movie on `HudThread`.
///
/// The list is rewritten in place each frame and sent only when a plate has
/// moved a whole pixel, gained or lost a percent of health or changed in some
/// other way. Sending it every frame made the movie write every property and
/// draw itself again for plates that were exactly where they already were.
pub(super) fn sync_nameplates(
    mut overlay: ResMut<Overlay>,
    game: Res<crate::Game>,
    creating: Option<Res<crate::creator::CreatorScreen>>,
    // The player's view: portraits film with cameras of their own.
    cameras: Query<(&Camera, &GlobalTransform), With<viewer::MainCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    walk: Option<Res<viewer::Walk>>,
    bodies: Query<(
        &viewer_bodies::SkinnedBody,
        &GlobalTransform,
        &InheritedVisibility,
    )>,
    units: Query<(&viewer_bodies::Body, &InheritedVisibility)>,
    mut scratch: Local<NameplateScratch>,
) {
    if !overlay.shown {
        return;
    }
    let suppressed = creating.is_some() || crate::ccs::active() || overlay.last_dialog_active;
    if suppressed {
        // Sent once, when there was something to clear: an empty list every
        // frame made the movie clear itself and draw again.
        if !overlay.nameplates.is_empty() {
            overlay.nameplates.clear();
            overlay.thread.set_nameplates(Vec::new());
        }
        return;
    }
    let Ok((camera, cam_gt)) = cameras.single() else {
        return;
    };
    let (sx, sy) = windows
        .single()
        .map(|w| {
            (
                overlay.size.0 as f32 / w.width().max(1.0),
                overlay.size.1 as f32 / w.height().max(1.0),
            )
        })
        .unwrap_or((1.0, 1.0));
    let cam_pos = cam_gt.translation();
    begin_nameplate_los_frame(&mut scratch, cam_pos);
    let selected_id = game.world.unit(crate::PLAYER).and_then(|me| me.target);
    let max_dist = overlay.thread.nameplate_max_distance();
    // A nameplate shows only while its character can be seen: none through
    // a wall or the ground.
    let placed = |scratch: &mut NameplateScratch, id: u64, head: Vec3| match camera
        .world_to_viewport(cam_gt, head)
    {
        Ok(at) => {
            let visible = query_nameplate_los(id, cam_pos, head, scratch, |c, h| {
                walk.as_deref().is_some_and(|w| {
                    let v = |p: Vec3| fmt_swtor::math::V3::new(p.x, p.y, p.z);
                    w.collision.segment_blocked(v(c), v(h))
                })
            });
            (at, visible)
        }
        Err(_) => (Vec2::ZERO, false),
    };
    // Where each dressed area NPC stands, by its spawner name.
    scratch.standing.clear();
    for (skinned, at, shown) in &bodies {
        if !shown.get() {
            continue;
        }
        let Some(spawner) = skinned.spawner.as_deref() else {
            continue;
        };
        let (scale, _, feet) = at.to_scale_rotation_translation();
        scratch.standing.insert(spawner.to_owned(), (feet, scale.y));
    }
    // The sim's units that have a body on show (the practice droids are
    // units with none in most areas).
    scratch.embodied.clear();
    for (body, shown) in &units {
        if shown.get() {
            scratch.embodied.insert(body.0);
        }
    }
    scratch.plated.clear();
    let mut changed = false;
    let mut count = 0usize;
    let np_opts = &game.menu.gameplay;
    let companion_id = game.world.unit(crate::PLAYER).and_then(|p| p.companion);
    let show_health_for = |hostile: bool, ratio: f32| -> bool {
        let base = if hostile {
            np_opts.nameplate_enemy_health_bar
        } else {
            np_opts.nameplate_friendly_health_bar
        };
        base && (!np_opts.nameplate_health_only_damaged || ratio < 0.999)
    };
    for u in &game.world.units {
        if !u.alive() || !scratch.embodied.contains(&u.id) {
            continue;
        }
        let is_self = u.id == crate::PLAYER;
        let is_companion = companion_id == Some(u.id);
        let category_enabled = if is_self {
            np_opts.nameplate_show_self
        } else if is_companion {
            np_opts.nameplate_show_companion
        } else if u.hostile {
            np_opts.nameplate_show_enemy_npcs
        } else {
            np_opts.nameplate_show_friendly_npcs
        };
        if !category_enabled {
            continue;
        }
        let selected = Some(u.id) == selected_id;
        let damaged = u.max_hp > 0 && u.hp < u.max_hp;
        let in_combat = u.brain.as_ref().is_some_and(|b| b.aggro > 0);
        if !np_opts.nameplate_always_show && !selected && !damaged && !in_combat {
            continue;
        }
        let head = crate::action_hud::plate_anchor(crate::to_bevy(u.position), 1.0);
        let distance = cam_pos.distance(head);
        if distance > max_dist {
            continue;
        }
        let (viewport_pos, visible) = placed(&mut scratch, u.id.0 as u64, head);
        // The tactical style's selector shows the same in the plate's place.
        let visible = visible && !(selected && overlay.tactical_plate);
        let health_ratio = if u.max_hp > 0 {
            (u.hp as f32 / u.max_hp as f32).clamp(0.0, 1.0)
        } else {
            1.0
        };
        crate::hud_bridge::write_unit_name(&mut scratch.name, u, &game.foe_names);
        changed |= set_plate(
            &mut overlay.nameplates,
            count,
            u.id.0 as u64,
            &scratch.name,
            health_ratio,
            viewport_pos.x * sx,
            viewport_pos.y * sy,
            distance,
            PlateLook {
                hostile: u.hostile,
                neutral: u.hostile && u.brain.as_ref().is_some_and(|b| b.aggro <= 0),
                friend: !u.hostile && !is_self && !is_companion,
                selected,
                visible,
                show_health_bar: show_health_for(u.hostile, health_ratio),
                scale_with_distance: np_opts.nameplate_scale_with_distance,
            },
        );
        count += 1;
    }
    // Spawners whose fighter is up: its plate comes from its sim unit above,
    // so its dressed body gets no second one.
    scratch.fighting.clear();
    for (id, (spawner, _)) in &game.foe_spawners {
        if game.world.unit(*id).is_some_and(|u| u.alive()) {
            scratch.fighting.insert(spawner.clone());
        }
    }
    for (idx, npc) in game.npcs.iter().enumerate() {
        if npc.phased_out || scratch.fighting.contains(npc.record.as_str()) {
            continue;
        }
        // A placeable (a terminal, a seed point) carries no nameplate, nor an
        // NPC whose record names nobody.
        let Some(name) = npc.screen_name.as_deref() else {
            continue;
        };
        // Over the body where one is dressed and shown: a spawner with none
        // in the scene (another story phase, one not streamed in yet) gets
        // no nameplate.
        let Some(&(feet, scale)) = scratch.standing.get(npc.name.as_str()) else {
            continue;
        };
        // Two spawners of one NPC (a story's and the area's) stand as one body.
        if !scratch.plated.insert(npc.name.clone()) {
            continue;
        }
        let head = crate::action_hud::plate_anchor(feet, scale);
        let distance = cam_pos.distance(head);
        if distance > max_dist {
            continue;
        }
        let (viewport_pos, visible) = placed(
            &mut scratch,
            crate::hud_bridge::NPC_TARGET_ID_BASE + idx as u64,
            head,
        );
        let (hostile, aggressive) = game
            .npc_attitudes
            .get(&npc.record)
            .copied()
            .unwrap_or((false, false));
        let category_enabled = if hostile {
            np_opts.nameplate_show_enemy_npcs
        } else {
            np_opts.nameplate_show_friendly_npcs
        };
        if !category_enabled {
            continue;
        }
        let selected = selected_id.is_none() && game.picked_npc == Some(idx);
        if !np_opts.nameplate_always_show && !selected {
            continue;
        }
        changed |= set_plate(
            &mut overlay.nameplates,
            count,
            crate::hud_bridge::NPC_TARGET_ID_BASE + idx as u64,
            name,
            1.0,
            viewport_pos.x * sx,
            viewport_pos.y * sy,
            distance,
            PlateLook {
                hostile,
                neutral: hostile && !aggressive,
                friend: !hostile,
                selected,
                visible,
                show_health_bar: show_health_for(hostile, 1.0),
                scale_with_distance: np_opts.nameplate_scale_with_distance,
            },
        );
        count += 1;
    }
    if overlay.nameplates.len() > count {
        overlay.nameplates.truncate(count);
        changed = true;
    }
    // The Bevy nameplates read the list from the overlay.
    if changed && flash_hud::flash_unit_frames() {
        let entries = overlay.nameplates.clone();
        overlay.thread.set_nameplates(entries);
    }
}

/// The parts of a drawn nameplate, in the movie's own pixels at full size. The
/// movie stacks them upwards from the plate's anchor: the health bar, the line
/// with the name, and the arrow over the selected target.
const PLATE_HEALTH_BAR: f32 = 14.0;
/// The space the movie leaves under the name when there is no health bar.
const PLATE_NO_HEALTH_BAR: f32 = 18.0;
const PLATE_NAME: f32 = 33.0;
const PLATE_ARROW: f32 = 43.0;

/// How far `plate` reaches over its anchor, in window pixels.
fn plate_rise(
    plate: &flash_hud::nameplates::NameplateEntry,
    config: &flash_hud::nameplates::NameplateConfig,
) -> f32 {
    let bar = if plate.show_health_bar {
        PLATE_HEALTH_BAR
    } else {
        PLATE_NO_HEALTH_BAR
    };
    let arrow = if plate.selected { PLATE_ARROW } else { 0.0 };
    // A plate that keeps its size is as large as one right at the camera.
    let distance = if plate.scale_with_distance {
        plate.distance
    } else {
        0.0
    };
    let scale = config.scale_percent(distance, 1.0) as f32 / 100.0;
    (bar + PLATE_NAME + arrow) * scale
}

impl Overlay {
    /// How far the nameplate with this id reaches over its anchor, in window
    /// pixels, or `None` when the character has no plate. A plate that a wall
    /// hides for a moment counts, so that what hangs over it does not jump.
    pub(crate) fn plate_rise(&self, id: u64) -> Option<f32> {
        if !self.shown {
            return None;
        }
        let plate = self.nameplates.iter().find(|p| p.id == id)?;
        let config = flash_hud::nameplates::NameplateConfig {
            maximum_distance: self.thread.nameplate_max_distance(),
            ..Default::default()
        };
        Some(plate_rise(plate, &config))
    }
}

/// Screen position to whole HUD pixels, health to whole percent and distance
/// to 5 cm: a difference smaller than that draws the same plate.
fn px(v: f32) -> flash_hud::PhysicalPx {
    flash_hud::PhysicalPx::new(v.round())
}

fn percent(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

fn metres(v: f32) -> f32 {
    (v * 20.0).round() / 20.0
}

/// How a plate is drawn: its colour (hostile, or hostile but only fighting
/// back), whether it is the target, and whether it can be seen at all.
#[derive(Clone, Copy)]
struct PlateLook {
    hostile: bool,
    neutral: bool,
    friend: bool,
    selected: bool,
    visible: bool,
    show_health_bar: bool,
    scale_with_distance: bool,
}

/// Write one plate into `plates` at `index`, growing the list when the plate
/// is new, and answer whether anything the movie draws has changed.
#[allow(clippy::too_many_arguments)]
fn set_plate(
    plates: &mut Vec<flash_hud::nameplates::NameplateEntry>,
    index: usize,
    id: u64,
    name: &str,
    health_ratio: f32,
    screen_x: f32,
    screen_y: f32,
    distance: f32,
    look: PlateLook,
) -> bool {
    let PlateLook {
        hostile,
        neutral,
        friend,
        selected,
        visible,
        show_health_bar,
        scale_with_distance,
    } = look;
    let (screen_x, screen_y) = (px(screen_x), px(screen_y));
    let (health_ratio, distance) = (percent(health_ratio), metres(distance));
    if index >= plates.len() {
        plates.push(flash_hud::nameplates::NameplateEntry {
            id,
            name: name.to_string(),
            title: String::new(),
            health_ratio,
            screen_x,
            screen_y,
            distance,
            hostile,
            neutral,
            friend,
            selected,
            visible,
            show_health_bar,
            scale_with_distance,
        });
        return true;
    }
    let plate = &mut plates[index];
    let mut changed = false;
    if plate.id != id {
        plate.id = id;
        changed = true;
    }
    if plate.name != name {
        plate.name.clear();
        plate.name.push_str(name);
        changed = true;
    }
    if plate.health_ratio != health_ratio {
        plate.health_ratio = health_ratio;
        changed = true;
    }
    if plate.screen_x != screen_x {
        plate.screen_x = screen_x;
        changed = true;
    }
    if plate.screen_y != screen_y {
        plate.screen_y = screen_y;
        changed = true;
    }
    if plate.distance != distance {
        plate.distance = distance;
        changed = true;
    }
    if plate.hostile != hostile {
        plate.hostile = hostile;
        changed = true;
    }
    if plate.neutral != neutral {
        plate.neutral = neutral;
        changed = true;
    }
    if plate.friend != friend {
        plate.friend = friend;
        changed = true;
    }
    if plate.selected != selected {
        plate.selected = selected;
        changed = true;
    }
    if plate.visible != visible {
        plate.visible = visible;
        changed = true;
    }
    if plate.show_health_bar != show_health_bar {
        plate.show_health_bar = show_health_bar;
        changed = true;
    }
    if plate.scale_with_distance != scale_with_distance {
        plate.scale_with_distance = scale_with_distance;
        changed = true;
    }
    changed
}

/// System message yellow used for `Broadcast String` HUD chat alerts.
const SYSTEM_MESSAGE_COLOR: u32 = 0xff_d7_00;

/// Builds the exact seven arguments for `CharacterDataManager.setCharacterCast`:
/// `(casterID, abilityID, abilityName, abilityIcon, castTime, timeRemaining, channelled)`.
///
/// Interruptibility tinting is dispatched separately via
/// `HudThread::set_cast_interruptible`.
fn character_cast_args(id: f64, c: &super::Cast, shown_ms: u64) -> Vec<Value> {
    vec![
        Value::Number(id),
        Value::Number(f64::from(c.ability)),
        Value::String(c.name.clone()),
        Value::String(c.icon.clone()),
        Value::Number(c.length as f64 / 1000.0),
        Value::Number(shown_ms as f64 / 1000.0),
        Value::Bool(c.channel),
    ]
}

/// Applies a single Hydra [`crate::hydra_runner::GuiCommand`] to the Flash HUD
/// and game log/state so every presentation command has a real runtime path.
fn apply_hydra_gui_command(
    overlay: &mut Overlay,
    mut game: Option<&mut viewer::Game>,
    cmd: crate::hydra_runner::GuiCommand,
) {
    use crate::hydra_runner::GuiCommand;
    let push_banner = |overlay: &Overlay, game: &mut Option<&mut viewer::Game>, text: &str| {
        if text.is_empty() {
            return;
        }
        if let Some(g) = game.as_deref_mut() {
            g.log.push(text.to_string());
        }
        for (method, args) in system_message_invokes(text) {
            overlay.thread.invoke(method, args);
        }
    };
    match cmd {
        GuiCommand::ShowTaxiUi { target: _, arg } => {
            let pos = game
                .as_deref()
                .and_then(|g| g.world.unit(viewer::PLAYER))
                .map(|u| crate::to_bevy(u.position).to_array())
                .unwrap_or([0.0, 0.0, 0.0]);
            crate::taxi::use_pad(pos);
            if let Some(g) = game.as_deref_mut() {
                g.log.push(if arg.is_empty() {
                    "Opened taxi map".to_string()
                } else {
                    format!("Opened taxi map ({arg})")
                });
            }
        }
        GuiCommand::ShowGuiDialog { dialog, .. } => {
            overlay.thread.invoke(
                "displayDialog",
                vec![
                    Value::String(dialog.clone()),
                    Value::String("OK".to_string()),
                ],
            );
            push_banner(overlay, &mut game, &dialog);
        }
        GuiCommand::OpenGui { gui } => {
            let lower = gui.trim().to_ascii_lowercase();
            let panel = match lower.as_str() {
                s if s.contains("inventory") => {
                    super::sheet_ui::set_open(overlay, super::sheet_ui::Which::Inventory, true);
                    return;
                }
                s if s.contains("character") => {
                    super::sheet_ui::set_open(overlay, super::sheet_ui::Which::Character, true);
                    return;
                }
                s if s.contains("mission") || s.contains("quest") => {
                    Some("onChangedMissionLogEnabled")
                }
                s if s.contains("codex") => Some("onChangedCodexEnabled"),
                s if s.contains("ability") || s.contains("abilities") => {
                    super::set_abilities_open(overlay, true);
                    return;
                }
                s if s.contains("map") => Some("onChangedWorldMapEnabled"),
                s if s.contains("guild") => Some("onChangedGuildWindowEnabled"),
                s if s.contains("legacy") => Some("onChangedLegacyWindowEnabled"),
                s if s.contains("preferences") || s.contains("options") => {
                    Some("onChangedPreferencesEnabled")
                }
                _ => None,
            };
            if let Some(method) = panel {
                overlay.open_panel(method, vec![Value::Bool(true)]);
            } else {
                overlay
                    .thread
                    .invoke("openWindow", vec![Value::String(gui.clone())]);
            }
            if let Some(g) = game.as_deref_mut() {
                g.log.push(format!("Opened UI window: {gui}"));
            }
        }
        GuiCommand::ShowTutorial { tutorial } => {
            overlay
                .thread
                .invoke("onShowTutorial", vec![Value::String(tutorial.clone())]);
            push_banner(overlay, &mut game, &format!("Tutorial: {tutorial}"));
        }
        GuiCommand::ShowAbilityTutorialNotification { ability } => {
            overlay.thread.invoke(
                "onShowAbilityTutorialNotification",
                vec![Value::String(ability.clone())],
            );
            push_banner(overlay, &mut game, &format!("New Ability: {ability}"));
        }
        GuiCommand::ShowCredits => {
            overlay.thread.invoke("onShowCredits", vec![]);
            push_banner(overlay, &mut game, "Rolling Credits");
        }
        GuiCommand::ShowGuiInfoPopup { popup } => {
            overlay
                .thread
                .invoke("displayInfoPopup", vec![Value::String(popup.clone())]);
            push_banner(overlay, &mut game, &popup);
        }
        GuiCommand::SetGameOption { option } => {
            info!("hydra_gui: Set Game Option: {option}");
            if let Some(g) = game.as_deref_mut() {
                g.log.push(format!("Game option updated: {option}"));
            }
        }
        GuiCommand::DebugBroadcastString { message } => {
            let line = format!("[Hydra Debug]: {message}");
            overlay.thread.invoke(
                "addChatMessage",
                vec![
                    Value::Number(0.0),
                    Value::Number(f64::from(SYSTEM_MESSAGE_COLOR)),
                    Value::String(line.clone()),
                ],
            );
            if let Some(g) = game.as_deref_mut() {
                g.log.push(line);
            }
        }
        GuiCommand::BroadcastStringFromPlayer { message } => {
            push_banner(overlay, &mut game, &message);
        }
        GuiCommand::DiscoverBindpoint { bindpoint } => {
            push_banner(
                overlay,
                &mut game,
                &format!("Quick Travel Bindpoint Discovered: {bindpoint}"),
            );
        }
        GuiCommand::UnlockTaxiDestination { terminal } => {
            push_banner(
                overlay,
                &mut game,
                &format!("Taxi Destination Unlocked: {terminal}"),
            );
        }
        GuiCommand::SetAreaExplored { area, explored } => {
            let verb = if explored { "Explored" } else { "Unexplored" };
            push_banner(overlay, &mut game, &format!("Map Area {verb}: {area}"));
        }
        GuiCommand::ForbidQuickTravel { forbid } => {
            if let Some(g) = game.as_deref_mut() {
                g.log.push(if forbid {
                    "Quick Travel is now restricted in this area.".to_string()
                } else {
                    "Quick Travel is now available.".to_string()
                });
            }
        }
        GuiCommand::GrantCodex { codex } => super::codex::grant(codex),
        GuiCommand::GrantTitle { title } => {
            overlay
                .thread
                .invoke("onTitleGranted", vec![Value::String(title.clone())]);
            push_banner(overlay, &mut game, &format!("Title Granted: {title}"));
        }
    }
}

/// Builds the Flash HUD invokes for a Hydra `Broadcast String` alert:
/// one `addChatMessage` line in the default chat tab and one centered
/// `systemMessage` banner via `as.SystemMessage`.
pub(super) fn system_message_invokes(text: &str) -> [(&'static str, Vec<Value>); 2] {
    [
        (
            "addChatMessage",
            vec![
                Value::Number(0.0),
                Value::Number(f64::from(SYSTEM_MESSAGE_COLOR)),
                Value::String(text.to_string()),
            ],
        ),
        ("systemMessage", vec![Value::String(text.to_string())]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nameplate_reaches_higher_with_the_arrow_and_shrinks_with_distance() {
        let config = flash_hud::nameplates::NameplateConfig::default();
        let mut plate = flash_hud::nameplates::NameplateEntry {
            id: 1,
            name: "Derrin Weller".into(),
            title: String::new(),
            health_ratio: 1.0,
            screen_x: px(0.0),
            screen_y: px(0.0),
            distance: 3.0,
            hostile: false,
            neutral: false,
            friend: true,
            selected: false,
            visible: true,
            show_health_bar: true,
            scale_with_distance: true,
        };
        let near = plate_rise(&plate, &config);
        assert!((near - (PLATE_HEALTH_BAR + PLATE_NAME)).abs() < 1e-3);
        plate.selected = true;
        assert!((plate_rise(&plate, &config) - near - PLATE_ARROW).abs() < 1e-3);
        plate.selected = false;
        plate.distance = 40.0;
        assert!(plate_rise(&plate, &config) < near);
        // With the distance scale off, a far plate is as large as a near one.
        plate.scale_with_distance = false;
        assert!((plate_rise(&plate, &config) - near).abs() < 1e-3);
    }

    #[test]
    fn character_cast_args_match_seven_arg_as2_signature_and_tint_maps() {
        let interruptible = super::super::Cast {
            ability: 42,
            name: "Force Lightning".into(),
            icon: "abl_si_force_lightning".into(),
            ends: 3000,
            length: 3000,
            channel: true,
            interruptible: true,
        };
        let args = character_cast_args(1.0, &interruptible, 1500);
        assert_eq!(args.len(), 7);
        assert_eq!(args[0], Value::Number(1.0));
        assert_eq!(args[1], Value::Number(42.0));
        assert_eq!(args[2], Value::String("Force Lightning".into()));
        assert_eq!(args[3], Value::String("abl_si_force_lightning".into()));
        assert_eq!(args[4], Value::Number(3.0));
        assert_eq!(args[5], Value::Number(1.5));
        assert_eq!(args[6], Value::Bool(true));

        assert_eq!(
            flash_hud::cast_bar_color(interruptible.interruptible),
            flash_hud::CAST_BAR_INTERRUPTIBLE_COLOR
        );
        let uninterruptible = super::super::Cast {
            interruptible: false,
            ..interruptible
        };
        assert_eq!(
            flash_hud::cast_bar_color(uninterruptible.interruptible),
            flash_hud::CAST_BAR_UNINTERRUPTIBLE_COLOR
        );
    }

    #[test]
    fn system_message_invokes_emit_chat_and_banner_alerts() {
        let invokes = system_message_invokes("Shield generator offline!");
        assert_eq!(invokes[0].0, "addChatMessage");
        assert_eq!(
            invokes[0].1,
            vec![
                Value::Number(0.0),
                Value::Number(f64::from(SYSTEM_MESSAGE_COLOR)),
                Value::String("Shield generator offline!".into()),
            ]
        );
        assert_eq!(invokes[1].0, "systemMessage");
        assert_eq!(
            invokes[1].1,
            vec![Value::String("Shield generator offline!".into())]
        );
    }

    #[test]
    fn refusal_banner_and_cast_pushback_and_group_helpers_match_as2_signatures() {
        let (method, args) = refusal_banner_invoke("Not enough Energy");
        assert_eq!(method, "systemMessage");
        assert_eq!(args.len(), 7);
        assert_eq!(args[0], Value::String("Not enough Energy".into()));
        assert_eq!(args[4], Value::Number(255.0)); // R
        assert_eq!(args[5], Value::Number(48.0)); // G
        assert_eq!(args[6], Value::Number(48.0)); // B

        let fl = focus_target_level_args(75);
        assert_eq!(fl, vec![Value::Number(75.0), Value::Number(75.0)]);

        let prev = super::super::Cast {
            ability: 42,
            name: "Ambush".into(),
            icon: "ambush".into(),
            ends: 2500,
            length: 2500,
            channel: false,
            interruptible: true,
        };
        let pushed = super::super::Cast {
            ends: 3000,
            ..prev.clone()
        };
        assert_eq!(cast_pushback_delta_secs(&prev, &pushed), Some(0.5));
        assert_eq!(cast_pushback_delta_secs(&prev, &prev), None);

        let group_args = flash_hud::build_group_composition_args(&[1.0, 1011.0]);
        assert_eq!(
            group_args,
            vec![
                Value::Number(0.0),
                Value::Number(2.0),
                Value::Number(1.0),
                Value::Number(1011.0),
            ]
        );
    }

    /// Runs one frame of line of sight checks for `ids` and returns the ids
    /// that were ray cast.
    fn los_frame(
        scratch: &mut NameplateScratch,
        cam_pos: Vec3,
        ids: std::ops::Range<u64>,
        blocked: bool,
    ) -> Vec<u64> {
        begin_nameplate_los_frame(scratch, cam_pos);
        let mut cast = Vec::new();
        for id in ids {
            query_nameplate_los(id, cam_pos, Vec3::Z, scratch, |_, _| {
                cast.push(id);
                blocked
            });
        }
        cast
    }

    #[test]
    fn nameplate_los_checks_new_plates_at_once_and_throttles_the_rest() {
        let mut scratch = NameplateScratch::default();
        assert_eq!(los_frame(&mut scratch, Vec3::ZERO, 0..10, false).len(), 10);
        // The results stay good for a few frames.
        for _ in 1..NAMEPLATE_LOS_TTL_FRAMES {
            assert!(los_frame(&mut scratch, Vec3::ZERO, 0..10, true).is_empty());
        }
        assert!(scratch.los_cache.values().all(|los| los.visible));
        // Then they are checked again, a few in each frame.
        assert_eq!(
            los_frame(&mut scratch, Vec3::ZERO, 0..10, true).len(),
            NAMEPLATE_LOS_MAX_RAYCASTS_PER_FRAME
        );
    }

    #[test]
    fn nameplate_los_keeps_its_limit_while_the_camera_moves() {
        let mut scratch = NameplateScratch::default();
        los_frame(&mut scratch, Vec3::ZERO, 0..20, false);
        let mut seen = std::collections::HashSet::new();
        for step in 1..=4 {
            let cam = Vec3::X * 2.0 * step as f32;
            let cast = los_frame(&mut scratch, cam, 0..20, true);
            assert!(cast.len() <= NAMEPLATE_LOS_MAX_RAYCASTS_PER_FRAME);
            // Moving makes every result due without waiting for its age.
            assert!(!cast.is_empty());
            seen.extend(cast);
        }
        assert_eq!(
            seen.len(),
            20,
            "every plate is checked again after the move"
        );
        assert!(scratch.los_cache.values().all(|los| !los.visible));
    }

    #[test]
    fn nameplate_los_gives_every_plate_a_turn_in_a_crowd() {
        let mut scratch = NameplateScratch::default();
        los_frame(&mut scratch, Vec3::ZERO, 0..60, false);
        for _ in 0..(NAMEPLATE_LOS_TTL_FRAMES + 10) {
            los_frame(&mut scratch, Vec3::ZERO, 0..60, true);
        }
        let stuck: Vec<u64> = (0..60).filter(|id| scratch.los_cache[id].visible).collect();
        assert!(stuck.is_empty(), "plates never checked again: {stuck:?}");
    }
}
