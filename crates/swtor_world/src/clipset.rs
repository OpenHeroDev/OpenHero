//! Which of a body type's clips plays each movement and combat role.
//!
//! The install names its humanoid clips by a fixed pattern, so a role is
//! found by name rather than written down per body type:
//!
//! - `mv_…` clips move the character: `mv_walk_forward`, `mv_run_left`,
//!   `mv_jump_start`. With a weapon drawn out of combat they carry the
//!   weapon's token (`mv_saber_walk_forward_01`), and in combat they carry
//!   `cb_` as well (`mv_cb_saber_walk_forward`).
//! - `cb_…` clips are combat: idles, draws and sheathes, attacks and parries
//!   (`cb_saber_normal_to_combat`, `cb_saber_parry_north_right`).
//! - `dg_…` clips are damage: reactions, knockdowns, get-ups and deaths
//!   (`dg_death_back`, `dg_getup_front_right_1`).
//! - `cc_…` clips are conversation and standing idles (`cc_stand_idle_1`).
//!
//! Each role lists the names it accepts in order, and the first one the
//! body type has wins. A trailing `_1` or `_01` is tried after each bare
//! name, because the install numbers some clips and not others. A role the
//! body type has no clip for is reported as missing, so a gap is visible
//! before anything is drawn.

use std::collections::BTreeSet;

/// How the character holds its weapon. The token is the one the install's
/// clip names use for that weapon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Weapon {
    /// No weapon in hand: unarmed fighting, and the plain walking clips.
    Unarmed,
    /// One lightsaber or sword.
    Saber,
    /// A lightsaber in each hand.
    DualSaber,
    /// A double-bladed lightsaber or a staff.
    Staff,
    Pistol,
    DualPistol,
    Rifle,
    /// The trooper's assault cannon (`bfg` in the clip names).
    Cannon,
}

impl Weapon {
    pub const ALL: [Weapon; 8] = [
        Weapon::Unarmed,
        Weapon::Saber,
        Weapon::DualSaber,
        Weapon::Staff,
        Weapon::Pistol,
        Weapon::DualPistol,
        Weapon::Rifle,
        Weapon::Cannon,
    ];

    /// The token the clip names use.
    pub fn token(self) -> &'static str {
        match self {
            Weapon::Unarmed => "unarmed",
            Weapon::Saber => "saber",
            Weapon::DualSaber => "2saber",
            Weapon::Staff => "pole",
            Weapon::Pistol => "pistol",
            Weapon::DualPistol => "2pistol",
            Weapon::Rifle => "rifle",
            Weapon::Cannon => "bfg",
        }
    }

    /// The value of the action table's `Weapon` input for this weapon, as
    /// its conditions write it.
    pub fn table_value(self) -> &'static str {
        match self {
            Weapon::Unarmed => "Unarmed",
            Weapon::Saber => "Saber",
            Weapon::DualSaber => "DualSaber",
            Weapon::Staff => "Polearm",
            Weapon::Pistol => "Pistol",
            Weapon::DualPistol => "DualPistol",
            Weapon::Rifle => "Rifle",
            Weapon::Cannon => "BFG",
        }
    }
}

/// A clip's job in movement or combat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    Idle,
    WalkForward,
    WalkBack,
    RunForward,
    RunBack,
    RunLeft,
    RunRight,
    Sprint,
    TurnLeft,
    TurnRight,
    StartWalk,
    StopWalk,
    StartRun,
    StopRun,
    JumpStart,
    JumpAir,
    JumpLand,
    RunJumpLand,
    Fall,
    HardLand,
    /// Combat only: taking the weapon out.
    Draw,
    /// Combat only: putting the weapon away.
    Sheathe,
    /// Combat only: a blocked or parried blow.
    Parry,
    /// A hit that lands.
    Hurt,
    /// A critical hit that lands.
    HurtCrit,
    Knockdown,
    GetUpFromBack,
    GetUpFromFront,
    /// Combat only: the plain attack (a saber swing, a blaster shot).
    Attack,
    /// Combat only: the three special attacks the clip names number
    /// (`sp1`, `sp2`, `sp3`), or a heavier shot for a gun.
    Special1,
    Special2,
    Special3,
    /// Combat only: a kick, or a blow with the weapon for a gun.
    Kick,
    /// Combat only: a leap or charge at the target.
    Charge,
    /// A Force push or throw with one hand.
    ForcePush,
    /// Force lightning from one hand.
    ForceLightning,
}

