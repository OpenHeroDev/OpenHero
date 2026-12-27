//! Who may wear what. Every rule about equipping an item is
//! [`Wearer::unmet`], so an option that relaxes one has a single place to
//! change.
//!
//! The game's data gives a weapon kind the ability its user must have
//! (`cbtWpnDataRequiredAbility`), and each combat style's packages hold the
//! ones it has. What the data does not say is allowed, so a gap in it never
//! takes gear away. Which styles use a shield, a focus or a generator is a
//! table here, as is each style's armor.

use std::collections::HashSet;
use std::sync::Arc;

use fmt_swtor::gom::known::{self, ItemRecord};
use swtor_world::catalog::PrototypeSource;

use crate::arsenal::{ClassKit, Weapon, armor_weight, starter_weapons};
use crate::loadout;

/// The package every player character has.
const EVERYONE: &str = "apc.pc_default";
/// The eight story classes, as their `class.pc.*` records are named.
const STORY_CLASSES: [&str; 8] = [
    "jedi_knight",
    "jedi_consular",
    "trooper",
    "smuggler",
    "sith_warrior",
    "sith_inquisitor",
    "bounty_hunter",
    "agent",
];

/// What an off-hand item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffHand {
    Shield,
    Focus,
    Generator,
}

impl OffHand {
    /// From `itmShieldSpec`: like the armor weights, the kind's name in upper
    /// case as a 64-bit FNV-1a hash.
    fn of(spec: i64) -> Option<Self> {
        match spec {
            // SHIELD and SHIELD_FORCE.
            -3_325_415_850_905_959_312 | -8_489_117_329_102_589_124 => Some(OffHand::Shield),
            3_927_728_356_064_183_411 => Some(OffHand::Focus),
            6_944_519_570_668_593_218 => Some(OffHand::Generator),
            _ => None,
        }
    }

    /// Whether the style `advanced` uses one: shields are for the styles that
    /// can tank, a focus for the Force styles with one weapon and a generator
    /// for the tech styles without a second weapon.
    fn used_by(self, advanced: &str) -> bool {
        match self {
            OffHand::Shield => matches!(
                advanced,
                "guardian" | "juggernaut" | "shadow" | "assassin" | "specialist" | "powertech"
            ),
            OffHand::Focus => matches!(
                advanced,
                "guardian" | "juggernaut" | "shadow" | "assassin" | "sage" | "sorcerer"
            ),
            OffHand::Generator => matches!(advanced, "specialist" | "commando" | "powertech"),
        }
    }
}

/// What an item asks of its wearer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GearNeeds {
    pub level: i64,
    /// The alignment tier: 1 to 5 for light, -1 to -5 for dark, 0 for none.
    pub alignment: i64,
    /// The classes it is for (`class.pc.*`); empty for everyone.
    pub classes: Vec<u64>,
    /// Its weapon kind.
    pub weapon: Option<u64>,
    /// It goes in the off hand.
    pub off_hand: bool,
    pub off_hand_kind: Option<OffHand>,
    pub armor: Option<i64>,
}

impl GearNeeds {
    pub fn of(item: &ItemRecord, off_hand: bool) -> Self {
        Self {
            level: item.minimum_level.unwrap_or(0),
            alignment: item
                .alignment_tier
                .filter(|t| (-5..=5).contains(t))
                .unwrap_or(0),
            classes: item.required_classes.clone(),
            weapon: item.weapon_spec,
            off_hand,
            off_hand_kind: item.shield_spec.and_then(OffHand::of),
            armor: item.armor_spec,
        }
    }
}

/// Why a character cannot equip an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unmet {
    Weapon,
    /// A second weapon, for a style that holds one.
    SecondWeapon,
    OffHand,
    Armor,
    Class,
    Level(i64),
    Alignment(i64),
}

impl Unmet {
    /// Whether the character's combat style is what stands in the way.
    pub fn is_style(self) -> bool {
        !matches!(self, Unmet::Level(_) | Unmet::Alignment(_))
    }

    /// The line a tooltip and the chat show. The wording is ours.
    pub fn text(self) -> String {
        match self {
            Unmet::Weapon => "Your combat style cannot use this weapon".into(),
            Unmet::SecondWeapon => "Your combat style cannot use a second weapon".into(),
            Unmet::OffHand => "Your combat style cannot use this off-hand item".into(),
            Unmet::Armor => "Your combat style cannot wear armor this heavy".into(),
            Unmet::Class => "Requires another class".into(),
            Unmet::Level(level) => format!("Requires level {level}"),
            Unmet::Alignment(tier) => {
                let side = if tier < 0 { "Dark" } else { "Light" };
                let tier = ["I", "II", "III", "IV", "V"][(tier.unsigned_abs() as usize - 1).min(4)];
                format!("Requires {side} {tier}")
            }
        }
    }
}

