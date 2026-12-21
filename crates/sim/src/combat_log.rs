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
        } => format!(
            "[{ts}] [{}] [{}] [{}] [ApplyEffect: Damage] ({} -blocked)",
            unit_name(by),
            unit_name(on),
            ability_name(ability),
            amount / 100
        ),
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
            who,
            by,
            ability,
            ..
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
        Event::Whiffed { .. } | Event::Staggered { .. } | Event::Telegraph { .. } => return None,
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
}
