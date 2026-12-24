//! The Character Sheet's numbers, as SWTOR's sheet shows them.
//!
//! SWTOR's Gear tab has four stat blocks, and its own strings
//! (`str.gui.charactersheet`) say what each one measures:
//! - DAMAGE: "Approximate damage dealt per second by a standardized ability,
//!   based on the character's attack stats."
//! - SURVIVABILITY: "Approximate incoming damage per second required to defeat
//!   the character within 30 seconds, based on their survivability stats."
//! - SUPPORT: "Approximate healing dealt per second by a standardized ability,
//!   based on the character's support stats."
//! - ITEM RATING: "Item Rating measures the capability of your equipment."
//!
//! The sheet's Details popup reads its rows from `as.VariablesPlayer`
//! (`maxHealth`, `meleeBonusDamage`, `meleeCriticalChance`, ...), which the
//! client fills and then announces with `onChangedPlayer<Field>`.
//!
//! Everything here is worked out from the numbers the fight itself uses (the
//! player's `sim` stats and health), so the sheet and the blows agree.

use flash_hud::Value;

/// The standardized ability the summary blocks rate: an ability of
/// coefficient 1.0 with the matching standard-health share (SWTOR's abilities
/// pair a coefficient with a tenth of it as their share), used once per
/// global cooldown.
pub(crate) const STANDARD_COEFFICIENT: f64 = 1.0;
pub(crate) const STANDARD_SHARE: f64 = 0.1;
/// The global cooldown before alacrity, seconds.
pub(crate) const GCD: f64 = 1.5;
/// SURVIVABILITY's window: damage that defeats the character in 30 s.
pub(crate) const SURVIVE_SECONDS: f64 = 30.0;

/// What the sheet needs from the character, in plain units.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Inputs {
    pub level: u32,
    pub max_health: f64,
    pub bonus_damage: f64,
    pub bonus_healing: f64,
    /// Percent (100 is every ability landing).
    pub accuracy: f64,
    pub crit: f64,
    /// What a critical adds, percent (50 is half again).
    pub surge: f64,
    pub defence: f64,
    pub shield: f64,
    pub absorb: f64,
    pub damage_reduction: f64,
    /// The game's "glance" chance, which is its shield chance under an
    /// older name (`cbt.melee.glance_chance`, shown as Shield Chance).
    pub glance: f64,
    /// Alacrity, percent.
    pub alacrity: f64,
    /// The install's standard damage and healing at this level for the
    /// player's table key, when the tables were read.
    pub standard_damage: Option<f64>,
    pub standard_healing: Option<f64>,
    pub armour_rating: f64,
    /// The ratings the character's base and worn gear add up to
    /// (`swtor_world::arsenal::player_ratings`), for the Details window's
    /// attribute rows.
    pub ratings: swtor_prep::stats::Ratings,
}

impl Inputs {
    /// From the sim's unit: its stats are per mille and hundredths.
    pub(crate) fn from_unit(u: &sim::Unit, level: u32) -> Inputs {
        let s = &u.stats;
        let permille = |v: i32| f64::from(v) / 10.0;
        Inputs {
            level,
            max_health: u.max_hp as f64 / 100.0,
            bonus_damage: s.bonus_damage as f64 / 100.0,
            bonus_healing: s.bonus_healing as f64 / 100.0,
            accuracy: permille(s.accuracy),
            crit: permille(s.crit),
            surge: permille(s.surge),
            defence: permille(s.defence),
            shield: permille(s.shield),
            absorb: permille(s.absorb),
            damage_reduction: permille(s.armour),
            glance: permille(s.shield),
            alacrity: (f64::from(u.pace) - 100.0).max(0.0),
            ..Inputs::default()
        }
    }
}

/// The sheet's numbers.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Numbers {
    pub damage: f64,
    pub survivability: f64,
    pub support: f64,
}

fn share(percent: f64) -> f64 {
    (percent / 100.0).clamp(0.0, 1.0)
}

/// The global cooldown at this alacrity.
fn gcd(alacrity: f64) -> f64 {
    GCD / (1.0 + alacrity.max(0.0) / 100.0)
}

