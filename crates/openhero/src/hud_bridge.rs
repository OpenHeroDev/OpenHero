//! Flash HUD feed, Bevy HUD model, combat state, and cursor management.

use super::*;

pub(crate) enum State {
    Normal,
    Staggered,
    /// Winding up a blow that blocking turns into a stagger.
    WindingUp,
    /// Casting something unblockable that an interrupt stops.
    ForceCast,
    Blocking,
}

pub(crate) fn state(w: &World, u: &sim::Unit) -> State {
    if u.staggered(w.now) {
        return State::Staggered;
    }
    if u.blocking {
        return State::Blocking;
    }
    let casting = u
        .caster
        .activating
        .and_then(|a| w.abilities.get(a.ability as usize));
    match casting {
        Some(d) if d.defence == Defence::Staggers => State::WindingUp,
        Some(d) if d.interruptible => State::ForceCast,
        _ => State::Normal,
    }
}

/// The abilities a proc of the player's kit can light on the bar
/// (`getsAbilityHasEffectProcVisuals`).
pub(crate) static PROC_ABILITIES: std::sync::Mutex<Vec<AbilityId>> =
    std::sync::Mutex::new(Vec::new());

/// The player's interrupt, which the danger warning names.
pub(crate) static PLAYER_INTERRUPT: std::sync::Mutex<Option<AbilityId>> =
    std::sync::Mutex::new(None);

/// Enemies about to land something on the player, and the answer to each.
pub(crate) fn threats(w: &World) -> Vec<String> {
    // Only a melee character can block, and only while that rule is on.
    let can_block = w.rules.block && w.unit(PLAYER).is_some_and(|me| !me.ranged_style);
    w.units
        .iter()
        .filter(|u| u.alive() && u.hostile && u.target == Some(PLAYER))
        .filter_map(|u| {
            let a = u.caster.activating?;
            let d = w.abilities.get(a.ability as usize)?;
            let answer = match (can_block, d.defence) {
                (_, _) if d.interruptible => {
                    let kick = PLAYER_INTERRUPT
                        .lock()
                        .ok()
                        .and_then(|i| *i)
                        .map_or_else(|| "the interrupt".to_string(), name_of);
                    format!("INTERRUPT ({kick}) or get away")
                }
                (true, Defence::Staggers) => "BLOCK to stagger it".into(),
                (true, Defence::Blockable) => "block".into(),
                _ => "get out of reach".into(),
            };
            Some(format!(
                "!! #{} {} {}%  -> {answer}",
                u.id.0,
                name_of(d.id),
                u.caster.bar(w.now).unwrap_or(0) / 10
            ))
        })
        .collect()
}

/// Base ID for non-combat area NPCs (`game.npcs`) in Flash HUD unit frames
/// and 3D nameplates, kept distinct from simulation `EntityId`s.
pub(crate) const NPC_TARGET_ID_BASE: u64 = 0x4000_0000;

/// How far `other` is from `me` for an ability's range, in metres: between the
/// edges of the two bodies ([`sim::Unit::gap_cm`]).
fn range_m(me: &sim::Unit, other: &sim::Unit) -> f64 {
    f64::from(me.gap_cm(other)) / 100.0
}

fn percent(value: i64, max: i64) -> u32 {
    if max <= 0 {
        return 0;
    }
    ((value as f32 / max as f32) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u32
}

pub(crate) fn short_name(name: &str) -> String {
    name.strip_prefix("demo.")
        .or_else(|| name.strip_prefix("foe."))
        .unwrap_or(name)
        .to_string()
}

/// `cbtToughness_none`, `_player` and `_companion`, as the HUD's
/// `HSLEnums` number them.
const TOUGHNESS_NONE: f64 = 1.0;
const TOUGHNESS_PLAYER: f64 = 7.0;
const TOUGHNESS_COMPANION: f64 = 8.0;

/// A Trooper's energy cells show as 12 whole cells; the other pools show
/// their whole points.
fn resource_shown_for_style(u: &sim::Unit, resource_style: f64) -> f64 {
    if (flash_hud::hsl_enums::ENERGY_STYLE_AMMO_PLASMA
        ..=flash_hud::hsl_enums::ENERGY_STYLE_AMMO_NORMAL)
        .contains(&resource_style)
    {
        u.resource.current as f64 * 12.0 / 10_000.0
    } else {
        (u.resource.current as f64 / 100.0).round()
    }
}

fn resource_max_shown_for_style(u: &sim::Unit, resource_style: f64) -> f64 {
    if (flash_hud::hsl_enums::ENERGY_STYLE_AMMO_PLASMA
        ..=flash_hud::hsl_enums::ENERGY_STYLE_AMMO_NORMAL)
        .contains(&resource_style)
    {
        u.resource.max as f64 * 12.0 / 10_000.0
    } else {
        (u.resource.max as f64 / 100.0).round()
    }
}

/// Maps a unit's resource pool to its verified Scaleform `ENERGY_STYLE_*` code.
///
/// For the player, uses the combat style's exact `Resource::energy_style_for`.
/// For NPCs and other units, derives the bar style from the pool's shape
/// (inverted heat pool, large Force pool, small Focus/Rage pool, or standard
/// Energy pool) instead of hardcoding Focus (`2.0`).
#[cfg(feature = "flash_hud")]
pub(crate) fn resource_style_for_unit(
    u: &sim::Unit,
    player_resource: swtor_world::arsenal::Resource,
    discipline: &str,
) -> f64 {
    if u.id == PLAYER {
        return player_resource.energy_style_for(discipline);
    }
    if u.resource.inverted {
        flash_hud::hsl_enums::ENERGY_STYLE_HEAT
    } else if u.resource.max >= 30_000 {
        flash_hud::hsl_enums::ENERGY_STYLE_FORCE
    } else if u.resource.max > 0 && u.resource.max <= 1_200 {
        if u.hostile {
            flash_hud::hsl_enums::ENERGY_STYLE_RAGE
        } else {
            flash_hud::hsl_enums::ENERGY_STYLE_FOCUS
        }
    } else {
        flash_hud::hsl_enums::ENERGY_STYLE_ENERGY
    }
}

/// Computes `(ENERGY_REGEN_*, rate_per_second)` for a unit's resource pool,
/// matching `swtor_prep::combat::Pool::rate` and scaling by effective alacrity.
#[cfg(feature = "flash_hud")]
pub(crate) fn resource_regen_telemetry(pool: &swtor_prep::combat::Pool, pace: u32) -> (f64, f64) {
    use flash_hud::hsl_enums::{
        ENERGY_REGEN_FAST, ENERGY_REGEN_INVALID, ENERGY_REGEN_MODERATE, ENERGY_REGEN_SLOW,
        ENERGY_REGEN_VERY_SLOW,
    };
    let raw_rate = pool.rate();
    let scaled_rate = (raw_rate.abs() as f64 / 100.0) * (f64::from(pace.max(1)) / 100.0);
    let has_tiers = pool.steps[0].0 != i64::MAX;
    if !has_tiers || pool.max <= 0 {
        return (ENERGY_REGEN_INVALID, scaled_rate);
    }
    let matched_step = pool.steps.iter().position(|&(pct, _)| {
        pool.max
            .checked_mul(pct)
            .is_some_and(|line| pool.current * 100 >= line)
    });
    let tier = if pool.inverted {
        // Heat cools fastest when cool (no high-heat step matched) and slowest
        // when overheated (step 0 matched).
        match matched_step {
            Some(0) => ENERGY_REGEN_VERY_SLOW,
            Some(1) => ENERGY_REGEN_SLOW,
            Some(2) => ENERGY_REGEN_MODERATE,
            _ => ENERGY_REGEN_FAST,
        }
    } else {
        // Energy and Cells regenerate fastest when fullest (step 0 matched).
        match matched_step {
            Some(0) => ENERGY_REGEN_FAST,
            Some(1) => ENERGY_REGEN_MODERATE,
            Some(2) => ENERGY_REGEN_SLOW,
            _ => ENERGY_REGEN_VERY_SLOW,
        }
    };
    (tier, scaled_rate)
}

/// Whether an advanced class uses SWTOR's cover quickbar. It takes the
/// advanced class's key (`Gameplay::advanced_key`), such as `sniper`, and not
/// the key of the class it belongs to, such as `agent`.
#[cfg(feature = "flash_hud")]
pub(crate) fn is_cover_class(advanced_key: &str) -> bool {
    matches!(advanced_key, "gunslinger" | "sniper")
}

/// Subtitle line for a combat NPC target based on its toughness rank and role.
pub(crate) fn npc_class_label(u: &sim::Unit, toughness: Option<i64>) -> String {
    if !u.hostile {
        return if u.master == Some(PLAYER) {
            "Companion".into()
        } else {
            "Ally".into()
        };
    }
    match toughness.unwrap_or(3) {
        1 => String::new(),
        2 => "Weak".into(),
        3 => "Standard".into(),
        4 => "Strong".into(),
        5 => "Elite".into(),
        6 => "Champion".into(),
        _ => "Boss".into(),
    }
}

/// Subtitle line for a non-combat area NPC (vendor, trainer, or contact).
pub(crate) fn area_npc_class_label(npc: &viewer::Npc) -> String {
    if !npc.vendor_packages.is_empty() {
        return if npc.vendor_repair {
            "Vendor (Repair)".into()
        } else {
            "Vendor".into()
        };
    }
    if npc.name.to_ascii_lowercase().contains("trainer")
        || npc.record.to_ascii_lowercase().contains("trainer")
    {
        return "Trainer".into();
    }
    if npc.conversation.is_some() {
        return "Contact".into();
    }
    String::new()
}

/// Returns `(current, max)` for the unit's active secondary stack pool, if any.
fn active_secondary_stacks(u: &sim::Unit) -> (u32, u32) {
    for kind in sim::StackKind::ALL {
        let pool = u.stacks[kind.index()];
        if pool.max > 0 {
            return (pool.count, pool.max);
        }
    }
    (0, 0)
}

/// Label and icon for a secondary stack pool shown on the HUD buff tray.
fn secondary_stack_meta(kind: sim::StackKind) -> (u32, &'static str, &'static str) {
    match kind {
        sim::StackKind::Centering => (0x7000_0101, "Centering / Fury", "centering"),
        sim::StackKind::UpperHand => (0x7000_0102, "Upper Hand / Tactical Advantage", "upperhand"),
        sim::StackKind::Supercharge => (0x7000_0103, "Supercharge", "superchargedcells"),
        sim::StackKind::EnergyLode => (0x7000_0104, "Energy Lode", "energylode"),
    }
}

/// The number an aura's tray slot is given: its record, its caster and its
/// wearer, so two players' copies of one debuff are told apart, and a
/// right-click (`cmdRemoveEffect`) finds it again.
pub(crate) fn aura_slot_id(aura: AbilityId, source: EntityId, wearer: EntityId) -> u32 {
    (aura.0 as u32).max(1) ^ source.0.wrapping_mul(40_503) ^ wearer.0.wrapping_mul(2_654_435_761)
}

/// Maps a simulation ability refusal reason to SWTOR's standard player-facing
/// center-screen error banner text.
pub(crate) fn refusal_message(
    why: Refusal,
    resource: swtor_world::arsenal::Resource,
) -> &'static str {
    match why {
        Refusal::Cost => match resource {
            swtor_world::arsenal::Resource::Force { .. } => "Not enough Force",
            swtor_world::arsenal::Resource::Focus => "Not enough Focus",
            swtor_world::arsenal::Resource::Rage => "Not enough Rage",
            swtor_world::arsenal::Resource::Heat => "Too much Heat",
            swtor_world::arsenal::Resource::Cells => "Not enough Energy Cells",
            swtor_world::arsenal::Resource::Energy => "Not enough Energy",
        },
        Refusal::OutOfRange => "Out of range",
        Refusal::TooClose => "Target is too close",
        Refusal::NoLineOfSight => "Target not in line of sight",
        Refusal::OutOfArc => "Cannot see target",
        Refusal::Cooling | Refusal::Locked => "Not ready yet",
        Refusal::Gcd | Refusal::Busy => "Ability is not ready yet",
        Refusal::NoTarget | Refusal::InvalidTarget => "Invalid target",
        Refusal::TargetInCover => "Target is in cover",
        Refusal::InCombat => "Cannot use while in combat",
        Refusal::Stacks => "Not enough charges",
        Refusal::Staggered => "Cannot use while staggered",
        Refusal::Blocking => "Cannot use while blocking",
        Refusal::Silenced => "Cannot use while silenced",
        Refusal::NotGrounded => "Cannot use while airborne",
        Refusal::CombatLockout => "Already used once this combat",
        Refusal::Dead => "Cannot use while defeated",
        Refusal::UnknownAbility => "Ability unavailable",
    }
}

