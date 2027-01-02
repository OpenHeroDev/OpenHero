//! Clean-room SWTOR-format combat log formatter (`CombatLogs/combat_*.txt`).
//!
//! Converts deterministic [`crate::Event`] values into timestamped plain-text
//! combat log lines matching the observable structure of SWTOR's combat log
//! files (`[HH:MM:SS.mmm] [Source] [Target] [Ability] [Event] (Amount)`).

use crate::Event;
use play::{AbilityId, EntityId};
use swtor_prep::combat::Ms;

/// Formats a simulation timestamp in milliseconds as `HH:MM:SS.mmm`.
pub fn format_timestamp(ms: Ms) -> String {
    let millis = ms % 1_000;
    let total_secs = ms / 1_000;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = (total_secs / 3_600) % 24;
    format!("{hours:02}:{mins:02}:{secs:02}.{millis:03}")
}

/// Formats one simulation event into a combat log line, returning `None` for
/// UI-only events that do not belong in a combat parse.
pub fn format_event(
    now: Ms,
    event: &Event,
    unit_name: impl Fn(EntityId) -> String,
    ability_name: impl Fn(AbilityId) -> String,
) -> Option<String> {
    let ts = format_timestamp(now);
    let line = match *event {
        Event::Used { by, ability, .. } => format!(
            "[{ts}] [{}] [{}] [{}] [Event: AbilityActivate] ()",
            unit_name(by),
            unit_name(by),
            ability_name(ability)
        ),
        Event::Hit {
            by,
            on,
            ability,
            amount,
            critical,
            shielded,
            absorbed,
            periodic: _,
        } => {
            let dmg = amount / 100;
            let star = if critical { "*" } else { "" };
            // As SWTOR's log has it: a shield roll, then what an absorb
            // took.
            let mut tag = if shielded {
                " -shield".to_string()
            } else {
                String::new()
            };
            if absorbed > 0 {
                tag.push_str(&format!(" ({} absorbed)", absorbed / 100));
            }
            format!(
                "[{ts}] [{}] [{}] [{}] [ApplyEffect: Damage] ({dmg}{star}{tag})",
                unit_name(by),
                unit_name(on),
                ability_name(ability)
            )
        }
        Event::Healed {
            by,
            on,
            ability,
            amount,
            critical,
        } => {
            let heal = amount / 100;
            let star = if critical { "*" } else { "" };
            format!(
                "[{ts}] [{}] [{}] [{}] [ApplyEffect: Heal] ({heal}{star})",
                unit_name(by),
                unit_name(on),
                ability_name(ability)
            )
        }
        Event::Defended {
            by,
            on,
            ability,
            how,
        } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Damage] (0 -{})",
            unit_name(by),
            unit_name(on),
            ability_name(ability),
            match how {
                crate::Avoided::Miss => "miss",
                crate::Avoided::Parry => "parry",
                crate::Avoided::Deflect => "deflect",
                crate::Avoided::Dodge => "dodge",
            }
        ),
        Event::Resisted { by, on, ability } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Damage] (0 -resist)",
            unit_name(by),
            unit_name(on),
            ability_name(ability)
        ),
        Event::Blocked {
            by,
            on,
            ability,
            amount,
            perfect,
        } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Damage] ({} -{})",
            unit_name(by),
            unit_name(on),
            ability_name(ability),
            amount / 100,
            if perfect { "perfect block" } else { "blocked" }
        ),
        Event::Avoided {
            by,
            on,
            ability,
            why,
        } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Damage] (0 -{})",
            unit_name(by),
            unit_name(on),
            ability_name(ability),
            match why {
                crate::Avoided::Miss => "miss",
                crate::Avoided::Parry => "parry",
                crate::Avoided::Deflect => "deflect",
                crate::Avoided::Dodge => "dodge",
            }
        ),
        Event::GuardBroken { who, by } => format!(
            "[{ts}] [{}] [{}] [] [Event: GuardBreak] ()",
            unit_name(by),
            unit_name(who)
        ),
        Event::Bashed {
            by,
            on,
            interrupted,
        } => format!(
            "[{ts}] [{}] [{}] [Bash] [Event: Bash] ({})",
            unit_name(by),
            unit_name(on),
            if interrupted { "interrupted" } else { "hit" }
        ),
        Event::BrokeFree { who, .. } => {
            format!("[{ts}] [{}] [] [] [Event: BreakFree] ()", unit_name(who))
        }
        Event::OffBalance { who, by, .. } => format!(
            "[{ts}] [{}] [{}] [] [ApplyEffect: Off-Balance] ()",
            unit_name(by),
            unit_name(who)
        ),
        Event::Dodged { .. }
        | Event::Swing { .. }
        | Event::Shot { .. }
        | Event::ManeuverNotReady { .. }
        | Event::HeavyImpact { .. }
        | Event::BlockBuilt { .. }
        | Event::Headshot { .. } => {
            return None;
        }
        Event::Interrupted { who, ability, by } => format!(
            "[{ts}] [{}] [{}] [{}] [Event: Interrupt] ()",
            unit_name(by),
            unit_name(who),
            ability_name(ability)
        ),
        Event::Stunned {
            who, by, ability, ..
        } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Stun] ()",
            unit_name(by),
            unit_name(who),
            ability_name(ability)
        ),
        Event::Silenced {
            who, by, ability, ..
        } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Silence] ()",
            unit_name(by),
            unit_name(who),
            ability_name(ability)
        ),
        Event::KnockedDown {
            who, by, ability, ..
        } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Knockdown] ()",
            unit_name(by),
            unit_name(who),
            ability_name(ability)
        ),
        Event::Slowed {
            who,
            by,
            ability,
            percent,
            ..
        } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Slow] ({percent}%)",
            unit_name(by),
            unit_name(who),
            ability_name(ability)
        ),
        Event::Guarded { who, ability, .. } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Guard] ()",
            unit_name(who),
            unit_name(who),
            ability_name(ability)
        ),
        Event::CastBroken { by, ability } => format!(
            "[{ts}] [{}] [{}] [{}] [Event: AbilityCancel] ()",
            unit_name(by),
            unit_name(by),
            ability_name(ability)
        ),
        Event::Died { who } => format!("[{ts}] [] [{}] [] [Event: Death] ()", unit_name(who)),
        Event::Taunted { who, by, ability } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Taunt] ()",
            unit_name(by),
            unit_name(who),
            ability_name(ability)
        ),
        Event::ThreatHeld {
            who,
            on,
            by,
            held_threat,
            by_threat,
        } => format!(
            "[{ts}] [{}] [{}] [] [Event: TargetKept] ({} {} over {} {}, {}%)",
            unit_name(who),
            unit_name(on),
            unit_name(on),
            held_threat,
            unit_name(by),
            by_threat,
            by_threat * 100 / held_threat.max(1)
        ),
        Event::ThreatSwitch {
            who,
            from,
            to,
            from_threat,
            to_threat,
            taunted,
        } => format!(
            "[{ts}] [{}] [{}] [] [Event: TargetChanged] ({} {} -> {} {}{})",
            unit_name(who),
            unit_name(to),
            unit_name(from),
            from_threat,
            unit_name(to),
            to_threat,
            if taunted { ", taunted" } else { "" }
        ),
        Event::StealthChanged { who, stealthed } => format!(
            "[{ts}] [{}] [{}] [Stealth] [{}] ()",
            unit_name(who),
            unit_name(who),
            if stealthed {
                "ApplyEffect: Stealth"
            } else {
                "RemoveEffect: Stealth"
            }
        ),
        Event::CoverChanged { who, in_cover } => format!(
            "[{ts}] [{}] [{}] [Cover] [{}] ()",
            unit_name(who),
            unit_name(who),
            if in_cover {
                "ApplyEffect: Cover"
            } else {
                "RemoveEffect: Cover"
            }
        ),
        Event::Suspicious { who, of } => format!("#{} grew suspicious of #{}", who.0, of.0),
        Event::Perceived { who, target } => format!("#{} perceived #{}", who.0, target.0),
        Event::LeftCombat { who } => {
            format!("[{ts}] [{}] [] [] [Event: ExitCombat] ()", unit_name(who))
        }
        // Its health as a number, so a leash can be read from the log.
        Event::Leashed { who, hp, max_hp } => format!(
            "[{ts}] [{}] [] [] [Event: Leash] ({}/{} health)",
            unit_name(who),
            hp / 100,
            max_hp / 100
        ),
        Event::ReturnedHome { who, hp, max_hp } => format!(
            "[{ts}] [{}] [] [] [Event: ReturnedHome] ({}/{} health -> {}/{})",
            unit_name(who),
            hp / 100,
            max_hp / 100,
            max_hp / 100,
            max_hp / 100
        ),
        // A refused use is kept with its reason, so a parse can tell range,
        // facing, cost and target apart when a press does nothing.
        Event::Refused { by, ability, why } => format!(
            "[{ts}] [{}] [{}] [{}] [Event: AbilityRefused] ({why:?})",
            unit_name(by),
            unit_name(by),
            ability_name(ability)
        ),
        // As SWTOR logs a buff or debuff: the effect's own name, with
        // its stacks and how long it holds.
        Event::AuraApplied {
            who,
            by,
            aura,
            stacks,
            until,
        } => {
            let name = ability_name(aura);
            // A passive holds for good: no time.
            let time = if until >= crate::aura::PERMANENT {
                "passive".to_string()
            } else {
                format!("{:.1} s", until.saturating_sub(now) as f64 / 1000.0)
            };
            format!(
                "[{ts}] [{}] [{}] [{name}] [ApplyEffect: {name}] ({stacks} stack{}, {time})",
                unit_name(by),
                unit_name(who),
                if stacks == 1 { "" } else { "s" },
            )
        }
        Event::AuraRemoved { who, aura } => {
            let name = ability_name(aura);
            format!(
                "[{ts}] [{}] [{}] [{name}] [RemoveEffect: {name}] ()",
                unit_name(who),
                unit_name(who)
            )
        }
        Event::ResolveFull { who, until } => format!(
            "[{ts}] [{}] [] [] [Event: ResolveFull] (immune {:.1} s)",
            unit_name(who),
            until.saturating_sub(now) as f64 / 1000.0
        ),
        Event::LevelUp { who, level } => format!(
            "[{ts}] [{}] [] [] [Event: LevelUp] (level {level})",
            unit_name(who)
        ),
        Event::Whiffed { .. }
        | Event::Staggered { .. }
        | Event::Telegraph { .. }
        | Event::Hook { .. } => return None,
    };
    Some(line)
}