/// The three rated blocks.
pub(crate) fn numbers(i: &Inputs) -> Numbers {
    let crit_factor = 1.0 + share(i.crit) * i.surge.max(0.0) / 100.0;
    let hit = share(i.accuracy.min(100.0));
    let hit_damage =
        STANDARD_COEFFICIENT * i.bonus_damage + STANDARD_SHARE * i.standard_damage.unwrap_or(0.0);
    let heal =
        STANDARD_COEFFICIENT * i.bonus_healing + STANDARD_SHARE * i.standard_healing.unwrap_or(0.0);
    let taken = (1.0 - share(i.damage_reduction))
        * (1.0 - share(i.defence))
        * (1.0 - share(i.shield) * share(i.absorb));
    Numbers {
        damage: hit_damage * hit * crit_factor / gcd(i.alacrity),
        survivability: i.max_health / SURVIVE_SECONDS / taken.max(0.01),
        support: heal * crit_factor / gcd(i.alacrity),
    }
}

/// A whole number the way the sheet prints it: 12,345.
pub(crate) fn grouped(n: f64) -> String {
    let n = n.round().max(0.0) as u64;
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn pct(v: f64) -> String {
    format!("{:.2}%", v)
}

/// The four stat blocks' tooltips: SWTOR's own description of the block,
/// then the stats it is built from, named as the sheet's strings name them.
pub(crate) fn tooltips(i: &Inputs, item_rating: u32) -> [String; 4] {
    [
        format!(
            "Approximate damage dealt per second by a standardized ability, based on the character's attack stats.\n\nBonus Damage: {:.1}\nAccuracy: {}\nCritical Chance: {}\nCritical Multiplier: {}\nAlacrity: {}",
            i.bonus_damage,
            pct(i.accuracy),
            pct(i.crit),
            pct(i.surge),
            pct(i.alacrity)
        ),
        format!(
            "Approximate incoming damage per second required to defeat the character within 30 seconds, based on their survivability stats.\n\nHealth: {}\nDamage Reduction: {}\nDefense Chance: {}\nShield Chance: {}\nShield Absorption: {}",
            grouped(i.max_health),
            pct(i.damage_reduction),
            pct(i.defence),
            pct(i.shield),
            pct(i.absorb)
        ),
        format!(
            "Approximate healing dealt per second by a standardized ability, based on the character's support stats.\n\nBonus Healing: {:.1}\nCritical Chance: {}\nCritical Multiplier: {}",
            i.bonus_healing,
            pct(i.crit),
            pct(i.surge)
        ),
        format!(
            "Item Rating measures the capability of your equipment.\n\nAverage Item Rating: {item_rating}"
        ),
    ]
}

/// `as.VariablesPlayer` fields the Details popup reads, with their values.
/// The attribute rows are the ratings the character's base and worn gear
/// add up to. Presence (`attributeCharisma`) is 0, because the sheet does
/// not track it.
pub(crate) fn detail_fields(i: &Inputs) -> Vec<(String, Value)> {
    let n = Value::Number;
    let r = &i.ratings;
    let whole = |v: f32| n(f64::from(v).round());
    let fixed: [(&str, Value); 20] = [
        ("maxHealth", n(i.max_health.round())),
        ("armorRating", n(i.armour_rating.round())),
        ("attributeMastery", whole(r.mastery)),
        ("attributeEndurance", whole(r.endurance)),
        ("attributePower", whole(r.power)),
        ("attributeCharisma", whole(r.presence)),
        ("attributeAccuracy", whole(r.accuracy)),
        ("attributeCriticalChance", whole(r.crit)),
        ("attributeAlacrity", whole(r.alacrity)),
        ("attributeDefense", whole(r.defence)),
        ("attributeShield", whole(r.shield)),
        ("attributeAbsorb", whole(r.absorb)),
        ("defenseChance", n(i.defence)),
        ("defenseDamageReduction", n(i.damage_reduction)),
        ("defenseShieldChance", n(i.shield)),
        ("defenseAbsorb", n(i.absorb)),
        ("defenseAbsorbRating", whole(r.absorb)),
        ("defenseGlanceChance", n(i.glance)),
        ("defenseGlanceChanceRating", whole(r.shield)),
        ("activationSpeed", n(i.alacrity)),
    ];
    let mut out: Vec<(String, Value)> = fixed
        .into_iter()
        .map(|(name, v)| (name.to_string(), v))
        .collect();
    for kind in ["melee", "ranged", "force", "tech"] {
        out.push((format!("{kind}BonusDamage"), n(i.bonus_damage)));
        out.push((format!("{kind}Accuracy"), n(i.accuracy)));
        out.push((format!("{kind}CriticalChance"), n(i.crit)));
        out.push((format!("{kind}CriticalDamage"), n(i.surge)));
    }
    out.push(("forceBonusHealing".into(), n(i.bonus_healing)));
    out.push(("techBonusHealing".into(), n(i.bonus_healing)));
    out
}

/// The object of `as.VariablesPlayer` that holds a [`detail_fields`] field.
pub(crate) fn field_home(field: &str) -> &'static str {
    match field {
        "maxHealth" => "as.VariablesPlayer",
        f if f.starts_with("attribute") => "as.VariablesPlayer.attributes",
        _ => "as.VariablesPlayer.combat",
    }
}