/// The main-hand weapon kinds of the player styles.
const WEAPONS: [Weapon; 6] = [
    Weapon::Lightsaber,
    Weapon::DoubleBladedLightsaber,
    Weapon::BlasterRifle,
    Weapon::AssaultCannon,
    Weapon::SniperRifle,
    Weapon::BlasterPistol,
];

/// What a combat style can use, read once from the game's data.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StyleGear {
    advanced: &'static str,
    /// The weapon kinds it cannot use.
    barred: HashSet<u64>,
    dual: bool,
    /// The off-hand weapon kinds a style with one main weapon uses (a knife,
    /// a shotgun); `None` when its first off-hand could not be read.
    second: Option<Vec<u64>>,
    armor: i64,
    /// The character's own class, the style's class and the style's record.
    classes: Vec<u64>,
    /// Every player class and style there is.
    all_classes: HashSet<u64>,
}

impl StyleGear {
    /// What `kit` can use, for a character of the story class `origin`.
    pub fn read(source: &dyn PrototypeSource, kit: ClassKit, origin: &str) -> Self {
        let spec = |name: &str| {
            let fields = source.fields_by_name(name).ok()?;
            Some(ItemRecord::from_fields(&fields).weapon_spec)
        };
        let (main, off) = starter_weapons(kit.advanced);
        let second = spec(off).map(|s| s.into_iter().collect::<Vec<_>>());
        // Whatever else the data says, a style can use the weapon it fights
        // with and the ones it starts with.
        let own: HashSet<u64> = [Some(kit.weapon.spec()), spec(main).flatten()]
            .into_iter()
            .flatten()
            .chain(second.iter().flatten().copied())
            .collect();

        let has: HashSet<u64> = [EVERYONE.to_string(), kit.base(), kit.package()]
            .iter()
            .filter_map(|name| source.fields_by_name(name).ok())
            .flat_map(|package| loadout::entries(&package))
            .filter(loadout::Entry::marked)
            .map(|entry| entry.id)
            .collect();
        let kinds = source
            .fields_by_name(known::WEAPON_KINDS)
            .map(|f| known::weapon_proficiencies(&f))
            .unwrap_or_default();
        let mut barred: HashSet<u64> = if kinds.iter().any(|(_, ability)| has.contains(ability)) {
            kinds
                .iter()
                .filter(|(_, ability)| !has.contains(ability))
                .map(|(kind, _)| *kind)
                .collect()
        } else {
            WEAPONS.iter().map(|w| w.spec()).collect()
        };
        barred.retain(|kind| !own.contains(kind));

        let advanced_id = |key: &str| {
            let key = crate::classes::ClassRoster::roster_advanced_key(key);
            source.id_by_name(&format!("class.pc.advanced.{key}"))
        };
        let story_id = |key: &str| {
            let key = crate::classes::ClassRoster::roster_story_key(key);
            source.id_by_name(&format!("class.pc.{key}"))
        };
        Self {
            advanced: kit.advanced,
            barred,
            dual: kit.weapon.dual_wielding(),
            second,
            armor: armor_weight(kit.advanced),
            classes: [
                story_id(origin),
                story_id(kit.class),
                advanced_id(kit.advanced),
            ]
            .into_iter()
            .flatten()
            .collect(),
            all_classes: STORY_CLASSES
                .iter()
                .filter_map(|key| story_id(key))
                .chain(
                    swtor_world::starting_items::STYLES
                        .iter()
                        .filter_map(|key| advanced_id(key)),
                )
                .collect(),
        }
    }
}

/// The character an item is tried on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wearer {
    pub style: Arc<StyleGear>,
    /// Their own level, not the one level sync holds them to.
    pub level: u8,
    /// Their alignment tier, as [`GearNeeds::alignment`].
    pub alignment: i64,
}