/// The player and the target, as SWTOR's own HUD shows them.
#[cfg(feature = "flash_hud")]
pub(crate) fn flash_feed(g: &Game) -> flash::Feed {
    let w = &g.world;
    let Some(me) = w.unit(PLAYER) else {
        return flash::Feed::default();
    };
    let loadouts = &input::options::LOADOUTS;
    let loadout_key = loadouts[g.menu.gameplay.loadout.min(loadouts.len() - 1)].0;
    let discipline = g.menu.gameplay.discipline_key();
    let player_resource = kit_of(loadout_key, discipline).resource;
    let unit = |u: &sim::Unit, distance: Option<f64>| {
        let mut effects = Vec::new();
        for b in w
            .buffs
            .running
            .iter()
            .filter(|b| b.target == u.id.0 && b.ends > w.now)
        {
            if let Some(a) = w.abilities.get(b.ability as usize) {
                let positive =
                    !a.slow.is_some() && !u.hostile || (b.source == u.id.0 && a.slow.is_none());
                let length = a.slow.map(|(_, ms)| ms).unwrap_or(10_000) as i64;
                let text = crate::armory::effect_text(a.id);
                effects.push(flash::EffectSlot {
                    id: (a.id.0 as u32).max(1) ^ (u.id.0.wrapping_mul(2654435761)),
                    name: text.name,
                    description: text.description,
                    icon: text.icon,
                    positive,
                    quantity: if b.stacks > 1 { b.stacks } else { 0 },
                    ends: b.ends as i64,
                    length,
                    caster_is_player: b.source == PLAYER.0,
                });
            }
        }
        // The buffs and debuffs from the game's own effect records, with
        // their names, icons, stacks and time left.
        let aura_stun = w.auras_on(u.id).any(|a| a.def.stun);
        // Passives (held for good) stay off the trays, as SWTOR's do.
        for a in w
            .auras_on(u.id)
            .filter(|a| !a.def.hidden && !a.def.permanent())
        {
            let mut text = crate::armory::effect_text(a.def.id);
            // Out of the guardian's reach, Guard shows the game's own
            // out-of-range icon and description (`guard_desat`).
            if let Some(alt) = a.def.out_of_range
                && a.def.redirect.is_some_and(|r| !w.aura_in_range(a, r.range))
            {
                let alt = crate::armory::effect_text(alt);
                text.icon = alt.icon;
                text.description = alt.description;
            }
            effects.push(flash::EffectSlot {
                id: aura_slot_id(a.def.id, a.source, u.id),
                name: text.name,
                description: text.description,
                icon: text.icon,
                positive: a.def.positive,
                quantity: a.quantity(),
                ends: a.ends as i64,
                length: a.def.duration as i64,
                caster_is_player: a.source == PLAYER,
            });
        }
        if u.stunned_until > w.now && !aura_stun {
            effects.push(flash::EffectSlot {
                id: 0x7000_0002 ^ u.id.0,
                name: "Stunned".into(),
                description: "Incapacitated and unable to act.".into(),
                icon: "forcestasis".into(),
                positive: false,
                quantity: 0,
                ends: u.stunned_until as i64,
                length: 4000,
                caster_is_player: u.id != PLAYER,
            });
        }
        if u.staggered_until > w.now {
            effects.push(flash::EffectSlot {
                id: 0x7000_0003 ^ u.id.0,
                name: "Staggered".into(),
                description: "Off balance and unable to act briefly.".into(),
                icon: "forcepush".into(),
                positive: false,
                quantity: 0,
                ends: u.staggered_until as i64,
                length: 1200,
                caster_is_player: u.id != PLAYER,
            });
        }
        if u.knocked_down_until > w.now {
            effects.push(flash::EffectSlot {
                id: 0x7000_0004 ^ u.id.0,
                name: "Knocked Down".into(),
                description: "Knocked down and unable to act.".into(),
                icon: "forcepush".into(),
                positive: false,
                quantity: 0,
                ends: u.knocked_down_until as i64,
                length: 2000,
                caster_is_player: u.id != PLAYER,
            });
        }
        if w.rules.off_balance && u.off_balance_until > w.now {
            effects.push(flash::EffectSlot {
                id: 0x7000_0005 ^ u.id.0,
                name: "Off-Balance".into(),
                description: "A full heavy attack deals 40% more damage to this enemy, knocks it down and restores twice as much of the attacker's resource.".into(),
                icon: "forcepush".into(),
                positive: false,
                quantity: 0,
                ends: u.off_balance_until as i64,
                length: 5000,
                caster_is_player: u.id != PLAYER,
            });
        }
        // Surface active secondary class stacks (Centering/Fury, Upper Hand,
        // Supercharge, Energy Lode) as a live buff tracker with stack count.
        for kind in sim::StackKind::ALL {
            let pool = u.stacks[kind.index()];
            if pool.count > 0 {
                let (base_id, label, icon) = secondary_stack_meta(kind);
                effects.push(flash::EffectSlot {
                    id: base_id ^ u.id.0,
                    name: label.into(),
                    description: format!("{label}: {} / {} stacks.", pool.count, pool.max).into(),
                    icon: icon.into(),
                    positive: true,
                    quantity: pool.count,
                    ends: (w.now + 30_000) as i64,
                    length: 30_000,
                    caster_is_player: u.id == PLAYER,
                });
            }
        }
        let cast_end_outcome = w.events.iter().find_map(|e| match *e {
            Event::Interrupted { who, ability, .. } if who == u.id => {
                Some(((ability.0 as u32).max(1), flash::CAST_INTERRUPTED))
            }
            Event::CastBroken { by, ability } if by == u.id => {
                Some(((ability.0 as u32).max(1), flash::CAST_CANCELLED))
            }
            _ => None,
        });
        // The level the player's numbers are set for: the character's own
        // in an area (the area's limit under level sync), the practice
        // arena's there.
        let level = if u.id == PLAYER {
            u32::from(g.stats_level.max(1))
        } else {
            g.foe_levels.get(&u.id).copied().map(u32::from).unwrap_or(1)
        };
        let res_style = resource_style_for_unit(u, player_resource, discipline);
        let (energy_regen_tier, energy_regen_rate) =
            resource_regen_telemetry(&u.resource, w.effective_pace(u.id));
        let (secondary_stacks, secondary_max) = active_secondary_stacks(u);
        flash::Unit {
            sim_id: u.id.0 as u64,
            name: unit_name(u, &g.foe_names),
            level,
            hp: (u.hp as f64 / 100.0).round(),
            max_hp: (u.max_hp as f64 / 100.0).round(),
            resource: resource_shown_for_style(u, res_style),
            max_resource: resource_max_shown_for_style(u, res_style),
            resource_style: res_style,
            energy_regen_tier,
            energy_regen_rate,
            secondary_stacks,
            secondary_max,
            stealthed: u.stealthed,
            in_cover: u.in_cover,
            resolve: f64::from(u.resolve),
            resolve_immune_secs: u.resolve_immune_until.saturating_sub(w.now) as f64 / 1000.0,
            npc: u.id != PLAYER,
            toughness: if u.id == PLAYER {
                TOUGHNESS_PLAYER
            } else if u.hostile {
                g.foe_toughness.get(&u.id).copied().unwrap_or(3) as f64
            } else {
                TOUGHNESS_COMPANION
            },
            // The line under the name. The player's is the advanced class of
            // the discipline chosen in the play settings, as the game shows it.
            // NPCs show their toughness rank or ally/companion role.
            class: if u.id == PLAYER {
                g.menu.gameplay.chosen().advanced_name.into()
            } else {
                npc_class_label(u, g.foe_toughness.get(&u.id).copied())
            },
            distance,
            cast: u.caster.activating.as_ref().and_then(|a| {
                let def = w.abilities.get(a.ability as usize)?;
                Some(flash::Cast {
                    ability: (def.id.0 as u32).max(1),
                    name: name_of(def.id),
                    icon: icon_of(def.id).unwrap_or_default(),
                    ends: a.ends as i64,
                    length: (a.ends - a.started) as i64,
                    channel: matches!(a.activation, swtor_prep::combat::Activation::Channel { .. }),
                    interruptible: def.interruptible,
                })
            })
            // Using an object fills the player's cast bar for its use time,
            // as the object's interact ability does in SWTOR.
            .or_else(|| {
                let ch = g.interact_channel.filter(|_| u.id == PLAYER)?;
                let item = g.interactables.iter().find(|i| i.id == ch.target_id)?;
                Some(flash::Cast {
                    ability: INTERACT_CAST_ID,
                    name: title_case(&item.name),
                    icon: String::new(),
                    ends: ch.ends_ms as i64,
                    length: (ch.ends_ms - ch.started_ms) as i64,
                    channel: false,
                    interruptible: false,
                })
            })
            .or_else(|| {
                let item = g.item_cast.as_ref().filter(|_| u.id == PLAYER)?;
                let ch = item.channel;
                Some(flash::Cast {
                    ability: ITEM_CAST_ID,
                    name: item.name.clone(),
                    icon: item.icon.clone(),
                    ends: ch.ends_ms as i64,
                    length: (ch.ends_ms - ch.started_ms) as i64,
                    channel: false,
                    interruptible: false,
                })
            }),
            cast_end_outcome,
            effects,
        }
    };
    let target_unit = me.target.and_then(|t| w.unit(t)).filter(|t| t.alive());
    let target = target_unit
        .map(|t| unit(t, Some(range_m(me, t))))
        .or_else(|| {
            let idx = g.picked_npc?;
            let npc = g.npcs.get(idx)?;
            Some(flash::Unit {
                sim_id: NPC_TARGET_ID_BASE + idx as u64,
                // The name its nameplate shows, as SWTOR's target frame
                // does; the spawner's own name only when the install has none.
                name: npc.screen_name.clone().unwrap_or_else(|| npc.name.clone()),
                level: 1,
                hp: 100.0,
                max_hp: 100.0,
                resource: 0.0,
                max_resource: 0.0,
                resource_style: flash_hud::hsl_enums::ENERGY_STYLE_ENERGY,
                energy_regen_tier: flash_hud::hsl_enums::ENERGY_REGEN_INVALID,
                energy_regen_rate: 0.0,
                secondary_stacks: 0,
                secondary_max: 0,
                stealthed: false,
                in_cover: false,
                resolve: 0.0,
                resolve_immune_secs: 0.0,
                npc: true,
                toughness: TOUGHNESS_NONE,
                class: area_npc_class_label(npc),
                distance: Some(f64::from(me.gap_to_point_cm(npc.stands_at())) / 100.0),
                cast: None,
                cast_end_outcome: None,
                effects: Vec::new(),
            })
        });
    let target_of_target = target_unit
        .and_then(|t| t.target)
        .and_then(|tt| w.unit(tt))
        .filter(|tt| tt.alive())
        .map(|tt| unit(tt, None));
    let focus_target = g
        .focus_target
        .and_then(|f| w.unit(f))
        .filter(|f| f.alive())
        .map(|f| unit(f, Some(range_m(me, f))));
    let mut party_members = Vec::new();
    let mut party_targets = Vec::new();
    if me.party > 0 {
        for member in w
            .units
            .iter()
            .filter(|u| u.id != PLAYER && u.alive() && u.party == me.party)
        {
            party_members.push(unit(member, Some(range_m(me, member))));
            if let Some(mt) = member
                .target
                .and_then(|tid| w.unit(tid))
                .filter(|t| t.alive())
            {
                party_targets.push((member.id.0 as u64, mt.id.0 as u64));
            }
        }
    }
    let mut refusal_banners = Vec::new();
    let mut chat_lines = Vec::new();
    for e in &w.events {
        if let Event::Refused { by, why, .. } = *e
            && (by == PLAYER || w.unit(PLAYER).is_some_and(|p| p.companion == Some(by)))
        {
            refusal_banners.push(refusal_message(why, player_resource).to_string());
        }
        if let Some(line) = sim::combat_log::format_ui_event(
            w.now,
            e,
            |id| {
                w.unit(id)
                    .map(|u| unit_name(u, &g.foe_names))
                    .unwrap_or_else(|| format!("#{}", id.0))
            },
            name_of,
            PLAYER,
        ) {
            chat_lines.push((line.color_rgb, line.text));
        }
    }
    // The HUD knows each ability by a small whole number. The low half of
    // its install id is whole, above 0 for any real ability, and stays the
    // same for the same ability. Static ability metadata (names, icons,
    // formatted descriptions, costs, cast times) is cached per `(bar, loadout,
    // discipline, pace)` so per-frame HUD feeds avoid locking global ability
    // tables or reformatting descriptions every frame while still reflecting
    // alacrity-scaled GCD, cooldowns, and cast times.
    let target_distance = target.as_ref().and_then(|t| t.distance);
    let pace = w.effective_pace(PLAYER);
    #[derive(Clone)]
    struct CachedBarSlot {
        id: u32,
        min_range_cm: i32,
        range_cm: i32,
        ability: std::sync::Arc<flash_hud::game::Ability>,
    }
    struct BarCache {
        bar: Vec<play::AbilityId>,
        loadout: usize,
        discipline: usize,
        epoch: u64,
        pace: u32,
        slots: Vec<CachedBarSlot>,
    }
    thread_local! {
        static BAR_CACHE: std::cell::RefCell<Option<BarCache>> = const { std::cell::RefCell::new(None) };
    }
    let meta_epoch = ABILITY_META_EPOCH.load(std::sync::atomic::Ordering::Acquire);
    let active_procs: Vec<(u32, u32)> = {
        let mut procs: Vec<(u32, u32)> = w
            .proc_glows(PLAYER)
            .into_iter()
            .map(|(aura, ability)| {
                (
                    aura_slot_id(aura, PLAYER, PLAYER),
                    (ability.0 as u32).max(1),
                )
            })
            .collect();
        procs.sort_unstable();
        procs.dedup();
        procs
    };
    let bar = BAR_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let needs_rebuild = cache.as_ref().is_none_or(|c| {
            c.bar.as_slice() != g.bar.as_slice()
                || (c.loadout, c.discipline, c.epoch, c.pace)
                    != (
                        g.menu.gameplay.loadout,
                        g.menu.gameplay.discipline,
                        meta_epoch,
                        pace,
                    )
        });
        if needs_rebuild {
            let slots = g
                .bar
                .iter()
                .map(|&a| {
                    let def = w.ability(a);
                    let (
                        gcd,
                        cooldown,
                        cooldown_charge,
                        min_range_cm,
                        range_cm,
                        range_min,
                        range_max,
                        energy_cost,
                        force_cost,
                        action_point_cost,
                        cast_time,
                        channel_time,
                        is_passive,
                        is_modal,
                        damage_type,
                    ) = match def {
                        Some(d) => {
                            let scale = if d.flags.ignore_alacrity {
                                1.0
                            } else {
                                100.0 / f64::from(pace.max(1))
                            };
                            let (cast, chan) = match d.activation {
                                Some(swtor_prep::combat::Activation::Cast { ms }) => {
                                    (ms as f64 * scale / 1000.0, 0.0)
                                }
                                Some(swtor_prep::combat::Activation::Channel { ms, .. }) => {
                                    (0.0, ms as f64 * scale / 1000.0)
                                }
                                None => (0.0, 0.0),
                            };
                            let dtype = match d.damage_type {
                                sim::resolve::DamageType::Kinetic => "Kinetic",
                                sim::resolve::DamageType::Energy => "Energy",
                                sim::resolve::DamageType::Internal => "Internal",
                                sim::resolve::DamageType::Elemental => "Elemental",
                            };
                            let cost = d.cost as f64 / 100.0;
                            // Each cost goes to the slot its own record field
                            // fills (`ablEnergyCost`, `ablForceCost`,
                            // `ablActionPointCost`).
                            let (energy_cost, force_cost, action_point_cost) = match d.cost_slot {
                                sim::CostSlot::Energy => (cost, 0.0, 0.0),
                                sim::CostSlot::Force => (0.0, cost, 0.0),
                                sim::CostSlot::ActionPoints => (0.0, 0.0, cost),
                                sim::CostSlot::None => (0.0, 0.0, 0.0),
                            };
                            let charge_cd = d
                                .charges
                                .map(|(_, _, recharge_ms)| recharge_ms as f64 * scale / 1000.0)
                                .unwrap_or(0.0);
                            let passive = d.activation.is_none()
                                && d.cost == 0
                                && d.damage == 0
                                && d.heal.is_none()
                                && d.cooldown == 0
                                && d.deeds.is_empty()
                                && !d.on_gcd;
                            (
                                if d.on_gcd {
                                    sim::GCD as f64 * scale / 1000.0
                                } else {
                                    0.0
                                },
                                d.cooldown as f64 * scale / 1000.0,
                                charge_cd,
                                d.min_range,
                                d.range,
                                // IconButtonIdAbility multiplies range by 10 to show metres.
                                d.min_range as f64 / 1000.0,
                                d.range as f64 / 1000.0,
                                energy_cost,
                                force_cost,
                                action_point_cost,
                                cast,
                                chan,
                                passive,
                                d.flags.modal_group.is_some(),
                                dtype.to_string(),
                            )
                        }
                        None => (
                            0.0,
                            0.0,
                            0.0,
                            0,
                            0,
                            0.0,
                            0.0,
                            0.0,
                            0.0,
                            0.0,
                            0.0,
                            0.0,
                            false,
                            false,
                            String::new(),
                        ),
                    };
                    let resolved_desc = {
                        let raw = game_description(a);
                        let (dmg, heal, dur) = match def {
                            Some(d) => {
                                let dmg = (d.damage > 0).then_some(d.damage / 100);
                                let heal = d
                                    .heal
                                    .as_ref()
                                    .map(|h| (h.standard_health * 100.0).round() as i64);
                                let dur = d
                                    .guard
                                    .map(|g| g.ms as f64 / 1000.0)
                                    .or_else(|| (d.stun > 0).then(|| d.stun as f64 / 1000.0))
                                    .or_else(|| d.slow.map(|(_, ms)| ms as f64 / 1000.0));
                                (dmg, heal, dur)
                            }
                            None => (None, None, None),
                        };
                        let tokens = desc_tokens_of(a);
                        swtor_world::abilities::format_description(
                            &raw,
                            &tokens,
                            dmg,
                            heal,
                            dur,
                            (cooldown > 0.0).then_some(cooldown),
                        )
                    };
                    CachedBarSlot {
                        id: (a.0 as u32).max(1),
                        min_range_cm,
                        range_cm,
                        ability: std::sync::Arc::new(flash_hud::game::Ability {
                            icon: icon_of(a).unwrap_or_default(),
                            name: name_of(a),
                            description: resolved_desc,
                            level: 0,
                            damage_type,
                            gcd,
                            cooldown,
                            cooldown_charge,
                            range_min,
                            range_max,
                            energy_cost,
                            force_cost,
                            action_point_cost,
                            is_passive,
                            cast_time,
                            channel_time,
                            is_modal,
                            is_auto_cast: false,
                            on_equip: String::new(),
                            has_effect_proc_visuals: PROC_ABILITIES
                                .lock()
                                .is_ok_and(|p| p.contains(&a)),
                        }),
                    }
                })
                .collect();
            *cache = Some(BarCache {
                bar: g.bar.clone(),
                loadout: g.menu.gameplay.loadout,
                discipline: g.menu.gameplay.discipline,
                epoch: meta_epoch,
                pace,
                slots,
            });
        }
        let queued_ability = viewer_combat::tactical::queued_ability(g);
        let active_cast_id = me
            .caster
            .activating
            .and_then(|act| w.abilities.get(act.ability as usize).map(|d| d.id));
        cache
            .as_ref()
            .unwrap()
            .slots
            .iter()
            .enumerate()
            .map(|(idx, slot)| {
                let ab_id = g.bar.get(idx).copied();
                let dist_ok = match target_distance {
                    Some(dist) if slot.range_cm > 0 => {
                        let min_m = slot.min_range_cm.max(0) as f64 / 100.0;
                        let max_m = slot.range_cm as f64 / 100.0;
                        dist <= max_m && dist >= min_m
                    }
                    _ => true,
                };
                // An attack along the crosshair needs no target in range.
                let dist_ok = dist_ok
                    || ab_id.is_some_and(|id| viewer_combat::combat_input::along_crosshair(g, id));
                // Also flag facing-arc, too-close, and line-of-sight obstructions directly in slot usability.
                let los_and_arc_ok = ab_id.is_none_or(|id| {
                    !matches!(
                        viewer_combat::combat_input::check_press(g, id),
                        Err(Refusal::OutOfRange
                            | Refusal::TooClose
                            | Refusal::OutOfArc
                            | Refusal::NoLineOfSight)
                    )
                });
                let in_range = dist_ok && los_and_arc_ok;
                let is_queued = queued_ability.is_some_and(|qa| ab_id == Some(qa));
                let is_in_use = ab_id.is_some_and(|id| {
                    active_cast_id == Some(id)
                        || (slot.ability.is_modal && w.auras_on(PLAYER).any(|a| a.def.id == id))
                });
                let has_proc_visuals = slot.ability.has_effect_proc_visuals
                    || active_procs.iter().any(|&(_, pid)| pid == slot.id);
                let ability = if has_proc_visuals && !slot.ability.has_effect_proc_visuals {
                    let mut cloned = (*slot.ability).clone();
                    cloned.has_effect_proc_visuals = true;
                    std::sync::Arc::new(cloned)
                } else {
                    slot.ability.clone()
                };
                let (timer_charge_id, quantity, max_quantity) = ab_id
                    .and_then(|id| {
                        let ab_idx = w.abilities.iter().position(|a| a.id == id)? as u32;
                        let (start_charges, max_charges, _) =
                            w.abilities[ab_idx as usize].charges?;
                        let cur = me
                            .charges
                            .iter()
                            .find(|c| c.0 == ab_idx)
                            .map(|c| c.1)
                            .unwrap_or(start_charges);
                        Some((slot.id, cur, max_charges))
                    })
                    .unwrap_or((0, 0, 0));
                flash::Slot {
                    id: slot.id,
                    in_range,
                    is_in_use,
                    is_queued,
                    has_proc_visuals,
                    timer_charge_id,
                    quantity,
                    max_quantity,
                    ability,
                }
            })
            .collect()
    });
    flash::Feed {
        player: Some(unit(me, None)),
        target,
        target_of_target,
        focus_target,
        party_members,
        party_targets,
        refusal_banners,
        chat_lines,
        bar,
        keys: g.bar_keys.clone(),
        procs: active_procs,
        cooldowns: g
            .bar
            .iter()
            .filter_map(|&a| {
                let (ends, length) = w.cooldown_of(PLAYER, a)?;
                Some(((a.0 as u32).max(1), ends as i64, length as i64))
            })
            .collect(),
        charge_timers: g
            .bar
            .iter()
            .filter_map(|&a| {
                let ab_idx = w.abilities.iter().position(|d| d.id == a)? as u32;
                let (_, _, recharge_ms) = w.abilities[ab_idx as usize].charges?;
                if recharge_ms == 0 {
                    return None;
                }
                let (_, _, next_at) = me.charges.iter().find(|c| c.0 == ab_idx)?;
                if *next_at <= w.now {
                    return None;
                }
                Some(((a.0 as u32).max(1), *next_at as i64, recharge_ms as i64))
            })
            .collect(),
        cover_bar_access: is_cover_class(g.menu.gameplay.advanced_key()),
        gcd: w
            .gcd_of(PLAYER)
            .map(|(ends, length)| (ends as i64, length as i64)),
        clock: flash::Clock(w.now as i64),
    }
}

