//! What an enemy's record says beside its fight: whether it gives
//! experience, the codex entry it carries, and what it does in the world.
//! Each record is read when its first enemy is armed, and kept by name for
//! the systems that see only a defeated enemy's record.

use super::*;
use fmt_swtor::gom::npc_extra::NpcExtra;
use fmt_swtor::math::V3;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use swtor_world::catalog::PrototypeSource;

/// The ability package that marks an enemy without experience. That it does
/// the same as the record's own flag is inferred from its name.
const NO_XP_PACKAGE: &str = "apn.extra.utility.no_xp";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoeExtra {
    pub npc: Arc<NpcExtra>,
    /// Defeating it gives no experience.
    pub no_experience: bool,
    /// The codex entry it carries, by its record's name (`cdx.…`).
    pub codex: Option<String>,
}

static FOE_EXTRAS: Mutex<Option<HashMap<String, Arc<FoeExtra>>>> = Mutex::new(None);

/// What the record of an enemy armed this session says. `None` when no enemy
/// was armed with it.
pub fn foe_extra(record: &str) -> Option<Arc<FoeExtra>> {
    FOE_EXTRAS.lock().ok()?.as_ref()?.get(record).cloned()
}

/// Keeps what `record` says for [`foe_extra`].
pub fn remember_foe_extra(record: &str, extra: FoeExtra) -> Arc<FoeExtra> {
    let extra = Arc::new(extra);
    if let Ok(mut known) = FOE_EXTRAS.lock() {
        known
            .get_or_insert_default()
            .insert(record.to_string(), extra.clone());
    }
    extra
}

/// Reads `record` for [`foe_extra`], once.
pub(super) fn read_foe_extra(
    source: &swtor_world::catalog::InstallSource,
    record: &str,
) -> Arc<FoeExtra> {
    if let Some(known) = foe_extra(record) {
        return known;
    }
    let npc = source
        .catalog
        .npc_extra(source.install, record)
        .unwrap_or_default();
    let extra = FoeExtra::new(npc, |id| source.catalog.name_by_id(source.install, id));
    remember_foe_extra(record, extra)
}

impl FoeExtra {
    fn new(npc: Arc<NpcExtra>, name_of: impl Fn(u64) -> Option<String>) -> Self {
        let no_xp_package = |id: &u64| name_of(*id).is_some_and(|name| name == NO_XP_PACKAGE);
        Self {
            no_experience: npc.xp_disabled || npc.ability_packages.iter().any(no_xp_package),
            codex: npc.codex.and_then(&name_of),
            npc,
        }
    }
}

/// Adds the ability an enemy uses when its fight ends to what it can use,
/// off its bar, and answers which one it is.
pub(super) fn add_combat_end_ability(
    extra: &FoeExtra,
    source: &swtor_world::catalog::InstallSource,
    tables: &swtor_combat_data::combat::Tables,
    keys: &swtor_combat_data::combat::Keys,
    fight: &mut swtor_combat_data::arsenal::NpcFight,
) -> Option<AbilityId> {
    use swtor_combat_data::combat::{Attacker, Caster, definition_from_record};
    let (name, fields) = source
        .fields_and_name_by_id(extra.npc.combat_end_ability?)
        .ok()
        .filter(|(name, _)| name.starts_with("abl."))?;
    let ability =
        swtor_combat_data::abilities::Ability::from_record(&name, &fields).with_effects(source);
    let id = ability.id;
    if fight.kit.abilities.iter().any(|(def, _)| def.id == id) {
        return Some(id);
    }
    let caster = Caster {
        off_hand: None,
        attacker: Attacker::Toughness(fight.toughness),
        level: fight.level,
        bonus_damage: 0.0,
        weapon: None,
    };
    let mut def = match definition_from_record(&ability, tables, keys, caster) {
        Ok(def) if def.damage == 0 => def,
        // It is used on the enemy itself, so it must not strike.
        Ok(_) => {
            fight.kit.problems.push(format!("{name}: strikes its user"));
            return None;
        }
        Err(error) => {
            fight.kit.problems.push(format!("{name}: {error}"));
            return None;
        }
    };
    def.cost = 0; // An enemy has no resource to pay with.
    hold_state(&mut def);
    if let Some(r) = &ability.name_ref {
        fight.kit.name_refs.push((id, r.clone()));
    }
    fight.kit.abilities.push((def, name));
    Some(id)
}