impl Role {
    pub const ALL: [Role; 36] = [
        Role::Idle,
        Role::WalkForward,
        Role::WalkBack,
        Role::RunForward,
        Role::RunBack,
        Role::RunLeft,
        Role::RunRight,
        Role::Sprint,
        Role::TurnLeft,
        Role::TurnRight,
        Role::StartWalk,
        Role::StopWalk,
        Role::StartRun,
        Role::StopRun,
        Role::JumpStart,
        Role::JumpAir,
        Role::JumpLand,
        Role::RunJumpLand,
        Role::Fall,
        Role::HardLand,
        Role::Draw,
        Role::Sheathe,
        Role::Parry,
        Role::Hurt,
        Role::HurtCrit,
        Role::Knockdown,
        Role::GetUpFromBack,
        Role::GetUpFromFront,
        Role::Attack,
        Role::Special1,
        Role::Special2,
        Role::Special3,
        Role::Kick,
        Role::Charge,
        Role::ForcePush,
        Role::ForceLightning,
    ];

    /// Whether the role is one of the attacks.
    pub fn attack(self) -> bool {
        matches!(
            self,
            Role::Attack
                | Role::Special1
                | Role::Special2
                | Role::Special3
                | Role::Kick
                | Role::Charge
                | Role::ForcePush
                | Role::ForceLightning
        )
    }
}

/// Which set of clips a character is moving with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stance {
    /// Weapon away, out of combat.
    Normal,
    /// Weapon drawn, out of combat.
    Ready(Weapon),
    /// Weapon drawn, in combat.
    Combat(Weapon),
}

