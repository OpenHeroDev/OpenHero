//! How each kind of weapon feels to aim: the crosshair, the zoom, the recoil
//! and how far the crosshair pulls to an enemy. The numbers are OpenHero's
//! own, chosen by feel. They never change what an attack hits.

use crate::targeting::DEFAULT_MAGNETISM_CONE_RAD;

/// The kind of weapon the basic attack uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WeaponFeel {
    #[default]
    Melee,
    Pistol,
    Rifle,
    Sniper,
    Cannon,
    Shotgun,
    /// Force and Tech attacks at range.
    Caster,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FeelValues {
    /// Half-angle in radians within which the crosshair takes an enemy
    /// (`targeting::Soft::cone`).
    pub cone_rad: f32,
    /// Size of the crosshair, where 1 is the normal one.
    pub crosshair_scale: f32,
    /// Degrees added to the vertical field of view while aiming. Negative
    /// zooms in.
    pub aim_fov_offset_deg: f32,
    /// What the camera's distance is multiplied by while aiming.
    pub aim_boom_scale: f32,
    /// Degrees one shot kicks the camera up.
    pub recoil_kick_deg: f32,
    /// How much one shot opens the crosshair, where 1 doubles its size.
    pub bloom_per_shot: f32,
    /// How much of that closes again each second.
    pub bloom_recover_per_sec: f32,
}

impl FeelValues {
    /// The cone for this weapon when the tuning file's cone is
    /// `tuned_cone_rad`. The file's default gives `cone_rad`, and another
    /// value widens or narrows every weapon's cone alike.
    pub fn cone_with(&self, tuned_cone_rad: f32) -> f32 {
        self.cone_rad * tuned_cone_rad / DEFAULT_MAGNETISM_CONE_RAD
    }
}

impl WeaponFeel {
    pub const ALL: [WeaponFeel; 7] = [
        Self::Melee,
        Self::Pistol,
        Self::Rifle,
        Self::Sniper,
        Self::Cannon,
        Self::Shotgun,
        Self::Caster,
    ];

    pub fn values(self) -> FeelValues {
        match self {
            // Melee characters block instead of aiming, so nothing zooms.
            Self::Melee => FeelValues {
                cone_rad: 0.22,
                crosshair_scale: 1.0,
                aim_fov_offset_deg: 0.0,
                aim_boom_scale: 1.0,
                recoil_kick_deg: 0.0,
                bloom_per_shot: 0.0,
                bloom_recover_per_sec: 1.0,
            },
            Self::Pistol => FeelValues {
                cone_rad: 0.20,
                crosshair_scale: 1.0,
                aim_fov_offset_deg: -8.0,
                aim_boom_scale: 0.75,
                recoil_kick_deg: 0.3,
                bloom_per_shot: 0.12,
                bloom_recover_per_sec: 1.2,
            },
            Self::Rifle => FeelValues {
                cone_rad: DEFAULT_MAGNETISM_CONE_RAD,
                crosshair_scale: 1.0,
                aim_fov_offset_deg: -12.0,
                aim_boom_scale: 0.65,
                recoil_kick_deg: 0.25,
                bloom_per_shot: 0.1,
                bloom_recover_per_sec: 1.0,
            },
            Self::Sniper => FeelValues {
                cone_rad: 0.07,
                crosshair_scale: 0.55,
                aim_fov_offset_deg: -24.0,
                aim_boom_scale: 0.45,
                recoil_kick_deg: 1.4,
                bloom_per_shot: 0.6,
                bloom_recover_per_sec: 0.8,
            },
            Self::Cannon => FeelValues {
                cone_rad: 0.25,
                crosshair_scale: 1.5,
                aim_fov_offset_deg: -6.0,
                aim_boom_scale: 0.8,
                recoil_kick_deg: 0.4,
                bloom_per_shot: 0.08,
                bloom_recover_per_sec: 0.6,
            },
            // The cone is short because the shotgun's abilities are. Here it
            // is only wide.
            Self::Shotgun => FeelValues {
                cone_rad: 0.24,
                crosshair_scale: 1.4,
                aim_fov_offset_deg: -6.0,
                aim_boom_scale: 0.8,
                recoil_kick_deg: 1.0,
                bloom_per_shot: 0.4,
                bloom_recover_per_sec: 1.0,
            },
            // As a rifle, but the Force has no recoil.
            Self::Caster => FeelValues {
                recoil_kick_deg: 0.0,
                ..Self::Rifle.values()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_weapon_has_its_place() {
        let v = WeaponFeel::values;
        let sniper = v(WeaponFeel::Sniper);
        for w in WeaponFeel::ALL {
            let f = v(w);
            assert!(f.cone_rad >= sniper.cone_rad, "{w:?}");
            assert!(f.crosshair_scale >= sniper.crosshair_scale, "{w:?}");
            assert!(f.aim_fov_offset_deg >= sniper.aim_fov_offset_deg, "{w:?}");
            assert!(f.aim_boom_scale >= sniper.aim_boom_scale, "{w:?}");
            assert!(f.cone_rad <= v(WeaponFeel::Cannon).cone_rad, "{w:?}");
            assert!(f.aim_fov_offset_deg <= 0.0, "{w:?}");
            assert!(f.aim_boom_scale > 0.0 && f.aim_boom_scale <= 1.0, "{w:?}");
            // Every opened crosshair closes again.
            assert!(f.bloom_recover_per_sec > 0.0, "{w:?}");
        }
        let melee = v(WeaponFeel::Melee);
        assert_eq!((melee.aim_fov_offset_deg, melee.aim_boom_scale), (0.0, 1.0));
        let (caster, rifle) = (v(WeaponFeel::Caster), v(WeaponFeel::Rifle));
        assert_eq!(caster.cone_rad, rifle.cone_rad);
        assert_eq!(caster.aim_fov_offset_deg, rifle.aim_fov_offset_deg);
    }

    #[test]
    fn the_tuned_cone_scales_every_weapon() {
        let f = WeaponFeel::Sniper.values();
        assert!((f.cone_with(DEFAULT_MAGNETISM_CONE_RAD) - f.cone_rad).abs() < 1e-6);
        let wide = f.cone_with(DEFAULT_MAGNETISM_CONE_RAD * 2.0);
        assert!((wide - f.cone_rad * 2.0).abs() < 1e-6);
    }
}