/// Default SWTOR chat tab index for the in-game Combat Log channel (`tabIndex == 2`
/// in `ui_hud`'s `ChatPanel.addListenersForChatTab`).
pub const COMBAT_LOG_TAB_INDEX: u8 = 2;

/// One formatted combat log entry ready for the in-game Chat / Combat Log UI tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CombatLogUiLine {
    /// Target chat tab index (`COMBAT_LOG_TAB_INDEX = 2`).
    pub tab_index: u8,
    /// Six-digit uppercase hex RGB string without a leading `#`, matching
    /// `ChatTabContainer.addMessage(tab, color, msg, fromSelf)`.
    pub color_hex: &'static str,
    /// Packed 24-bit RGB colour (`0xRRGGBB`) for legacy numeric callers.
    pub color_rgb: u32,
    /// Timestamped, human-readable line with bracketed ability tags and mitigation/threat notes.
    pub text: String,
}

/// Formats a simulation timestamp in milliseconds as `HH:MM:SS` for the in-game chat log.
pub fn format_chat_timestamp(ms: Ms) -> String {
    let total_secs = ms / 1_000;
    let secs = total_secs % 60;
    let mins = (total_secs / 60) % 60;
    let hours = (total_secs / 3_600) % 24;
    format!("{hours:02}:{mins:02}:{secs:02}")
}