/// The names a role accepts in a stance, in the order they are tried.
/// `{s}` stands for the weapon's token.
fn candidates(stance: Stance, role: Role) -> Vec<String> {
    use Role::*;
    let (weapon, pattern): (Option<Weapon>, &[&str]) = match stance {
        Stance::Normal => (
            None,
            match role {
                Idle => &[
                    "cc_stand_idle",
                    "mv_walk_stop_wait_idle",
                    "dl_idle",
                    "ex_idle",
                ],
                WalkForward => &["mv_walk_forward"],
                WalkBack => &["mv_walk_back"],
                RunForward => &["mv_run_forward"],
                RunBack => &["mv_run_back"],
                RunLeft => &["mv_run_left"],
                RunRight => &["mv_run_right"],
                Sprint => &["mv_run_sprint_forward", "mv_sprint_forward"],
                TurnLeft => &["mv_turn_left_90", "mv_turn_normal_to_90_ccw"],
                TurnRight => &["mv_turn_right_90", "mv_turn_normal_to_90_cw"],
                StartWalk => &["mv_walk_normal_enter"],
                StopWalk => &["mv_walk_normal_exit"],
                StartRun => &["mv_run_enter"],
                StopRun => &["mv_run_exit"],
                JumpStart => &["mv_jump_start"],
                JumpAir => &["mv_jump_mid_idle", "mv_jump_mid"],
                JumpLand => &["mv_jump_end"],
                RunJumpLand => &["mv_run_jump_end"],
                Fall => &["mv_fall"],
                HardLand => &["mv_hard_land"],
                // The creature and droid names come last: `dg_damage_1`,
                // `dg_knock_down` and `dg_getup_1`.
                Hurt => &["dg_normal", "dg_right", "dg_damage"],
                HurtCrit => &["dg_unarmed_crit_damage_right", "dg_crit_damage"],
                Knockdown => &["dg_knockdown", "dg_knock_down"],
                GetUpFromBack => &["dg_getup_back_right", "dg_getup"],
                GetUpFromFront => &["dg_getup_front_right", "dg_getup"],
                Draw | Sheathe | Parry | Attack | Special1 | Special2 | Special3 | Kick
                | Charge | ForcePush | ForceLightning => &[],
            },
        ),
        Stance::Ready(w) => (
            Some(w),
            match role {
                WalkForward => &["mv_{s}_walk_forward"],
                WalkBack => &["mv_{s}_walk_back"],
                RunForward => &["mv_{s}_run_forward"],
                RunBack => &["mv_{s}_run_back"],
                Sprint => &["mv_{s}_sprint_forward", "mv_{s}_run_sprint"],
                // Turns, starts and stops fall back to the plain clips,
                // which several weapons share.
                TurnLeft => &[
                    "mv_{s}_turn_retracted_ccw_90",
                    "mv_{s}_stealth_turn_ccw_90",
                    "mv_turn_left_90",
                ],
                TurnRight => &[
                    "mv_{s}_turn_retracted_cw_90",
                    "mv_{s}_stealth_turn_cw_90",
                    "mv_turn_right_90",
                ],
                StartWalk => &["mv_{s}_ready_walk_enter", "mv_walk_normal_enter"],
                StopWalk => &["mv_{s}_ready_walk_exit", "mv_walk_normal_exit"],
                StartRun => &["mv_{s}_ready_run_enter", "mv_run_enter"],
                StopRun => &["mv_{s}_ready_run_exit", "mv_run_exit"],
                JumpStart => &["mv_{s}_jump_start"],
                JumpAir => &["mv_{s}_jump_mid_idle", "mv_{s}_jump_mid"],
                JumpLand => &["mv_{s}_jump_end"],
                RunJumpLand => &["mv_{s}_run_jump_end"],
                Fall => &["mv_{s}_fall"],
                HardLand => &["mv_{s}_hard_land"],
                _ => &[],
            },
        ),
        Stance::Combat(w) => (
            Some(w),
            match role {
                Idle => &[
                    "cb_{s}_idle_right",
                    "cb_{s}_idle",
                    "cb_{s}_idle_knight",
                    "cb_knight_{s}_idle",
                    "cb_ready",
                ],
                // A single saber moves with the generic combat clips
                // (`mv_cb_walk_forward`), so they are every weapon's last
                // choice.
                WalkForward => &["mv_cb_{s}_walk_forward", "mv_cb_walk_forward"],
                WalkBack => &["mv_cb_{s}_walk_back", "mv_cb_walk_back"],
                RunForward => &["mv_cb_{s}_run_forward", "mv_cb_run_forward"],
                RunBack => &["mv_cb_{s}_run_back", "mv_cb_run_back"],
                TurnLeft => &[
                    "mv_cb_{s}_turn_ccw_90_right",
                    "mv_cb_{s}_turn_ccw_90",
                    "mv_cb_turn_ccw_90_right",
                    "mv_cb_turn_ccw_90",
                ],
                TurnRight => &[
                    "mv_cb_{s}_turn_cw_90_right",
                    "mv_cb_{s}_turn_cw_90",
                    "mv_cb_turn_cw_90_right",
                    "mv_cb_turn_cw_90",
                ],
                Draw => &[
                    "cb_{s}_normal_to_combat",
                    "cb_{s}_normal_to_combat_2",
                    "mv_cb_{s}_normal_to_combat",
                    "cb_enter",
                ],
                Sheathe => &[
                    "cb_{s}_combat_to_normal",
                    "mv_cb_{s}_combat_to_normal",
                    "cb_exit",
                ],
                Parry => &["cb_{s}_parry_north_right", "cb_knight_{s}_parry"],
                Hurt => &["dg_{s}_2h_damage", "dg_{s}", "dg_normal", "dg_damage"],
                HurtCrit => &[
                    "dg_{s}_crit_damage_right",
                    "dg_unarmed_crit_damage_right",
                    "dg_crit_damage",
                ],
                // Creatures and droids attack with `cb_attack_<n>` (1, 2, 4,
                // 5 and 6 in every folder), `cb_sp_attack_<n>` (1 and 2) and
                // `cb_crit_attack_<n>` (1 and 2), whatever their weapon.
                Attack => &[
                    "cb_{s}_attack_right",
                    "cb_{s}_fire",
                    "cb_{s}_attack",
                    "cb_attack",
                ],
                Special1 => &[
                    "cb_{s}_sp1_attack_right",
                    "cb_{s}_fire_big",
                    "cb_{s}_crit_attack_right",
                    "cb_sp_attack",
                ],
                Special2 => &[
                    "cb_{s}_sp2_attack_right",
                    "cb_{s}_fire_big_2",
                    "cb_{s}_crit_attack",
                    "cb_sp_attack_2",
                ],
                Special3 => &[
                    "cb_{s}_sp3_attack_right",
                    "cb_{s}_crit_attack",
                    "cb_{s}_kill_attack_right",
                    "cb_crit_attack",
                ],
                Kick => &[
                    "cb_{s}_kick_attack_right",
                    "cb_{s}_attack",
                    "cb_unarmed_attack_right",
                    "cb_crit_attack_2",
                ],
                Charge => &["cb_{s}_charge", "cb_{s}_dash_attack", "cb_attack_lunge"],
                ForcePush => &["fp_force_push", "fp_force_project"],
                ForceLightning => &["fp_1h_elect_instant_right"],
                _ => &[],
            },
        ),
    };
    let token = weapon.map_or("", Weapon::token);
    pattern.iter().map(|p| p.replace("{s}", token)).collect()
}

