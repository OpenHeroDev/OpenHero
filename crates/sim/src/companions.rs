//! Saved per-character companion roster state: unlocked companions, influence,
//! chosen combat role, active summoned companion, and worn gear references.

use std::collections::{BTreeMap, BTreeSet};

/// Combat role a companion can adopt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub enum CompanionRole {
    Tank = 0,
    #[default]
    Damage = 1,
    Heal = 2,
}

impl CompanionRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tank => "tank",
            Self::Damage => "damage",
            Self::Heal => "heal",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tank" => Some(Self::Tank),
            "damage" | "dps" => Some(Self::Damage),
            "heal" | "healer" => Some(Self::Heal),
            _ => None,
        }
    }
}

/// Saved state for a single companion in a character's roster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionState {
    /// `chrCompanionInfo_Prototype` key (the companion's spec id).
    pub spec_id: u64,
    pub unlocked: bool,
    pub influence: i64,
    pub role: CompanionRole,
    pub summoned: bool,
    /// Equipped item GOM ids.
    pub gear: Vec<u64>,
    /// Abilities the player switched off, by the role they were switched off
    /// in. The companion uses these only when the player presses them.
    pub switched_off: BTreeSet<(CompanionRole, u64)>,
}

impl CompanionState {
    pub fn new(spec_id: u64) -> Self {
        Self {
            spec_id,
            unlocked: true,
            influence: 0,
            role: CompanionRole::Damage,
            summoned: false,
            gear: Vec::new(),
            switched_off: BTreeSet::new(),
        }
    }

    /// The abilities switched off in the companion's present role.
    pub fn switched_off_now(&self) -> impl Iterator<Item = u64> + '_ {
        self.switched_off
            .iter()
            .filter(|(role, _)| *role == self.role)
            .map(|(_, ability)| *ability)
    }
}

/// Deterministic per-character companion roster.
///
/// Stored in `BTreeMap` order by `spec_id` so serialization and `World::hash`
/// are deterministic across peers. At most one companion is `summoned` at a time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompanionRoster {
    entries: BTreeMap<u64, CompanionState>,
}

impl CompanionRoster {
    /// Grants `spec_id` to the roster (marking it unlocked) and returns its
    /// state. Existing influence, role, summoned flag, and gear are preserved.
    pub fn grant(&mut self, spec_id: u64) -> &mut CompanionState {
        let entry = self
            .entries
            .entry(spec_id)
            .or_insert_with(|| CompanionState::new(spec_id));
        entry.unlocked = true;
        entry
    }

    /// Summons `spec_id` if it is in the roster and unlocked, dismissing any
    /// currently active companion. Returns `false` if `spec_id` is absent or
    /// locked.
    pub fn summon(&mut self, spec_id: u64) -> bool {
        self.is_unlocked(spec_id) && self.summon_by_script(spec_id)
    }

    /// Summons `spec_id` for a mission script. Missions bring companions that
    /// the player cannot call, so a locked companion comes too. Returns `false`
    /// if `spec_id` is not in the roster.
    pub fn summon_by_script(&mut self, spec_id: u64) -> bool {
        if !self.entries.contains_key(&spec_id) {
            return false;
        }
        for c in self.entries.values_mut() {
            c.summoned = c.spec_id == spec_id;
        }
        true
    }

    /// Dismisses whichever companion is currently summoned, returning its spec id.
    pub fn dismiss(&mut self) -> Option<u64> {
        let mut dismissed = None;
        for c in self.entries.values_mut() {
            if c.summoned {
                c.summoned = false;
                dismissed = Some(c.spec_id);
            }
        }
        dismissed
    }

    /// Dismisses `spec_id` if it is currently summoned.
    pub fn dismiss_id(&mut self, spec_id: u64) -> bool {
        if let Some(c) = self.entries.get_mut(&spec_id)
            && c.summoned
        {
            c.summoned = false;
            return true;
        }
        false
    }

    /// The currently summoned companion, if any.
    pub fn summoned(&self) -> Option<&CompanionState> {
        self.entries.values().find(|c| c.summoned)
    }

