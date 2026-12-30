//! The blade effects and the weapon tunings a player picks from at the
//! workbench. All of them are the game's own.
//!
//! A blade effect is the blade itself: its core, its glow and its sparks, as
//! one of the game's special lightsabers has it. A tuning is what the game's
//! weapon tuning items add around any blade, such as lightning.

/// A blade effect or a tuning.
#[derive(Debug, PartialEq)]
pub struct Effect {
    /// Its name in a design file.
    pub id: &'static str,
    /// The name a player reads.
    pub name: &'static str,
    /// The install's effect for a single-bladed saber.
    single: &'static str,
    /// The one for a double-bladed saber. An effect made for a single blade
    /// plays on each of the two.
    double: &'static str,
}

impl Effect {
    /// The install's effect to play.
    pub fn file(&self, double: bool) -> &'static str {
        if double { self.double } else { self.single }
    }
}

macro_rules! effect {
    ($id:literal, $name:literal, $file:expr) => {
        effect!($id, $name, $file, $file)
    };
    ($id:literal, $name:literal, $single:expr, $double:expr) => {
        Effect {
            id: $id,
            name: $name,
            single: $single,
            double: $double,
        }
    };
}

macro_rules! tuning {
    ($id:literal, $name:literal, $file:literal) => {
        effect!(
            $id,
            $name,
            concat!("mtx/weapon_tuning/mtx_wt_", $file, "_saber"),
            concat!("mtx/weapon_tuning/mtx_wt_", $file, "_dualsaber")
        )
    };
}

/// Every blade effect is named after the lightsaber that has it. Most of the
/// game's special lightsabers have the standard blade and only light up their
/// own hilt, so they are not here.
pub const BLADES: &[Effect] = &[
    effect!(
        "standard",
        "Standard",
        "all_lightsaber_dynamic",
        "all_dynamic_pole_saber_01"
    ),
    effect!(
        "unstable",
        "Unstable Arbiter",
        "mtx/mtx_saber_high98_a01_v02",
        "mtx/mtx_dualsaber_high98_a01_v02"
    ),
    effect!(
        "twisted-fang",
        "Twisted Fang",
        "mtx/mtx_saber_black_mamba_a01_v01",
        "mtx/mtx_dualsaber_black_mamba_a01_v01"
    ),
    effect!("tulak-hord", "Tulak Hord", "mtx/mtx_saber_mtxth_a01_v01"),
    effect!(
        "darth-nul",
        "Darth Nul",
        "mtx/mtx_saber_nul_a01_v01",
        "mtx/mtx_dualsaber_nul_a01_v01"
    ),
    effect!("tau", "Tau", "mtx/mtx_saber_mtx_tau_a01_v01"),
    effect!("revan", "Redeemed Revan", "mtx/mtx_saber_revan_a01_v01"),
    effect!(
        "derelict",
        "Over-Tuned Derelict",
        "mtx/mtx_saber_high12_a01_v03",
        "mtx/mtx_dualsaber_high12_a01_v04"
    ),
    // The file for a double-bladed saber has no second blade.
    effect!("tythian", "Tythian", "mtx/mtx_saber_mtx_tyth_a01_v01"),
    effect!(
        "furious",
        "Furious",
        "pvp_weapons/pvp_saber_high30_a02_v03",
        "pvp_weapons/pvp_dualsaber_high30_a02_v03"
    ),
    effect!(
        "gray-helix",
        "Gray Helix",
        "mtx/gree/saber_jedihigh02_a01_v01_vfx",
        "mtx/gree/dualsaber_sithlow01_a01_v01_vfx"
    ),
    effect!(
        "conqueror",
        "Volatile Conqueror",
        "mtx/mtx_vfx_saber_high10_sr",
        "mtx/mtx_vfx_dualsaber_high05_sr"
    ),
];

/// The game's weapon tunings, by the names of their items. The Nightmare Dread
/// Seed tuning is left out, because the install has no file of it for a
/// single-bladed saber.
pub const TUNINGS: &[Effect] = &[
    tuning!("lightning", "Lightning", "lightning"),
    tuning!("volatile", "Volatile", "lightning_large"),
    tuning!("executioner", "Executioner Lightning", "sovex_lightning"),
    tuning!("overcharged", "Overcharged", "fire"),
    tuning!("incinerator", "Incinerator", "flamethrower"),
    tuning!("light", "Light-attuned", "lvd_light"),
    tuning!("dark", "Dark-attuned", "lvd_dark"),
    tuning!(
        "dark-channeling",
        "Dark Side Channeling",
        "purple_haze_darkside"
    ),
    tuning!("indigo-fog", "Indigo Fog", "umbaran"),
    tuning!("gravity", "Gravity Anomaly", "force_rubble"),
    tuning!("dread-seed", "Dread Seed", "dread_seed"),
    tuning!("embers", "Scattered Embers", "scattered_ember"),
    tuning!("blossom", "Scattered Blossom", "scattered_blossom"),
    tuning!("laser", "Laser", "laser"),
    tuning!("gemini", "GEMINI", "geminipulse"),
    tuning!("galactic", "Galactic Command", "gcd"),
    tuning!("technolith", "Technolith Matrix", "iokath"),
    tuning!("holographic", "Holographic", "holoweapon"),
    tuning!("holoshield", "Holoshield", "obsishield"),
    tuning!("riot", "Riot Control", "riotcontrol"),
    tuning!("damaged", "Damaged", "damaged"),
    tuning!("creep", "Creep", "creep"),
    tuning!("rakghoul", "Rakghoul Infection", "rakghoul"),
    tuning!("geonosian", "Geonosian Egg", "genoshian_egg"),
    tuning!("ood-bnar", "Ood Bnar", "ood_bnar"),
    tuning!("hover-light", "Hover Light", "hover_flashlight"),
    tuning!("repair-droid", "Repair Droid", "repair_drone"),
    tuning!("strap", "Strap Attachment", "strap"),
    tuning!("flare", "G-XV Flare", "gxv_flare"),
    tuning!("festive", "Festive", "festivesparkler"),
    tuning!("snowfall", "Festive Snow Fall", "lifeday_2018"),
];

/// The blade effect or the tuning called `id` in `of`.
pub fn find(of: &'static [Effect], id: &str) -> Option<&'static Effect> {
    of.iter().find(|e| e.id.eq_ignore_ascii_case(id))
}
