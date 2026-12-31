//! Which looping idle animation the game's data gives an NPC placed in an
//! area.
//!
//! One record (`npcIdlePackagePrototype`) maps package names to an animation
//! action, and sometimes an effect and the weapon the NPC holds. An NPC's package comes
//! from the first of these that names one the map holds:
//!
//! 1. The idle list of the spawner row it spawned from. The spawner gives a
//!    key for each row (`spnIdleAnimationIndices`) into a second record
//!    (`npcListSpawnersIdleAnimationsPrototype`), and one name of the list is
//!    chosen.
//! 2. The idle the room file gives the placed spawner.
//! 3. The NPC record's idle package (`npcIdlePackageSpec`).
//! 4. The NPC record's idle class (`npcIdleAnimationClass`), when a package
//!    has that name.
//!
//! The order comes from another server project's reading of the game's
//! records, described here in our own words. It has not been compared with the
//! original game.

use std::collections::HashMap;

use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::{
    NPC_IDLE_ANIMATION_CLASS, NPC_IDLE_PACKAGE_ANIM, NPC_IDLE_PACKAGE_EPP, NPC_IDLE_PACKAGE_MAP,
    NPC_IDLE_PACKAGE_SPEC, NPC_IDLE_PACKAGE_WEAPON_MODE, NPC_LIST_SPAWNER_IDLE_ANIMATIONS,
    SpawnerAnim,
};

use crate::catalog::{
    PrototypeSource, SPAWNED_FQN, SPAWNER_ROWS, as_text, field, object_field, rows,
    spawned_records_from, spawner_fields_from,
};
use crate::spawners::{Spawner, SpawnerKind};

pub const IDLE_PACKAGES_RECORD: &str = "npcIdlePackagePrototype";
pub const SPAWNER_IDLES_RECORD: &str = "npcListSpawnersIdleAnimationsPrototype";

/// One idle package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdlePackage {
    pub name: String,
    /// The action it loops, such as `ambient.dg_shutdown_loop`. Empty when
    /// the package gives none.
    pub anim: String,
    /// The effect script that plays with it (`epp.…`).
    pub effect: Option<String>,
    /// The weapon it holds drawn. An idle without one keeps it put away.
    pub weapon: Option<IdleWeaponKind>,
}

/// Which of its weapons an NPC holds while it idles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleWeaponKind {
    Melee,
    Ranged,
}

impl IdleWeaponKind {
    /// From the client's combat mode (`staCombatMode`: 1 none, 2 melee,
    /// 3 ranged, 4 unarmed). The idle packages use only 2 and 3. That the
    /// field holds this enum is inferred: another server project hands its
    /// value to the client as the combat mode, with the weapon drawn.
    fn from_mode(mode: i64) -> Option<Self> {
        match mode {
            2 => Some(Self::Melee),
            3 => Some(Self::Ranged),
            _ => None,
        }
    }
}

/// Every idle package, and the idle lists spawners pick from.
#[derive(Debug, Clone, Default)]
pub struct IdleTable {
    /// By lower-case package name.
    packages: HashMap<String, IdlePackage>,
    lists: HashMap<i64, Vec<String>>,
}

fn int(value: &Value) -> Option<i64> {
    match value {
        Value::Int(n) | Value::Enum(n) => Some(*n),
        _ => None,
    }
}