pub(crate) fn unit_name(
    u: &sim::Unit,
    foes: &std::collections::HashMap<EntityId, String>,
) -> String {
    let mut out = String::new();
    write_unit_name(&mut out, u, foes);
    out
}

/// [`unit_name`] written into a string the caller keeps, so a caller that asks
/// for the same name every frame allocates nothing.
pub(crate) fn write_unit_name(
    out: &mut String,
    u: &sim::Unit,
    foes: &std::collections::HashMap<EntityId, String>,
) {
    use std::fmt::Write as _;
    out.clear();
    if u.id == PLAYER {
        out.push_str(&crate::story::player_name());
    } else if let Some(name) = foes.get(&u.id) {
        out.push_str(name);
    } else if u.hostile {
        let _ = write!(out, "Practice droid #{}", u.id.0);
    } else {
        let _ = write!(out, "Unit #{}", u.id.0);
    }
}

/// Timed buffs or debuffs on one character, as one short line.
pub(crate) fn effects_line(w: &World, who: EntityId) -> String {
    let mut listed: Vec<String> = w
        .buffs
        .running
        .iter()
        .filter(|b| b.target == who.0)
        .filter_map(|b| {
            let a = w.abilities.get(b.ability as usize)?;
            let left = b.ends.saturating_sub(w.now) as f32 / 1000.0;
            let stacks = if b.stacks > 1 {
                format!(" x{}", b.stacks)
            } else {
                String::new()
            };
            Some(format!("{} {left:.1}s{stacks}", short_name(&name_of(a.id))))
        })
        .collect();
    listed.sort();
    listed.join("   ")
}