/// Event name and argument list for announcing one [`detail_fields`] update
/// to the HUD.
///
/// Passing the field value as the argument is required for invokes such as
/// `onChangedPlayerMaxHealth`, which write their first argument into
/// `as.VariablesPlayer.maxHealth` and `CharacterDataManager`; calling them
/// with no arguments overwrites `maxHealth` with `undefined` and empties the
/// player health bar.
pub(crate) fn detail_field_invoke(field: &str, value: Value) -> (String, Vec<Value>) {
    let mut name = String::from("onChangedPlayer");
    let mut chars = field.chars();
    if let Some(first) = chars.next() {
        name.extend(first.to_uppercase());
        name.push_str(chars.as_str());
    }
    (name, vec![value])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level_one() -> Inputs {
        Inputs {
            level: 1,
            max_health: 268.0,
            accuracy: 100.0,
            crit: 5.0,
            surge: 50.0,
            defence: 5.0,
            standard_damage: Some(100.0),
            standard_healing: Some(100.0),
            ..Inputs::default()
        }
    }

    #[test]
    fn survivability_is_the_damage_that_defeats_in_thirty_seconds() {
        let n = numbers(&level_one());
        // 268 health over 30 s, through 5% defence.
        assert!((n.survivability - 268.0 / 30.0 / 0.95).abs() < 1e-9);
    }

    #[test]
    fn damage_is_a_standard_ability_each_global_cooldown() {
        let mut i = level_one();
        let base = numbers(&i).damage;
        // 0.1 x 100 standard damage, 5% crits for +50%, every 1.5 s.
        assert!((base - 10.0 * 1.025 / 1.5).abs() < 1e-9);
        i.bonus_damage = 50.0;
        assert!(numbers(&i).damage > base);
        i.alacrity = 10.0;
        assert!((numbers(&i).damage - 60.0 * 1.025 / (1.5 / 1.1)).abs() < 1e-9);
    }

    #[test]
    fn numbers_group_like_the_sheet() {
        assert_eq!(grouped(1_234_567.4), "1,234,567");
        assert_eq!(grouped(268.0), "268");
        assert_eq!(grouped(1000.0), "1,000");
    }

    #[test]
    fn details_name_every_kind_of_attack() {
        let mut input = level_one();
        input.shield = 24.5;
        input.ratings.presence = 310.0;
        let fields = detail_fields(&input);
        for name in [
            "maxHealth",
            "meleeBonusDamage",
            "techCriticalChance",
            "defenseChance",
            "defenseShieldChance",
        ] {
            assert!(fields.iter().any(|(f, _)| *f == name), "{name}");
        }
        assert!(
            fields
                .iter()
                .any(|(f, v)| f == "attributeCharisma" && *v == Value::Number(310.0))
        );
    }

    #[test]
    fn inputs_from_unit_reads_pace_as_alacrity() {
        let mut unit = sim::Unit::new(play::EntityId(1), 50_000, [0, 0, 0], false);
        unit.pace = 112;
        let inputs = Inputs::from_unit(&unit, 75);
        assert!((inputs.alacrity - 12.0).abs() < 1e-9);
    }

    #[test]
    fn detail_field_invoke_passes_value_for_max_health() {
        let input = level_one();
        let fields = detail_fields(&input);
        let (field, value) = fields
            .into_iter()
            .find(|(f, _)| f == "maxHealth")
            .expect("detail_fields must include maxHealth");
        let (event, args) = detail_field_invoke(&field, value.clone());
        assert_eq!(event, "onChangedPlayerMaxHealth");
        assert_eq!(
            args,
            vec![value],
            "onChangedPlayerMaxHealth must pass the max health value so Flash does not overwrite maxHealth with undefined"
        );
    }
}
