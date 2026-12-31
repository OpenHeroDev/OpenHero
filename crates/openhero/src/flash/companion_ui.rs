//! Companion party frame, quickbar, companion sheet, and influence HUD sync.

use std::collections::HashSet;

use bevy::prelude::*;
use flash_hud::Value;
use flash_hud::ext::alliance::{AllianceAlertEntry, AllianceContactEntry, AllianceHudState};
use flash_hud::ext::companion::{CompanionHudState, normalize_portrait_address};
use play::AbilityId;
use sim::ai::CompanionBrain;
use sim::companions::{CompanionRole, CompanionRoster};
use swtor_world::companions::{
    CompanionScaling, ContactEntry, KitRole, check_reactivation, contact_category_label,
    follower_category_label, rank_for_affection, read_contacts,
};

use super::Overlay;

/// HUD unit ID used for the active companion (`setCompanionId`).
pub(super) const COMPANION_HUD_ID: f64 = 2.0;

/// Maps SWTOR `CHARACTERROLE_*` enum values (`2=HEAL`, `3=TANK`, `4=DAMAGE`,
/// `5=DAMAGE_AND_TANK`, `6=DAMAGE_AND_HEALS`, `7=HEALS_AND_TANK`) to [`CompanionRole`].
pub(super) fn swtor_role_to_sim(role_num: u32) -> Option<CompanionRole> {
    match role_num {
        2 | 6 | 7 => Some(CompanionRole::Heal),
        3 | 5 => Some(CompanionRole::Tank),
        4 => Some(CompanionRole::Damage),
        _ => None,
    }
}

/// The companion that a role chosen in the HUD is for. The companions window
/// names a contact, and the character sheet and the companion's own frame mean
/// the companion who is there.
pub(super) fn role_target(
    command: &str,
    who: Option<&Value>,
    contacts: &[ContactEntry],
    roster: &CompanionRoster,
) -> Option<u64> {
    if command == "cmdSelectCompanionRole" {
        return contact_of(contacts, who)?.npc_spec;
    }
    match who {
        Some(Value::Number(n)) if n.is_finite() && *n > 0.0 => Some(*n as u64),
        _ => None,
    }
    .filter(|&id| roster.get(id).is_some())
    .or_else(|| roster.summoned_id())
}

/// The contact that the companions window means.
pub(super) fn contact_of<'a>(
    contacts: &'a [ContactEntry],
    who: Option<&Value>,
) -> Option<&'a ContactEntry> {
    let who = who?;
    contacts
        .iter()
        .find(|c| flash_hud::ext::alliance::is_contact(c.id, who))
}

/// Maps [`CompanionRole`] to SWTOR's `CHARACTERROLE_*` enum value.
pub(super) fn sim_role_to_swtor(role: CompanionRole) -> u8 {
    match role {
        CompanionRole::Heal => 2,
        CompanionRole::Tank => 3,
        CompanionRole::Damage => 4,
    }
}

/// How many abilities the companion's quickbar holds.
const QUICKSLOTS: usize = 4;

/// The number the HUD knows an ability by.
pub(super) fn hud_ability_id(ability: AbilityId) -> u32 {
    (ability.0 as u32).max(1)
}

/// What the companion's quickbar shows: its abilities, and whether each is on.
fn quickslots_of(cb: &CompanionBrain) -> Vec<(AbilityId, bool)> {
    cb.abilities
        .iter()
        .take(QUICKSLOTS)
        .map(|a| (*a, !cb.switched_off.contains(a)))
        .collect()
}

/// The ability in the companion's quickbar slot `slot`, counted from 1.
pub(super) fn ability_in_slot(cb: &CompanionBrain, slot: u32) -> Option<AbilityId> {
    let slot = (slot as usize).saturating_sub(1);
    cb.abilities.iter().take(QUICKSLOTS).nth(slot).copied()
}

/// The companion's ability that one of a command's arguments names.
pub(super) fn ability_in_args(cb: &CompanionBrain, args: &[Value]) -> Option<AbilityId> {
    args.iter().find_map(|arg| {
        let id = match arg {
            Value::Number(n) => *n,
            Value::String(s) => s.trim().parse().ok()?,
            _ => return None,
        };
        cb.abilities
            .iter()
            .find(|a| f64::from(hud_ability_id(**a)) == id)
            .copied()
    })
}

