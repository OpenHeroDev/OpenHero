//! The character's experience and level: kills and finished missions give
//! experience, a full bar is a level, and both are the saved character's
//! own (their `.toon` file), not the program's.
//!
//! What a mission gives is the game's own table (`qstExperiencePrototype`);
//! the level curve and kill amounts are the server's and are estimated
//! from that table ([`swtor_world::quest_rewards::RewardTables`]).

use std::collections::BTreeSet;
use std::sync::Mutex;

use bevy::prelude::*;

use crate::{Game, PLAYER, QuestIndex};

/// Emitted whenever [`grant`] increments `g.player_level`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LevelUp {
    pub level: u8,
}

static PENDING_LEVEL_UPS: Mutex<Vec<LevelUp>> = Mutex::new(Vec::new());

/// Drains all queued [`LevelUp`] events since the last call.
pub(crate) fn drain_level_ups() -> Vec<LevelUp> {
    PENDING_LEVEL_UPS
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

/// Level-up `.fxspec` candidates tried in order on the player entity.
const LEVEL_UP_FX_CANDIDATES: [&str; 3] = ["player/level_up", "character/level_up", "level_up"];

/// Interface sound cue played when the player gains a level.
const LEVEL_UP_SOUND: &str = "Play_gui_interface_next_level_unlock_shimmer";

#[derive(Default)]
struct AbilityUnlockState {
    unlocked: BTreeSet<play::AbilityId>,
    pending_training: Vec<(play::AbilityId, String, u8)>,
    ability_book_dirty: bool,
}

static ABILITY_UNLOCKS: Mutex<AbilityUnlockState> = Mutex::new(AbilityUnlockState {
    unlocked: BTreeSet::new(),
    pending_training: Vec::new(),
    ability_book_dirty: false,
});

/// Credit fee charged by a class trainer to learn an ability at `level`.
pub(crate) fn training_fee(level: u8) -> u32 {
    if level <= 1 { 0 } else { u32::from(level) * 25 }
}

/// Evaluates `abilities` (`(id, name, unlock_level)`) against `g.player_level`.
/// When `require_trainer` is false (default), newly unlocked abilities are
/// auto-granted immediately and marked dirty for Flash HUD sync; when true,
/// they are held in `pending_training` until trained at a class trainer NPC.
pub(crate) fn sync_abilities_for_level(
    g: &mut Game,
    abilities: &[(play::AbilityId, String, u8)],
    require_trainer: bool,
) {
    let Ok(mut state) = ABILITY_UNLOCKS.lock() else {
        return;
    };
    for (id, name, unlock_level) in abilities {
        if *unlock_level > g.player_level.max(1) || state.unlocked.contains(id) {
            continue;
        }
        if require_trainer {
            if !state.pending_training.iter().any(|(pid, _, _)| pid == id) {
                state
                    .pending_training
                    .push((*id, name.clone(), *unlock_level));
                let fee = training_fee(*unlock_level);
                g.log.push(format!(
                    "abilities: {name} ready to train at class trainer (level {unlock_level}, {fee} credits)"
                ));
            }
        } else {
            state.unlocked.insert(*id);
            state.pending_training.retain(|(pid, _, _)| pid != id);
            state.ability_book_dirty = true;
            g.log
                .push(format!("abilities: unlocked {name} (level {unlock_level})"));
        }
    }
}

/// Trains pending abilities in unlock-level order while `credits` covers each
/// ability's [`training_fee`]. Returns `(id, name, fee)` for each trained ability.
pub(crate) fn train_pending_abilities(
    g: &mut Game,
    credits: &mut i64,
) -> Vec<(play::AbilityId, String, u32)> {
    let Ok(mut state) = ABILITY_UNLOCKS.lock() else {
        return Vec::new();
    };
    state.pending_training.sort_by_key(|(_, _, lvl)| *lvl);
    let pending = std::mem::take(&mut state.pending_training);
    let mut trained = Vec::new();
    let mut remaining = Vec::new();
    for (id, name, lvl) in pending {
        let fee = training_fee(lvl);
        if *credits >= i64::from(fee) {
            *credits -= i64::from(fee);
            state.unlocked.insert(id);
            state.ability_book_dirty = true;
            g.log.push(format!(
                "abilities: trained {name} (level {lvl}) for {fee} credits"
            ));
            trained.push((id, name, fee));
        } else {
            remaining.push((id, name, lvl));
        }
    }
    state.pending_training = remaining;
    trained
}

/// Returns and clears whether the Flash HUD Ability Book needs a refresh.
pub(crate) fn take_ability_book_dirty() -> bool {
    ABILITY_UNLOCKS
        .lock()
        .map(|mut s| std::mem::take(&mut s.ability_book_dirty))
        .unwrap_or(false)
}

#[cfg(test)]
fn reset_ability_unlocks_for_test() {
    if let Ok(mut s) = ABILITY_UNLOCKS.lock() {
        *s = AbilityUnlockState::default();
    }
}

/// Maximum distance in metres for group members to share kill XP (estimate).
pub(crate) const GROUP_XP_RANGE_M: f32 = 50.0;

/// Computes the player's share of `base_xp` when grouped with `member_levels`
/// (including the player). Solo kills return `base_xp` unchanged; groups apply
/// a +10% bonus per additional member (capped at +30%) split by level weight.
pub(crate) fn group_xp_share(base_xp: u32, member_levels: &[u8], player_level: u8) -> u32 {
    if base_xp == 0 || member_levels.len() <= 1 {
        return base_xp;
    }
    let extra = (member_levels.len() - 1).min(3) as f64;
    let group_bonus = 1.0 + 0.1 * extra;
    let total_levels: u32 = member_levels.iter().map(|&l| u32::from(l.max(1))).sum();
    let weight = f64::from(u32::from(player_level.max(1))) / f64::from(total_levels.max(1));
    (f64::from(base_xp) * group_bonus * weight).round().max(1.0) as u32
}

/// Applies rested XP (+100% kill XP bonus up to `rested_available`) and
/// returns `(total_xp, rested_bonus_used)`.
pub(crate) fn apply_rested_xp(kill_xp: u32, rested_available: &mut u32) -> (u32, u32) {
    let bonus = kill_xp.min(*rested_available);
    *rested_available = rested_available.saturating_sub(bonus);
    (kill_xp.saturating_add(bonus), bonus)
}

/// Adds `amount` experience, scaled by the active XP rate multiplier,
/// levelling up as often as the bar fills (up to the cap), with a line in the
/// game log and a [`LevelUp`] event for each.
pub(crate) fn grant(
    g: &mut Game,
    tables: &swtor_world::quest_rewards::RewardTables,
    amount: u32,
    why: &str,
) {
    let max = level_cap(tables);
    let is_class_story = why.to_ascii_lowercase().contains("class");
    let mut scaled = crate::config::xp_rate_multiplier().apply(amount, is_class_story);
    if crate::config::subscriber_xp() {
        scaled = sim::progression::with_subscriber_bonus(scaled, g.player_level);
    }
    grant_with_needs(g, scaled, why, max, |lvl| level_needs(tables, lvl));
}

/// For testing: lifts the character to `level` at once, without the experience and
/// the effects of the levels between. A character who is there already keeps theirs.
/// Answers whether it changed.
pub(crate) fn raise_to_level(g: &mut Game, level: u8) -> bool {
    if g.player_level >= level {
        return false;
    }
    g.player_level = level;
    g.player_xp = 0;
    // Not known yet: `load_toon_progress` reads it.
    g.player_xp_needed = 0;
    let combat_level = g.combat_level();
    if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
        me.level = combat_level;
        sim::progression::restore_unit_full(me);
    }
    true
}

