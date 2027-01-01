//! Melee swings that go the way of the movement keys.
//!
//! This is an option of OpenHero's action camera. The keys work as in KJK and
//! Jedi Academy. They are read when a swing starts, and the blade travels
//! towards the keys that are held: D cuts from the left to the right, and S
//! with A cuts from the lower right to the upper left. W alone, S alone and no
//! key at all cut straight down. Only the looks of the swing change.
//!
//! SWTOR numbers its swings and does not say which way they go. The lists in
//! [`clips`] were measured: they follow the tip of each blade through the clips
//! of the average male body, and take the first fast cut ahead of the body.

use play::AbilityId;
use play::repeat::Asked;
use swtor_world::clipset::Weapon;

/// Where the blade travels, as the attacker sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Way {
    Down,
    Right,
    Left,
    DownRight,
    DownLeft,
    UpRight,
    UpLeft,
}

impl Way {
    pub const ALL: [Way; 7] = [
        Way::Down,
        Way::Right,
        Way::Left,
        Way::DownRight,
        Way::DownLeft,
        Way::UpRight,
        Way::UpLeft,
    ];

    /// The way for the movement keys or the stick, `right` and `forward` from
    /// -1 to 1. A stick counts for a side when it leans at least 22.5 degrees
    /// that way.
    pub fn of_keys(right: f32, forward: f32) -> Way {
        let length = right.hypot(forward);
        if length < 0.3 {
            return Way::Down;
        }
        let side = |v: f32| {
            let part = v / length;
            i8::from(part > 0.38) - i8::from(part < -0.38)
        };
        match (side(right), side(forward)) {
            (1, 1) => Way::DownRight,
            (1, -1) => Way::UpRight,
            (1, _) => Way::Right,
            (-1, 1) => Way::DownLeft,
            (-1, -1) => Way::UpLeft,
            (-1, _) => Way::Left,
            _ => Way::Down,
        }
    }
}

/// The swings of `weapon` that go `way`, best first. A weapon that is not here
/// keeps SWTOR's own order of swings. `@back8` plays a clip backwards from its
/// frame 8, which is after its cut, to the stance that it starts from.
pub fn clips(weapon: Weapon, way: Way) -> &'static [&'static str] {
    match (weapon, way) {
        (Weapon::Saber, Way::Down) => &["cb_saber_attack_right_7"],
        (Weapon::Saber, Way::Right) => &["cb_consular_saber_strike_2", "cb_knight_saber_slash_3"],
        (Weapon::Saber, Way::Left) => &["cb_warrior_assault_1"],
        (Weapon::Saber, Way::DownRight) => &["cb_saber_attack_right_2", "cb_warrior_assault_2"],
        (Weapon::Saber, Way::DownLeft) => &["cb_saber_attack_right_1", "cb_warrior_assault_3"],
        (Weapon::Saber, Way::UpRight) => &["cb_inquisitor_saber_strike_3"],
        (Weapon::Saber, Way::UpLeft) => &["cb_consular_saber_strike_1"],

        (Weapon::DualSaber, Way::Down) => &["cb_warrior_2saber_assault_3"],
        // In SWTOR's own swings to these three sides the two blades go apart, or
        // go a short way. These are the cuts to the other side, backwards.
        (Weapon::DualSaber, Way::Right) => &["cb_2saber_attack_right_3@back8"],
        (Weapon::DualSaber, Way::UpRight) => &["cb_2saber_attack_right_1@back8"],
        (Weapon::DualSaber, Way::UpLeft) => &["cb_2saber_attack_right_2@back8"],
        (Weapon::DualSaber, Way::Left) => {
            &["cb_2saber_attack_right_3", "cb_warrior_2saber_assault_1"]
        }
        (Weapon::DualSaber, Way::DownRight) => &["cb_2saber_attack_right_2"],
        (Weapon::DualSaber, Way::DownLeft) => &["cb_2saber_attack_right_1"],

        (Weapon::Staff, Way::Down) => &["cb_inquisitor_pole_strike_3"],
        (Weapon::Staff, Way::Right) => &["cb_inquisitor_pole_strike_2"],
        // SWTOR has none, so this is the cut to the lower left, backwards.
        (Weapon::Staff, Way::UpRight) => &["cb_pole_attack_right_1@back7"],
        (Weapon::Staff, Way::Left) => &["cb_pole_attack_west_right", "cb_pole_attack_right_3"],
        (Weapon::Staff, Way::DownRight) => &["cb_pole_attack_right_2", "cb_pole_attack_right_4"],
        (Weapon::Staff, Way::DownLeft) => &["cb_pole_attack_right_1"],
        (Weapon::Staff, Way::UpLeft) => &["cb_pole_attack_right_5"],
        _ => &[],
    }
}