/// A cast or channel now running, for the player's or a target's bar.
pub(crate) fn cast_of(w: &World, u: &sim::Unit) -> Option<hud::Cast> {
    let a = u.caster.activating?;
    let def = w.abilities.get(a.ability as usize)?;
    let total = a.ends.saturating_sub(a.started).max(1);
    let elapsed = w.now.saturating_sub(a.started).min(total);
    let kind = if u.id == PLAYER {
        hud::CastKind::Player
    } else if a.interruptible {
        hud::CastKind::Interruptible
    } else {
        hud::CastKind::Unavoidable
    };
    Some(hud::Cast {
        name: short_name(&name_of(def.id)),
        percent: ((elapsed * 100) / total).min(100) as u32,
        left: hud::seconds(a.ends.saturating_sub(w.now)),
        kind,
    })
}

pub(crate) fn slot_model(
    g: &Game,
    id: AbilityId,
    action: Action,
    suggestion: Option<AbilityId>,
) -> hud::Slot {
    let w = &g.world;
    let me = w.unit(PLAYER);
    let def = w.ability(id);
    let state = match viewer_combat::combat_input::check_press(g, id) {
        Err(Refusal::Cooling | Refusal::Locked) => hud::SlotState::Cooling,
        Err(Refusal::Cost) => hud::SlotState::Unaffordable,
        Err(
            Refusal::OutOfRange
            | Refusal::TooClose
            | Refusal::InvalidTarget
            | Refusal::OutOfArc
            | Refusal::NoLineOfSight,
        ) => hud::SlotState::OutOfRange,
        Err(Refusal::Gcd | Refusal::Busy) => hud::SlotState::Gcd,
        _ => hud::SlotState::Ready,
    };
    let cooldown = me.and_then(|m| {
        let idx = w.abilities.iter().position(|a| a.id == id)? as u32;
        match m.caster.ready_at(idx, w.now)? {
            Refused::Cooling { ready_at } | Refused::Locked { until: ready_at } => {
                let left = ready_at.saturating_sub(w.now);
                Some((left, def.map_or(left, |d| d.cooldown.max(left))))
            }
            Refused::Busy => None,
        }
    });
    let pad = g.frame.last_device == Device::Gamepad;
    let profile = if pad { PAD } else { KEYBOARD };
    let key = bound(&g.mapper.profiles[profile], action)
        .split(',')
        .next()
        .unwrap_or("-")
        .trim()
        .to_string();
    hud::Slot {
        key,
        name: short_name(&name_of(id)),
        cost: def.map_or(0, |d| d.cost / 100),
        cooldown,
        state,
        suggested: suggestion == Some(id),
    }
}