/// Snapshot of the last companion state sent to Flash so only changes are emitted.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompanionHudSnapshot {
    pub active: bool,
    pub summonable: bool,
    pub spec_id: u64,
    pub name: String,
    pub gender_male: bool,
    pub level: u32,
    pub role: u8,
    pub hp: i64,
    pub max_hp: i64,
    pub dead: bool,
    pub in_combat: bool,
    pub influence: i64,
    pub influence_max: i64,
    /// The abilities on its quickbar, and whether each is switched on.
    pub quickslots: Vec<(AbilityId, bool)>,
}

/// Computes `(damage_stat, damage_tip, surv_stat, surv_tip, support_stat, support_tip)`
/// from the companion's role, level, and influence rank.
pub(super) fn compute_companion_stats(
    role: CompanionRole,
    level: u32,
    rank: u32,
    scaling: &CompanionScaling,
) -> (String, String, String, String, String, String) {
    let stats = scaling.stats_for(KitRole::from(role), None, level.clamp(1, 80) as u8, rank);
    let dmg = stats.damage_pct.to_string();
    let dmg_tip = format!(
        "Damage Output: {}% (Level {}, Influence Rank {})",
        stats.damage_pct, level, rank
    );
    let surv = (stats.max_hp / 100).to_string();
    let surv_tip = format!(
        "Max Health: {} | Defense: {:.1}% | Armor: {:.1}%",
        stats.max_hp / 100,
        stats.defense_per_mille as f32 / 10.0,
        stats.armor_per_mille as f32 / 10.0
    );
    let sup = stats.healing_pct.to_string();
    let sup_tip = format!(
        "Healing Output: {}% | Presence: +{}",
        stats.healing_pct, stats.presence
    );
    (dmg, dmg_tip, surv, surv_tip, sup, sup_tip)
}