    /// The spec id of the currently summoned companion, if any.
    pub fn summoned_id(&self) -> Option<u64> {
        self.summoned().map(|c| c.spec_id)
    }

    pub fn is_unlocked(&self, spec_id: u64) -> bool {
        self.entries.get(&spec_id).is_some_and(|c| c.unlocked)
    }

    pub fn get(&self, spec_id: u64) -> Option<&CompanionState> {
        self.entries.get(&spec_id)
    }

    pub fn get_mut(&mut self, spec_id: u64) -> Option<&mut CompanionState> {
        self.entries.get_mut(&spec_id)
    }

    pub fn set_role(&mut self, spec_id: u64, role: CompanionRole) -> bool {
        let Some(c) = self.entries.get_mut(&spec_id) else {
            return false;
        };
        c.role = role;
        true
    }

    /// Switches `ability` on or off for `spec_id` in its present role, and
    /// returns whether it is now on. `None` when the roster lacks `spec_id`.
    pub fn toggle_ability(&mut self, spec_id: u64, ability: u64) -> Option<bool> {
        let c = self.entries.get_mut(&spec_id)?;
        let key = (c.role, ability);
        let on = c.switched_off.remove(&key);
        if !on {
            c.switched_off.insert(key);
        }
        Some(on)
    }

    pub fn set_influence(&mut self, spec_id: u64, influence: i64) -> bool {
        let Some(c) = self.entries.get_mut(&spec_id) else {
            return false;
        };
        c.influence = influence;
        true
    }

    pub fn add_influence(&mut self, spec_id: u64, delta: i64) -> i64 {
        let entry = self
            .entries
            .entry(spec_id)
            .or_insert_with(|| CompanionState::new(spec_id));
        entry.influence += delta;
        entry.influence
    }

    pub fn set_unlocked(&mut self, spec_id: u64, unlocked: bool) {
        let entry = self
            .entries
            .entry(spec_id)
            .or_insert_with(|| CompanionState::new(spec_id));
        entry.unlocked = unlocked;
        if !unlocked {
            entry.summoned = false;
        }
    }

    /// Returns `true` when `spec_id` is in the roster but currently lost/locked.
    pub fn can_reactivate(&self, spec_id: u64) -> bool {
        self.entries.get(&spec_id).is_some_and(|c| !c.unlocked)
    }

    /// Regains a previously lost companion (`unlocked == false` -> `true`),
    /// preserving saved influence, role, and gear.
    pub fn reactivate(&mut self, spec_id: u64) -> bool {
        let Some(c) = self.entries.get_mut(&spec_id) else {
            return false;
        };
        if c.unlocked {
            return false;
        }
        c.unlocked = true;
        true
    }

    pub fn remove(&mut self, spec_id: u64) -> Option<CompanionState> {
        self.entries.remove(&spec_id)
    }

    pub fn set_gear(&mut self, spec_id: u64, gear: Vec<u64>) -> bool {
        let Some(c) = self.entries.get_mut(&spec_id) else {
            return false;
        };
        c.gear = gear;
        true
    }

    /// Inserts a parsed companion state, preserving the invariant that at most
    /// one companion is summoned.
    pub fn insert(&mut self, state: CompanionState) {
        if state.summoned {
            self.dismiss();
        }
        self.entries.insert(state.spec_id, state);
    }