/// The default controls in one line. `action` is the action style, whose
/// extra rules decide which of its controls do something.
pub(crate) fn controls_text(action: bool, pad: bool, rules: sim::Rules) -> String {
    let hold = if rules.block { "block or aim" } else { "aim" };
    let when = |on: bool, text: &'static str| if on { text } else { "" };
    match (action, pad) {
        (true, true) => format!(
            "Pad: L stick move, R stick look, RT hold attack, LT {hold}, {}X/Y/B abilities 1 to 3, \
             RB with X/Y/B/A abilities 4 to 7, LB with X/Y/B/A abilities 8 to 11, LB with D-pad up \
             rotation, A jump, {}{}D-pad up cover, D-pad down interact, R stick click lock target, \
             View camera. Menu: options",
            when(rules.bash, "LT+RT bash, "),
            when(rules.dodge, "LT+A dodge, "),
            when(rules.sprint, "L stick click sprint, "),
        ),
        (true, false) => format!(
            "Keys: WASD move, left mouse hold attack, Q or right mouse {hold}, {}middle mouse lock \
             target, Tab next target, 1 to 0, minus and equals abilities, E with 1 to 6 abilities 7 \
             to 12, R rotation, C cover, {}{}{}V action camera. Esc: options",
            when(rules.bash, "left mouse while blocking bash, "),
            when(rules.dodge, "Shift dodge, "),
            when(rules.sprint, "right Shift sprint, "),
            when(rules.break_free, "G break free, "),
        ),
        (false, true) => {
            "Pad: L stick move, R stick look, A/B/X/Y abilities (LT, RT, both: more bars), \
             D-pad up rotation, bumpers target. Menu: options (combat style)"
                .into()
        }
        (false, false) => {
            "Keys: W and S move, A and D turn (strafe with right mouse held), Q and E strafe, \
             right mouse look, Shift sprint, Z walk, 1 to 0, minus and equals abilities (the last \
             one interrupts), Tab or left click target, R one-button rotation. Esc: options (loadout, combat style)"
                .into()
        }
    }
}

/// What the HUD draws this frame, from the sim and the viewer's own state.
pub(crate) fn build_hud(g: &Game, picker: Option<&viewer::chooser::Picker>) -> hud::Model {
    let w = &g.world;
    let pad = g.frame.last_device == Device::Gamepad;
    let mut m = hud::Model::default();
    let Some(me) = w.unit(PLAYER) else {
        return m;
    };
    m.hp_percent = percent(me.hp, me.max_hp);
    m.hp_text = format!("{}%", m.hp_percent);
    m.defeat = g.defeat.map(|d| hud::Defeat {
        title: "Defeated".to_string(),
        line: "You have been defeated. Choose where to revive.".to_string(),
        #[cfg(feature = "flash_hud")]
        hint: crate::flash::death_window::bevy_defeat_hint(&d, w.now, &Default::default()),
        #[cfg(not(feature = "flash_hud"))]
        hint: "Enter: Revive at Medical Center    H: Revive here".to_string(),
    });
    m.resource_percent = percent(me.resource.current, me.resource.max);
    m.resource_text = format!(
        "Resource   {:.0} / {:.0}",
        me.resource.current as f32 / 100.0,
        me.resource.max as f32 / 100.0
    );
    m.player_buffs = effects_line(w, PLAYER);
    m.state = match state(w, me) {
        State::Blocking => "BLOCKING".into(),
        State::Staggered => "STAGGERED".into(),
        _ => String::new(),
    };

    let target = me.target.and_then(|t| w.unit(t)).filter(|t| t.alive());
    m.target = target
        .map(|t| hud::Target {
            name: unit_name(t, &g.foe_names),
            level: g.foe_levels.get(&t.id).copied(),
            hp_percent: percent(t.hp, t.max_hp),
            hp_text: format!("{}%", percent(t.hp, t.max_hp)),
            locked: g.soft.locked,
            distance: format!("{:.0} m", range_m(me, t)),
            cast: cast_of(w, t),
            debuffs: effects_line(w, t.id),
            boss_immunity: !t.staggerable,
        })
        .or_else(|| {
            let npc = g.picked_npc.and_then(|i| g.npcs.get(i))?;
            Some(hud::Target {
                name: npc.screen_name.clone().unwrap_or_else(|| npc.name.clone()),
                level: None,
                hp_percent: 100,
                hp_text: "100%".into(),
                locked: false,
                distance: format!(
                    "{:.0} m",
                    f64::from(me.gap_to_point_cm(npc.stands_at())) / 100.0
                ),
                cast: None,
                debuffs: String::new(),
                boss_immunity: false,
            })
        });

    m.cast = cast_of(w, me).or_else(|| {
        let left = me.gcd_until.saturating_sub(w.now);
        (left > 0).then(|| {
            let total = sim::GCD.max(1);
            hud::Cast {
                name: "Global cooldown".into(),
                percent: (((total.saturating_sub(left)) * 100) / total).min(100) as u32,
                left: hud::seconds(left),
                kind: hud::CastKind::Gcd,
            }
        })
    });

    let suggestion = viewer_combat::combat_input::next_in_rotation(g);
    let mut slots = Vec::with_capacity(hud::SLOTS);
    for (i, id) in g.bar.iter().take(hud::SLOTS - 1).enumerate() {
        slots.push(slot_model(
            g,
            *id,
            Action::Slot {
                bar: 0,
                slot: i as u8,
            },
            suggestion,
        ));
    }
    slots.push(slot_model(g, g.basic, Action::Attack, suggestion));
    m.slots = slots;
    m.threats = threats(w);
    m.log = g.log.iter().rev().take(6).rev().cloned().collect();
    m.help = controls_text(
        g.style == viewer::options::CombatStyle::Action,
        pad,
        w.rules,
    );
    let interact_key = bound(
        &g.mapper.profiles[if pad { PAD } else { KEYBOARD }],
        Action::Interact,
    )
    .split(',')
    .next()
    .unwrap_or("-")
    .trim()
    .to_string();
    // The action camera shows the key over its target instead (`action_hud`).
    let prompted = near_npc(g).filter(|_| g.rig.mode != Mode::Action);
    m.interact = prompted.map(|npc| {
        if crate::combat_input::npc_opens_vendor(g, npc) {
            let name = npc.screen_name.as_deref().unwrap_or(&npc.name);
            format!("{interact_key}   Shop with {name}")
        } else {
            format!("{interact_key}   Talk to {}", npc.name)
        }
    });

    let mode = match g.rig.mode {
        Mode::Classic => "Classic (tab targeting)",
        Mode::Action => "Action (reticle targeting)",
    };
    m.status.push(format!(
        "{}  |  {}",
        mode,
        if pad { "gamepad" } else { "keyboard & mouse" }
    ));
    if !g.caption.is_empty() {
        m.status.push(g.caption.clone());
    }
    m.status.push(format!(
        "Rotation suggests: {}",
        suggestion.map_or_else(|| "(waiting)".to_string(), |a| short_name(&name_of(a)))
    ));
    if !m.state.is_empty() {
        m.status.push(m.state.clone());
    }
    let quests: Vec<String> = w
        .quests
        .iter()
        .take(4)
        .map(|(q, p)| match p {
            sim::quests::Progress::At(s) => format!("{q:016x} step {s}"),
            sim::quests::Progress::Done => format!("{q:016x} done"),
        })
        .collect();
    if !quests.is_empty() {
        m.status.push(format!("Quests: {}", quests.join(", ")));
    }
    m.talk = if g.flash_hud {
        None
    } else {
        g.talk.as_ref().map(Talk::scene)
    };
    // A conversation's fades, and an elevator's.
    m.fade_alpha = g
        .talk
        .as_ref()
        .map_or(0.0, Talk::fade_alpha)
        .max(crate::elevators::fade_alpha());
    m.subtitle = g.menu.subtitle;
    m.menu = g.menu.open.then(|| hud::Menu {
        rows: g.menu.lines(&g.mapper.profiles),
    });
    m.picker = picker.map(|p| hud::PickList {
        title: p.title(),
        rows: p.lines(),
        hint: p.hint().into(),
    });
    m
}