/// The clips one body type has for one stance, by role.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClipSet {
    /// The clip found for each role, in [`Role::ALL`] order. Roles the
    /// stance does not use are left out.
    pub found: Vec<(Role, String)>,
    /// Roles the stance uses but the body type has no clip for.
    pub missing: Vec<Role>,
}

impl ClipSet {
    pub fn get(&self, role: Role) -> Option<&str> {
        self.found
            .iter()
            .find(|(r, _)| *r == role)
            .map(|(_, name)| name.as_str())
    }
}

/// The first of `names` the body type has, trying `_1` and `_01` after each.
fn first_present(clips: &BTreeSet<String>, names: &[String]) -> Option<String> {
    names.iter().find_map(|name| {
        [name.clone(), format!("{name}_1"), format!("{name}_01")]
            .into_iter()
            .find(|n| clips.contains(n))
    })
}

/// The clip set for `stance`, from the names of one body type's clips (bare
/// names, such as `mv_walk_forward`).
pub fn clip_set(clips: &BTreeSet<String>, stance: Stance) -> ClipSet {
    let mut set = ClipSet::default();
    for role in Role::ALL {
        let names = candidates(stance, role);
        if names.is_empty() {
            continue;
        }
        match first_present(clips, &names) {
            Some(name) => set.found.push((role, name)),
            None => set.missing.push(role),
        }
    }
    set
}

/// The body type's death clips: `dg_death_<n>`, `dg_death_back`,
/// `dg_death_front` and the ranged ones, in name order. Poses and twitches
/// (`dg_death_back_pose`) are what a body holds after a death clip ends and
/// are left out.
pub fn deaths(clips: &BTreeSet<String>) -> Vec<String> {
    clips
        .iter()
        .filter(|n| n.starts_with("dg_death_"))
        .filter(|n| !n.contains("pose") && !n.contains("twitch"))
        .cloned()
        .collect()
}

/// The pose a body holds after dying on its back or its front.
pub fn death_pose(clips: &BTreeSet<String>, on_back: bool) -> Option<String> {
    let name = if on_back {
        "dg_death_back_pose"
    } else {
        "dg_death_front_pose"
    };
    clips.contains(name).then(|| name.to_string())
}

/// Whether a folder's clips follow the creature and droid naming:
/// `cb_ready_<n>` for the combat idle and `cb_attack_<n>` for the attacks.
/// Such a body plays its attacks and reactions on its whole body, because
/// it has no upper body to split off the way a humanoid does.
pub fn is_creature(clips: &BTreeSet<String>) -> bool {
    clips.contains("cb_ready_1") && clips.contains("cb_attack_1")
}

/// The bare names of the clips under one animation folder (`humanoid/bmanew`),
/// from the install's clip paths, one a line, as
/// [`crate::clips::game_clip_names`] gives them.
pub fn folder_clips(paths: &str, folder: &str) -> BTreeSet<String> {
    let prefix = format!("/resources/anim/{}/", folder.trim_matches('/'));
    paths
        .lines()
        .filter_map(|p| p.strip_prefix(&prefix))
        .filter(|rest| !rest.contains('/'))
        .filter_map(|rest| rest.strip_suffix(".jba"))
        .map(str::to_string)
        .collect()
}

/// SWTOR incapacitation and stun clip families (`Damage|Incapacitations`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum IncapKind {
    #[default]
    Stun,
    StunKneel,
    Choke,
    Shock,
    Carbonize,
    Lift,
    Burn,
    Blind,
    Aural,
    Drain,
    Cower,
    ForceCrush,
    Net,
    Neural,
    Sick,
}

