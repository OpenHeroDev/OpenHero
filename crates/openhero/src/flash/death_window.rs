//! SWTOR's revive window: `ui_hud`'s `DeathWindow`, which loads
//! `bwaui_death` ("YOU HAVE BEEN DEFEATED", "How do you want to be
//! revived?") when the game turns it on.
//!
//! The game drives it with two calls: `onChangedDeathWindowEnabled(shown)`,
//! and `onChangedDeathWindowButtons(n, label, line, enabled, ability,
//! upsell tooltip, upsell args...)` for each of its six buttons (an empty
//! label hides one). A button sends `cmdRevivePlayer(ability)` back. The two
//! offered here are the player's own revive abilities, named from the
//! install: `abl.player.revive_at_medcenter` and `abl.player.revive`.
//!
//! Both buttons respect `sim::defeat::Defeat::remaining` (`RETURN_MS = 5000`),
//! and Field Revive additionally enforces Medical Probe charge counts,
//! restricted-zone locks, and escalating field-revive lockout timers.

use bevy::prelude::*;
use flash_hud::Value;

use super::Overlay;

/// The ability behind "Return to Medcenter".
pub(super) const MEDCENTER: &str = "abl.player.revive_at_medcenter";
/// The ability behind "Field Revive": where the player fell.
pub(super) const HERE: &str = "abl.player.revive";
/// The window's button slots (`DeathWindow.NUM_BUTTONS`).
const BUTTONS: usize = 6;
/// The buttons are sent again this often while the window is open, so they
/// fill in once its movie has loaded and timers tick down.
const RESEND_SECS: f32 = 0.25;

/// Escalating Medical Probe lockout durations (milliseconds) after consecutive
/// field revives within [`ESCALATION_RESET_MS`]:
/// 1st field revive = immediate (after `RETURN_MS`), 2nd = 2 min, 3rd = 5 min, 4th+ = 10 min.
pub(crate) const PROBE_LOCKOUT_MS: [u64; 4] = [0, 120_000, 300_000, 600_000];
/// Window of time (15 minutes) without a field revive after which escalation resets.
pub(crate) const ESCALATION_RESET_MS: u64 = 900_000;

/// Tracks Medical Probe charges, escalating cooldown lockouts, and zone restrictions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReviveGateState {
    /// Optional finite Medical Probe charges (`None` = unlimited subscriber revives).
    pub probe_charges: Option<u32>,
    /// Number of consecutive field revives used within [`ESCALATION_RESET_MS`].
    pub consecutive_field_revives: u32,
    /// Sim timestamp (ms) when Field Revive becomes available again.
    pub field_revive_ready_at_ms: u64,
    /// Sim timestamp (ms) of the last field revive, for escalation decay.
    pub last_field_revive_ms: Option<u64>,
    /// True when the player is in an encounter or zone that disallows Field Revive.
    pub restricted_zone: bool,
}

impl ReviveGateState {
    /// Remaining Medical Probe lockout time in milliseconds at sim time `now`.
    pub(crate) fn probe_cooldown_remaining(&self, now: u64) -> u64 {
        self.field_revive_ready_at_ms.saturating_sub(now)
    }

    /// Resets escalation if enough time has passed since the last field revive.
    pub(crate) fn decay_escalation(&mut self, now: u64) {
        if let Some(last) = self.last_field_revive_ms
            && now.saturating_sub(last) >= ESCALATION_RESET_MS
        {
            self.consecutive_field_revives = 0;
            self.last_field_revive_ms = None;
        }
    }

    /// Records a completed revive choice and updates Medical Probe charges and lockout.
    pub(crate) fn record_revive(&mut self, choice: sim::defeat::Choice, now: u64) {
        self.decay_escalation(now);
        match choice {
            sim::defeat::Choice::MedicalCenter => {
                // Returning to a Medical Center clears consecutive field-revive escalation.
                self.consecutive_field_revives = 0;
                self.last_field_revive_ms = None;
            }
            sim::defeat::Choice::Here => {
                if let Some(charges) = self.probe_charges.as_mut() {
                    *charges = charges.saturating_sub(1);
                }
                self.consecutive_field_revives = self.consecutive_field_revives.saturating_add(1);
                let tier =
                    (self.consecutive_field_revives as usize).min(PROBE_LOCKOUT_MS.len() - 1);
                let lockout_ms = PROBE_LOCKOUT_MS[tier];
                self.field_revive_ready_at_ms = now.saturating_add(lockout_ms);
                self.last_field_revive_ms = Some(now);
            }
        }
    }
}