#[cfg(feature = "flash_hud")]
#[derive(PartialEq)]
pub(crate) struct FlashFeedKey {
    /// Quantized timer bucket: `0` when idle, `(now / 33) + 1` during active casts,
    /// `(now / 250) + 1` during active cooldowns, auras, or combat timers.
    timer_bucket: u64,
    player_hp: i64,
    player_max_hp: i64,
    player_resource: i64,
    player_max_resource: i64,
    player_resolve: i32,
    player_stacks: (u32, u32),
    player_in_combat: bool,
    player_stealthed: bool,
    player_in_cover: bool,
    player_auras_len: usize,
    player_cast: Option<(u32, i64, i64)>,
    item_cast: Option<(i64, i64)>,
    player_target: Option<play::EntityId>,
    target_hp: i64,
    target_max_hp: i64,
    target_resource: i64,
    target_max_resource: i64,
    target_resolve: i32,
    target_in_combat: bool,
    target_auras_len: usize,
    target_cast: Option<(u32, i64, i64)>,
    target_pos: Option<[i32; 3]>,
    focus_target: Option<play::EntityId>,
    group_hash: u64,
    buffs_running_len: usize,
    picked_npc: Option<usize>,
    queued: Option<play::AbilityId>,
    loadout: usize,
    discipline: usize,
    stats_level: u8,
    pace: u32,
    bar_hash: u64,
    bar_keys_hash: u64,
    meta_epoch: u64,
    interact_target: Option<u64>,
    player_pos: [i32; 3],
    player_facing: i32,
}

#[derive(Default)]
pub(crate) struct HudBridgeLocals {
    #[cfg(feature = "flash_hud")]
    last_feed_key: Option<FlashFeedKey>,
    last_model: Option<hud::Model>,
    last_covered: bool,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn hud(
    game: Res<Game>,
    picker: Option<Res<viewer::chooser::Picker>>,
    mut text: Query<(&hud::Part, &mut Text)>,
    mut node: Query<(&hud::Part, &mut Node)>,
    mut background: Query<(&hud::Part, &mut BackgroundColor)>,
    mut border: Query<(&hud::Part, &mut BorderColor)>,
    mut visibility: Query<(&hud::Part, &mut Visibility)>,
    mut colour: Query<(&hud::Part, &mut TextColor)>,
    mut photos: Query<(&hud::Part, &mut ImageNode)>,
    mut fonts: Query<(&hud::Part, &mut TextFont)>,
    portraits: Res<portrait::Portraits>,
    creating: Option<Res<creator::CreatorScreen>>,
    enemy_picker: Option<Res<spawner::EnemyPicker>>,
    #[cfg(feature = "flash_hud")] feed: Option<ResMut<flash::Feed>>,
    #[cfg(feature = "flash_hud")] overlay: Option<Res<flash::Overlay>>,
    mut locals: Local<HudBridgeLocals>,
) {
    let g = &*game;
    #[cfg(feature = "flash_hud")]
    if let Some(mut feed) = feed {
        use std::hash::{Hash, Hasher};
        let me = g.world.unit(PLAYER);
        let target_unit = me.and_then(|u| u.target).and_then(|id| g.world.unit(id));
        let mut bar_hasher = std::collections::hash_map::DefaultHasher::new();
        g.bar.hash(&mut bar_hasher);
        let mut keys_hasher = std::collections::hash_map::DefaultHasher::new();
        g.bar_keys.hash(&mut keys_hasher);
        let player_cast = me
            .and_then(|u| u.caster.activating)
            .map(|a| (a.ability, a.started as i64, a.ends as i64));
        let target_cast = target_unit
            .and_then(|u| u.caster.activating)
            .map(|a| (a.ability, a.started as i64, a.ends as i64));
        let item_cast = g
            .item_cast
            .as_ref()
            .map(|c| (c.channel.started_ms as i64, c.channel.ends_ms as i64));
        let player_auras_len = me.map_or(0, |u| g.world.auras_on(u.id).count());
        let target_auras_len = target_unit.map_or(0, |u| g.world.auras_on(u.id).count());
        let buffs_running_len = g.world.buffs.running.len();
        let has_timers = player_auras_len > 0
            || target_auras_len > 0
            || buffs_running_len > 0
            || g.defeat.is_some()
            || me.is_some_and(|u| {
                u.gcd_until > g.world.now
                    || u.resolve_immune_until > g.world.now
                    || u.stunned_until > g.world.now
                    || u.staggered_until > g.world.now
                    || u.knocked_down_until > g.world.now
                    || u.off_balance_until > g.world.now
                    || (0..g.world.abilities.len() as u32)
                        .any(|i| u.caster.ready_at(i, g.world.now).is_some())
            });
        let timer_bucket = if player_cast.is_some() || target_cast.is_some() || item_cast.is_some()
        {
            (g.world.now / 33) + 1
        } else if has_timers {
            (g.world.now / 250) + 1
        } else {
            0
        };
        let mut group_hasher = std::collections::hash_map::DefaultHasher::new();
        for group_id in [g.focus_target, target_unit.and_then(|u| u.target)]
            .into_iter()
            .flatten()
        {
            if let Some(u) = g.world.unit(group_id) {
                u.id.hash(&mut group_hasher);
                u.hp.hash(&mut group_hasher);
                u.max_hp.hash(&mut group_hasher);
                u.resource.current.hash(&mut group_hasher);
                u.in_combat.hash(&mut group_hasher);
                u.caster
                    .activating
                    .map(|a| a.ability)
                    .hash(&mut group_hasher);
            }
        }
        if let Some(u) = me {
            u.charges.hash(&mut group_hasher);
            if u.party > 0 {
                for pm in g
                    .world
                    .units
                    .iter()
                    .filter(|m| m.id != PLAYER && m.alive() && m.party == u.party)
                {
                    pm.id.hash(&mut group_hasher);
                    pm.hp.hash(&mut group_hasher);
                    pm.max_hp.hash(&mut group_hasher);
                    pm.resource.current.hash(&mut group_hasher);
                    pm.target.hash(&mut group_hasher);
                }
            }
        }
        let key = FlashFeedKey {
            timer_bucket,
            player_hp: me.map_or(0, |u| u.hp),
            player_max_hp: me.map_or(0, |u| u.max_hp),
            player_resource: me.map_or(0, |u| u.resource.current),
            player_max_resource: me.map_or(0, |u| u.resource.max),
            player_resolve: me.map_or(0, |u| u.resolve),
            player_stacks: me.map_or((0, 0), active_secondary_stacks),
            player_in_combat: me.is_some_and(|u| u.in_combat),
            player_stealthed: me.is_some_and(|u| u.stealthed),
            player_in_cover: me.is_some_and(|u| u.in_cover),
            player_auras_len,
            player_cast,
            item_cast,
            player_target: me.and_then(|u| u.target),
            target_hp: target_unit.map_or(0, |u| u.hp),
            target_max_hp: target_unit.map_or(0, |u| u.max_hp),
            target_resource: target_unit.map_or(0, |u| u.resource.current),
            target_max_resource: target_unit.map_or(0, |u| u.resource.max),
            target_resolve: target_unit.map_or(0, |u| u.resolve),
            target_in_combat: target_unit.is_some_and(|u| u.in_combat),
            target_auras_len,
            target_cast,
            target_pos: target_unit.map(|u| u.position),
            focus_target: g.focus_target,
            group_hash: group_hasher.finish(),
            buffs_running_len,
            picked_npc: g.picked_npc,
            queued: viewer_combat::tactical::queued_ability(g),
            loadout: g.menu.gameplay.loadout,
            discipline: g.menu.gameplay.discipline,
            stats_level: g.stats_level,
            pace: g.world.effective_pace(PLAYER),
            bar_hash: bar_hasher.finish(),
            bar_keys_hash: keys_hasher.finish(),
            meta_epoch: ABILITY_META_EPOCH.load(std::sync::atomic::Ordering::Acquire),
            interact_target: g.interact_channel.map(|c| c.target_id),
            player_pos: me.map_or([0; 3], |u| u.position),
            player_facing: me.map_or(0, |u| u.facing_deg),
        };
        if !g.world.events.is_empty()
            || feed.player.is_none()
            || locals.last_feed_key.as_ref() != Some(&key)
        {
            locals.last_feed_key = Some(key);
            let next = flash_feed(g);
            if *feed != next {
                *feed = next;
            }
        }
    }
    // While SWTOR's HUD covers the window and no menu, picker, creator,
    // conversation or defeat panel is up, every part of this model would be
    // hidden, so none of it is built. The feed above is still filled, because
    // the SWTOR HUD draws from it.
    #[cfg(feature = "flash_hud")]
    let flash_docks_pickers = overlay.as_deref().is_some_and(|o| o.shown);
    #[cfg(feature = "flash_hud")]
    let covered = g.flash_hud
        && overlay.as_deref().is_some_and(|o| o.shown)
        && !g.menu.open
        && g.talk.is_none()
        && g.defeat.is_none()
        && creating.is_none()
        && (flash_docks_pickers || (picker.is_none() && enemy_picker.is_none()));
    #[cfg(not(feature = "flash_hud"))]
    let flash_docks_pickers = false;
    #[cfg(not(feature = "flash_hud"))]
    let covered = false;
    if !covered {
        let mut model = build_hud(g, picker.as_deref().filter(|_| !flash_docks_pickers));
        model.hide_combat = g.flash_hud;
        #[cfg(feature = "flash_hud")]
        {
            model.hide_combat |= overlay.as_deref().is_some_and(|o| o.shown);
        }
        portrait::faces(&portraits, &mut model);
        if !flash_docks_pickers && let Some(enemies) = enemy_picker.as_deref() {
            model.picker = Some(spawner::pick_list(enemies));
        }
        model.creator = creating
            .as_deref()
            .filter(|_| !creator::swtor_screen())
            .map(creator::CreatorScreen::panel);
        if locals.last_model.as_ref() != Some(&model) {
            hud::apply(
                &model,
                &mut text,
                &mut node,
                &mut background,
                &mut border,
                &mut visibility,
                &mut colour,
                &mut photos,
                &mut fonts,
            );
            locals.last_model = Some(model);
        }
    } else if !locals.last_covered {
        let covered_model = hud::Model {
            hide_combat: true,
            ..Default::default()
        };
        if locals.last_model.as_ref() != Some(&covered_model) {
            hud::apply(
                &covered_model,
                &mut text,
                &mut node,
                &mut background,
                &mut border,
                &mut visibility,
                &mut colour,
                &mut photos,
                &mut fonts,
            );
            locals.last_model = Some(covered_model);
        }
    }
    locals.last_covered = covered;
}

/// Whether a window, a menu or a conversation has the mouse. The classic
/// camera may still turn with a mouse button held while a HUD window is open.
fn interface_has_mouse(game: &Game) -> bool {
    game.menu.open
        || game.flash_prefs_open
        || (game.rig.mode == Mode::Action && game.flash_window_open)
        || game.creating
        || game.talk.is_some()
}

/// Whether the camera holds the hidden mouse. The action camera does so
/// unless the player freed it. The classic camera does so while a mouse
/// button turns it, as SWTOR does.
fn camera_holds_mouse(game: &Game) -> bool {
    let wants = match game.rig.mode {
        Mode::Action => !game.rig.cursor_free,
        Mode::Classic => game.orbit,
    };
    wants && !interface_has_mouse(game)
}

pub(crate) fn cursor(
    mut commands: Commands,
    game: Res<Game>,
    mut windows: Query<(Entity, &mut CursorOptions), With<PrimaryWindow>>,
    mut cursors: Option<ResMut<crate::cursor_art::SwtorCursors>>,
    menu_pointer: Option<Res<crate::menu_focus::MenuPointer>>,
    mut close_requests: MessageReader<bevy::window::WindowCloseRequested>,
    mut app_exit: MessageReader<AppExit>,
) {
    if !close_requests.is_empty() || !app_exit.is_empty() {
        close_requests.clear();
        app_exit.clear();
        return;
    }
    let Ok((window_entity, mut c)) = windows.single_mut() else {
        return;
    };
    let ui_blocking = game.hud_pointer || interface_has_mouse(&game);
    if let Some(cur) = cursors.as_deref_mut() {
        let ctx = match game.ground_aim {
            Some(ab) => {
                let in_range = game
                    .world
                    .unit(PLAYER)
                    .zip(game.world.ability(ab))
                    .zip(game.ground_point)
                    .is_some_and(|((me, def), pt)| {
                        crate::target_ring::reticle_in_range(
                            me,
                            pt,
                            def.min_range,
                            game.world.reach_of(PLAYER, def),
                        )
                    });
                crate::cursor_art::CursorContext::GroundAoE { in_range }
            }
            None => crate::cursor_art::CursorContext::Normal,
        };
        crate::cursor_art::sync_native_cursor_with_context(
            ui_blocking,
            game.hover.as_ref(),
            ctx,
            window_entity,
            cur,
            &mut commands,
        );
    }
    let grab = !crate::charselect::active() && camera_holds_mouse(&game);
    let (mode, visible) = if grab {
        (CursorGrabMode::Locked, false)
    } else {
        // The gamepad's focus takes the place of the mouse cursor.
        let hidden = menu_pointer.is_some_and(|p| p.hides_mouse());
        (CursorGrabMode::None, !hidden)
    };
    if c.grab_mode != mode {
        c.grab_mode = mode;
    }
    if c.visible != visible {
        c.visible = visible;
    }
}

/// The cast bar's ability number while the player uses an object (no
/// ability of the kit's has it).
const INTERACT_CAST_ID: u32 = 999_001;
/// The same for a bag item used over time.
const ITEM_CAST_ID: u32 = 999_002;

/// An object's spawner name as words (`remote control station` ->
/// `Remote Control Station`).
pub(crate) fn title_case(name: &str) -> String {
    name.split_whitespace()
        .filter(|w| *w != "dynamic")
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(all(test, feature = "flash_hud"))]
mod tests {
    use super::*;
    use flash_hud::hsl_enums::{
        ENERGY_REGEN_FAST, ENERGY_REGEN_INVALID, ENERGY_REGEN_MODERATE, ENERGY_REGEN_VERY_SLOW,
        ENERGY_STYLE_AMMO_AP, ENERGY_STYLE_AMMO_ION, ENERGY_STYLE_AMMO_NORMAL,
        ENERGY_STYLE_AMMO_PLASMA, ENERGY_STYLE_ENERGY, ENERGY_STYLE_FOCUS, ENERGY_STYLE_FORCE,
        ENERGY_STYLE_HEAT, ENERGY_STYLE_RAGE,
    };
    use swtor_world::arsenal::Resource;

