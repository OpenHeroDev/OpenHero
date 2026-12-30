//! Which surfaces give off sparks when a blaster bolt hits them.
//!
//! SWTOR's material files do not say what a surface is made of, so this goes by
//! the words in the material's name. Shine does not help: some of the game's
//! concrete and paper is shinier than most of its metal. A surface whose name
//! says nothing either way gives off no sparks.

/// Metals and things that are always metal. They win over every other word, so
/// a metal floor tile gives off sparks.
const METAL: &[&str] = &[
    "iron", "grate", "grating", "pipe", "chrome", "copper", "brass", "bronze",
];

/// Things that give off no sparks, whatever they are a part of: a screen on a
/// console or a rug in a hangar.
const DULL: &[&str] = &[
    // Cloth, paper and wood.
    "rug",
    "carpet",
    "cloth",
    "fabric",
    "canvas",
    "tarp",
    "tarpset",
    "tent",
    "curtain",
    "banner",
    "flag",
    "plush",
    "pillow",
    "cushion",
    "leather",
    "rope",
    "net",
    "paper",
    "poster",
    "book",
    "card",
    "sign",
    "signage",
    "billboard",
    "wallart",
    "painting",
    "wood",
    "wooden",
    "plank",
    "log",
    "bark",
    "trunk", // Plants and food.
    "tree",
    "speedtree",
    "acacia",
    "leaf",
    "leaves",
    "frond",
    "fern",
    "branch",
    "root",
    "vine",
    "grass",
    "moss",
    "plant",
    "veg",
    "vegetation",
    "flower",
    "fruit",
    "grain",
    "food",
    "seaweed",
    // Ground, rock and water.
    "rock",
    "boulder",
    "stone",
    "cliff",
    "cave",
    "mound",
    "dirt",
    "sand",
    "soil",
    "mud",
    "earth",
    "clay",
    "gravel",
    "lava",
    "ice",
    "snow",
    "water",
    "puddle",
    "pool",
    "falls",
    "waterfall",
    "river",
    "swamp",
    "swampscum", // Masonry.
    "concrete",
    "cement",
    "brick",
    "marble",
    "plaster",
    "tile",
    "floortile",
    "rubble",
    "foundation",
    "ruin",
    "temple",
    "tomb",
    "statue",
    "sculpture",
    "pottery",
    "relic",
    "ancient",
    "sarcophagus", // Glass and light.
    "glass",
    "window",
    "screen",
    "tablescreen",
    "holo",
    "hologram",
    "holosignage",
    "emiss",
    "emissive",
    "light",
    "redlight",
    "forcefield",
    "fire",
    "smoke",
    "smoldering",
    "steam",
    "flame",
    "laser",
    "plasma", // Bodies.
    "corpse",
    "skin",
    "hair",
    "creature",
    "beast",
    "bone",
    "skeleton",
    "person",
    "crowd",
    // What is not there to be hit.
    "collision",
    "util",
    "occluder",
    "fadeportal",
    "portal",
    "blank",
    "hidden",
    "sky",
    "skyscene",
    "fog",
    "cloud",
];

/// Things that are made of metal in this game.
const MADE_OF_METAL: &[&str] = &[
    // Buildings.
    "tech",
    "panel",
    "vent",
    "door",
    "gate",
    "hatch",
    "elevator",
    "lift",
    "hangar",
    "spaceport",
    "scaffold",
    "truss",
    "girder",
    "catwalk",
    "rail",
    "railing",
    "handrail",
    "strut",
    "brace",
    "vault",
    "smokestack",
    "silo",
    "factory",
    "industrial",
    "pneumatic",
    "fence",
    "lamppost",
    "lamp",
    "floodlight",
    "pole",
    "greeble",
    "wire",
    "cable", // Vehicles.
    "veh",
    "vehicle",
    "speeder",
    "swoop",
    "walker",
    "tank",
    "atst",
    "atv",
    "shuttle",
    "ship",
    "starship",
    "neuship",
    "deepstation",
    "spc",
    "train",
    "transport",
    "podracer",
    "taxi",
    // Droids and weapons.
    "droid",
    "battledroid",
    "robot",
    "turret",
    "cannon",
    "missile",
    "weapon",
    "blaster",
    "rifle",
    "pistol",
    "armor", // Machines.
    "generator",
    "machine",
    "machinery",
    "engine",
    "reactor",
    "turbine",
    "console",
    "computer",
    "terminal",
    "server",
    "monitor",
    "radar",
    "antenna",
    "vaporator",
    "device",
    "module",
    "battery",
    "conveyor",
    "crane",
    "forklift", // Containers.
    "crate",
    "container",
    "cargo",
    "canister",
    "cylinder",
    "barrel",
    "locker",
    "cabinet",
    "safe",
];

/// Whether a blaster bolt strikes sparks from a surface with this material.
pub fn can_spark(material: &str) -> bool {
    let name = material.rsplit(['/', '\\']).next().unwrap_or(material);
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".mat").unwrap_or(&name);
    let words = || {
        name.split(|c: char| !c.is_ascii_alphabetic())
            .filter(|word| !word.is_empty())
    };
    // The names use the plural as often as the singular.
    let any = |list: &[&str]| {
        words().any(|word| {
            list.contains(&word)
                || word
                    .strip_suffix('s')
                    .is_some_and(|one| list.contains(&one))
        })
    };
    if words().any(|word| word.contains("metal") || word.contains("steel")) || any(METAL) {
        return true;
    }
    !any(DULL) && any(MADE_OF_METAL)
}

#[cfg(test)]
mod tests {
    use super::can_spark;

    /// Every name here is a real material of Ord Mantell, Hutta or Balmorra.
    #[test]
    fn only_metal_things_give_off_sparks() {
        for metal in [
            "all_item_techcave_grate_mod",
            "hut_arch_industrial_pipemetal",
            "mek_arch_floortile_metal_01",
            "all_arch_pipe_set_07",
            "all_item_con_crate_stackable",
            "all_arch_und_factory_int_panels02",
            "all_item_rep_scaffold",
            "battledroid_combat_a01_v01",
            "all_arch_city_security_fence",
            "resources\\art\\shaders\\materials\\veh_neu_speeder_04.mat",
        ] {
            assert!(can_spark(metal), "{metal}");
        }
        for dull in [
            "all_item_rep_barricade_concrete",
            "hut_tree_bark_01_mod",
            "ord_env_boulders_no_moss",
            "all_item_city_plush_red_rug",
            "all_item_poster_separatist",
            "all_item_tech_server_screen_suv",
            "cor_arch_works_glass",
            "all_arch_rep_house_a02",
            "all_item_rep_sandbag",
            // `bot` and `man` are planets here, and `techcave` is a cave.
            "bot_env_crazyfruit",
            "man_env_oceanfloor_seaweed_01",
            "all_arch_techcave_wall_mod",
            "",
        ] {
            assert!(!can_spark(dull), "{dull}");
        }
    }
}
