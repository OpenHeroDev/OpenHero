//! SWTOR's own effect for taking cover: the slide's sound and the dust it
//! raises.
//!
//! The game's ability for taking cover plays one appearance script. OpenHero's
//! simulation has no such ability, because a character takes cover by an order
//! of its own, so no use of an ability starts the script. The simulation's
//! `CoverChanged` event starts it here instead, by the same script runner that
//! plays every ability's effects.

use std::sync::Arc;

use bevy::prelude::*;
use play::{AbilityId, EntityId};
use swtor_combat_data::appearance_script::{ScriptPlan, Start, weapon_slots};
use swtor_combat_data::fx::{AppearanceHold, AttachTarget};
use swtor_world::catalog::PrototypeCatalog;
use viewer::{Game, PLAYER, SharedCatalog, SharedInstall};
use viewer_bodies::fx::{
    ActionFxQueue, ActionFxTrigger, FxCue, FxCues, HitPart, ability_scripts, set_ability_scripts,
};

/// The ability whose use the game shows with [`TAKE_COVER_SCRIPT`].
const TAKE_COVER: &str = "abl.state.take_cover";

/// The appearance script of taking cover. The ability has other scripts, but
/// they belong to talents and play only when a talent's effect goes off.
const TAKE_COVER_SCRIPT: &str = "epp.state.take_cover";

fn take_cover_id() -> AbilityId {
    play::rotation::ability(TAKE_COVER)
}

/// Reads the script and resolves its effects. The script plays no animation
/// and launches nothing, so each effect is resolved on its caster.
fn take_cover_plan(install: &tor_vfs::Install, catalog: &PrototypeCatalog) -> Option<ScriptPlan> {
    use fmt_swtor::gom::epp::{Who, read};
    let record = catalog.fields_by_name(install, TAKE_COVER_SCRIPT).ok()?;
    let script = read(&record.fields);
    let side = |who: Who| match who {
        Who::Caster => AttachTarget::Caster,
        Who::Target => AttachTarget::Target,
    };
    let effects: Vec<_> = script
        .effects
        .iter()
        .map(|fx| {
            let mut resolved = if swtor_world::sfx::is_sound_dummy(&fx.fx) {
                swtor_combat_data::fx::resolve_sound_dummy(install, &fx.fx, false, &fx.params)
            } else {
                swtor_combat_data::fx::resolve_with_params(install, &fx.fx, false, &fx.params)
            }?;
            resolved.is_looping = fx.is_looping;
            resolved.appearance_script = TAKE_COVER_SCRIPT.to_string();
            resolved.appearance_hold = AppearanceHold {
                known: true,
                ..Default::default()
            };
            resolved.implicit_bindings = fx.implicit_bindings.clone();
            resolved.apply_bone_overrides(fx.caster_bone.as_deref(), fx.target_bone.as_deref());
            resolved.caster_override = fx.fx_caster.map(side);
            resolved.target_override = fx.fx_target.map(side);
            Some(Arc::new(resolved))
        })
        .collect();
    if effects.iter().all(Option::is_none) {
        return None;
    }
    Some(ScriptPlan {
        name: TAKE_COVER_SCRIPT.to_string(),
        start: Start::Use,
        effects,
        voices: vec![None; script.voice_cues.len()],
        weapons: vec![None; script.weapon_events.len()],
        caster_weapons: weapon_slots("Rifle"),
        gate: None,
        action_clips: vec![Vec::new(); script.actions.len()],
        script,
    })
}

/// Takes the characters who took cover out of the queue, in order. Moving from
/// one spot to another counts again, because the character slides again.
fn take_entries(queue: &mut ActionFxQueue) -> Vec<EntityId> {
    let mut entered = Vec::new();
    queue.0.retain(|trigger| match trigger {
        ActionFxTrigger::TakeCover { who } => {
            entered.push(*who);
            false
        }
        _ => true,
    });
    entered
}

/// Starts the taking-cover script on each character who took cover this frame.
/// Only Snipers and Gunslingers have the ability in the game, so a character of
/// another class who crouches raises no dust. The script is read once, when the
/// player first has such a class.
pub fn cue_cover_effects(
    mut queue: ResMut<ActionFxQueue>,
    mut cues: ResMut<FxCues>,
    game: Option<Res<Game>>,
    install: Option<Res<SharedInstall>>,
    catalog: Option<Res<SharedCatalog>>,
    mut read: Local<bool>,
) {
    let Some(game) = game else {
        return;
    };
    let takes_cover = |who: EntityId| game.world.unit(who).is_some_and(|u| u.can_take_cover);
    let entered = take_entries(&mut queue);
    if !*read
        && (takes_cover(PLAYER) || entered.iter().any(|who| takes_cover(*who)))
        && let (Some(install), Some(catalog)) = (install, catalog)
    {
        *read = true;
        if ability_scripts(take_cover_id()).is_empty() {
            match take_cover_plan(&install.0, &catalog.0) {
                Some(plan) => set_ability_scripts(take_cover_id(), vec![plan]),
                None => warn!("cover: the game's effect for taking cover could not be read"),
            }
        }
    }
    for who in entered.into_iter().filter(|who| takes_cover(*who)) {
        cues.0.push(FxCue {
            caster: who,
            target: None,
            ability: take_cover_id(),
            on_hit: false,
            ground_pos: None,
            result: None,
            part: HitPart::Whole,
            blow: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use viewer_bodies::fx::push_action_fx_events;

    #[test]
    fn each_entry_is_taken_once_and_needs_no_rule() {
        let events = [
            sim::Event::CoverChanged {
                who: EntityId(1),
                in_cover: true,
            },
            // The second character rolls from one spot to another.
            sim::Event::CoverChanged {
                who: EntityId(2),
                in_cover: false,
            },
            sim::Event::CoverChanged {
                who: EntityId(2),
                in_cover: true,
            },
        ];
        let mut queue = ActionFxQueue::default();
        push_action_fx_events(&events, sim::Rules::default(), &mut queue);
        queue
            .0
            .push(ActionFxTrigger::BreakFreeBurst { who: EntityId(3) });
        assert_eq!(take_entries(&mut queue), [EntityId(1), EntityId(2)]);
        assert_eq!(queue.0.len(), 1, "the other effects stay queued");
        assert!(take_entries(&mut queue).is_empty());
    }

    /// Reads the real script, so it does nothing on a machine without the
    /// game.
    #[test]
    fn the_games_script_brings_the_dust_and_the_slide() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping the live cover script: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let catalog = PrototypeCatalog::with_abilities(&install);
        let plan = take_cover_plan(&install, &catalog).expect("the script of taking cover");
        assert!(
            plan.script
                .effects
                .iter()
                .any(|fx| fx.fx.ends_with("sm_take_cover_dust_01"))
        );
        let slide = "Play_ability_smuggler_takecover_slide";
        assert!(plan.effects.iter().flatten().any(|fx| {
            fx.sounds
                .iter()
                .any(|s| s.audio_start_event.eq_ignore_ascii_case(slide))
        }));
    }
}