/// Formats one simulation event for the in-game Combat Log UI tab (`tabIndex = 2`).
///
/// Includes timestamps, source and target names, bracketed ability tags,
/// critical markers, mitigation details (shield, absorb, miss, parry, deflect,
/// dodge, resist, block), CC/status triggers, and threat telemetry.
pub fn format_ui_event(
    now: Ms,
    event: &Event,
    unit_name: impl Fn(EntityId) -> String,
    ability_name: impl Fn(AbilityId) -> String,
    player_id: EntityId,
) -> Option<CombatLogUiLine> {
    let ts = format_chat_timestamp(now);
    let mk = |color_hex: &'static str, color_rgb: u32, body: String| CombatLogUiLine {
        tab_index: COMBAT_LOG_TAB_INDEX,
        color_hex,
        color_rgb,
        text: format!("[{ts}] {body}"),
    };
    let line = match *event {
        Event::Hit {
            by,
            on,
            ability,
            amount,
            critical,
            shielded,
            absorbed,
            periodic: _,
        } => {
            let dmg = amount / 100;
            let star = if critical { "*" } else { "" };
            let mut notes = String::new();
            if shielded {
                notes.push_str(" (Shielded)");
            }
            if absorbed > 0 {
                notes.push_str(&format!(" ({} absorbed)", absorbed / 100));
            }
            let (hex, rgb) = if on == player_id {
                ("FF5555", 0xFF5555)
            } else if critical {
                ("FFAA33", 0xFFAA33)
            } else {
                ("FFD966", 0xFFD966)
            };
            mk(
                hex,
                rgb,
                format!(
                    "{}'s [{}] hits {} for {dmg}{star}{notes}.",
                    unit_name(by),
                    ability_name(ability),
                    unit_name(on)
                ),
            )
        }
        Event::Healed {
            by,
            on,
            ability,
            amount,
            critical,
        } => {
            let heal = amount / 100;
            let star = if critical { "*" } else { "" };
            mk(
                "55FF77",
                0x55FF77,
                format!(
                    "{}'s [{}] heals {} for {heal}{star}.",
                    unit_name(by),
                    ability_name(ability),
                    unit_name(on)
                ),
            )
        }
        Event::Defended {
            by,
            on,
            ability,
            how,
        } => {
            let verb = match how {
                crate::Avoided::Miss => "misses",
                crate::Avoided::Parry => "is parried by",
                crate::Avoided::Deflect => "is deflected by",
                crate::Avoided::Dodge => "is dodged by",
            };
            mk(
                "99BBDD",
                0x99BBDD,
                format!(
                    "{}'s [{}] {verb} {}.",
                    unit_name(by),
                    ability_name(ability),
                    unit_name(on)
                ),
            )
        }
        Event::Resisted { by, on, ability } => mk(
            "99BBDD",
            0x99BBDD,
            format!(
                "{} resists {}'s [{}].",
                unit_name(on),
                unit_name(by),
                ability_name(ability)
            ),
        ),
        Event::Blocked {
            by,
            on,
            ability,
            amount,
            perfect,
        } => mk(
            if perfect { "FFEE66" } else { "99BBDD" },
            if perfect { 0xFFEE66 } else { 0x99BBDD },
            format!(
                "{} {} {} from {}'s [{}].",
                unit_name(on),
                if perfect {
                    "perfectly blocks"
                } else {
                    "blocks"
                },
                amount / 100,
                unit_name(by),
                ability_name(ability)
            ),
        ),
        Event::Avoided {
            by,
            on,
            ability,
            why,
        } => {
            let verb = match why {
                crate::Avoided::Miss => "misses",
                crate::Avoided::Parry => "is parried by",
                crate::Avoided::Deflect => "is deflected by",
                crate::Avoided::Dodge => "is dodged by",
            };
            mk(
                "99BBDD",
                0x99BBDD,
                format!(
                    "{}'s [{}] {verb} {}.",
                    unit_name(by),
                    ability_name(ability),
                    unit_name(on)
                ),
            )
        }
        Event::GuardBroken { who, by } => mk(
            "FF8844",
            0xFF8844,
            format!("{} breaks {}'s guard!", unit_name(by), unit_name(who)),
        ),
        Event::Bashed {
            by,
            on,
            interrupted,
        } => mk(
            "66CCFF",
            0x66CCFF,
            if interrupted {
                format!("{} bashes and interrupts {}!", unit_name(by), unit_name(on))
            } else {
                format!("{} bashes {}.", unit_name(by), unit_name(on))
            },
        ),
        Event::BrokeFree { who, .. } => mk(
            "66FFCC",
            0x66FFCC,
            format!("{} breaks free from crowd control!", unit_name(who)),
        ),
        Event::OffBalance { who, by, .. } => mk(
            "FFDD55",
            0xFFDD55,
            format!("{} sets {} Off-Balance!", unit_name(by), unit_name(who)),
        ),
        Event::Dodged { .. }
        | Event::Swing { .. }
        | Event::Shot { .. }
        | Event::ManeuverNotReady { .. }
        | Event::HeavyImpact { .. }
        | Event::BlockBuilt { .. }
        | Event::Headshot { .. } => {
            return None;
        }
        Event::Interrupted { who, ability, by } => mk(
            "66CCFF",
            0x66CCFF,
            format!(
                "{} interrupts {}'s [{}]!",
                unit_name(by),
                unit_name(who),
                ability_name(ability)
            ),
        ),
        Event::Stunned {
            who, by, ability, ..
        } => mk(
            "88CCFF",
            0x88CCFF,
            format!(
                "{} stuns {} with [{}].",
                unit_name(by),
                unit_name(who),
                ability_name(ability)
            ),
        ),
        Event::Silenced {
            who, by, ability, ..
        } => mk(
            "88CCFF",
            0x88CCFF,
            format!(
                "{} silences {} with [{}].",
                unit_name(by),
                unit_name(who),
                ability_name(ability)
            ),
        ),
        Event::KnockedDown {
            who, by, ability, ..
        } => mk(
            "88CCFF",
            0x88CCFF,
            format!(
                "{} knocks down {} with [{}].",
                unit_name(by),
                unit_name(who),
                ability_name(ability)
            ),
        ),
        Event::Slowed {
            who,
            by,
            ability,
            percent,
            ..
        } => mk(
            "88CCFF",
            0x88CCFF,
            format!(
                "{} slows {} by {percent}% with [{}].",
                unit_name(by),
                unit_name(who),
                ability_name(ability)
            ),
        ),
        Event::Taunted { who, by, ability } => mk(
            "FF9944",
            0xFF9944,
            format!(
                "{} taunts {} with [{}].",
                unit_name(by),
                unit_name(who),
                ability_name(ability)
            ),
        ),
        Event::ThreatSwitch {
            who,
            from,
            to,
            from_threat,
            to_threat,
            taunted,
        } => mk(
            "FF9944",
            0xFF9944,
            format!(
                "{} switches target from {} ({from_threat}) to {} ({to_threat}){}.",
                unit_name(who),
                unit_name(from),
                unit_name(to),
                if taunted { " [Taunted]" } else { "" }
            ),
        ),
        Event::ThreatHeld {
            who,
            on,
            by,
            held_threat,
            by_threat,
        } => mk(
            "CCAA77",
            0xCCAA77,
            format!(
                "{} holds target on {} ({held_threat} vs {} {by_threat}).",
                unit_name(who),
                unit_name(on),
                unit_name(by)
            ),
        ),
        Event::ResolveFull { who, until } => mk(
            "FFFFFF",
            0xFFFFFF,
            format!(
                "{}'s Resolve is full (CC immune for {:.1}s).",
                unit_name(who),
                until.saturating_sub(now) as f64 / 1000.0
            ),
        ),
        Event::Died { who } => mk(
            "FFAA44",
            0xFFAA44,
            format!("{} was defeated.", unit_name(who)),
        ),
        _ => return None,
    };
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_hit_and_timestamp_in_swtor_combat_log_style() {
        let ev = Event::Hit {
            by: EntityId(1),
            on: EntityId(2),
            ability: AbilityId(42),
            amount: 123_400,
            critical: true,
            shielded: false,
            absorbed: 0,
            periodic: false,
        };
        let line = format_event(
            3_661_250,
            &ev,
            |e| {
                if e.0 == 1 {
                    "Player".into()
                } else {
                    "Flesh Raider".into()
                }
            },
            |_| "Force Leap".into(),
        )
        .expect("formatted line");
        assert_eq!(
            line,
            "[01:01:01.250] [Player] [Flesh Raider] [Force Leap] [ApplyEffect: Damage] (1234*)"
        );
    }

    #[test]
    fn formats_ui_combat_log_lines_for_tab_two_with_mitigation_and_threat() {
        let player = EntityId(1);
        let foe = EntityId(2);
        let ab = AbilityId(42);
        let name = |e: EntityId| {
            if e == player {
                "Player".into()
            } else {
                "Flesh Raider".into()
            }
        };
        let ab_name = |_: AbilityId| "Force Leap".into();

        let hit = format_ui_event(
            65_000,
            &Event::Hit {
                by: foe,
                on: player,
                ability: ab,
                amount: 42_000,
                critical: true,
                shielded: true,
                absorbed: 10_000,
                periodic: false,
            },
            name,
            ab_name,
            player,
        )
        .expect("incoming hit line");
        assert_eq!(hit.tab_index, COMBAT_LOG_TAB_INDEX);
        assert_eq!(hit.color_hex, "FF5555");
        assert!(hit.text.starts_with("[00:01:05] "));
        assert!(hit.text.contains("[Force Leap]"));
        assert!(hit.text.contains("420*"));
        assert!(hit.text.contains("(Shielded)"));
        assert!(hit.text.contains("(100 absorbed)"));

        let threat = format_ui_event(
            70_000,
            &Event::ThreatSwitch {
                who: foe,
                from: EntityId(3),
                to: player,
                from_threat: 500,
                to_threat: 800,
                taunted: true,
            },
            name,
            ab_name,
            player,
        )
        .expect("threat switch line");
        assert_eq!(threat.tab_index, COMBAT_LOG_TAB_INDEX);
        assert_eq!(threat.color_hex, "FF9944");
        assert!(threat.text.contains("[Taunted]"));
        assert!(threat.text.contains("800"));

        let resolve = format_ui_event(
            75_000,
            &Event::ResolveFull {
                who: player,
                until: 83_000,
            },
            name,
            ab_name,
            player,
        )
        .expect("resolve full line");
        assert_eq!(resolve.tab_index, COMBAT_LOG_TAB_INDEX);
        assert!(resolve.text.contains("Resolve is full"));
    }
}