/// Gives an ability whose effect only shows a pose a hidden effect that
/// holds. The pose's scripts start when an effect lands and end when it is
/// taken off, and such a record leaves no effect of its own.
fn hold_state(def: &mut sim::AbilityDef) {
    if def.auras.is_empty() {
        let mut aura = sim::aura::AuraDef::new(def.id, sim::aura::PERMANENT);
        aura.hidden = true;
        def.auras.push(sim::aura::AuraUse {
            aura,
            on_self: true,
            whom: None,
        });
    }
}

/// The motion an enemy starts with at `feet`. The first step lets one down
/// to the floor, except one whose record keeps the height it was placed at.
pub(super) fn first_motion(extra: &FoeExtra, feet: V3) -> viewer::collision::Motion {
    viewer::collision::Motion {
        feet,
        grounded: extra.npc.ignores_grounding,
        ..Default::default()
    }
}

/// The spawners of NPCs the player greeted that neither talk nor trade.
static GREETED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Notes that the player interacted with the NPC they picked, when it is in
/// reach. A profession trainer has no conversation, so nothing else tells.
pub fn greet_picked_npc(g: &Game) {
    let (Some(npc), Some(me)) = (
        g.picked_npc.and_then(|i| g.npcs.get(i)),
        g.world.unit(PLAYER),
    ) else {
        return;
    };
    let reach = viewer::tune::Talk::current().interact_reach;
    let away = to_bevy(npc.stands_at()).distance(to_bevy(me.position));
    if !npc.phased_out
        && away <= reach
        && let Ok(mut greeted) = GREETED.lock()
    {
        greeted.push(npc.record.clone());
    }
}

/// Takes the spawners noted since the last call.
pub fn take_greeted_npcs() -> Vec<String> {
    GREETED
        .lock()
        .map(|mut greeted| std::mem::take(&mut *greeted))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(id: u64) -> Option<String> {
        match id {
            1 => Some(NO_XP_PACKAGE.into()),
            2 => Some("apn.extra.utility.no_xp_pvp".into()),
            3 => Some("cdx.species.killik".into()),
            _ => None,
        }
    }

    fn extra(npc: NpcExtra) -> FoeExtra {
        FoeExtra::new(Arc::new(npc), names)
    }

    #[test]
    fn the_flag_or_the_package_takes_the_experience_away() {
        let with = |xp_disabled, packages: &[u64]| {
            extra(NpcExtra {
                xp_disabled,
                ability_packages: packages.to_vec(),
                ..Default::default()
            })
            .no_experience
        };
        assert!(with(true, &[]));
        assert!(with(false, &[9, 1]));
        assert!(!with(false, &[2, 9]));
        assert!(!with(false, &[]));
    }

    #[test]
    fn a_codex_entry_is_kept_by_name() {
        let with = |codex| {
            extra(NpcExtra {
                codex,
                ..Default::default()
            })
            .codex
        };
        assert_eq!(with(Some(3)).as_deref(), Some("cdx.species.killik"));
        assert_eq!(with(Some(99)), None);
        assert_eq!(with(None), None);
    }

    #[test]
    fn a_pose_holds_as_a_hidden_effect() {
        let mut def = sim::AbilityDef::instant(ability("abl.test.surrender"), 0, 0);
        hold_state(&mut def);
        hold_state(&mut def);
        assert_eq!(def.auras.len(), 1);
        let held = &def.auras[0];
        assert!(held.on_self && held.aura.hidden && held.aura.permanent());
        assert_eq!(held.aura.from, def.id);
    }

    #[test]
    fn a_turret_that_ignores_the_ground_starts_at_rest() {
        let turret = extra(NpcExtra {
            ignores_grounding: true,
            ..Default::default()
        });
        let post = V3::new(1.0, 9.0, 2.0);
        assert!(first_motion(&turret, post).grounded);
        assert!(!first_motion(&FoeExtra::default(), post).grounded);
    }
}