fn text(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(as_text)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

impl IdleTable {
    /// Reads both records. One that is missing leaves its part empty.
    pub fn read(source: &dyn PrototypeSource) -> Self {
        let mut table = Self::default();
        if let Ok(fields) = source.fields_by_name(IDLE_PACKAGES_RECORD) {
            table.take_packages(&fields);
        }
        if let Ok(fields) = source.fields_by_name(SPAWNER_IDLES_RECORD) {
            table.take_lists(&fields);
        }
        table
    }

    fn take_packages(&mut self, fields: &Fields) {
        let Some(Value::Map(entries)) = field(fields, NPC_IDLE_PACKAGE_MAP) else {
            return;
        };
        for (key, value) in entries {
            let Some(name) =
                text(Some(key)).or_else(|| text(object_field(value, NPC_IDLE_PACKAGE_SPEC)))
            else {
                continue;
            };
            let owned = |id| text(object_field(value, id)).map(str::to_string);
            self.packages.insert(
                name.to_ascii_lowercase(),
                IdlePackage {
                    name: name.to_string(),
                    anim: owned(NPC_IDLE_PACKAGE_ANIM).unwrap_or_default(),
                    effect: owned(NPC_IDLE_PACKAGE_EPP),
                    weapon: object_field(value, NPC_IDLE_PACKAGE_WEAPON_MODE)
                        .and_then(int)
                        .and_then(IdleWeaponKind::from_mode),
                },
            );
        }
    }

    fn take_lists(&mut self, fields: &Fields) {
        let Some(Value::Map(entries)) = field(fields, NPC_LIST_SPAWNER_IDLE_ANIMATIONS) else {
            return;
        };
        for (key, value) in entries {
            let Some(key) = int(key) else { continue };
            let names = rows(value)
                .into_iter()
                .filter_map(|v| text(Some(v)).map(str::to_string))
                .collect();
            self.lists.insert(key, names);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.packages.is_empty()
    }

    pub fn package(&self, name: &str) -> Option<&IdlePackage> {
        self.packages.get(&name.trim().to_ascii_lowercase())
    }

    /// The effect scripts the packages name. One can come more than once.
    pub fn effects(&self) -> impl Iterator<Item = &str> {
        self.packages.values().filter_map(|p| p.effect.as_deref())
    }

    /// The package the NPC at `spawner` idles with. The choice from a list
    /// follows [`Spawner::roll`], so it is the same in every session.
    pub fn for_spawner(
        &self,
        source: &dyn PrototypeSource,
        spawner: &Spawner,
    ) -> Option<&IdlePackage> {
        if spawner.kind != SpawnerKind::Creature || self.is_empty() {
            return None;
        }
        let npc = spawned_records_from(source, spawner)
            .ok()
            .and_then(|records| records.into_iter().next());
        self.spawner_list_idle(source, spawner, npc.as_ref().map(|(name, _)| name.as_str()))
            .or_else(|| self.package(spawner.idle.as_deref()?))
            .or_else(|| {
                let (_, npc) = npc.as_ref()?;
                [NPC_IDLE_PACKAGE_SPEC, NPC_IDLE_ANIMATION_CLASS]
                    .into_iter()
                    .find_map(|id| self.package(text(field(npc, id))?))
            })
    }

    fn spawner_list_idle(
        &self,
        source: &dyn PrototypeSource,
        spawner: &Spawner,
        npc: Option<&str>,
    ) -> Option<&IdlePackage> {
        if self.lists.is_empty() || spawner.fqn.starts_with("npc.") {
            return None;
        }
        let record = spawner_fields_from(source, spawner).ok()?;
        let keys = SpawnerAnim::from_fields(&record).idle_indices;
        if keys.is_empty() {
            return None;
        }
        // The keys follow the record's own row order, not the order the
        // spawn chances put the rows in.
        let row = rows(field(&record, SPAWNER_ROWS)?)
            .into_iter()
            .position(|row| object_field(row, SPAWNED_FQN).and_then(as_text) == npc)?;
        let known: Vec<&IdlePackage> = self
            .lists
            .get(keys.get(row)?)?
            .iter()
            .filter_map(|name| self.package(name))
            .collect();
        // The row's own choice reads the roll's low bits, so this one reads
        // the high ones.
        let roll = (spawner.roll() >> 32) as usize;
        known.get(roll.checked_rem(known.len())?).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::Field;
    use fmt_swtor::gom::known::SPN_IDLE_ANIMATION_INDICES;
    use fmt_swtor::math::Quat;

    struct Records(HashMap<String, Fields>);

    impl PrototypeSource for Records {
        fn fields_by_name(&self, name: &str) -> Result<Fields, String> {
            self.0.get(name).cloned().ok_or_else(|| name.to_string())
        }
        fn fields_and_name_by_id(&self, id: u64) -> Result<(String, Fields), String> {
            Err(format!("{id:x}"))
        }
    }

    fn list(pairs: Vec<(u64, Value)>) -> Vec<Field> {
        pairs
            .into_iter()
            .map(|(id, value)| Field { id, kind: 0, value })
            .collect()
    }

    fn record(pairs: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: list(pairs),
        }
    }

    fn s(text: &str) -> Value {
        Value::Str(text.into())
    }

    fn package(name: &str, anim: &str) -> (Value, Value) {
        let fields = vec![(NPC_IDLE_PACKAGE_ANIM, s(anim))];
        (s(name), Value::Object(list(fields)))
    }

    #[test]
    fn a_package_says_which_weapon_is_held() {
        let held = |mode: Option<i64>| {
            let mut fields = vec![(NPC_IDLE_PACKAGE_ANIM, s("ambient.guard"))];
            fields.extend(mode.map(|m| (NPC_IDLE_PACKAGE_WEAPON_MODE, Value::Enum(m))));
            let mut table = IdleTable::default();
            table.take_packages(&record(vec![(
                NPC_IDLE_PACKAGE_MAP,
                Value::Map(vec![(s("Guard"), Value::Object(list(fields)))]),
            )]));
            table.package("guard").unwrap().weapon
        };
        assert_eq!(held(Some(2)), Some(IdleWeaponKind::Melee));
        assert_eq!(held(Some(3)), Some(IdleWeaponKind::Ranged));
        assert_eq!(held(Some(1)), None);
        assert_eq!(held(None), None);
    }

    /// A spawner of two NPCs whose second row has the idle list 7.
    fn records() -> Records {
        let row = |npc: &str| Value::Object(list(vec![(SPAWNED_FQN, s(npc))]));
        Records(HashMap::from([
            (
                IDLE_PACKAGES_RECORD.to_string(),
                record(vec![(
                    NPC_IDLE_PACKAGE_MAP,
                    Value::Map(vec![
                        package("Sit", "ambient.sit"),
                        package("Lean", "ambient.lean"),
                        package("Console", "ambient.console"),
                        package("Creature - Default", "ambient.creature"),
                    ]),
                )]),
            ),
            (
                SPAWNER_IDLES_RECORD.to_string(),
                record(vec![(
                    NPC_LIST_SPAWNER_IDLE_ANIMATIONS,
                    Value::Map(vec![(
                        Value::Int(7),
                        Value::List(vec![s("Sit"), s("gone"), s("Lean")]),
                    )]),
                )]),
            ),
            (
                "spn.one".to_string(),
                record(vec![
                    (SPAWNER_ROWS, Value::List(vec![row("npc.beast")])),
                    (
                        SPN_IDLE_ANIMATION_INDICES,
                        Value::List(vec![Value::Int(0), Value::Int(7)]),
                    ),
                ]),
            ),
            (
                "spn.listed".to_string(),
                record(vec![
                    (
                        SPAWNER_ROWS,
                        Value::List(vec![row("npc.missing"), row("npc.tech")]),
                    ),
                    (
                        SPN_IDLE_ANIMATION_INDICES,
                        Value::List(vec![Value::Int(0), Value::Int(7)]),
                    ),
                ]),
            ),
            (
                "npc.beast".to_string(),
                record(vec![(NPC_IDLE_ANIMATION_CLASS, s("Creature - Default"))]),
            ),
            (
                "npc.tech".to_string(),
                record(vec![
                    (NPC_IDLE_PACKAGE_SPEC, s("console")),
                    (NPC_IDLE_ANIMATION_CLASS, s("Creature - Default")),
                ]),
            ),
        ]))
    }

    fn spawner(fqn: &str, idle: Option<&str>) -> Spawner {
        Spawner {
            name: fqn.into(),
            path: fqn.into(),
            fqn: fqn.into(),
            kind: SpawnerKind::Creature,
            encounter: None,
            encounter_instance: None,
            idle: idle.map(str::to_string),
            position: [0.0; 3],
            rotation: Quat::IDENTITY,
        }
    }

    #[test]
    fn the_idle_comes_from_the_first_place_that_names_a_known_package() {
        let source = records();
        let table = IdleTable::read(&source);
        let anim = |fqn: &str, idle| {
            table
                .for_spawner(&source, &spawner(fqn, idle))
                .map(|p| p.anim.clone())
        };
        // The class, when nothing nearer names a package.
        assert_eq!(anim("spn.one", None).unwrap(), "ambient.creature");
        // The NPC's own package before its class.
        assert_eq!(anim("npc.tech", None).unwrap(), "ambient.console");
        // The room's before the NPC's, unless no package has its name.
        assert_eq!(anim("npc.tech", Some("Sit")).unwrap(), "ambient.sit");
        assert_eq!(anim("npc.tech", Some("nope")).unwrap(), "ambient.console");
        assert_eq!(anim("spn.unknown", None), None);
    }

    #[test]
    fn a_spawner_list_belongs_to_the_row_that_spawned() {
        let source = records();
        let table = IdleTable::read(&source);
        let mut seen = std::collections::BTreeSet::new();
        for x in 0..40 {
            let mut place = spawner("spn.listed", Some("Console"));
            place.position[0] = x as f32;
            let anim = &table.for_spawner(&source, &place).unwrap().anim;
            assert_eq!(anim, &table.for_spawner(&source, &place).unwrap().anim);
            seen.insert(anim.clone());
        }
        // Both known names of the list come up, and the room's never does.
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            ["ambient.lean", "ambient.sit"]
        );
    }

    #[test]
    fn placeables_have_no_idle() {
        let source = records();
        let mut thing = spawner("npc.tech", None);
        thing.kind = SpawnerKind::Placeable;
        assert!(
            IdleTable::read(&source)
                .for_spawner(&source, &thing)
                .is_none()
        );
    }
}
