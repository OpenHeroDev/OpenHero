//! The character's experience and level: kills and finished missions give
//! experience, a full bar is a level, and both are the saved character's
//! own (their `.toon` file), not the program's.
//!
//! What a mission gives is the game's own table (`qstExperiencePrototype`);
//! the level curve and kill amounts are the server's and are estimated
//! from that table ([`swtor_world::quest_rewards::RewardTables`]).

use bevy::prelude::*;

use crate::{Game, QuestIndex};

/// Adds `amount` experience, levelling up as often as the bar fills (up to
/// the cap), with a line in the game log for each.
pub(crate) fn grant(
    g: &mut Game,
    tables: &swtor_world::quest_rewards::RewardTables,
    amount: u32,
    why: &str,
) {
    if amount == 0 {
        return;
    }
    let max = tables.max_level().clamp(1, i64::from(u8::MAX)) as u8;
    if g.player_level >= max {
        return;
    }
    g.player_xp = g.player_xp.saturating_add(amount);
    let line = format!("experience: +{amount} ({why})");
    info!("{line}");
    g.log.push(line);
    loop {
        let needed = tables.level_needs(i64::from(g.player_level));
        g.player_xp_needed = needed;
        if needed == 0 || g.player_xp < needed {
            break;
        }
        g.player_xp -= needed;
        g.player_level = g.player_level.saturating_add(1);
        let line = format!("experience: reached level {}", g.player_level);
        info!("{line}");
        g.log.push(line);
        if g.player_level >= max {
            g.player_xp = 0;
            g.player_xp_needed = 0;
            break;
        }
    }
}

/// The experience a defeated foe gives, by its level and rank.
pub(crate) fn grant_for_kill(g: &mut Game, index: &mut QuestIndex, who: play::EntityId) {
    let Some(missions) = index.loaded() else {
        return;
    };
    let level = g.foe_levels.get(&who).copied().unwrap_or(1);
    let toughness = g.foe_toughness.get(&who).copied().unwrap_or(3);
    let amount =
        missions
            .rewards
            .kill_experience(i64::from(level), toughness, i64::from(g.player_level));
    let name = g.foe_names.get(&who).cloned().unwrap_or_default();
    grant(g, &missions.rewards, amount, &format!("defeated {name}"));
}

/// Reads the played character's level and experience from their file as
/// they start (and again when another character is picked), and keeps
/// the bar's size in step with the level.
pub(crate) fn load_toon_progress(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    mut level_of: Local<u8>,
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
        g.progress_toon = toon;
        info!("experience: character {id} is level {level} with {xp} experience");
        *level_of = 0;
    }
    if *level_of == game.player_level && game.player_xp_needed != 0 {
        return;
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    *level_of = game.player_level;
    game.player_xp_needed = missions.rewards.level_needs(i64::from(game.player_level));
}