/// Synchronizes the active companion's state, stats, portrait, and quickbar with
/// `flash_hud` and emits `setCompanion*` / `onChangedCompanion*` invokes on change.
pub(super) fn sync_companion(
    o: &mut Overlay,
    game: &crate::Game,
    active: Option<&crate::companions::ActiveCompanion>,
) {
    let roster_state = game.world.companions();
    let summonable = roster_state.iter().any(|c| c.unlocked);
    let summoned = roster_state.summoned();

    let Some(state) = summoned else {
        let hud_state = CompanionHudState {
            active: false,
            summonable,
            quickbar_expanded: o.thread.companion_state().quickbar_expanded,
            ..Default::default()
        };
        o.thread.set_companion_state(hud_state);

        let was_active = o.last_companion.as_ref().is_some_and(|c| c.active);
        let was_summonable = o.last_companion.as_ref().is_some_and(|c| c.summonable);
        if o.last_companion.is_none() || was_active {
            o.thread
                .invoke_function("setCompanionActive", vec![Value::Bool(false)]);
            o.thread.invoke_function(
                "setCompanionId",
                vec![Value::Number(0.0), Value::Number(0.0)],
            );
        }
        if o.last_companion.is_none() || was_summonable != summonable {
            o.thread
                .invoke_function("setCompanionSummonable", vec![Value::Bool(summonable)]);
        }
        o.last_companion = Some(CompanionHudSnapshot {
            active: false,
            summonable,
            spec_id: 0,
            name: String::new(),
            gender_male: false,
            level: 0,
            role: 0,
            hp: 0,
            max_hp: 0,
            dead: false,
            in_combat: false,
            influence: 0,
            influence_max: 250_000,
            quickslots: Vec::new(),
        });
        return;
    };

    let comp_meta = active
        .and_then(|a| a.roster.as_ref())
        .and_then(|r| r.companions.iter().find(|c| c.spec == state.spec_id));
    let name = comp_meta
        .and_then(|c| c.display.clone())
        .unwrap_or_else(|| format!("Companion {:08x}", state.spec_id as u32));
    let gender_male = comp_meta.is_some_and(|c| c.gender_male);
    let portrait = comp_meta
        .and_then(|c| c.portrait.as_deref())
        .map(normalize_portrait_address)
        .unwrap_or_default();

    let level = u32::from(game.combat_level());
    let rank = active
        .map(|a| rank_for_affection(&a.rank_map, state.influence))
        .unwrap_or(1);
    let scaling = active
        .and_then(|a| a.scaling.as_ref())
        .cloned()
        .unwrap_or_default();
    let (
        damage_stat,
        damage_tooltip,
        survivability_stat,
        survivability_tooltip,
        support_stat,
        support_tooltip,
    ) = compute_companion_stats(state.role, level, rank, &scaling);

    let unit = active
        .and_then(|a| a.unit_id)
        .and_then(|uid| game.world.unit(uid));
    let (hp, max_hp, dead, in_combat, quickslots) = match unit {
        Some(u) => {
            let slots = u
                .companion_brain
                .as_ref()
                .map(quickslots_of)
                .unwrap_or_default();
            (
                (u.hp / 100).max(0),
                (u.max_hp / 100).max(1),
                !u.alive(),
                u.in_combat,
                slots,
            )
        }
        None => {
            let stats = scaling.stats_for(KitRole::from(state.role), None, level as u8, rank);
            let mhp = (stats.max_hp / 100).max(1);
            (mhp, mhp, false, false, Vec::new())
        }
    };

    let swtor_role = sim_role_to_swtor(state.role);
    let influence_max = 250_000i64;
    let influence_level_max = 50u32;

    let hud_state = CompanionHudState {
        active: true,
        summonable: true,
        quickbar_expanded: o.thread.companion_state().quickbar_expanded,
        spec_id: state.spec_id,
        name: name.clone(),
        gender_male,
        level,
        role: swtor_role,
        influence: state.influence,
        influence_max,
        influence_level: rank,
        influence_level_max,
        portrait,
        damage_stat,
        damage_tooltip,
        survivability_stat,
        survivability_tooltip,
        support_stat,
        support_tooltip,
        hide_helmet: false,
        can_hide_helmet: true,
        can_color_match: true,
        equip_slots: Vec::new(),
    };
    o.thread.set_companion_state(hud_state);

    let snap = CompanionHudSnapshot {
        active: true,
        summonable: true,
        spec_id: state.spec_id,
        name: name.clone(),
        gender_male,
        level,
        role: swtor_role,
        hp,
        max_hp,
        dead,
        in_combat,
        influence: state.influence,
        influence_max,
        quickslots: quickslots.clone(),
    };

    let prev = o.last_companion.as_ref();
    let changed_comp = prev.is_none_or(|p| !p.active || p.spec_id != snap.spec_id);

    if changed_comp {
        o.thread.invoke_function(
            "setCompanionId",
            vec![
                Value::Number(COMPANION_HUD_ID),
                Value::Number(state.spec_id as f64),
            ],
        );
        o.thread
            .invoke_function("setCompanionActive", vec![Value::Bool(true)]);
        o.thread
            .invoke_function("setCompanionSummonable", vec![Value::Bool(true)]);
        o.thread.invoke_function(
            "setCompanionNameWithGender",
            vec![
                Value::String(name),
                Value::Number(if gender_male { 1.0 } else { 2.0 }),
            ],
        );
    }
    if changed_comp || prev.is_some_and(|p| p.level != snap.level) {
        o.thread.invoke_function(
            "setCompanionLevel",
            vec![Value::Number(f64::from(snap.level))],
        );
    }
    if changed_comp || prev.is_some_and(|p| p.role != snap.role) {
        o.thread.invoke_function(
            "setCompanionRole",
            vec![Value::Number(f64::from(snap.role))],
        );
    }
    if changed_comp || prev.is_some_and(|p| p.max_hp != snap.max_hp) {
        o.thread.invoke(
            "onChangedCompanionMaxHealth",
            vec![
                Value::Number(COMPANION_HUD_ID),
                Value::Number(snap.max_hp as f64),
            ],
        );
    }
    if changed_comp || prev.is_some_and(|p| p.hp != snap.hp) {
        o.thread.invoke(
            "onChangedCompanionHealth",
            vec![
                Value::Number(COMPANION_HUD_ID),
                Value::Number(snap.hp as f64),
            ],
        );
    }
    if changed_comp || prev.is_some_and(|p| p.dead != snap.dead) {
        o.thread.invoke(
            "onChangedCompanionDead",
            vec![Value::Number(COMPANION_HUD_ID), Value::Bool(snap.dead)],
        );
    }
    if changed_comp || prev.is_some_and(|p| p.in_combat != snap.in_combat) {
        o.thread.invoke(
            "onChangedCompanionCombat",
            vec![Value::Number(COMPANION_HUD_ID), Value::Bool(snap.in_combat)],
        );
    }
    if changed_comp
        || prev
            .is_some_and(|p| p.influence != snap.influence || p.influence_max != snap.influence_max)
    {
        o.thread.invoke_function(
            "onChangedCompanionInfluence",
            vec![
                Value::Number(state.spec_id as f64),
                Value::Number(snap.influence as f64),
                Value::Number(snap.influence_max as f64),
            ],
        );
    }
    if changed_comp || prev.is_some_and(|p| p.quickslots != snap.quickslots) {
        for idx in 0..4usize {
            let slot_num = (idx + 1) as f64;
            if let Some(&(play_id, on)) = snap.quickslots.get(idx) {
                let ab_id = hud_ability_id(play_id);
                let def = game.world.ability(play_id);
                let ab_name = crate::armory::name_of(play_id);
                let ab_icon = crate::armory::icon_of(play_id).unwrap_or_default();
                let (cooldown, gcd, range_min, range_max, cast_time, channel_time) = match def {
                    Some(d) => (
                        d.cooldown as f64 / 1000.0,
                        if d.on_gcd { 1.5 } else { 0.0 },
                        // The HUD counts ranges in tens of metres.
                        d.min_range as f64 / 1000.0,
                        d.range as f64 / 1000.0,
                        match d.activation {
                            Some(swtor_prep::combat::Activation::Cast { ms, .. }) => {
                                ms as f64 / 1000.0
                            }
                            _ => 0.0,
                        },
                        match d.activation {
                            Some(swtor_prep::combat::Activation::Channel { ms, .. }) => {
                                ms as f64 / 1000.0
                            }
                            _ => 0.0,
                        },
                    ),
                    None => (0.0, 1.5, 0.0, 3.0, 0.0, 0.0),
                };
                o.thread.set_ability(
                    ab_id,
                    flash_hud::game::Ability {
                        icon: ab_icon,
                        name: ab_name,
                        description: String::new(),
                        level,
                        damage_type: String::new(),
                        gcd,
                        cooldown,
                        cooldown_charge: 0.0,
                        range_min,
                        range_max,
                        energy_cost: 0.0,
                        force_cost: 0.0,
                        action_point_cost: 0.0,
                        is_passive: false,
                        cast_time,
                        channel_time,
                        is_modal: false,
                        is_auto_cast: on,
                        on_equip: String::new(),
                        has_effect_proc_visuals: false,
                    },
                );
                o.thread.invoke(
                    "onChangedCompanionQuickSlot",
                    vec![
                        Value::Number(slot_num),
                        Value::Number(super::SLOT_ABILITY),
                        Value::Number(f64::from(ab_id)),
                        Value::Number(0.0),
                        Value::Bool(false),
                        Value::Number(f64::from(ab_id)),
                        Value::Number(0.0),
                        Value::Number(0.0),
                        Value::Number(0.0),
                        Value::Number(0.0),
                        Value::Number(1.0),
                        Value::Bool(false), // isQueued
                        Value::Bool(on),    // isAutoCastOn
                        Value::Number(COMPANION_HUD_ID),
                    ],
                );
            } else {
                o.thread.invoke(
                    "onChangedCompanionQuickSlot",
                    vec![Value::Number(slot_num), Value::Null],
                );
            }
        }
    }

    o.last_companion = Some(snap);
}