struct Chosen {
    /// The player's basic attack, and the way that the keys send its swings now.
    way: Option<(AbilityId, Way)>,
    /// The attack that began last is one whose swings the keys choose.
    applies: bool,
}

static CHOSEN: std::sync::Mutex<Chosen> = std::sync::Mutex::new(Chosen {
    way: None,
    applies: true,
});

/// Says which way the keys send the swings of the player's basic attack now.
/// `None` leaves every swing as SWTOR has it.
pub fn set(way: Option<(AbilityId, Way)>) {
    CHOSEN.lock().unwrap().way = way;
}

/// An attack of the player begins. A charged one keeps its own swing, so the
/// keys do not apply to it. They do not apply either to one that only a held
/// button started, while one click makes one swing.
pub fn attack_began(applies: bool) {
    CHOSEN.lock().unwrap().applies = applies;
}

/// The way the next swing of `ability` goes, when the keys choose it.
/// `asked` is how the player asked for that swing, if it waited for them.
pub(crate) fn of(ability: AbilityId, asked: Option<Asked>) -> Option<Way> {
    let chosen = CHOSEN.lock().unwrap();
    let applies = match asked {
        Some(asked) => asked == Asked::Press,
        None => chosen.applies,
    };
    chosen
        .way
        .filter(|(of, _)| applies && *of == ability)
        .map(|(_, way)| way)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blade_travels_towards_the_held_keys() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        for (right, forward, way) in [
            (0.0, 0.0, Way::Down),
            (0.0, 1.0, Way::Down),
            (0.0, -1.0, Way::Down),
            (1.0, 0.0, Way::Right),
            (-1.0, 0.0, Way::Left),
            (half, half, Way::DownRight),
            (-half, half, Way::DownLeft),
            (half, -half, Way::UpRight),
            (-half, -half, Way::UpLeft),
            // A stick that is not quite straight.
            (0.97, 0.2, Way::Right),
            (0.1, 0.1, Way::Down),
        ] {
            assert_eq!(Way::of_keys(right, forward), way, "{right} {forward}");
        }
    }

    #[test]
    fn each_lightsaber_has_a_swing_for_every_way() {
        for weapon in [Weapon::Saber, Weapon::DualSaber, Weapon::Staff] {
            for way in Way::ALL {
                assert!(!clips(weapon, way).is_empty(), "{weapon:?} {way:?}");
            }
        }
        assert!(clips(Weapon::Rifle, Way::Down).is_empty());
    }

    #[test]
    fn the_keys_choose_the_swings_of_clicks_and_not_of_a_held_button() {
        // No other test uses this ability.
        let ability = AbilityId(990_091);
        set(Some((ability, Way::Left)));
        for applies in [true, false] {
            attack_began(applies);
            assert_eq!(of(ability, None), applies.then_some(Way::Left));
            assert_eq!(of(ability, Some(Asked::Press)), Some(Way::Left));
            assert_eq!(of(ability, Some(Asked::Hold)), None);
        }
        attack_began(true);
        set(None);
        assert_eq!(of(ability, Some(Asked::Press)), None);
    }

    /// Every body of the player has every swing. Without an install it does
    /// nothing.
    #[test]
    fn live_every_body_has_the_swings() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        for body in ["bfa", "bfb", "bfn", "bfs", "bma", "bmf", "bmn", "bms"] {
            for weapon in [Weapon::Saber, Weapon::DualSaber, Weapon::Staff] {
                for clip in Way::ALL.into_iter().flat_map(|way| clips(weapon, way)) {
                    let clip = clip.split('@').next().unwrap();
                    let path = format!("/resources/anim/humanoid/{body}new/{clip}.jba");
                    assert!(matches!(install.read(&path), Some(Ok(_))), "{path}");
                }
            }
        }
    }
}