impl IncapKind {
    /// Maps an `epp` `PlayStunAnim` action name (`DamageShock`, `SpecialDamageChoke`,
    /// `DamageCarbonize`, etc.) to its clip family.
    pub fn from_action_name(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        if lower.contains("choke") {
            Some(IncapKind::Choke)
        } else if lower.contains("shock") || lower.contains("elect") {
            Some(IncapKind::Shock)
        } else if lower.contains("carbon") || lower.contains("freeze") {
            Some(IncapKind::Carbonize)
        } else if lower.contains("lift") || lower.contains("cyclone") || lower.contains("whirlwind")
        {
            Some(IncapKind::Lift)
        } else if lower.contains("burn") {
            Some(IncapKind::Burn)
        } else if lower.contains("blind") {
            Some(IncapKind::Blind)
        } else if lower.contains("aural") {
            Some(IncapKind::Aural)
        } else if lower.contains("drain") {
            Some(IncapKind::Drain)
        } else if lower.contains("cower") || lower.contains("fear") {
            Some(IncapKind::Cower)
        } else if lower.contains("crush") {
            Some(IncapKind::ForceCrush)
        } else if lower.contains("net") || lower.contains("ensnare") {
            Some(IncapKind::Net)
        } else if lower.contains("neural") || lower.contains("mind") || lower.contains("sleep") {
            Some(IncapKind::Neural)
        } else if lower.contains("sick") {
            Some(IncapKind::Sick)
        } else if lower.contains("kneel") {
            Some(IncapKind::StunKneel)
        } else if lower.contains("stun") || lower.contains("incap") {
            Some(IncapKind::Stun)
        } else {
            None
        }
    }
}

/// Returns the `(start, loop, end)` clip names in `humanoid/*` for `kind`.
pub fn incap_clips(kind: IncapKind) -> (&'static str, &'static str, &'static str) {
    match kind {
        IncapKind::Stun => (
            "dg_incap_stun_start",
            "dg_incap_stun_loop",
            "dg_incap_stun_end",
        ),
        IncapKind::StunKneel => (
            "dg_incap_stun_kneel_enter",
            "dg_incap_stun_kneel_loop",
            "dg_incap_stun_kneel_end",
        ),
        IncapKind::Choke => (
            "dg_incap_choke_start",
            "dg_incap_choke_loop",
            "dg_incap_choke_exit",
        ),
        IncapKind::Shock => (
            "dg_incap_shock_start",
            "dg_incap_shock_loop",
            "dg_incap_shock_end",
        ),
        IncapKind::Carbonize => (
            "dg_incap_carbonize_start",
            "dg_incap_carbonize_loop",
            "dg_incap_carbonize_end",
        ),
        IncapKind::Lift => (
            "dg_incap_lift_start",
            "dg_incap_lift_loop",
            "dg_incap_lift_end_1",
        ),
        IncapKind::Burn => (
            "dg_incap_burn_start",
            "dg_incap_burn_loop",
            "dg_incap_burn_end",
        ),
        IncapKind::Blind => (
            "dg_incap_blind_start",
            "dg_incap_blind_loop",
            "dg_incap_blind_end",
        ),
        IncapKind::Aural => (
            "dg_incap_aural_start",
            "dg_incap_aural_loop",
            "dg_incap_aural_end",
        ),
        IncapKind::Drain => (
            "dg_incap_drain_start",
            "dg_incap_drain_loop",
            "dg_incap_drain_end",
        ),
        IncapKind::Cower => (
            "dg_incap_cower_start",
            "dg_incap_cower_loop",
            "dg_incap_cower_end",
        ),
        IncapKind::ForceCrush => (
            "dg_incap_force_crush_start",
            "dg_incap_force_crush_loop",
            "dg_incap_force_crush_end",
        ),
        IncapKind::Net => (
            "dg_incap_net_start",
            "dg_incap_net_loop",
            "dg_incap_net_end",
        ),
        IncapKind::Neural => (
            "dg_incap_neural_start",
            "dg_incap_neural_loop",
            "dg_incap_neural_end",
        ),
        IncapKind::Sick => (
            "dg_incap_sick_loop",
            "dg_incap_sick_loop",
            "dg_incap_sick_end",
        ),
    }
}