/// Regains each lost companion whose `cntReactivationConditionalId` holds. One
/// whose condition cannot be worked out stays lost, and the log says why once.
pub(super) fn regain_lost(world: &mut World, mut told: Local<HashSet<u64>>) {
    let Some(game) = world.get_resource::<crate::Game>() else {
        return;
    };
    let roster = game.world.companions();
    let Some(overlay) = world.get_resource::<Overlay>() else {
        return;
    };
    if !overlay.alliance_contacts.iter().any(|c| {
        c.reactivation_conditional_id.is_some()
            && c.npc_spec.is_some_and(|s| roster.can_reactivate(s))
    }) {
        return;
    }
    let (Some(install), Some(catalog)) = (
        world.get_resource::<viewer::SharedInstall>(),
        world.get_resource::<viewer::SharedCatalog>(),
    ) else {
        return;
    };
    let (install, catalog) = (install.0.clone(), catalog.0.clone());
    let contacts = overlay.alliance_contacts.clone();
    let ctx = crate::hydra_runner::EvalContext::from_world(world, Default::default());
    let mut player = crate::hydra_runner::conditions::player_context(&ctx, &install, &catalog);
    name_contacts(&mut player, &contacts, |record| {
        catalog.id_by_name(&install, record)
    });

    let mut game = world.resource_mut::<crate::Game>();
    regain(&contacts, game.world.companions_mut(), &mut told, |id| {
        swtor_world::conditions::evaluate_known_by_id(&install, &catalog, id, &player)
    });
}