impl Wearer {
    /// Everything that keeps this character from equipping an item, what
    /// belongs to their combat style first.
    pub fn unmet(&self, item: &GearNeeds) -> Vec<Unmet> {
        let style = &self.style;
        let mut out = vec![];
        if let Some(kind) = item.weapon {
            if style.barred.contains(&kind) {
                out.push(Unmet::Weapon);
            } else if item.off_hand && !style.dual {
                let fits = match &style.second {
                    Some(kinds) => kinds.contains(&kind),
                    None => !WEAPONS.iter().any(|w| w.spec() == kind),
                };
                if !fits {
                    out.push(Unmet::SecondWeapon);
                }
            }
        }
        if item
            .off_hand_kind
            .is_some_and(|k| !k.used_by(style.advanced))
        {
            out.push(Unmet::OffHand);
        }
        if item.armor.map_or(0, heaviness) > heaviness(style.armor) {
            out.push(Unmet::Armor);
        }
        // A list that names no player class is not about players.
        if item.classes.iter().any(|c| style.all_classes.contains(c))
            && !item.classes.iter().any(|c| style.classes.contains(c))
        {
            out.push(Unmet::Class);
        }
        if i64::from(self.level) < item.level {
            out.push(Unmet::Level(item.level));
        }
        let short = match item.alignment {
            0 => false,
            light @ 1.. => self.alignment < light,
            dark => self.alignment > dark,
        };
        if short {
            out.push(Unmet::Alignment(item.alignment));
        }
        out
    }
}