/// The clip token of a weapon that has cover clips. SWTOR has them for one
/// blaster pistol, two blaster pistols and a rifle.
fn cover_token(weapon: Weapon) -> Option<&'static str> {
    matches!(weapon, Weapon::Pistol | Weapon::DualPistol | Weapon::Rifle).then(|| weapon.token())
}

/// The idle clips of a body that hides in cover, in the order they are
/// preferred. The first three are the low crouch and its variations. The last
/// one stands beside a corner, and serves a body type without the crouch. The
/// list is empty for a weapon without cover clips.
pub fn cover_idle_clips(weapon: Weapon) -> Vec<String> {
    let Some(tok) = cover_token(weapon) else {
        return Vec::new();
    };
    let mut clips: Vec<String> = (1..=COVER_IDLE_VARIANTS)
        .map(|n| format!("cb_{tok}_cover_crouch_hide_idle_{n}"))
        .collect();
    clips.push(match weapon {
        Weapon::Rifle => "cb_rifle_cover_hide_idle_right_1".to_string(),
        _ => format!("cb_{tok}_cover_idle_right_1"),
    });
    clips
}

/// How many crouched cover idles each weapon has.
pub const COVER_IDLE_VARIANTS: usize = 3;

/// The idle clip of a body that aims a gun with both hands. In cover it is
/// the pose the body rises to when it shoots over the edge.
pub fn aim_idle_clip(weapon: Weapon) -> Option<&'static str> {
    match weapon {
        Weapon::Pistol => Some("cb_pistol_2h_idle_1"),
        Weapon::DualPistol => Some("cb_2pistol_2h_idle_1"),
        Weapon::Rifle => Some("cb_rifle_sniper_idle_1"),
        _ => None,
    }
}

/// The clip that drops a standing body into the cover crouch.
pub fn cover_enter_clip(weapon: Weapon) -> Option<String> {
    cover_token(weapon).map(|tok| format!("cb_{tok}_cover_crouch_enter_far"))
}