/// Lists the player's companions under their contact ids too. The roster knows
/// a companion by its `npc.*` spec, and a condition by its `nco.*` contact.
fn name_contacts(
    player: &mut swtor_world::conditions::PlayerContext,
    contacts: &[ContactEntry],
    id_by_name: impl Fn(&str) -> Option<u64>,
) {
    for contact in contacts {
        let Some(spec) = contact.npc_spec else {
            continue;
        };
        let influence = player.contact_influence.get(&spec).copied();
        let unlocked = player.unlocked_contacts.contains(&spec);
        for id in [Some(contact.id), id_by_name(&contact.record)]
            .into_iter()
            .flatten()
        {
            if unlocked {
                player.unlocked_contacts.push(id);
            }
            if let Some(influence) = influence {
                player.contact_influence.insert(id, influence);
            }
        }
    }
}

fn regain(
    contacts: &[ContactEntry],
    roster: &mut CompanionRoster,
    told: &mut HashSet<u64>,
    mut holds: impl FnMut(u64) -> Result<bool, String>,
) {
    for contact in contacts {
        let regained = check_reactivation(contact, roster, |id| {
            holds(id).unwrap_or_else(|why| {
                if told.insert(id) {
                    warn!(
                        "{} stays lost: condition {id:#018x} cannot be worked out: {why}",
                        contact.name
                    );
                }
                false
            })
        });
        if regained {
            info!("{} is regained", contact.name);
        }
    }
}

/// Returns whether a contact's summon button should be disabled due to story
/// area restrictions (either the current area is a story-restricted instance or
/// the companion is currently unavailable in the story).
pub(super) fn is_contact_disabled_for_story_area(
    unlocked: bool,
    is_companion: bool,
    contact_category: i64,
    here_area_id: Option<&str>,
) -> bool {
    const UNAVAILABLE_COMPANIONS_CATEGORY: i64 = 3599878378750234;
    if here_area_id.is_some_and(crate::armory::is_story_mode_flashpoint) {
        return true;
    }
    is_companion && (!unlocked || contact_category == UNAVAILABLE_COMPANIONS_CATEGORY)
}

