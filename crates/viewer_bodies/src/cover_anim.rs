//! Cover on a character's body: which idle it takes, and the dive roll to a
//! cover spot.
//!
//! The simulation decides who is in cover (`Unit::in_cover`), at which spot
//! (`Unit::cover_point`) and how the spot faces (`Unit::cover_facing_deg`).
//! The program that moves the player also turns the player to that facing.
//! The body follows those fields every frame, so a stun or a knockdown that
//! interrupts the pose does not make it lose its cover. Cover works in every
//! combat style, so nothing here asks for a rule.

use std::collections::BTreeSet;

use bevy::prelude::*;
use swtor_world::clipset::{COVER_IDLE_VARIANTS, Weapon, aim_idle_clip, cover_idle_clips};

use crate::action_anim::{RollDir, find_aim_clip};

/// How long a body in cover stays up after its last shot, in seconds, so that
/// it does not duck between two shots.
pub const RISE_LINGER_SECS: f32 = 0.6;

/// The leap that carries a body to its cover spot, as it stands now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverLeap {
    /// When the leap started, in simulation milliseconds. It tells one leap
    /// from the next.
    pub start: u64,
    /// Seconds since the start.
    pub elapsed: f32,
    /// The whole length in seconds.
    pub duration: f32,
    /// Which way the body rolls, seen from the way the spot faces.
    pub dir: RollDir,
}

/// What the simulation says about one body's cover and aim.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CoverSeen {
    pub in_cover: bool,
    pub can_take_cover: bool,
    pub aiming: bool,
    /// The leap to a cover spot, while it lasts. An ability's own leap is not
    /// one.
    pub leap: Option<CoverLeap>,
}

impl CoverSeen {
    pub fn of(unit: &sim::Unit, now: u64) -> Self {
        let leap = unit
            .leaping
            .filter(|_| unit.in_cover && unit.cover_point.is_some())
            .map(|leap| {
                let facing = unit.cover_facing_deg.unwrap_or(unit.facing_deg) as f32;
                let (sin, cos) = facing.to_radians().sin_cos();
                CoverLeap {
                    start: leap.start,
                    elapsed: now.saturating_sub(leap.start) as f32 / 1000.0,
                    duration: leap.end.saturating_sub(leap.start) as f32 / 1000.0,
                    dir: RollDir::from_sim_dir(
                        [leap.to[0] - leap.from[0], leap.to[1] - leap.from[1]],
                        Vec3::new(sin, 0.0, -cos),
                    ),
                }
            });
        CoverSeen {
            in_cover: unit.in_cover,
            can_take_cover: unit.can_take_cover,
            aiming: unit.aiming,
            leap,
        }
    }
}

/// The idle a body stands in, on top of its stance. It is part of the key the
/// movement sets are cached under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CoverPose {
    /// The stance's own idle.
    #[default]
    Stand,
    /// Hidden in cover, with one of the clips of [`cover_idle_clips`].
    Hide(u8),
    /// Up on both feet with the gun aimed.
    Aim,
}

impl CoverPose {
    /// The idle for a body. `up` is true while it aims, shoots or has only
    /// just shot. `variant` varies the crouch. A body whose folder lacks the
    /// clip keeps its stance's idle.
    pub fn choose(
        present: &BTreeSet<String>,
        weapon: Weapon,
        in_cover: bool,
        up: bool,
        variant: u32,
    ) -> Self {
        if up {
            return match find_aim_clip(present, weapon) {
                Some(_) => CoverPose::Aim,
                None => CoverPose::Stand,
            };
        }
        if !in_cover {
            return CoverPose::Stand;
        }
        let clips = cover_idle_clips(weapon);
        let held: Vec<usize> = (0..clips.len())
            .filter(|i| present.contains(&clips[*i]))
            .collect();
        let crouches: Vec<usize> = held
            .iter()
            .copied()
            .filter(|i| *i < COVER_IDLE_VARIANTS)
            .collect();
        let pool = if crouches.is_empty() { held } else { crouches };
        if pool.is_empty() {
            return CoverPose::Stand;
        }
        CoverPose::Hide(pool[variant as usize % pool.len()] as u8)
    }

    /// The idle clip of this pose, or `None` for the stance's own.
    pub fn idle_clip(self, weapon: Weapon) -> Option<String> {
        match self {
            CoverPose::Stand => None,
            CoverPose::Hide(n) => cover_idle_clips(weapon).into_iter().nth(n as usize),
            CoverPose::Aim => aim_idle_clip(weapon).map(str::to_string),
        }
    }

    pub fn hides(self) -> bool {
        matches!(self, CoverPose::Hide(_))
    }
}