    #[test]
    fn energy_style_enum_matches_hsl_enums_for_all_styles() {
        let force = Resource::Force { max: 600 };
        assert_eq!(force.energy_style_for(""), ENERGY_STYLE_FORCE);
        assert_eq!(Resource::Focus.energy_style_for(""), ENERGY_STYLE_FOCUS);
        assert_eq!(Resource::Rage.energy_style_for(""), ENERGY_STYLE_RAGE);
        assert_eq!(Resource::Energy.energy_style_for(""), ENERGY_STYLE_ENERGY);
        assert_eq!(Resource::Heat.energy_style_for(""), ENERGY_STYLE_HEAT);
        assert_eq!(
            Resource::Cells.energy_style_for("plasmatech"),
            ENERGY_STYLE_AMMO_PLASMA
        );
        assert_eq!(
            Resource::Cells.energy_style_for("shield_specialist"),
            ENERGY_STYLE_AMMO_ION
        );
        assert_eq!(
            Resource::Cells.energy_style_for("gunnery"),
            ENERGY_STYLE_AMMO_AP
        );
        assert_eq!(
            Resource::Cells.energy_style_for("combat_medic"),
            ENERGY_STYLE_AMMO_NORMAL
        );

        let mut npc_energy = sim::Unit::new(EntityId(2), 10_000, [0, 0, 0], true);
        npc_energy.resource = swtor_prep::combat::Pool::new(10_000, 10_000, 500, 0);
        assert_eq!(
            resource_style_for_unit(&npc_energy, Resource::Focus, ""),
            ENERGY_STYLE_ENERGY
        );
        npc_energy.resource = swtor_prep::combat::Pool::new(60_000, 60_000, 800, 0);
        assert_eq!(
            resource_style_for_unit(&npc_energy, Resource::Energy, ""),
            ENERGY_STYLE_FORCE
        );
        npc_energy.resource = swtor_prep::combat::Pool::new(0, 10_000, -500, 0).inverted();
        assert_eq!(
            resource_style_for_unit(&npc_energy, force, ""),
            ENERGY_STYLE_HEAT
        );
        npc_energy.resource = swtor_prep::combat::Pool::new(0, 1_200, 0, 0);
        assert_eq!(
            resource_style_for_unit(&npc_energy, force, ""),
            ENERGY_STYLE_RAGE
        );
    }

    #[test]
    fn resource_regen_tier_and_rate_for_normal_and_heat_pools() {
        let energy_high = swtor_prep::combat::Pool::new(8_000, 10_000, 200, 0).with_steps([
            (60, 500),
            (40, 350),
            (20, 250),
        ]);
        let (tier, rate) = resource_regen_telemetry(&energy_high, 110);
        assert_eq!(tier, ENERGY_REGEN_FAST);
        assert!((rate - 5.5).abs() < 1e-6);

        let energy_mid = swtor_prep::combat::Pool::new(4_500, 10_000, 200, 0).with_steps([
            (60, 500),
            (40, 350),
            (20, 250),
        ]);
        assert_eq!(
            resource_regen_telemetry(&energy_mid, 100).0,
            ENERGY_REGEN_MODERATE
        );

        let energy_low = swtor_prep::combat::Pool::new(1_000, 10_000, 200, 0).with_steps([
            (60, 500),
            (40, 350),
            (20, 250),
        ]);
        assert_eq!(
            resource_regen_telemetry(&energy_low, 100).0,
            ENERGY_REGEN_VERY_SLOW
        );

        let heat_cool = swtor_prep::combat::Pool::new(1_000, 10_000, -500, 0)
            .with_steps([(80, -200), (60, -300), (40, -400)])
            .inverted();
        assert_eq!(
            resource_regen_telemetry(&heat_cool, 100).0,
            ENERGY_REGEN_FAST
        );

        let heat_hot = swtor_prep::combat::Pool::new(9_000, 10_000, -500, 0)
            .with_steps([(80, -200), (60, -300), (40, -400)])
            .inverted();
        assert_eq!(
            resource_regen_telemetry(&heat_hot, 100).0,
            ENERGY_REGEN_VERY_SLOW
        );

        let force = swtor_prep::combat::Pool::new(60_000, 60_000, 800, 0);
        let (tier, rate) = resource_regen_telemetry(&force, 100);
        assert_eq!(tier, ENERGY_REGEN_INVALID);
        assert!((rate - 8.0).abs() < 1e-6);
    }

    #[test]
    fn npc_class_label_and_area_npc_label_replace_generic_defaults() {
        let hostile = sim::Unit::new(EntityId(5), 10_000, [0, 0, 0], true);
        assert_eq!(npc_class_label(&hostile, Some(3)), "Standard");
        assert_eq!(npc_class_label(&hostile, Some(4)), "Strong");
        assert_eq!(npc_class_label(&hostile, Some(5)), "Elite");
        assert_eq!(npc_class_label(&hostile, Some(6)), "Champion");
        assert_eq!(npc_class_label(&hostile, Some(9)), "Boss");

        let mut ally = sim::Unit::new(EntityId(6), 10_000, [0, 0, 0], false);
        assert_eq!(npc_class_label(&ally, None), "Ally");
        ally.master = Some(PLAYER);
        assert_eq!(npc_class_label(&ally, None), "Companion");

        let vendor = viewer::Npc {
            name: "Medical Droid".into(),
            record: "spn.vendor.med".into(),
            position: [0, 0, 0],
            conversation: None,
            screen_name: Some("Medical Droid".into()),
            phased_out: false,
            vendor_packages: vec!["pkg.vendor.med".into()],
            vendor_repair: true,
            encounter: None,
            stands: None,
        };
        assert_eq!(area_npc_class_label(&vendor), "Vendor (Repair)");
        assert!(is_cover_class("sniper"));
        assert!(is_cover_class("gunslinger"));
        assert!(!is_cover_class("guardian"));
    }