/// The highest level a character reaches: the last one the game's mission
/// experience and OpenHero's level curve both cover.
fn level_cap(tables: &swtor_world::quest_rewards::RewardTables) -> u8 {
    let curve = sim::progression::ProgressionTable::shared()
        .xp_to_next
        .len() as i64;
    tables.max_level().clamp(1, curve) as u8
}

/// The experience `level` takes to the next, 0 at the cap.
fn level_needs(tables: &swtor_world::quest_rewards::RewardTables, level: u8) -> u32 {
    if level >= level_cap(tables) {
        return 0;
    }
    sim::progression::ProgressionTable::shared().xp_needed(level)
}

/// Persists `light_points` and `dark_points` for `char_id` in `swtor_world::save`.
pub(crate) fn persist_alignment_points(char_id: &str, light_points: i64, dark_points: i64) {
    let Some(dir) = input::settings_dir() else {
        return;
    };
    let mut profile = swtor_world::save::SaveProfile::load(&dir, char_id)
        .unwrap_or_else(|| swtor_world::save::SaveProfile::new(char_id, "jedi_knight", "Hero"));
    if profile.light_points == light_points && profile.dark_points == dark_points {
        return;
    }
    profile.light_points = light_points;
    profile.dark_points = dark_points;
    let _ = profile.save(&dir);
}