/// Sets the inputs with which the animation networks pick a character's shots
/// from cover. The body rises and shoots over the edge, so the cover's
/// direction is its top, and a rifle uses the sniper's shots. The other
/// weapons have no such clips, and their inputs stay as they are.
pub fn set_cover_inputs(inputs: &mut swtor_combat_data::actions::ActionInputs, weapon: Weapon) {
    if aim_idle_clip(weapon).is_none() {
        return;
    }
    inputs.set("CoverMode", "Hide").set("CoverDirection", "Top");
    if weapon == Weapon::Rifle {
        inputs.set("SniperMode", "On");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clips(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn the_idle_follows_cover_and_the_weapon() {
        let present = clips(&[
            "cb_rifle_cover_crouch_hide_idle_1",
            "cb_rifle_cover_crouch_hide_idle_3",
            "cb_rifle_cover_hide_idle_right_1",
            "cb_rifle_sniper_idle_1",
        ]);
        let pick = |weapon, in_cover, up, n| CoverPose::choose(&present, weapon, in_cover, up, n);
        let rifle = Weapon::Rifle;
        assert_eq!(pick(rifle, false, false, 0), CoverPose::Stand);
        assert_eq!(pick(rifle, true, false, 0), CoverPose::Hide(0));
        // The second crouch is missing, so the next one takes its turn.
        assert_eq!(pick(rifle, true, false, 1), CoverPose::Hide(2));
        assert_eq!(pick(rifle, true, true, 0), CoverPose::Aim);
        assert_eq!(pick(rifle, false, true, 0), CoverPose::Aim);
        // This folder has nothing for the other weapons.
        for weapon in [Weapon::Pistol, Weapon::Saber, Weapon::Cannon] {
            assert_eq!(pick(weapon, true, false, 0), CoverPose::Stand);
            assert_eq!(pick(weapon, true, true, 0), CoverPose::Stand);
        }
        assert_eq!(
            CoverPose::Hide(2).idle_clip(rifle).as_deref(),
            Some("cb_rifle_cover_crouch_hide_idle_3")
        );
        assert_eq!(
            CoverPose::Aim.idle_clip(rifle).as_deref(),
            Some("cb_rifle_sniper_idle_1")
        );
        assert_eq!(CoverPose::Stand.idle_clip(rifle), None);
        let beside = clips(&["cb_rifle_cover_hide_idle_right_1"]);
        assert_eq!(
            CoverPose::choose(&beside, rifle, true, false, 5),
            CoverPose::Hide(3)
        );
    }

    #[test]
    fn a_leap_to_a_spot_rolls_by_the_spots_facing() {
        let mut unit = sim::Unit::new(viewer::PLAYER, 1_000, [0; 3], false);
        unit.in_cover = true;
        unit.leaping = Some(sim::Leap {
            from: [0, 0, 0],
            to: [400, 0, 0],
            start: 1_000,
            end: 1_500,
        });
        // No spot: this is an ability's own leap.
        assert_eq!(CoverSeen::of(&unit, 1_250).leap, None);
        unit.cover_point = Some(0);
        // The body rolls east. Facing 0 is north and 90 is east.
        for (deg, dir) in [
            (0, RollDir::Right),
            (90, RollDir::Forward),
            (180, RollDir::Left),
            (270, RollDir::Back),
        ] {
            unit.cover_facing_deg = Some(deg);
            let leap = CoverSeen::of(&unit, 1_250).leap.expect("a cover leap");
            assert_eq!(leap.dir, dir, "facing {deg}");
            assert_eq!(
                (leap.start, leap.elapsed, leap.duration),
                (1_000, 0.25, 0.5)
            );
        }
        unit.in_cover = false;
        assert_eq!(CoverSeen::of(&unit, 1_250), CoverSeen::default());
    }

    /// Reads the real folders, so it does nothing on a machine without the
    /// game.
    #[test]
    fn both_humanoid_folders_hold_every_cover_clip() {
        use swtor_world::clipset::{cover_enter_clip, cover_roll_clip};
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping live cover clips: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let mut bank = crate::driven::ClipBank::default();
        for folder in ["bmanew", "bfanew"] {
            let present = bank.folder_clips(&install, folder);
            for weapon in [Weapon::Pistol, Weapon::DualPistol, Weapon::Rifle] {
                let mut wanted = cover_idle_clips(weapon);
                wanted.extend(aim_idle_clip(weapon).map(str::to_string));
                wanted.extend(cover_enter_clip(weapon));
                wanted.extend(
                    ["forward", "back", "left", "right"]
                        .into_iter()
                        .filter_map(|dir| cover_roll_clip(weapon, dir)),
                );
                assert_eq!(wanted.len(), 10);
                for name in wanted {
                    assert!(present.contains(&name), "{folder} does not name {name}");
                    let facts = bank.facts(&install, folder, &name);
                    assert!(
                        facts.is_some_and(|f| f.length > 0.1),
                        "{folder}/{name} does not read"
                    );
                }
            }
        }
    }
}
