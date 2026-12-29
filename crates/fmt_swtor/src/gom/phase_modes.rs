//! The level rules a phase record (`phs.*`) sets for each mode it can be
//! played in: the level the mode raises a character to, and the highest level
//! a character fights at in it. [`super::known::PhaseRecord`] holds who may
//! enter the phase.

use super::fields::{Field, Fields, Value};

pub const STORY_BOLSTER: u64 = 0x4000_0042_6936_e2e9;
pub const NORMAL_BOLSTER: u64 = 0x4000_0042_6934_e681;
pub const HARD_BOLSTER: u64 = 0x4000_0042_6934_e682;
pub const MASTER_BOLSTER: u64 = 0x4000_0044_aea9_e5b2;
pub const SOLO_LEVEL_SYNC: u64 = 0x4000_0044_ab82_18d0;
pub const NORMAL_LEVEL_SYNC: u64 = 0x4000_0044_ab82_18d1;
pub const HARD_LEVEL_SYNC: u64 = 0x4000_0044_ab82_18d2;
pub const MASTER_LEVEL_SYNC: u64 = 0x4000_0044_aea9_e5b4;

/// The record that says which phase takes up a whole area.
pub const PHASE_INSTANCES: &str = "phsInstanceDataPrototype";
/// Its map from an area's id to the phase's record.
pub const PHASE_BY_AREA: u64 = 0x4000_0013_a33a_3f45;

/// The modes the records name. A flashpoint's normal mode is the one players
/// know as veteran, and its hard mode is the one they know as master. Only an
/// uprising has the fields of the fourth mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhaseMode {
    /// The records call its bolster "story" and its level sync "solo".
    Story,
    Normal,
    Hard,
    Master,
}

impl PhaseMode {
    /// The number conditions know the mode by (`phsFlashpointDifficulty`).
    pub fn difficulty(self) -> i64 {
        match self {
            PhaseMode::Normal => 1,
            PhaseMode::Hard => 2,
            PhaseMode::Story => 3,
            PhaseMode::Master => 5,
        }
    }
}

/// What one mode does to a character's level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModeLevels {
    /// The level the mode raises a lower character to. The records go up to
    /// 85, which is over the highest level a character can have.
    pub bolster: Option<u8>,
    /// The highest level a character fights at.
    pub sync: Option<u8>,
}

/// The level rules of every mode of one phase.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhaseModes {
    pub story: ModeLevels,
    pub normal: ModeLevels,
    pub hard: ModeLevels,
    pub master: ModeLevels,
}

impl PhaseModes {
    pub fn from_fields(f: &Fields) -> Self {
        let mut out = Self::default();
        for Field { id, value, .. } in &f.fields {
            let Value::Int(value) = *value else { continue };
            let level = u8::try_from(value).ok().filter(|level| *level > 0);
            match *id {
                STORY_BOLSTER => out.story.bolster = level,
                NORMAL_BOLSTER => out.normal.bolster = level,
                HARD_BOLSTER => out.hard.bolster = level,
                MASTER_BOLSTER => out.master.bolster = level,
                SOLO_LEVEL_SYNC => out.story.sync = sync_level(value),
                NORMAL_LEVEL_SYNC => out.normal.sync = sync_level(value),
                HARD_LEVEL_SYNC => out.hard.sync = sync_level(value),
                MASTER_LEVEL_SYNC => out.master.sync = sync_level(value),
                _ => {}
            }
        }
        out
    }

    pub fn levels(&self, mode: PhaseMode) -> ModeLevels {
        match mode {
            PhaseMode::Story => self.story,
            PhaseMode::Normal => self.normal,
            PhaseMode::Hard => self.hard,
            PhaseMode::Master => self.master,
        }
    }
}