pub(crate) fn grant_with_needs(
    g: &mut Game,
    amount: u32,
    why: &str,
    max: u8,
    mut level_needs: impl FnMut(u8) -> u32,
) {
    if amount == 0 {
        return;
    }
    let max = max.max(1);
    if g.player_level >= max {
        return;
    }
    g.player_xp = g.player_xp.saturating_add(amount);
    let line = format!("experience: +{amount} ({why})");
    info!("{line}");
    g.log.push(line);
    loop {
        let needed = level_needs(g.player_level);
        g.player_xp_needed = needed;
        if needed == 0 || g.player_xp < needed {
            break;
        }
        g.player_xp -= needed;
        g.player_level = g.player_level.saturating_add(1);
        let new_level = g.player_level;
        // Under level sync the character gains the level and fights on at
        // the area's limit.
        let combat_level = g.combat_level();
        if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
            me.level = combat_level;
            sim::progression::restore_unit_full(me);
        }
        g.world.events.push(sim::Event::LevelUp {
            who: PLAYER,
            level: new_level,
        });
        if let Ok(mut pending) = PENDING_LEVEL_UPS.lock() {
            pending.push(LevelUp { level: new_level });
        }
        let line = format!("experience: reached level {new_level}");
        info!("{line}");
        g.log.push(line);
        if g.player_level >= max {
            g.player_xp = 0;
            g.player_xp_needed = 0;
            break;
        }
    }
}