/// Evaluated display state for one button in `bwaui_deathwindow.gfx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeathWindowButton {
    pub label: String,
    pub line: String,
    pub enabled: bool,
    pub ability: &'static str,
}

fn format_countdown_secs(ms: u64) -> String {
    let secs = ms.div_ceil(1_000);
    if secs >= 60 {
        let mins = secs / 60;
        let rem = secs % 60;
        if rem == 0 {
            format!("{mins}m")
        } else {
            format!("{mins}m {rem}s")
        }
    } else {
        format!("{secs}s")
    }
}

/// Evaluates whether a specific revive choice is currently permitted.
pub(crate) fn can_revive(
    choice: sim::defeat::Choice,
    defeat: &sim::defeat::Defeat,
    now: u64,
    gate: &ReviveGateState,
) -> bool {
    if !defeat.ready(now) {
        return false;
    }
    match choice {
        sim::defeat::Choice::MedicalCenter => true,
        sim::defeat::Choice::Here => {
            !gate.restricted_zone
                && gate.probe_charges.is_none_or(|c| c > 0)
                && gate.probe_cooldown_remaining(now) == 0
        }
    }
}

/// Computes the two Death Window buttons (Medcenter and Field Revive) with
/// live countdowns, Medical Probe lockouts, and enabled flags.
pub(crate) fn evaluate_buttons(
    defeat: &sim::defeat::Defeat,
    now: u64,
    gate: &ReviveGateState,
    names: &[String; 2],
) -> [DeathWindowButton; 2] {
    let wait_ms = defeat.remaining(now);

    let medcenter = if wait_ms > 0 {
        DeathWindowButton {
            label: names[0].clone(),
            line: format!("Available in {}", format_countdown_secs(wait_ms)),
            enabled: false,
            ability: MEDCENTER,
        }
    } else {
        DeathWindowButton {
            label: names[0].clone(),
            line: String::new(),
            enabled: true,
            ability: MEDCENTER,
        }
    };

    let probe_cd = gate.probe_cooldown_remaining(now);
    let here = if gate.restricted_zone {
        DeathWindowButton {
            label: names[1].clone(),
            line: "Unavailable in this area".to_string(),
            enabled: false,
            ability: HERE,
        }
    } else if gate.probe_charges == Some(0) {
        DeathWindowButton {
            label: names[1].clone(),
            line: "No Medical Probes remaining".to_string(),
            enabled: false,
            ability: HERE,
        }
    } else if wait_ms > 0 || probe_cd > 0 {
        let block_ms = wait_ms.max(probe_cd);
        let reason = if probe_cd > wait_ms {
            format!(
                "Medical Probe cooldown: {}",
                format_countdown_secs(block_ms)
            )
        } else {
            format!("Available in {}", format_countdown_secs(block_ms))
        };
        DeathWindowButton {
            label: names[1].clone(),
            line: reason,
            enabled: false,
            ability: HERE,
        }
    } else {
        let line = match gate.probe_charges {
            Some(charges) => format!("Medical Probes: {charges}"),
            None => String::new(),
        };
        DeathWindowButton {
            label: names[1].clone(),
            line,
            enabled: true,
            ability: HERE,
        }
    };

    [medcenter, here]
}

/// Builds a concise status hint line for the Bevy fallback defeat overlay.
#[allow(dead_code)]
pub(crate) fn bevy_defeat_hint(
    defeat: &sim::defeat::Defeat,
    now: u64,
    gate: &ReviveGateState,
) -> String {
    let names = [
        "Return to Medcenter".to_string(),
        "Field Revive".to_string(),
    ];
    let [med, here] = evaluate_buttons(defeat, now, gate, &names);
    let med_str = if med.enabled {
        "Enter: Revive at Medical Center".to_string()
    } else {
        format!("Medcenter: {}", med.line)
    };
    let here_str = if here.enabled {
        "H: Revive here".to_string()
    } else {
        format!("Field Revive: {}", here.line)
    };
    format!("{med_str}    {here_str}")
}