    pub fn iter(&self) -> impl Iterator<Item = &CompanionState> {
        self.entries.values()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Formats a single `companion` save line.
    pub fn format_line(c: &CompanionState) -> String {
        let mut line = format!(
            "companion {:016x} {} {} {} {}",
            c.spec_id,
            u8::from(c.unlocked),
            c.influence,
            c.role.as_str(),
            u8::from(c.summoned),
        );
        for item in &c.gear {
            line.push_str(&format!(" {item:016x}"));
        }
        line
    }

    /// Parses a single `companion` save line.
    pub fn parse_line(line: &str) -> Option<CompanionState> {
        let mut parts = line.split_whitespace();
        if parts.next()? != "companion" {
            return None;
        }
        let spec_id = u64::from_str_radix(parts.next()?, 16).ok()?;
        let unlocked = match parts.next()? {
            "1" | "true" => true,
            "0" | "false" => false,
            _ => return None,
        };
        let influence = parts.next()?.parse::<i64>().ok()?;
        let role = CompanionRole::parse(parts.next()?)?;
        let summoned = match parts.next()? {
            "1" | "true" => true,
            "0" | "false" => false,
            _ => return None,
        };
        let mut gear = Vec::new();
        for tok in parts {
            gear.push(u64::from_str_radix(tok, 16).ok()?);
        }
        Some(CompanionState {
            spec_id,
            unlocked,
            influence,
            role,
            summoned,
            gear,
            switched_off: BTreeSet::new(),
        })
    }

    /// Formats the `companion_off` save lines of `c`: one for each role with
    /// abilities switched off. They are lines of their own so that a save with
    /// none reads as it always did, and an older build skips only these.
    pub fn format_off_lines(c: &CompanionState) -> String {
        let mut by_role: BTreeMap<CompanionRole, String> = BTreeMap::new();
        for (role, ability) in &c.switched_off {
            by_role
                .entry(*role)
                .or_default()
                .push_str(&format!(" {ability:016x}"));
        }
        by_role
            .iter()
            .map(|(role, ids)| format!("companion_off {:016x} {}{ids}\n", c.spec_id, role.as_str()))
            .collect()
    }

    /// Reads a `companion_off` save line into the companion it names, whose
    /// own line comes first. Returns `false`, changing nothing, when the line
    /// is malformed or its companion is not in the roster.
    pub fn read_off_line(&mut self, line: &str) -> bool {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("companion_off") {
            return false;
        }
        let spec_id = parts.next().and_then(|s| u64::from_str_radix(s, 16).ok());
        let role = parts.next().and_then(CompanionRole::parse);
        let ids: Option<Vec<u64>> = parts.map(|t| u64::from_str_radix(t, 16).ok()).collect();
        let (Some(spec_id), Some(role), Some(ids)) = (spec_id, role, ids) else {
            return false;
        };
        let Some(c) = self.entries.get_mut(&spec_id) else {
            return false;
        };
        c.switched_off.extend(ids.into_iter().map(|id| (role, id)));
        true
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for c in self.entries.values() {
            out.push_str(&Self::format_line(c));
            out.push('\n');
            out.push_str(&Self::format_off_lines(c));
        }
        out
    }

    pub fn from_text(text: &str) -> (Self, Vec<String>) {
        let mut roster = Self::default();
        let mut bad = Vec::new();
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            if roster.read_off_line(line) {
                continue;
            }
            match Self::parse_line(line) {
                Some(c) => roster.insert(c),
                None => bad.push(line.to_string()),
            }
        }
        (roster, bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIRA: u64 = 0xe000_1111_2222_3333;
    const T7: u64 = 0xe000_4444_5555_6666;

    #[test]
    fn grant_summon_and_dismiss() {
        let mut roster = CompanionRoster::default();
        assert!(!roster.summon(KIRA), "cannot summon ungranted companion");

        roster.grant(KIRA);
        assert!(roster.is_unlocked(KIRA));
        assert_eq!(roster.summoned_id(), None);

        assert!(roster.summon(KIRA));
        assert_eq!(roster.summoned_id(), Some(KIRA));

        roster.grant(T7);
        assert!(roster.summon(T7));
        assert_eq!(roster.summoned_id(), Some(T7));
        assert!(
            !roster.get(KIRA).unwrap().summoned,
            "summoning T7 dismisses Kira"
        );

        assert_eq!(roster.dismiss(), Some(T7));
        assert_eq!(roster.summoned_id(), None);
        assert_eq!(roster.dismiss(), None);
    }

    #[test]
    fn a_script_summons_a_locked_companion_and_the_player_cannot() {
        let mut roster = CompanionRoster::default();
        assert!(!roster.summon_by_script(KIRA), "Kira is not in the roster");
        roster.grant(KIRA);
        roster.grant(T7);
        roster.summon(T7);
        roster.set_unlocked(KIRA, false);
        assert!(!roster.summon(KIRA));
        assert_eq!(roster.summoned_id(), Some(T7));

        assert!(roster.summon_by_script(KIRA));
        assert_eq!(roster.summoned_id(), Some(KIRA));
        assert!(!roster.is_unlocked(KIRA));
        let (back, bad) = CompanionRoster::from_text(&roster.to_text());
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(back, roster, "the companion is still out after a reload");

        roster.set_unlocked(KIRA, false);
        assert_eq!(roster.summoned_id(), None, "locking sends Kira away");
    }

    #[test]
    fn save_and_reload_round_trip() {
        let mut roster = CompanionRoster::default();
        roster.grant(KIRA);
        roster.set_influence(KIRA, 4250);
        roster.set_role(KIRA, CompanionRole::Heal);
        roster.set_gear(KIRA, vec![0x1001, 0x1002]);
        roster.summon(KIRA);

        roster.grant(T7);
        roster.set_role(T7, CompanionRole::Tank);
        roster.set_influence(T7, 1200);

        let text = roster.to_text();
        let (reloaded, bad) = CompanionRoster::from_text(&text);
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(reloaded, roster);
        assert_eq!(reloaded.summoned_id(), Some(KIRA));
        assert_eq!(reloaded.get(KIRA).unwrap().gear, vec![0x1001, 0x1002]);
        assert_eq!(reloaded.get(T7).unwrap().role, CompanionRole::Tank);
    }

    #[test]
    fn switched_off_abilities_are_kept_for_each_companion_and_role() {
        let mut roster = CompanionRoster::default();
        roster.grant(KIRA);
        roster.grant(T7);
        roster.set_gear(KIRA, vec![0x1001]);
        roster.set_role(KIRA, CompanionRole::Tank);
        assert_eq!(roster.toggle_ability(KIRA, 7), Some(false));
        assert_eq!(roster.toggle_ability(KIRA, 8), Some(false));
        assert_eq!(roster.toggle_ability(KIRA, 8), Some(true));
        roster.set_role(KIRA, CompanionRole::Heal);
        assert_eq!(roster.toggle_ability(KIRA, 9), Some(false));

        roster.summon(KIRA);
        roster.summon(T7);
        roster.summon(KIRA);
        let (mut back, bad) = CompanionRoster::from_text(&roster.to_text());
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(back, roster);
        let off = |r: &CompanionRoster, id| -> Vec<u64> {
            r.get(id).unwrap().switched_off_now().collect()
        };
        assert_eq!(off(&back, KIRA), [9]);
        back.set_role(KIRA, CompanionRole::Tank);
        assert_eq!(off(&back, KIRA), [7]);
        back.set_role(KIRA, CompanionRole::Damage);
        assert!(off(&back, KIRA).is_empty());
        assert!(off(&back, T7).is_empty());
        assert_eq!(back.toggle_ability(0xdead, 7), None);
    }

    #[test]
    fn an_older_save_loads_with_every_ability_on() {
        let old = "companion e000111122223333 1 4250 heal 1 0000000000001001\n";
        let (roster, bad) = CompanionRoster::from_text(old);
        assert!(bad.is_empty(), "{bad:?}");
        assert!(roster.get(KIRA).unwrap().switched_off.is_empty());
        assert_eq!(
            roster.to_text(),
            old,
            "nothing off leaves the save as it was"
        );
    }

    #[test]
    fn a_bad_switched_off_line_is_reported_and_changes_nothing() {
        let text = "companion e000111122223333 1 0 tank 0\n\
                    companion_off e000111122223333 tank 0007 nope\n\
                    companion_off e000444455556666 tank 0007\n";
        let (roster, bad) = CompanionRoster::from_text(text);
        assert_eq!(bad.len(), 2);
        assert!(roster.get(KIRA).unwrap().switched_off.is_empty());
    }
}
