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
    w.units
        .iter()
        .filter(|u| u.alive() && u.hostile && u.target == Some(PLAYER))
        .filter_map(|u| {
            let a = u.caster.activating?;
            let d = w.abilities.get(a.ability as usize)?;
            let answer = match (w.rules.action, d.defence) {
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
fn resource_shown(u: &sim::Unit, resource: swtor_world::arsenal::Resource) -> f64 {
    match resource {
        swtor_world::arsenal::Resource::Cells => u.resource.current as f64 * 12.0 / 10_000.0,
        _ => (u.resource.current as f64 / 100.0).round(),
    }
}

fn resource_max_shown(u: &sim::Unit, resource: swtor_world::arsenal::Resource) -> f64 {
    match resource {
        swtor_world::arsenal::Resource::Cells => u.resource.max as f64 * 12.0 / 10_000.0,
        _ => (u.resource.max as f64 / 100.0).round(),
    }
}

/// The number an aura's tray slot is given: its record, its caster and its
/// wearer, so two players' copies of one debuff are told apart, and a
/// right-click (`cmdRemoveEffect`) finds it again.
pub(crate) fn aura_slot_id(aura: AbilityId, source: EntityId, wearer: EntityId) -> u32 {
    (aura.0 as u32).max(1) ^ source.0.wrapping_mul(40_503) ^ wearer.0.wrapping_mul(2_654_435_761)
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
    let player_resource_style = player_resource.energy_style_for(discipline);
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
                && a.def
                    .redirect
                    .is_some_and(|r| !w.aura_in_range(a, r.range))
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
        // in an area, the practice arena's there.
        let level = if u.id == PLAYER {
            u32::from(g.stats_level.max(1))
        } else {
            g.foe_levels.get(&u.id).copied().map(u32::from).unwrap_or(1)
        };
        flash::Unit {
            sim_id: u.id.0 as u64,
            name: unit_name(u, &g.foe_names),
            level,
            hp: (u.hp as f64 / 100.0).round(),
            max_hp: (u.max_hp as f64 / 100.0).round(),
            resource: resource_shown(u, player_resource),
            max_resource: resource_max_shown(u, player_resource),
            resource_style: if u.id == PLAYER {
                player_resource_style
            } else {
                2.0
            },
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
            // An ally has none yet, and a blank string leaves the line empty.
            class: if u.id == PLAYER {
                g.menu.gameplay.chosen().advanced_name.into()
            } else if u.hostile {
                "Enemy".into()
            } else {
                String::new()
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
            }),
            cast_end_outcome,
            effects,
        }
    };
    let target_unit = me.target.and_then(|t| w.unit(t)).filter(|t| t.alive());
    let target = target_unit
        .map(|t| unit(t, Some(f64::from(hud::distance(me.position, t.position)))))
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
                resource_style: 2.0,
                npc: true,
                toughness: TOUGHNESS_NONE,
                class: String::new(),
                distance: Some(f64::from(hud::distance(me.position, npc.position))),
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
    let mut chat_lines = Vec::new();
    for e in &w.events {
        match *e {
            Event::Hit {
                by,
                on,
                ability,
                amount,
                critical,
                ..
            } => {
                let who = w
                    .unit(by)
                    .map(|u| unit_name(u, &g.foe_names))
                    .unwrap_or_else(|| format!("#{}", by.0));
                let whom = w
                    .unit(on)
                    .map(|u| unit_name(u, &g.foe_names))
                    .unwrap_or_else(|| format!("#{}", on.0));
                let crit = if critical { " (Critical!)" } else { "" };
                let color = if by == PLAYER { 0xFFD966 } else { 0xFF7070 };
                chat_lines.push((
                    color,
                    format!(
                        "{who}'s {} hits {whom} for {}{crit}.",
                        name_of(ability),
                        amount / 100
                    ),
                ));
            }
            Event::Healed {
                by,
                on,
                ability,
                amount,
                critical,
            } => {
                let who = w
                    .unit(by)
                    .map(|u| unit_name(u, &g.foe_names))
                    .unwrap_or_else(|| format!("#{}", by.0));
                let whom = w
                    .unit(on)
                    .map(|u| unit_name(u, &g.foe_names))
                    .unwrap_or_else(|| format!("#{}", on.0));
                let crit = if critical { " (Critical!)" } else { "" };
                chat_lines.push((
                    0x66FF88,
                    format!(
                        "{who}'s {} heals {whom} for {}{crit}.",
                        name_of(ability),
                        amount / 100
                    ),
                ));
            }
            Event::Interrupted { who, ability, .. } => {
                let whom = w
                    .unit(who)
                    .map(|u| unit_name(u, &g.foe_names))
                    .unwrap_or_else(|| format!("#{}", who.0));
                chat_lines.push((
                    0x66CCFF,
                    format!("{whom}'s {} was interrupted!", name_of(ability)),
                ));
            }
            Event::Died { who } => {
                let whom = w
                    .unit(who)
                    .map(|u| unit_name(u, &g.foe_names))
                    .unwrap_or_else(|| format!("#{}", who.0));
                chat_lines.push((0xFFAA44, format!("{whom} was defeated.")));
            }
            _ => {}
        }
    }
    // The HUD knows each ability by a small whole number. The low half of
    // its install id is whole, above 0 for any real ability, and stays the
    // same for the same ability. Static ability metadata (names, icons,
    // formatted descriptions, costs, cast times) is cached per `(bar, loadout,
    // discipline)` so per-frame HUD feeds avoid locking global ability tables
    // or reformatting descriptions every frame.
    let target_distance = target.as_ref().and_then(|t| t.distance);
    #[derive(Clone)]
    struct CachedBarSlot {
        id: u32,
        range_cm: i32,
        ability: std::sync::Arc<flash_hud::game::Ability>,
    }
    struct BarCache {
        key: (Vec<play::AbilityId>, usize, usize, u64),
        slots: Vec<CachedBarSlot>,
    }
    thread_local! {
        static BAR_CACHE: std::cell::RefCell<Option<BarCache>> = const { std::cell::RefCell::new(None) };
    }
    let bar_key = (
        g.bar.clone(),
        g.menu.gameplay.loadout,
        g.menu.gameplay.discipline,
        ABILITY_META_EPOCH.load(std::sync::atomic::Ordering::Acquire),
    );
    let bar = BAR_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let needs_rebuild = cache.as_ref().is_none_or(|c| c.key != bar_key);
        if needs_rebuild {
            let slots = g
                .bar
                .iter()
                .map(|&a| {
                    let def = w.ability(a);
                    let (
                        gcd,
                        cooldown,
                        range_cm,
                        range_max,
                        energy_cost,
                        force_cost,
                        action_point_cost,
                        cast_time,
                        channel_time,
                        damage_type,
                    ) = match def {
                        Some(d) => {
                            let (cast, chan) = match d.activation {
                                Some(swtor_prep::combat::Activation::Cast { ms }) => {
                                    (ms as f64 / 1000.0, 0.0)
                                }
                                Some(swtor_prep::combat::Activation::Channel {
                                    ms, ..
                                }) => (0.0, ms as f64 / 1000.0),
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
                            (
                                if d.on_gcd {
                                    sim::GCD as f64 / 1000.0
                                } else {
                                    0.0
                                },
                                d.cooldown as f64 / 1000.0,
                                d.range,
                                // IconButtonIdAbility multiplies range by 10 to show metres.
                                d.range as f64 / 1000.0,
                                energy_cost,
                                force_cost,
                                action_point_cost,
                                cast,
                                chan,
                                dtype.to_string(),
                            )
                        }
                        None => (0.0, 0.0, 0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, String::new()),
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
                        range_cm,
                        ability: std::sync::Arc::new(flash_hud::game::Ability {
                            icon: icon_of(a).unwrap_or_default(),
                            name: name_of(a),
                            description: resolved_desc,
                            level: 0,
                            damage_type,
                            gcd,
                            cooldown,
                            cooldown_charge: 0.0,
                            range_min: 0.0,
                            range_max,
                            energy_cost,
                            force_cost,
                            action_point_cost,
                            is_passive: false,
                            cast_time,
                            channel_time,
                            is_modal: false,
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
                key: bar_key,
                slots,
            });
        }
        let queued_ability = g.queue.queued_ability();
        cache
            .as_ref()
            .unwrap()
            .slots
            .iter()
            .enumerate()
            .map(|(idx, slot)| {
                let in_range = match target_distance {
                    Some(dist) if slot.range_cm > 0 => {
                        dist <= slot.range_cm as f64 / 100.0 && dist >= slot.ability.range_min
                    }
                    _ => true,
                };
                let is_queued =
                    queued_ability.is_some_and(|qa| g.bar.get(idx).copied() == Some(qa));
                flash::Slot {
                    id: slot.id,
                    in_range,
                    is_queued,
                    ability: slot.ability.clone(),
                }
            })
            .collect()
    });
    flash::Feed {
        player: Some(unit(me, None)),
        target,
        target_of_target,
        chat_lines,
        bar,
        keys: g.bar_keys.clone(),
        procs: {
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
        },
        cooldowns: g
            .bar
            .iter()
            .filter_map(|&a| {
                let (ends, length) = w.cooldown_of(PLAYER, a)?;
                Some(((a.0 as u32).max(1), ends as i64, length as i64))
            })
            .collect(),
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
    let state = match w.check(PLAYER, id, me.and_then(|m| m.target)) {
        Err(Refusal::Cooling | Refusal::Locked) => hud::SlotState::Cooling,
        Err(Refusal::Cost) => hud::SlotState::Unaffordable,
        Err(
            Refusal::OutOfRange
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

pub(crate) fn controls_text(action: bool, pad: bool) -> &'static str {
    match (action, pad) {
        (true, true) => {
            "Pad: L stick move, R stick look, RT hold attack, A/B/X/Y abilities (LT: blast, kick), \
             LB block, D-pad up rotation, R stick click lock, D-pad L/R targets, RB dodge, View camera"
        }
        (true, false) => {
            "Keys: WASD move, left mouse hold attack, 1 to 0, minus and equals abilities (the last \
             one interrupts), R rotation, Q or right mouse block, Tab target, V action camera, \
             Shift dodge. Esc: options"
        }
        (false, true) => {
            "Pad: L stick move, R stick look, A/B/X/Y abilities (LT, RT, both: more bars), \
             D-pad up rotation, bumpers target. Menu: options (combat style)"
        }
        (false, false) => {
            "Keys: W and S move, A and D turn (strafe with right mouse held), Q and E strafe, \
             right mouse look, Shift sprint, Z walk, 1 to 0, minus and equals abilities (the last \
             one interrupts), Tab or left click target, R one-button rotation. Esc: options (loadout, combat style)"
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
    m.defeat = g.defeat.map(|_| hud::Defeat {
        title: "Defeated".to_string(),
        line: "You have been defeated. Choose where to revive.".to_string(),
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
            distance: format!("{:.0} m", hud::distance(me.position, t.position)),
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
                distance: format!("{:.0} m", hud::distance(me.position, npc.position)),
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

    let suggestion = g.rotation.next(&w.view(PLAYER));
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
    m.help = controls_text(w.rules.action, pad).into();
    let interact_key = bound(
        &g.mapper.profiles[if pad { PAD } else { KEYBOARD }],
        Action::Interact,
    )
    .split(',')
    .next()
    .unwrap_or("-")
    .trim()
    .to_string();
    m.interact = near_npc(g).map(|npc| {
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
    mut reticle: Query<&mut Visibility, (With<Reticle>, Without<hud::Part>)>,
    portraits: Res<portrait::Portraits>,
    creating: Option<Res<creator::CreatorScreen>>,
    enemy_picker: Option<Res<spawner::EnemyPicker>>,
    #[cfg(feature = "flash_hud")] feed: Option<ResMut<flash::Feed>>,
    #[cfg(feature = "flash_hud")] overlay: Option<Res<flash::Overlay>>,
) {
    let g = &*game;
    #[cfg(feature = "flash_hud")]
    if let Some(mut feed) = feed {
        let next = flash_feed(g);
        if *feed != next {
            *feed = next;
        }
    }
    // While SWTOR's HUD covers the window and no menu, picker, creator,
    // conversation or defeat panel is up, every part of this model would be
    // hidden, so none of it is built. The feed above is still filled, because
    // the SWTOR HUD draws from it.
    #[cfg(feature = "flash_hud")]
    let covered = g.flash_hud
        && overlay.as_deref().is_some_and(|o| o.shown)
        && !g.menu.open
        && !g.flash_prefs_open
        && g.talk.is_none()
        && g.defeat.is_none()
        && creating.is_none()
        && picker.is_none()
        && enemy_picker.is_none();
    #[cfg(not(feature = "flash_hud"))]
    let covered = false;
    if !covered {
        let mut model = build_hud(g, picker.as_deref());
        model.hide_combat = g.flash_hud;
        #[cfg(feature = "flash_hud")]
        {
            model.hide_combat |= overlay.as_deref().is_some_and(|o| o.shown);
        }
        portrait::faces(&portraits, &mut model);
        if let Some(enemies) = enemy_picker.as_deref() {
            model.picker = Some(spawner::pick_list(enemies));
        }
        model.creator = creating
            .as_deref()
            .filter(|_| !creator::swtor_screen())
            .map(creator::CreatorScreen::panel);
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
    }
    update_reticle(g, &mut reticle);
}

/// Show the action camera's reticle unless a menu, the preferences window, the
/// creator or a conversation is up.
fn update_reticle(
    g: &Game,
    reticle: &mut Query<&mut Visibility, (With<Reticle>, Without<hud::Part>)>,
) {
    let Ok(mut v) = reticle.single_mut() else {
        return;
    };
    let target_vis = if g.rig.mode == Mode::Action
        && !g.menu.open
        && !g.flash_prefs_open
        && !g.flash_window_open
        && !g.creating
        && g.talk.is_none()
    {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    if *v != target_vis {
        *v = target_vis;
    }
}

pub(crate) fn cursor(
    mut commands: Commands,
    game: Res<Game>,
    mut windows: Query<(Entity, &mut CursorOptions), With<PrimaryWindow>>,
    mut cursors: Option<ResMut<crate::cursor_art::SwtorCursors>>,
) {
    let Ok((window_entity, mut c)) = windows.single_mut() else {
        return;
    };
    let ui_blocking = game.hud_pointer
        || game.menu.open
        || game.flash_prefs_open
        || game.creating
        || game.talk.is_some();
    if let Some(cur) = cursors.as_deref_mut() {
        crate::cursor_art::sync_native_cursor(
            ui_blocking,
            game.hover.as_ref(),
            window_entity,
            cur,
            &mut commands,
        );
    }
    // The action camera keeps the cursor; the classic camera hides and holds
    // it while a mouse button turns the camera, as SWTOR does.
    let grab = ((game.rig.mode == Mode::Action && !game.rig.cursor_free)
        || (game.rig.mode == Mode::Classic && game.orbit))
        && !game.menu.open
        && !game.flash_prefs_open
        && !game.creating
        && game.talk.is_none();
    let (mode, visible) = if grab {
        (CursorGrabMode::Locked, false)
    } else {
        (CursorGrabMode::None, true)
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

/// An object's spawner name as words (`remote control station` ->
/// `Remote Control Station`).
fn title_case(name: &str) -> String {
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