/// The revive choice a `cmdRevivePlayer` ability names.
pub(super) fn choice(ability: &str) -> Option<sim::defeat::Choice> {
    if ability.eq_ignore_ascii_case(MEDCENTER) {
        Some(sim::defeat::Choice::MedicalCenter)
    } else if ability.eq_ignore_ascii_case(HERE) {
        Some(sim::defeat::Choice::Here)
    } else {
        None
    }
}

/// The two buttons' labels from the install's string tables, falling back
/// to the same English names when the records can't be read.
fn labels(
    install: Option<&viewer::SharedInstall>,
    catalog: Option<&viewer::SharedCatalog>,
) -> [String; 2] {
    let fallback = ["Return to Medcenter", "Field Revive"];
    let mut out = fallback.map(String::from);
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return out;
    };
    for (slot, name) in [MEDCENTER, HERE].iter().enumerate() {
        let Ok(fields) = catalog.0.fields_by_name(&install.0, name) else {
            continue;
        };
        let ability = swtor_world::abilities::Ability::from_record(name, &fields);
        let Some(name_ref) = ability.name_ref.clone() else {
            continue;
        };
        let names = swtor_world::abilities::english_names(&install.0, &[(ability.id, name_ref)]);
        if let Some(found) = names.get(&ability.id).filter(|n| !n.trim().is_empty()) {
            out[slot] = found.clone();
        }
    }
    out
}