/// Armor weights from lightest to heaviest. Adaptive armor takes its
/// wearer's weight, so it is never too heavy.
fn heaviness(weight: i64) -> u8 {
    match weight {
        known::ARMOR_LIGHT => 1,
        known::ARMOR_MEDIUM => 2,
        known::ARMOR_HEAVY | known::ARMOR_HEAVY_STANDARD => 3,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arsenal::advanced_kit;
    use fmt_swtor::gom::fields::{Field, Fields, Value};
    use swtor_world::starting_items::STYLES;

    /// Vibroblade, electrostaff, knife and shotgun kinds; the numbers are
    /// made up.
    const BLADE: u64 = 0xb1;
    const STAFF: u64 = 0xb2;
    const KNIFE: u64 = 0xb3;
    const SHOTGUN: u64 = 0xb4;

    fn story(advanced: &str) -> &'static str {
        match advanced {
            "guardian" | "sentinel" => "jedi_knight",
            "sage" | "shadow" => "jedi_consular",
            "commando" | "specialist" => "trooper",
            "gunslinger" | "scoundrel" => "smuggler",
            "juggernaut" | "marauder" => "sith_warrior",
            "sorcerer" | "assassin" => "sith_inquisitor",
            "mercenary" | "powertech" => "bounty_hunter",
            _ => "agent",
        }
    }

    /// The starter weapons; with `packages`, also the weapon kinds' abilities
    /// and a Guardian who has the ones for lightsabers and vibroblades.
    struct Game {
        packages: bool,
    }

    /// The ability a weapon kind asks for.
    fn ability(kind: u64) -> u64 {
        kind ^ 0xffff
    }

    fn fields(fields: Vec<Field>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields,
        }
    }

    fn record(id: u64, value: Value) -> Fields {
        fields(vec![Field { id, kind: 0, value }])
    }

    impl PrototypeSource for Game {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            let weapon = |kind| Ok(record(known::CBT_WEAPON_SPEC, Value::Ref(kind)));
            if let Some(item) = name.strip_prefix(crate::arsenal::STARTING_ITEMS) {
                return match item {
                    "mainhand_vibroblade" => weapon(BLADE),
                    "mainhand_electrostaff" => weapon(STAFF),
                    "offhand_vibroknife" => weapon(KNIFE),
                    "offhand_shotgun" => weapon(SHOTGUN),
                    "mainhand_blaster" => weapon(Weapon::BlasterPistol.spec()),
                    _ => Ok(fields(vec![])),
                };
            }
            if !self.packages {
                return Err("not here".into());
            }
            let has = [Weapon::Lightsaber.spec(), BLADE];
            match name {
                known::WEAPON_KINDS => {
                    let kinds = WEAPONS
                        .iter()
                        .map(|w| w.spec())
                        .chain([BLADE, STAFF, KNIFE, SHOTGUN])
                        .map(|kind| {
                            let needs = record(0x4000_000a_2d7b_8787, Value::Ref(ability(kind)));
                            (Value::Ref(kind), Value::Object(needs.fields))
                        })
                        .collect();
                    Ok(record(0x4000_0027_8630_6131, Value::Map(kinds)))
                }
                "apc.jedi_knight.guardian.base" => {
                    let entry = record(loadout::ENTRY_AUTO_ACQUIRE, Value::Bool(true));
                    let entries = has
                        .iter()
                        .map(|kind| {
                            let entry = Value::Object(entry.fields.clone());
                            (Value::Ref(ability(*kind)), entry)
                        })
                        .collect();
                    Ok(record(
                        known::ABL_PACKAGE_ABILITIES_LIST,
                        Value::Map(entries),
                    ))
                }
                _ => Err("not here".into()),
            }
        }

        fn fields_and_name_by_id(&self, _: u64) -> Result<(String, Fields), String> {
            Err("not here".into())
        }

        fn id_by_name(&self, name: &str) -> Option<u64> {
            let key = name.strip_prefix("class.pc.")?;
            Some(
                key.bytes()
                    .fold(7, |id, b| id * 31 % 1_000_003 + u64::from(b)),
            )
        }
    }

    fn wearer(advanced: &str, packages: bool) -> Wearer {
        Wearer {
            style: Arc::new(StyleGear::read(
                &Game { packages },
                advanced_kit(story(advanced), advanced),
                story(advanced),
            )),
            level: 50,
            alignment: 0,
        }
    }

    fn weapon(kind: u64, off_hand: bool) -> GearNeeds {
        GearNeeds {
            weapon: Some(kind),
            off_hand,
            ..Default::default()
        }
    }

    fn styles() -> impl Iterator<Item = &'static str> {
        STYLES
            .iter()
            .map(|s| crate::classes::ClassRoster::options_advanced_key(s))
    }

    #[test]
    fn each_style_uses_only_its_own_weapon() {
        for style in styles() {
            let me = wearer(style, false);
            let own = advanced_kit(story(style), style).weapon;
            for kind in WEAPONS {
                let allowed = me.unmet(&weapon(kind.spec(), false)).is_empty();
                assert_eq!(allowed, kind.spec() == own.spec(), "{style} {kind:?}");
            }
            // A second one of the same, only for the styles that fight so.
            let second = me.unmet(&weapon(own.spec(), true));
            let expected: &[Unmet] = if own.dual_wielding() {
                &[]
            } else {
                &[Unmet::SecondWeapon]
            };
            assert_eq!(second, expected, "{style}");
        }
    }

    #[test]
    fn every_style_can_use_what_it_starts_with() {
        for style in styles() {
            let me = wearer(style, true);
            let (main, off) = starter_weapons(style);
            for (name, off_hand) in [(main, false), (off, true)] {
                let item =
                    ItemRecord::from_fields(&Game { packages: true }.fields_by_name(name).unwrap());
                assert_eq!(
                    me.unmet(&GearNeeds::of(&item, off_hand)),
                    [],
                    "{style} {name}"
                );
            }
        }
    }

    #[test]
    fn the_abilities_a_style_has_decide_its_weapons() {
        let me = wearer("guardian", true);
        assert_eq!(me.unmet(&weapon(Weapon::Lightsaber.spec(), false)), []);
        assert_eq!(me.unmet(&weapon(BLADE, false)), []);
        assert_eq!(me.unmet(&weapon(STAFF, false)), [Unmet::Weapon]);
        assert_eq!(me.unmet(&weapon(SHOTGUN, true)), [Unmet::Weapon]);
        assert_eq!(me.unmet(&weapon(BLADE, true)), [Unmet::SecondWeapon]);
        assert_eq!(me.unmet(&weapon(0xdead, false)), [], "an unknown kind");
    }

    #[test]
    fn knives_and_shotguns_go_with_their_styles() {
        for (style, kind) in [
            ("sniper", KNIFE),
            ("operative", KNIFE),
            ("scoundrel", SHOTGUN),
        ] {
            let me = wearer(style, false);
            for other in [KNIFE, SHOTGUN] {
                let allowed = me.unmet(&weapon(other, true)).is_empty();
                assert_eq!(allowed, other == kind, "{style}");
            }
        }
    }

    #[test]
    fn off_hand_items_and_armor_follow_the_style() {
        let spec = |name: &str| {
            name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
            }) as i64
        };
        assert_eq!(spec("HEAVY"), known::ARMOR_HEAVY_STANDARD);
        let off = |name: &str| {
            let item = ItemRecord {
                shield_spec: Some(spec(name)),
                ..Default::default()
            };
            let needs = GearNeeds::of(&item, true);
            assert!(needs.off_hand_kind.is_some(), "{name}");
            needs
        };
        let armor = |weight| GearNeeds {
            armor: Some(weight),
            ..Default::default()
        };
        for (style, shield, focus, generator, heaviest) in [
            ("guardian", true, true, false, 3),
            ("juggernaut", true, true, false, 3),
            ("sentinel", false, false, false, 2),
            ("marauder", false, false, false, 2),
            ("sage", false, true, false, 1),
            ("sorcerer", false, true, false, 1),
            ("shadow", true, true, false, 1),
            ("assassin", true, true, false, 1),
            ("specialist", true, false, true, 3),
            ("powertech", true, false, true, 3),
            ("commando", false, false, true, 3),
            ("mercenary", false, false, false, 3),
            ("gunslinger", false, false, false, 2),
            ("scoundrel", false, false, false, 2),
            ("sniper", false, false, false, 2),
            ("operative", false, false, false, 2),
        ] {
            let me = wearer(style, false);
            let ok = |item: GearNeeds| me.unmet(&item).is_empty();
            assert_eq!(ok(off("SHIELD")), shield, "{style}");
            assert_eq!(ok(off("SHIELD_FORCE")), shield, "{style}");
            assert_eq!(ok(off("FOCUS")), focus, "{style}");
            assert_eq!(ok(off("GENERATOR")), generator, "{style}");
            assert!(ok(armor(known::ARMOR_ADAPTIVE)));
            assert!(ok(armor(known::ARMOR_LIGHT)));
            assert_eq!(ok(armor(known::ARMOR_MEDIUM)), heaviest >= 2, "{style}");
            assert_eq!(ok(armor(known::ARMOR_HEAVY)), heaviest >= 3, "{style}");
        }
    }

    #[test]
    fn level_alignment_and_class() {
        let mut me = wearer("sage", false);
        let level = |level| GearNeeds {
            level,
            ..Default::default()
        };
        assert_eq!(me.unmet(&level(50)), []);
        assert_eq!(me.unmet(&level(51)), [Unmet::Level(51)]);
        assert!(!Unmet::Level(51).is_style());

        let side = |alignment| GearNeeds {
            alignment,
            ..Default::default()
        };
        for (mine, item, allowed) in [
            (0, 1, false),
            (3, 3, true),
            (4, 3, true),
            (-4, 3, false),
            (0, -1, false),
            (-3, -3, true),
            (-2, -3, false),
            (5, -1, false),
        ] {
            me.alignment = mine;
            assert_eq!(me.unmet(&side(item)).is_empty(), allowed, "{mine} {item}");
        }
        assert_eq!(Unmet::Alignment(-4).text(), "Requires Dark IV");
        // The mark of no requirement.
        let none = ItemRecord {
            alignment_tier: Some(-100),
            ..Default::default()
        };
        assert_eq!(GearNeeds::of(&none, false).alignment, 0);

        let id = |name: &str| Game { packages: false }.id_by_name(name).unwrap();
        let only = |classes: Vec<u64>| GearNeeds {
            classes,
            ..Default::default()
        };
        // The game's records have names of their own for three classes.
        let consular = id("class.pc.jedi_wizard");
        assert_eq!(me.unmet(&only(vec![consular])), []);
        assert_eq!(
            me.unmet(&only(vec![consular, id("class.pc.jedi_knight")])),
            []
        );
        assert_eq!(
            wearer("commando", false).unmet(&only(vec![consular])),
            [Unmet::Class]
        );
        assert_eq!(
            me.unmet(&only(vec![id("class.pc.advanced.force_wizard")])),
            []
        );
        assert_eq!(
            me.unmet(&only(vec![id("class.pc.trooper")])),
            [Unmet::Class]
        );
        assert_eq!(me.unmet(&only(vec![0x77])), [], "a companion's class");
    }

    /// What the game's own data says each style can use. Prints it, to compare
    /// with the game.
    #[test]
    fn the_games_data_names_each_styles_weapons() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("install");
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let source = swtor_world::catalog::InstallSource {
            catalog: &catalog,
            install: &install,
        };
        let kinds =
            known::weapon_proficiencies(&source.fields_by_name(known::WEAPON_KINDS).unwrap());
        assert!(kinds.len() > WEAPONS.len());
        for style in styles() {
            let gear = StyleGear::read(&source, advanced_kit(story(style), style), story(style));
            let can: Vec<Weapon> = WEAPONS
                .into_iter()
                .filter(|w| !gear.barred.contains(&w.spec()))
                .collect();
            println!("{style}: {can:?}, {} kinds barred", gear.barred.len());
            assert!(can.len() < WEAPONS.len(), "{style}");
            assert_eq!(gear.all_classes.len(), 24);
            // The origin, the class (here the same) and the style are all found.
            assert_eq!(gear.classes.len(), 3, "{style}");
        }
    }
}