/// The dive roll that ends in the cover crouch. `dir` is `forward`, `back`,
/// `left` or `right`, seen from where the body faces.
pub fn cover_roll_clip(weapon: Weapon, dir: &str) -> Option<String> {
    cover_token(weapon).map(|tok| format!("cb_dive_roll_{tok}_crouch_{dir}_01"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_clips_follow_the_weapon() {
        assert_eq!(
            cover_idle_clips(Weapon::DualPistol),
            [
                "cb_2pistol_cover_crouch_hide_idle_1",
                "cb_2pistol_cover_crouch_hide_idle_2",
                "cb_2pistol_cover_crouch_hide_idle_3",
                "cb_2pistol_cover_idle_right_1",
            ]
        );
        assert_eq!(
            cover_idle_clips(Weapon::Rifle)[3],
            "cb_rifle_cover_hide_idle_right_1"
        );
        assert_eq!(
            cover_roll_clip(Weapon::Rifle, "left").as_deref(),
            Some("cb_dive_roll_rifle_crouch_left_01")
        );
        assert_eq!(
            cover_enter_clip(Weapon::Pistol).as_deref(),
            Some("cb_pistol_cover_crouch_enter_far")
        );
        for weapon in [
            Weapon::Unarmed,
            Weapon::Saber,
            Weapon::DualSaber,
            Weapon::Staff,
            Weapon::Cannon,
        ] {
            assert!(cover_idle_clips(weapon).is_empty());
            assert_eq!(cover_roll_clip(weapon, "forward"), None);
            assert_eq!(cover_enter_clip(weapon), None);
            assert_eq!(aim_idle_clip(weapon), None);
        }
    }

    fn names(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn finds_each_role_by_the_install_naming_pattern() {
        let clips = names(&[
            "cc_stand_idle_1",
            "mv_walk_forward",
            "mv_run_left",
            "mv_saber_walk_forward_01",
            "mv_cb_saber_walk_forward",
            "cb_saber_normal_to_combat",
            "cb_saber_idle_knight",
            "dg_saber_crit_damage_right",
            "dg_death_1",
            "dg_death_back",
            "dg_death_back_pose",
            "dg_death_back_twitch_a",
        ]);
        let normal = clip_set(&clips, Stance::Normal);
        assert_eq!(normal.get(Role::Idle), Some("cc_stand_idle_1"));
        assert_eq!(normal.get(Role::WalkForward), Some("mv_walk_forward"));
        assert_eq!(normal.get(Role::RunLeft), Some("mv_run_left"));
        assert!(normal.missing.contains(&Role::JumpStart));
        assert!(
            !normal.missing.contains(&Role::Draw),
            "normal has no draw role"
        );

        let ready = clip_set(&clips, Stance::Ready(Weapon::Saber));
        assert_eq!(
            ready.get(Role::WalkForward),
            Some("mv_saber_walk_forward_01")
        );

        let combat = clip_set(&clips, Stance::Combat(Weapon::Saber));
        assert_eq!(
            combat.get(Role::WalkForward),
            Some("mv_cb_saber_walk_forward")
        );
        assert_eq!(combat.get(Role::Draw), Some("cb_saber_normal_to_combat"));
        assert_eq!(combat.get(Role::Idle), Some("cb_saber_idle_knight"));
        assert_eq!(
            combat.get(Role::HurtCrit),
            Some("dg_saber_crit_damage_right")
        );

        assert_eq!(deaths(&clips), vec!["dg_death_1", "dg_death_back"]);
        assert_eq!(
            death_pose(&clips, true).as_deref(),
            Some("dg_death_back_pose")
        );
        assert_eq!(death_pose(&clips, false), None);
    }

    #[test]
    fn a_creature_folder_fills_the_combat_roles_with_its_own_names() {
        let clips = names(&[
            "mv_walk_forward",
            "cb_ready_1",
            "cb_enter",
            "cb_exit",
            "cb_attack_1",
            "cb_attack_2",
            "cb_sp_attack_1",
            "cb_sp_attack_2",
            "cb_crit_attack_1",
            "cb_crit_attack_2",
            "dg_damage_1",
            "dg_crit_damage_1",
            "dg_knock_down",
            "dg_getup_1",
            "mv_cb_turn_cw_90",
            "dg_death_1",
            "dg_death_pose_1",
        ]);
        assert!(is_creature(&clips));
        let combat = clip_set(&clips, Stance::Combat(Weapon::Unarmed));
        assert_eq!(combat.get(Role::Idle), Some("cb_ready_1"));
        assert_eq!(combat.get(Role::Draw), Some("cb_enter"));
        assert_eq!(combat.get(Role::Sheathe), Some("cb_exit"));
        assert_eq!(combat.get(Role::Attack), Some("cb_attack_1"));
        assert_eq!(combat.get(Role::Special1), Some("cb_sp_attack_1"));
        assert_eq!(combat.get(Role::Special2), Some("cb_sp_attack_2"));
        assert_eq!(combat.get(Role::Special3), Some("cb_crit_attack_1"));
        assert_eq!(combat.get(Role::Kick), Some("cb_crit_attack_2"));
        assert_eq!(combat.get(Role::Hurt), Some("dg_damage_1"));
        assert_eq!(combat.get(Role::HurtCrit), Some("dg_crit_damage_1"));
        assert_eq!(combat.get(Role::TurnRight), Some("mv_cb_turn_cw_90"));
        let normal = clip_set(&clips, Stance::Normal);
        assert_eq!(normal.get(Role::Knockdown), Some("dg_knock_down"));
        assert_eq!(normal.get(Role::GetUpFromBack), Some("dg_getup_1"));
        assert_eq!(deaths(&clips), vec!["dg_death_1"]);
        assert!(!is_creature(&names(&[
            "cc_stand_idle_1",
            "cb_saber_attack_right_1"
        ])));
    }

    #[test]
    fn reads_one_folders_bare_names() {
        let paths = "/resources/anim/humanoid/bmanew/mv_walk_forward.jba\n\
                     /resources/anim/humanoid/bfnnew/mv_walk_forward.jba\n\
                     /resources/anim/humanoid/bmanew/sub/x.jba\n";
        assert_eq!(
            folder_clips(paths, "humanoid/bmanew"),
            names(&["mv_walk_forward"])
        );
    }

    #[test]
    fn incapacitations_name_their_clips() {
        assert_eq!(
            IncapKind::from_action_name("SpecialDamageChoke"),
            Some(IncapKind::Choke)
        );
        assert_eq!(
            incap_clips(IncapKind::Shock),
            (
                "dg_incap_shock_start",
                "dg_incap_shock_loop",
                "dg_incap_shock_end"
            )
        );
    }
}