/// Shows the revive window while the player is defeated, fills its two
/// buttons with live lockout/timer gates, and hides it again once they are back.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync(
    overlay: Option<ResMut<Overlay>>,
    mut game: ResMut<crate::Game>,
    time: Res<Time>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    mut names: Local<Option<[String; 2]>>,
    mut resend: Local<f32>,
    mut gate: Local<ReviveGateState>,
    mut last_choice: Local<Option<sim::defeat::Choice>>,
) {
    let now = game.world.now;
    gate.decay_escalation(now);

    // Enforce revive gates on any pending revive request before sim consumes it.
    if let (Some(defeat), Some(req)) = (game.defeat, game.revive_choice) {
        if can_revive(req, &defeat, now, &gate) {
            *last_choice = Some(req);
        } else {
            game.revive_choice = None;
        }
    }

    let Some(mut o) = overlay else { return };
    if !o.shown {
        return;
    }
    let defeated = game.defeat.is_some();
    if defeated != o.death_window_open {
        if !defeated && let Some(chosen) = last_choice.take() {
            gate.record_revive(chosen, now);
        }
        o.death_window_open = defeated;
        o.thread
            .invoke("onChangedDeathWindowEnabled", vec![Value::Bool(defeated)]);
        *resend = 0.0;
    }
    let Some(defeat) = game.defeat else {
        return;
    };
    *resend -= time.delta_secs();
    if *resend > 0.0 {
        return;
    }
    *resend = RESEND_SECS;
    let names = names.get_or_insert_with(|| labels(install.as_deref(), catalog.as_deref()));
    let evaluated = evaluate_buttons(&defeat, now, &gate, names);
    for slot in 0..BUTTONS {
        let (label, line, enabled, ability) = match evaluated.get(slot) {
            Some(btn) => (
                btn.label.as_str(),
                btn.line.as_str(),
                btn.enabled,
                btn.ability,
            ),
            None => ("", "", false, ""),
        };
        o.thread.invoke(
            "onChangedDeathWindowButtons",
            vec![
                Value::Number((slot + 1) as f64),
                Value::String(label.into()),
                Value::String(line.into()),
                Value::Bool(enabled),
                Value::String(ability.into()),
                Value::Null,
            ],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use play::EntityId;
    use sim::defeat::{Choice, Defeat, RETURN_MS};

    fn test_names() -> [String; 2] {
        ["Return to Medcenter".into(), "Field Revive".into()]
    }

    #[test]
    fn each_button_names_its_revive() {
        assert_eq!(choice(MEDCENTER), Some(Choice::MedicalCenter));
        assert_eq!(choice(HERE), Some(Choice::Here));
        assert_eq!(choice("abl.player.something_else"), None);
    }

    #[test]
    fn death_window_medical_probe_lockout() {
        let names = test_names();
        let mut gate = ReviveGateState {
            probe_charges: Some(2),
            ..Default::default()
        };

        // Immediately on defeat (t = 1000), both buttons are disabled for RETURN_MS (5000ms).
        let defeat1 = Defeat::start(EntityId(1), 1_000, [0, 0, 0]);
        let btns = evaluate_buttons(&defeat1, 2_000, &gate, &names);
        assert!(!btns[0].enabled, "Medcenter disabled during RETURN_MS");
        assert!(!btns[1].enabled, "Field Revive disabled during RETURN_MS");
        assert!(btns[0].line.contains("4s"));
        assert!(!can_revive(Choice::MedicalCenter, &defeat1, 2_000, &gate));
        assert!(!can_revive(Choice::Here, &defeat1, 2_000, &gate));

        // After RETURN_MS elapses (t = 6000), both choices open and 2 probe charges remain.
        let btns_ready = evaluate_buttons(&defeat1, 6_000, &gate, &names);
        assert!(btns_ready[0].enabled);
        assert!(btns_ready[1].enabled);
        assert!(btns_ready[1].line.contains("2"));
        assert!(can_revive(Choice::Here, &defeat1, 6_000, &gate));

        // Using Field Revive consumes 1 charge and starts the 2-minute escalation lockout.
        gate.record_revive(Choice::Here, 6_000);
        assert_eq!(gate.probe_charges, Some(1));
        assert_eq!(gate.consecutive_field_revives, 1);
        assert_eq!(gate.field_revive_ready_at_ms, 6_000 + PROBE_LOCKOUT_MS[1]);

        // Second death 20s later: Medcenter opens after RETURN_MS, Field Revive stays locked.
        let defeat2 = Defeat::start(EntityId(1), 26_000, [0, 0, 0]);
        let t_after_wait = 26_000 + RETURN_MS;
        let btns2 = evaluate_buttons(&defeat2, t_after_wait, &gate, &names);
        assert!(btns2[0].enabled, "Medcenter available after RETURN_MS");
        assert!(
            !btns2[1].enabled,
            "Field Revive locked by Medical Probe cooldown"
        );
        assert!(btns2[1].line.contains("Medical Probe cooldown"));
        assert!(!can_revive(Choice::Here, &defeat2, t_after_wait, &gate));

        // Once the lockout expires, the second Field Revive uses the last charge and escalates to 5 min.
        let t_unlocked = gate.field_revive_ready_at_ms;
        assert!(can_revive(Choice::Here, &defeat2, t_unlocked, &gate));
        gate.record_revive(Choice::Here, t_unlocked);
        assert_eq!(gate.probe_charges, Some(0));
        assert_eq!(gate.consecutive_field_revives, 2);
        assert_eq!(
            gate.field_revive_ready_at_ms,
            t_unlocked + PROBE_LOCKOUT_MS[2]
        );

        // Third death after lockout: 0 charges left disables Field Revive permanently until refilled.
        let t_later = gate.field_revive_ready_at_ms + 10_000;
        let defeat3 = Defeat::start(EntityId(1), t_later, [0, 0, 0]);
        let btns3 = evaluate_buttons(&defeat3, t_later + RETURN_MS, &gate, &names);
        assert!(btns3[0].enabled);
        assert!(!btns3[1].enabled);
        assert!(btns3[1].line.contains("No Medical Probes"));

        // Reviving at Medcenter clears consecutive escalation.
        gate.record_revive(Choice::MedicalCenter, t_later + RETURN_MS);
        assert_eq!(gate.consecutive_field_revives, 0);
    }

    #[test]
    fn restricted_zone_blocks_field_revive_and_formats_bevy_hint() {
        let gate = ReviveGateState {
            restricted_zone: true,
            ..Default::default()
        };
        let defeat = Defeat::start(EntityId(1), 0, [0, 0, 0]);
        assert!(can_revive(Choice::MedicalCenter, &defeat, RETURN_MS, &gate));
        assert!(!can_revive(Choice::Here, &defeat, RETURN_MS, &gate));
        let hint = bevy_defeat_hint(&defeat, RETURN_MS, &gate);
        assert!(hint.contains("Enter: Revive at Medical Center"));
        assert!(hint.contains("Unavailable in this area"));
    }
}