/// Synchronizes the Alliance / Contact list and alerts with `flash_hud`.
pub(super) fn sync_alliance(
    o: &mut Overlay,
    game: &mut crate::Game,
    active: Option<&crate::companions::ActiveCompanion>,
    install: Option<&tor_vfs::Install>,
    catalog: Option<&swtor_world::catalog::PrototypeCatalog>,
    here_area_id: Option<&str>,
) {
    if o.alliance_contacts.is_empty()
        && let (Some(inst), Some(cat)) = (install, catalog)
        && let Some(a) = active
        && let Some(r) = a.roster.as_ref()
    {
        o.alliance_contacts = read_contacts(inst, cat, &r.companions);
    }

    let rank_map = active.map(|a| a.rank_map.as_slice()).unwrap_or(&[]);
    let roster_state = game.world.companions();
    let summoned_id = roster_state.summoned_id();

    let dirty_key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        o.alliance_contacts.len().hash(&mut h);
        rank_map.len().hash(&mut h);
        here_area_id.hash(&mut h);
        summoned_id.hash(&mut h);
        for c in &o.alliance_contacts {
            c.id.hash(&mut h);
            let saved = c.npc_spec.and_then(|s| roster_state.get(s));
            let unlocked = saved.is_some_and(|s| s.unlocked);
            unlocked.hash(&mut h);
            (c.npc_spec.is_some() && c.npc_spec == summoned_id).hash(&mut h);
            saved.map_or(0, |s| s.influence).hash(&mut h);
            saved.map_or(4, |s| sim_role_to_swtor(s.role)).hash(&mut h);
            if let Some(q) = c.quest_id {
                matches!(
                    game.world.quests.progress(q),
                    Some(sim::quests::Progress::Done)
                )
                .hash(&mut h);
            }
            for al in &c.alerts {
                if let Some(q) = al.quest_id {
                    matches!(
                        game.world.quests.progress(q),
                        Some(sim::quests::Progress::Done)
                    )
                    .hash(&mut h);
                }
            }
        }
        h.finish()
    };
    if o.last_alliance_key == Some(dirty_key) {
        return;
    }

    let mut contacts_out = Vec::with_capacity(o.alliance_contacts.len());
    let mut alerts_out = Vec::new();
    let mut active_fqn = String::new();

    for c in &o.alliance_contacts {
        let saved = c.npc_spec.and_then(|s| roster_state.get(s));
        let unlocked = saved.is_some_and(|s| s.unlocked);
        let is_summoned = c.npc_spec.is_some() && c.npc_spec == summoned_id;
        if is_summoned {
            active_fqn = c.record.clone();
        }
        let influence = saved.map_or(0, |s| s.influence);
        let influence_level = rank_for_affection(rank_map, influence);
        let role = saved.map_or(4, |s| sim_role_to_swtor(s.role));
        let area_name = c.area_name.clone().unwrap_or_default();
        let map_note_label = c.map_note_id.map(|_| c.name.clone()).unwrap_or_default();
        let active_alert = c.alerts.iter().find(|al| {
            !al.quest_id.is_some_and(|q| {
                matches!(
                    game.world.quests.progress(q),
                    Some(sim::quests::Progress::Done)
                )
            })
        });
        let quest_name = active_alert
            .map(|al| al.name.clone())
            .or_else(|| {
                c.quest_id
                    .filter(|&q| {
                        !matches!(
                            game.world.quests.progress(q),
                            Some(sim::quests::Progress::Done)
                        )
                    })
                    .and_then(|_| c.quest_name.clone())
            })
            .unwrap_or_default();
        let is_companion = c.npc_spec.is_some();
        let is_disabled_for_story_area = is_contact_disabled_for_story_area(
            unlocked,
            is_companion,
            c.contact_category,
            here_area_id,
        );
        let contact_category_name = if c.contact_category_name.is_empty() {
            contact_category_label(c.contact_category)
        } else {
            c.contact_category_name.clone()
        };
        let follower_category_name = if c.follower_category_name.is_empty() {
            follower_category_label(c.follower_category)
        } else {
            c.follower_category_name.clone()
        };

        contacts_out.push(AllianceContactEntry {
            id: c.id,
            fqn: c.record.clone(),
            is_reactivated: unlocked && c.reactivation_conditional_id.is_some(),
            is_companion,
            is_able_to_be_summoned: unlocked,
            is_ability_to_summon_overridden: false,
            is_able_to_sell: unlocked,
            name: c.name.clone(),
            description: if area_name.is_empty() {
                String::new()
            } else {
                format!("Location: {area_name}")
            },
            description_blurb: contact_category_name.clone(),
            contact_category: contact_category_name.clone(),
            contact_category_order: c.contact_category as i32,
            current_status: u32::from(unlocked),
            influence,
            max_influence: c.max_influence,
            influence_level_current: influence_level,
            influence_level_max: c.max_influence_level,
            image: c.image.clone(),
            can_dump_inventory: unlocked,
            quest_name,
            is_summoned,
            is_disabled_for_story_area,
            companion_role: role,
            follower_category: follower_category_name,
            follower_category_order: c.follower_category as i32,
            can_travel: c.area_id.is_some() && c.map_note_id.is_some() && c.area_available,
            map_note_label,
            area_name,
        });

        for al in &c.alerts {
            let done = al.quest_id.is_some_and(|q| {
                matches!(
                    game.world.quests.progress(q),
                    Some(sim::quests::Progress::Done)
                )
            });
            if done {
                continue;
            }
            alerts_out.push(AllianceAlertEntry {
                id: al.id,
                contact_id: c.id,
                quest_id: al.quest_id,
                name: al.name.clone(),
                contact_name: c.name.clone(),
                contact_status: u32::from(unlocked),
                image: c.image.clone(),
                category_name: contact_category_name.clone(),
                description: al.description.clone(),
            });
        }
    }

    let next_state = AllianceHudState {
        contacts: contacts_out,
        alerts: alerts_out,
        active_contact_fqn: active_fqn,
    };
    o.last_alliance_key = Some(dirty_key);
    if o.thread.alliance_state() != next_state {
        // The movie drops every contact that these arguments leave out.
        let contacts = next_state.flat_contacts();
        o.thread.set_alliance_state(next_state);
        o.thread.invoke("onAllianceContactsUpdated", contacts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quickbar_abilities_are_found_by_slot_and_hud_id() {
        let ids = [0xaaaa_0000_0000_0011, 0xbbbb_0000_0000_0012, 13, 14, 15];
        let mut cb = CompanionBrain::new(
            sim::demo::PLAYER,
            CompanionRole::Tank,
            ids.map(AbilityId).to_vec(),
            400,
        );
        cb.switched_off = vec![AbilityId(ids[1])];

        assert_eq!(
            quickslots_of(&cb),
            [
                (AbilityId(ids[0]), true),
                (AbilityId(ids[1]), false),
                (AbilityId(13), true),
                (AbilityId(14), true),
            ]
        );
        assert_eq!(ability_in_slot(&cb, 2), Some(AbilityId(ids[1])));
        assert_eq!(ability_in_slot(&cb, 5), None, "the bar holds four");
        // The HUD holds the low half of an id, and may send other arguments.
        let args = [Value::Bool(true), Value::Number(2.0), Value::Number(18.0)];
        assert_eq!(ability_in_args(&cb, &args), Some(AbilityId(ids[1])));
        assert_eq!(
            ability_in_args(&cb, &[Value::String("17".into())]),
            Some(AbilityId(ids[0]))
        );
        assert_eq!(ability_in_args(&cb, &[Value::Number(2.0)]), None);
    }

    #[test]
    fn swtor_role_maps_to_sim_combat_role() {
        assert_eq!(swtor_role_to_sim(2), Some(CompanionRole::Heal));
        assert_eq!(swtor_role_to_sim(3), Some(CompanionRole::Tank));
        assert_eq!(swtor_role_to_sim(4), Some(CompanionRole::Damage));
        assert_eq!(swtor_role_to_sim(5), Some(CompanionRole::Tank));
        assert_eq!(swtor_role_to_sim(6), Some(CompanionRole::Heal));
        assert_eq!(swtor_role_to_sim(7), Some(CompanionRole::Heal));
        assert_eq!(swtor_role_to_sim(99), None);

        assert_eq!(sim_role_to_swtor(CompanionRole::Heal), 2);
        assert_eq!(sim_role_to_swtor(CompanionRole::Tank), 3);
        assert_eq!(sim_role_to_swtor(CompanionRole::Damage), 4);
    }

    #[test]
    fn companion_stats_scale_with_role_level_and_rank() {
        let scaling = CompanionScaling::default();
        let (dmg_dps, _, surv_dps, _, sup_dps, _) =
            compute_companion_stats(CompanionRole::Damage, 25, 1, &scaling);
        let (dmg_dps_r10, _, surv_dps_r10, _, _, _) =
            compute_companion_stats(CompanionRole::Damage, 25, 10, &scaling);
        let (_, _, surv_tank, _, _, _) =
            compute_companion_stats(CompanionRole::Tank, 25, 1, &scaling);
        let (_, _, _, _, sup_heal, _) =
            compute_companion_stats(CompanionRole::Heal, 25, 1, &scaling);

        assert!(dmg_dps_r10.parse::<i64>().unwrap() > dmg_dps.parse::<i64>().unwrap());
        assert!(surv_dps_r10.parse::<i64>().unwrap() > surv_dps.parse::<i64>().unwrap());
        assert!(surv_tank.parse::<i64>().unwrap() > surv_dps.parse::<i64>().unwrap());
        assert!(sup_heal.parse::<i64>().unwrap() > sup_dps.parse::<i64>().unwrap());
    }

    const SPEC: u64 = 0xe000_1111;
    const CONTACT: u64 = 0xe000_2222;
    const CONDITION: u64 = 0xe000_3333;

    fn contact() -> ContactEntry {
        ContactEntry {
            id: 41,
            record: "nco.test".into(),
            npc_spec: Some(SPEC),
            name: "Test".into(),
            image: String::new(),
            contact_category: 0,
            contact_category_name: "Companions".into(),
            follower_category: 0,
            follower_category_name: "Followers".into(),
            max_influence: 250_000,
            max_influence_level: 50,
            reactivation_conditional_id: Some(CONDITION),
            map_note_condition_id: None,
            area_id: None,
            area_name: None,
            area_available: false,
            map_note_id: None,
            quest_id: None,
            quest_name: None,
            alerts: Vec::new(),
        }
    }

    #[test]
    fn story_area_availability_follows_swtor_rules() {
        // Normal area + unlocked companion -> available.
        assert!(!is_contact_disabled_for_story_area(
            true,
            true,
            3599878378750243,
            Some("4611686019869492753")
        ));
        // Locked / unavailable companion -> disabled.
        assert!(is_contact_disabled_for_story_area(
            false,
            true,
            3599878378750243,
            Some("4611686019869492753")
        ));
        assert!(is_contact_disabled_for_story_area(
            true,
            true,
            3599878378750234,
            Some("4611686019869492753")
        ));
        // Story-mode flashpoint (The Esseles) -> disabled even when unlocked.
        assert!(is_contact_disabled_for_story_area(
            true,
            true,
            3599878378750243,
            Some("4611686033507370314")
        ));
    }

    #[test]
    fn a_lost_companion_returns_only_when_its_condition_holds() {
        let mut roster = CompanionRoster::default();
        roster.grant(SPEC);
        roster.set_influence(SPEC, 5_000);
        roster.set_unlocked(SPEC, false);
        let mut told = HashSet::new();
        let contacts = [contact()];

        regain(&contacts, &mut roster, &mut told, |_| Ok(false));
        assert!(!roster.is_unlocked(SPEC), "the condition is not met");
        assert!(told.is_empty());

        regain(&contacts, &mut roster, &mut told, |_| Err("no".into()));
        assert!(!roster.is_unlocked(SPEC), "the condition is unknown");
        assert!(told.contains(&CONDITION), "and the log says so");

        regain(&contacts, &mut roster, &mut told, |id| Ok(id == CONDITION));
        assert!(roster.is_unlocked(SPEC));
        assert_eq!(roster.get(SPEC).unwrap().influence, 5_000);
    }

    #[test]
    fn the_companions_window_sets_the_role_of_the_chosen_contact() {
        const OTHER: u64 = 0xe000_0195_d006_fb9e;
        let mut roster = CompanionRoster::default();
        roster.grant(SPEC);
        roster.grant(OTHER);
        roster.summon(OTHER);
        let mut chosen = contact();
        chosen.id = 0xe000_0021_4052_bddf;
        let who = Value::Number(chosen.id as f64);
        let contacts = [chosen];
        let target = |command, who| role_target(command, Some(who), &contacts, &roster);
        assert_eq!(target("cmdSelectCompanionRole", &who), Some(SPEC));
        // An unknown contact changes nobody.
        let nobody = Value::Number(7.0);
        assert_eq!(target("cmdSelectCompanionRole", &nobody), None);
        // The character sheet means the companion who is there.
        let here = Value::Number(0.0);
        assert_eq!(target("cmdSetCompanionRole", &here), Some(OTHER));
    }

    #[test]
    fn conditions_find_companions_by_their_contact_ids() {
        let mut player = swtor_world::conditions::PlayerContext::default();
        let find = |name: &str| (name == "nco.test").then_some(CONTACT);
        player.contact_influence.insert(SPEC, 900);
        name_contacts(&mut player, &[contact()], find);
        assert!(!player.has_contact(CONTACT), "a lost companion is not had");
        assert_eq!(player.contact_influence(CONTACT), 900);

        player.unlocked_contacts.push(SPEC);
        name_contacts(&mut player, &[contact()], find);
        assert!(player.has_contact(CONTACT));
        assert!(player.has_contact(41));
    }
}