    #[test]
    fn only_snipers_and_gunslingers_get_the_cover_bar() {
        let mut g = crate::config::new_game(true);
        let mut with_cover = 0;
        for (loadout, disciplines) in input::options::DISCIPLINES.iter().enumerate() {
            for (discipline, d) in disciplines.iter().enumerate() {
                g.menu.gameplay.loadout = loadout;
                g.menu.gameplay.discipline = discipline;
                let wanted = matches!(d.advanced, "sniper" | "gunslinger");
                assert_eq!(flash_feed(&g).cover_bar_access, wanted, "{}", d.key);
                with_cover += usize::from(wanted);
            }
        }
        // Each of the two has three disciplines.
        assert_eq!(with_cover, 6);
    }

    #[test]
    fn the_warnings_and_effects_follow_their_own_rules() {
        let mut g = crate::config::new_game(true);
        g.world.set_rules(sim::Rules::default());
        g.world.units.clear();
        g.world.abilities.clear();
        let mut blow = sim::AbilityDef::instant(play::AbilityId(9003), 100, 3_000);
        blow.activation = Some(swtor_prep::combat::Activation::Cast { ms: 2_000 });
        blow.interruptible = false;
        blow.defence = Defence::Staggers;
        g.world.abilities.push(blow);
        g.world
            .units
            .push(sim::Unit::new(PLAYER, 100_000, [0, 0, 0], false));
        let mut foe = sim::Unit::new(EntityId(2), 50_000, [200, 0, 0], true);
        foe.target = Some(PLAYER);
        foe.off_balance_until = g.world.now + 5_000;
        let _ = foe.caster.start(
            0,
            0,
            Some(PLAYER.0),
            swtor_prep::combat::Activation::Cast { ms: 2_000 },
            false,
            100,
        );
        g.world.units.push(foe);
        g.world.units[0].target = Some(EntityId(2));

        let says_block = |g: &Game| threats(&g.world).iter().any(|t| t.contains("BLOCK"));
        let off_balance = |g: &Game| {
            let feed = flash_feed(g);
            let target = feed.target.expect("target unit");
            target.effects.iter().any(|e| &*e.name == "Off-Balance")
        };
        assert!(!says_block(&g) && !off_balance(&g));
        // The rules are set directly, because `set_rules` would clear what the
        // enemy already has.
        g.world.rules.block = true;
        assert!(says_block(&g) && !off_balance(&g));
        g.world.units[0].ranged_style = true;
        assert!(!says_block(&g), "a ranged character cannot block");
        g.world.rules = sim::Rules {
            off_balance: true,
            ..Default::default()
        };
        assert!(!says_block(&g) && off_balance(&g));
    }

    #[test]
    fn the_controls_text_names_only_what_works() {
        let none = sim::Rules::default();
        let all = sim::Rules::all_extras();
        let keys = controls_text(true, false, none);
        assert!(keys.contains("lock target") && keys.contains("C cover"));
        assert!(!keys.contains("dodge") && !keys.contains("block"));
        let keys = controls_text(true, false, all);
        assert!(keys.contains("Shift dodge") && keys.contains("block or aim"));
        let pad = controls_text(true, true, all);
        assert!(pad.contains("LT block or aim") && pad.contains("LT+A dodge"));
        assert!(pad.contains("D-pad up cover") && pad.contains("LB"));
        for pad in [false, true] {
            // The other styles have no extra rules and no lock.
            assert!(!controls_text(false, pad, none).contains("lock"));
        }
    }

    #[test]
    fn quickslot_alacrity_gcd_and_resolve_events() {
        let mut g = crate::config::new_game(true);
        g.world.units.clear();
        g.world.abilities.clear();
        let ab_id = play::AbilityId(9001);
        let mut def = sim::AbilityDef::instant(ab_id, 100, 3_000);
        def.on_gcd = true;
        def.cooldown = 12_000;
        def.min_range = 1_000; // 10 m min range
        def.charges = Some((2, 2, 10_000));
        def.flags.modal_group = Some(77);
        g.world.abilities.push(def);
        g.bar = vec![ab_id];

        let mut player = sim::Unit::new(PLAYER, 100_000, [0, 0, 0], false);
        player.pace = 110; // 10% alacrity
        player.resolve = 600;
        player.resolve_immune_until = g.world.now + 8_000;
        player.target = Some(EntityId(2));
        g.world.units.push(player);

        // Place target at 5 m (inside min_range of 10 m) -> slot must report out of range.
        let mut foe = sim::Unit::new(EntityId(2), 50_000, [500, 0, 0], true);
        foe.resolve = 1000;
        foe.resolve_immune_until = g.world.now + 10_000;
        g.world.units.push(foe);

        let feed = flash_feed(&g);
        let p = feed.player.as_ref().expect("player unit");
        assert_eq!(p.resolve, 600.0);
        assert!((p.resolve_immune_secs - 8.0).abs() < 0.01);

        let t = feed.target.as_ref().expect("target unit");
        assert_eq!(t.resolve, 1000.0);
        assert!((t.resolve_immune_secs - 10.0).abs() < 0.01);

        let slot = &feed.bar[0];
        let expected_gcd = (sim::GCD as f64) * (100.0 / 110.0) / 1000.0;
        assert!((slot.ability.gcd - expected_gcd).abs() < 1e-6);
        assert!((slot.ability.range_min - 1.0).abs() < 1e-6);
        assert!(slot.ability.is_modal);
        assert_eq!(slot.quantity, 2);
        assert_eq!(slot.max_quantity, 2);
        assert_eq!(slot.timer_charge_id, slot.id);
        assert!(!slot.in_range, "5 m target is inside 10 m min_range");

        // Move target to 15 m (within [10 m, 30 m]) -> slot becomes in range.
        g.world
            .units
            .iter_mut()
            .find(|u| u.id == EntityId(2))
            .unwrap()
            .position = [1_500, 0, 0];
        let feed2 = flash_feed(&g);
        assert!(feed2.bar[0].in_range, "15 m target is within [10 m, 30 m]");
    }

    #[test]
    fn focus_and_party_frame_invokes_emitted() {
        let mut g = crate::config::new_game(true);
        g.world.units.clear();
        g.world.abilities.clear();
        g.world.events.clear();
        let ab_id = play::AbilityId(9002);
        let mut def = sim::AbilityDef::instant(ab_id, 100, 3_000);
        def.activation = Some(swtor_prep::combat::Activation::Cast { ms: 2_000 });
        def.interruptible = false;
        g.world.abilities.push(def);

        let mut player = sim::Unit::new(PLAYER, 100_000, [0, 0, 0], false);
        player.party = 1;
        g.world.units.push(player);

        let mut focus = sim::Unit::new(EntityId(10), 50_000, [1_200, 0, 0], true);
        let _ = focus.caster.start(
            0,
            0,
            Some(PLAYER.0),
            swtor_prep::combat::Activation::Cast { ms: 2_000 },
            false,
            100,
        );
        g.world.units.push(focus);
        g.focus_target = Some(EntityId(10));

        let mut ally = sim::Unit::new(EntityId(11), 80_000, [400, 0, 0], false);
        ally.party = 1;
        ally.target = Some(EntityId(10));
        g.world.units.push(ally);

        g.world.events.push(Event::Refused {
            by: PLAYER,
            ability: ab_id,
            why: Refusal::NoLineOfSight,
        });

        let feed = flash_feed(&g);
        let f = feed.focus_target.as_ref().expect("focus target populated");
        assert_eq!(f.sim_id, 10);
        let fcast = f.cast.as_ref().expect("focus castbar populated");
        assert!(!fcast.interruptible);

        assert_eq!(feed.party_members.len(), 1);
        assert_eq!(feed.party_members[0].sim_id, 11);
        assert_eq!(feed.party_targets, vec![(11, 10)]);
        assert_eq!(feed.refusal_banners, vec!["Target not in line of sight"]);
    }
}

#[cfg(test)]
mod mouse_tests {
    use super::*;

    #[test]
    fn the_action_camera_gives_the_mouse_to_any_window_and_takes_it_back() {
        let mut g = crate::config::new_game(false);
        g.rig.mode = Mode::Action;
        g.rig.cursor_free = false;
        g.creating = false;
        assert!(camera_holds_mouse(&g));
        let states: [fn(&mut Game, bool); 5] = [
            |g, on| g.flash_window_open = on,
            |g, on| g.flash_prefs_open = on,
            |g, on| g.menu.open = on,
            |g, on| g.creating = on,
            |g, on| g.rig.cursor_free = on,
        ];
        for set in states {
            set(&mut g, true);
            assert!(!camera_holds_mouse(&g));
            set(&mut g, false);
            assert!(camera_holds_mouse(&g));
        }
    }

    #[test]
    fn the_classic_camera_holds_the_mouse_only_while_it_turns() {
        let mut g = crate::config::new_game(false);
        g.rig.mode = Mode::Classic;
        g.creating = false;
        g.orbit = false;
        assert!(!camera_holds_mouse(&g));
        g.orbit = true;
        g.flash_window_open = true;
        assert!(camera_holds_mouse(&g));
        g.flash_prefs_open = true;
        assert!(!camera_holds_mouse(&g));
    }
}