/// The phase record that takes up the whole area `area`, from the fields of
/// [`PHASE_INSTANCES`].
pub fn phase_of_area(instances: &Fields, area: u64) -> Option<u64> {
    let map = instances.fields.iter().find(|f| f.id == PHASE_BY_AREA)?;
    let Value::Map(rows) = &map.value else {
        return None;
    };
    let id = |v: &Value| match v {
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        _ => None,
    };
    rows.iter()
        .find(|(key, _)| id(key) == Some(area))
        .and_then(|(_, phase)| id(phase))
}

/// The FNV-1a state after the part of a level sync id's name that comes
/// before the level.
const SYNC_NAME: u64 = 0x8b2c_5252_4acd_632d;

/// The level a level sync id stands for. The id is the 64-bit FNV-1a hash of
/// a name that ends in the level. The first part of the name is not known,
/// but its hash state is, and it is the same for every id the area table
/// lists beside a level. The areas without a limit carry the id of level 80.
/// One id of the veteran and master modes does not fit, so it has no level.
pub fn sync_level(id: i64) -> Option<u8> {
    (1..=99u8).find(|level| sync_id(*level) == id)
}

fn sync_id(level: u8) -> i64 {
    level
        .to_string()
        .bytes()
        .fold(SYNC_NAME, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
        .cast_signed()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(fields: Vec<(u64, Value)>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields: fields
                .into_iter()
                .map(|(id, value)| Field { id, kind: 0, value })
                .collect(),
        }
    }

    /// Ids and levels that stand side by side in the area table.
    #[test]
    fn a_level_sync_id_gives_the_level_the_area_table_lists_beside_it() {
        for (id, level) in [
            (4219297930281930412, 10),
            (4221139612258805387, 33),
            (4215506814188615784, 50),
            (4215512311746756839, 55),
            (4218306170793473315, 60),
            (4217349595677118970, 70),
            (4217346297142234337, 75),
        ] {
            assert_eq!(sync_level(id), Some(level));
        }
        // The id of the areas without a limit.
        assert_eq!(sync_level(4212566720095347245), Some(80));
        // The id nearly every veteran mode has, whose meaning is not known.
        assert_eq!(sync_level(-2756855943444957119), None);
        assert_eq!(sync_level(0), None);
    }

    /// The values of an uprising, the only kind with a fourth mode, and of
    /// Corellia's story mode.
    #[test]
    fn every_mode_reads_its_own_fields() {
        let unknown = -2756855943444957119;
        let modes = PhaseModes::from_fields(&record(vec![
            (STORY_BOLSTER, Value::Int(75)),
            (SOLO_LEVEL_SYNC, Value::Int(4217346297142234337)),
            (NORMAL_BOLSTER, Value::Int(65)),
            (NORMAL_LEVEL_SYNC, Value::Int(4218309469328357948)),
            (HARD_BOLSTER, Value::Int(85)),
            (HARD_LEVEL_SYNC, Value::Int(unknown)),
            (MASTER_BOLSTER, Value::Int(80)),
            (MASTER_LEVEL_SYNC, Value::Int(unknown)),
        ]));
        let at = |mode| {
            let ModeLevels { bolster, sync } = modes.levels(mode);
            (bolster, sync)
        };
        assert_eq!(at(PhaseMode::Story), (Some(75), Some(75)));
        assert_eq!(at(PhaseMode::Normal), (Some(65), Some(65)));
        assert_eq!(at(PhaseMode::Hard), (Some(85), None));
        assert_eq!(at(PhaseMode::Master), (Some(80), None));
        assert_eq!(
            PhaseModes::from_fields(&record(vec![])),
            PhaseModes::default()
        );
    }

    #[test]
    fn an_area_names_the_phase_that_fills_it() {
        let rows = vec![(Value::Ref(20), Value::Ref(0xe000_0000_0000_0001))];
        let instances = record(vec![(PHASE_BY_AREA, Value::Map(rows))]);
        assert_eq!(phase_of_area(&instances, 20), Some(0xe000_0000_0000_0001));
        assert_eq!(phase_of_area(&instances, 21), None);
        assert_eq!(phase_of_area(&record(vec![]), 20), None);
    }
}