/// What a defeated foe gives: the codex entry its record carries, and
/// experience by its level and rank, scaled by active group sharing and
/// rested XP reserves. Some records give no experience.
pub(crate) fn grant_for_kill(g: &mut Game, index: &mut QuestIndex, who: play::EntityId) {
    let extra = g
        .foe_records
        .get(&who)
        .and_then(|record| crate::armory::foe_extra(record));
    if let Some(extra) = extra {
        #[cfg(feature = "flash_hud")]
        if let Some(entry) = &extra.codex {
            crate::flash::codex::grant(entry.clone());
        }
        if extra.no_experience {
            return;
        }
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    let level = g.foe_levels.get(&who).copied().unwrap_or(1);
    let toughness = g.foe_toughness.get(&who).copied().unwrap_or(3);
    let base_amount =
        missions
            .rewards
            .kill_experience(i64::from(level), toughness, i64::from(g.player_level));

    let mut member_levels = vec![g.player_level.max(1)];
    if let Some(player_unit) = g.world.unit(PLAYER) {
        let player_party = player_unit.party;
        let player_pos = crate::to_bevy(player_unit.position);
        let range_sq = GROUP_XP_RANGE_M * GROUP_XP_RANGE_M;
        if player_party != 0 {
            for u in &g.world.units {
                if u.id != PLAYER
                    && u.alive()
                    && u.party == player_party
                    && crate::to_bevy(u.position).distance_squared(player_pos) <= range_sq
                {
                    member_levels.push(u.level.max(1));
                }
            }
        }
    }

    let shared = group_xp_share(base_amount, &member_levels, g.player_level);
    let (amount, rested_bonus) = apply_rested_xp(shared, &mut g.player_rested_xp);
    let name = g.foe_names.get(&who).cloned().unwrap_or_default();
    let why = if rested_bonus > 0 {
        format!("defeated {name} (+{rested_bonus} rested)")
    } else {
        format!("defeated {name}")
    };
    grant(g, &missions.rewards, amount, &why);
}

/// Reads the played character's level and experience from their file as
/// they start (and again when another character is picked), triggers level-up
/// visual/audio cues when [`LevelUp`] events arrive, and keeps the bar's size
/// in step with the level.
pub(crate) fn load_toon_progress(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    shared_install: Option<Res<viewer::SharedInstall>>,
    mut level_of: Local<u8>,
    mut level_up_fx: Local<Option<Option<swtor_world::fx::ResolvedFx>>>,
) {
    let toon = crate::story::current_toon();
    if toon.is_some() && game.progress_toon != toon {
        let id = toon.unwrap_or_default();
        #[cfg(feature = "flash_hud")]
        let saved = crate::charselect::roster()
            .into_iter()
            .find(|t| t.id == id)
            .map(|t| (t.level, t.xp));
        #[cfg(not(feature = "flash_hud"))]
        let saved: Option<(u32, u32)> = None;
        let g = &mut *game;
        let (level, xp) = saved.unwrap_or((1, 0));
        g.player_level = u8::try_from(level.max(1)).unwrap_or(u8::MAX);
        g.player_xp = xp;
        // Not known yet: `rest` waits for it.
        g.player_xp_needed = 0;
        g.player_rested_xp = 0;
        g.player_rested_ready = false;
        g.progress_toon = toon;
        info!("experience: character {id} is level {level} with {xp} experience");
        *level_of = 0;
        let _ = drain_level_ups();
    }
    let level_ups = drain_level_ups();
    if !level_ups.is_empty() {
        crate::ui_sound::request(LEVEL_UP_SOUND);
        let bar_entries: Vec<(play::AbilityId, String, u8)> = game
            .bar
            .iter()
            .enumerate()
            .map(|(i, id)| {
                (
                    *id,
                    format!("ability_{}", id.0),
                    (i as u8).saturating_add(1).min(80),
                )
            })
            .collect();
        sync_abilities_for_level(
            &mut game,
            &bar_entries,
            crate::config::require_class_trainer(),
        );
        if let Some(install) = shared_install.as_deref() {
            let resolved = level_up_fx.get_or_insert_with(|| {
                LEVEL_UP_FX_CANDIDATES
                    .iter()
                    .find_map(|fx| swtor_world::fx::resolve(&install.0, fx, false))
            });
            if let Some(fx) = resolved.as_ref() {
                viewer_bodies::fx::spawn_actor_fx(&mut commands, fx.clone(), PLAYER);
            }
        }
    }
    // An empty quest log has not been read yet, and neither have the points.
    if let Some(id) = game.progress_toon
        && !game.world.quests.is_empty()
        && !game.saves_held()
    {
        let (light, dark) = game.world.quests.alignment();
        persist_alignment_points(&id.to_string(), light, dark);
    }
    if *level_of == game.player_level && game.player_xp_needed != 0 {
        return;
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    *level_of = game.player_level;
    game.player_xp_needed = level_needs(&missions.rewards, game.player_level);
}

/// Whether the player is in a rest area: their ship, a stronghold, the fleet
/// or a cantina ([`swtor_world::rest`]).
#[cfg(feature = "flash_hud")]
pub(crate) fn find_rest_area(
    mut game: ResMut<Game>,
    area: Option<Res<viewer::AreaPlay>>,
    overlay: Option<Res<crate::flash::Overlay>>,
) {
    let resting = area.is_some_and(|a| {
        openhero_state::CLASSES.iter().any(|c| c.ship == a.id)
            || swtor_world::rest::is_rest_area(&a.id)
    }) || overlay.is_some_and(|o| o.on_rest_page());
    if game.player_is_resting != resting {
        game.player_is_resting = resting;
        info!(
            "experience: {} a rest area",
            if resting { "entered" } else { "left" }
        );
    }
}

/// Builds up the played character's rested experience: for the time since
/// they were last played, once, then for the time spent in a rest area. At
/// the level cap there is none.
#[cfg(feature = "flash_hud")]
pub(crate) fn rest(mut game: ResMut<Game>, time: Res<Time>, mut part: Local<f64>) {
    let needed = game.player_xp_needed;
    let Some(id) = game.progress_toon else { return };
    if needed == 0 {
        return;
    }
    if !game.player_rested_ready {
        let saved = crate::charselect::roster()
            .into_iter()
            .find(|t| t.id == id)
            .map(|t| t.rested)
            .unwrap_or_default();
        let away = saved.away(crate::charselect::now());
        game.player_rested_xp =
            sim::progression::rested_while_away(saved.xp, needed, away, saved.in_area);
        game.player_rested_ready = true;
        *part = 0.0;
        info!(
            "experience: {} rested, {} before {away} s away",
            game.player_rested_xp, saved.xp
        );
    } else if game.player_is_resting {
        game.player_rested_xp = sim::progression::rested_after(
            game.player_rested_xp,
            &mut part,
            needed,
            time.delta_secs_f64(),
            sim::progression::REST_SECS_PER_LEVEL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_and_rested_xp_calculation() {
        // Solo kill returns base XP unchanged.
        assert_eq!(group_xp_share(100, &[10], 10), 100);
        // 2 equal-level members: +10% group bonus = 110 total, split 50/50 = 55.
        assert_eq!(group_xp_share(100, &[10, 10], 10), 55);
        // 4 equal-level members: +30% group bonus = 130 total, split 4 ways = 33 (rounded).
        assert_eq!(group_xp_share(100, &[10, 10, 10, 10], 10), 33);
        // Level-weighted share prevents full XP for low-level carried members.
        assert_eq!(group_xp_share(100, &[5, 15], 5), 28);

        // Rested XP doubles kill XP up to available reserve.
        let mut rested = 80;
        assert_eq!(apply_rested_xp(55, &mut rested), (110, 55));
        assert_eq!(rested, 25);
        assert_eq!(apply_rested_xp(55, &mut rested), (80, 25));
        assert_eq!(rested, 0);
    }

    /// Rested experience is spent by exactly the kills that give experience,
    /// so it shows which ones do without the install's tables.
    #[test]
    fn a_foe_marked_without_experience_gives_none() {
        const FOE: play::EntityId = play::EntityId(77);
        let rested_after = |record: &str| {
            let mut g = crate::new_game(false);
            g.player_level = 1;
            g.player_rested_xp = 1_000;
            g.foe_records.insert(FOE, record.into());
            g.foe_levels.insert(FOE, 1);
            g.foe_toughness.insert(FOE, 3);
            let mut index = QuestIndex {
                missions: Some(Default::default()),
                ..Default::default()
            };
            grant_for_kill(&mut g, &mut index, FOE);
            g.player_rested_xp
        };
        for (record, no_experience) in [("npc.test.xp.gives", false), ("npc.test.xp.none", true)] {
            crate::armory::remember_foe_extra(
                record,
                crate::armory::FoeExtra {
                    no_experience,
                    ..Default::default()
                },
            );
        }
        assert!(rested_after("npc.test.xp.gives") < 1_000);
        assert!(rested_after("npc.test.xp.unknown") < 1_000);
        assert_eq!(rested_after("npc.test.xp.none"), 1_000);
    }

    /// Held by the tests that gain a level: they share the list of level-ups.
    static LEVELLING: Mutex<()> = Mutex::new(());

    /// A level gained past the area's limit counts, and the character
    /// fights on at the limit.
    #[test]
    fn a_level_gained_under_level_sync_keeps_the_fighting_level() {
        let _turn = LEVELLING.lock().unwrap_or_else(|e| e.into_inner());
        let mut g = crate::new_game(false);
        g.player_level = 12;
        g.area_level_cap = Some(12);
        grant_with_needs(&mut g, 100, "quest", 80, |_| 100);
        assert_eq!(g.player_level, 13);
        assert_eq!(g.world.unit(PLAYER).unwrap().level, 12);
    }

    #[test]
    fn grant_emits_level_up_event_and_restores_hp_and_resource() {
        let _turn = LEVELLING.lock().unwrap_or_else(|e| e.into_inner());
        let _ = drain_level_ups();
        let mut g = crate::new_game(false);
        g.player_level = 1;
        g.player_xp = 0;
        if let Some(me) = g.world.units.iter_mut().find(|u| u.id == PLAYER) {
            me.max_hp = 10_000;
            me.hp = 2_000;
            me.resource = swtor_prep::combat::Pool::new(1_500, 10_000, 500, 0);
        } else {
            let mut player = sim::Unit::new(PLAYER, 10_000, [0, 0, 0], false);
            player.hp = 2_000;
            player.resource = swtor_prep::combat::Pool::new(1_500, 10_000, 500, 0);
            g.world.units.push(player);
        }

        grant_with_needs(&mut g, 250, "quest", 80, |lvl| u32::from(lvl) * 100);

        // 100 needed for level 1->2, leaving 150 XP; 200 needed for 2->3.
        assert_eq!(g.player_level, 2);
        assert_eq!(g.player_xp, 150);
        assert_eq!(g.player_xp_needed, 200);
        assert!(g.world.events.contains(&sim::Event::LevelUp {
            who: PLAYER,
            level: 2
        }));
        assert_eq!(drain_level_ups(), vec![LevelUp { level: 2 }]);
        let updated = g.world.unit(PLAYER).expect("player unit");
        assert_eq!(updated.level, 2);
        assert_eq!(updated.hp, updated.max_hp);
        assert_eq!(updated.resource.current, updated.resource.max);
    }

    #[test]
    fn auto_grant_vs_class_trainer_mode() {
        reset_ability_unlocks_for_test();
        let mut g = crate::new_game(false);
        g.player_level = 4;
        let abilities = vec![
            (play::AbilityId(1001), "abl.jedi_knight.slash".into(), 1),
            (
                play::AbilityId(1002),
                "abl.jedi_knight.force_leap".into(),
                2,
            ),
            (
                play::AbilityId(1003),
                "abl.jedi_knight.blade_storm".into(),
                10,
            ),
        ];

        // Auto-grant mode unlocks level 1 and 2 abilities immediately.
        sync_abilities_for_level(&mut g, &abilities, false);
        assert!(take_ability_book_dirty());
        assert!(!take_ability_book_dirty());
        {
            let s = ABILITY_UNLOCKS.lock().expect("lock");
            assert!(s.unlocked.contains(&play::AbilityId(1001)));
            assert!(s.unlocked.contains(&play::AbilityId(1002)));
            assert!(!s.unlocked.contains(&play::AbilityId(1003)));
        }

        // Trainer mode holds level 10 ability until trained at a trainer NPC.
        reset_ability_unlocks_for_test();
        g.player_level = 10;
        sync_abilities_for_level(&mut g, &abilities, true);
        assert!(!take_ability_book_dirty());
        {
            let s = ABILITY_UNLOCKS.lock().expect("lock");
            assert!(s.unlocked.is_empty());
            assert_eq!(s.pending_training.len(), 3);
        }

        let mut credits = 100; // Covers lvl 1 (0) + lvl 2 (50) = 50, not lvl 10 (250).
        let trained = train_pending_abilities(&mut g, &mut credits);
        assert_eq!(trained.len(), 2);
        assert_eq!(credits, 50);
        assert!(take_ability_book_dirty());

        let mut more_credits = 300;
        let trained_rest = train_pending_abilities(&mut g, &mut more_credits);
        assert_eq!(trained_rest.len(), 1);
        assert_eq!(more_credits, 50);
    }
}
