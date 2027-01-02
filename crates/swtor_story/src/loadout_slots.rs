//! A character's saved loadouts and their two combat styles.
//!
//! The loadout in use is only as fresh as the last time it was put away, so
//! every change of loadout is handed what the character has on now (`worn`)
//! and keeps that first.

use crate::save::{MAX_LOADOUT_SLOTS, SavedLoadoutSlot};

/// Loadouts a character has without buying more.
pub const OPEN_LOADOUT_SLOTS: u8 = 4;
/// The level a second combat style opens at. SWTOR opens it at the end of the
/// class story's third chapter, which is not tracked yet; that chapter was
/// written for level 50.
pub const SECOND_STYLE_LEVEL: u32 = 50;
/// The saved slot that holds the combat style not in use, as it was last
/// fought with. Not one of the loadouts a player sees.
const OTHER_STYLE: u8 = 0;

/// The loadouts of one character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loadouts {
    /// The combat style chosen first, once there is a second.
    pub first_style: Option<String>,
    pub second_style: Option<String>,
    pub second_style_unlocked: bool,
    /// The loadout in use, counted from 1.
    pub active_loadout: u8,
    pub slots: Vec<SavedLoadoutSlot>,
}

impl Default for Loadouts {
    fn default() -> Self {
        Self {
            first_style: None,
            second_style: None,
            second_style_unlocked: true,
            active_loadout: 1,
            slots: Vec::new(),
        }
    }
}

/// Why a combat style cannot be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleRefusal {
    NotYet,
    BothChosen,
}

impl StyleRefusal {
    pub fn text(self) -> String {
        match self {
            Self::NotYet => {
                format!("You can choose a second combat style at level {SECOND_STYLE_LEVEL}.")
            }
            Self::BothChosen => "You have already chosen both of your combat styles.".into(),
        }
    }
}

impl Loadouts {
    pub fn get(&self, slot: u8) -> Option<&SavedLoadoutSlot> {
        self.slots.iter().find(|s| s.slot == slot)
    }

    /// Writes `worn` into `slot`, which keeps its own number and name. An
    /// outfit that is not known keeps the one saved.
    fn put(&mut self, slot: u8, worn: &SavedLoadoutSlot) {
        let mut kept = worn.clone();
        kept.slot = slot;
        kept.name = format!("Loadout {slot}");
        match self.slots.iter_mut().find(|s| s.slot == slot) {
            Some(old) => {
                kept.name = std::mem::take(&mut old.name);
                kept.outfit = kept.outfit.or(old.outfit);
                *old = kept;
            }
            None => {
                self.slots.push(kept);
                self.slots.sort_by_key(|s| s.slot);
            }
        }
    }

    /// Keeps what the character has on as the loadout in use.
    pub fn keep(&mut self, worn: &SavedLoadoutSlot) {
        self.active_loadout = self.active_loadout.clamp(1, MAX_LOADOUT_SLOTS);
        self.put(self.active_loadout, worn);
    }

    /// Makes a new loadout of what the character has on, in the first free
    /// slot, and uses it. `None` with no slot free.
    pub fn create(&mut self, name: Option<&str>, worn: &SavedLoadoutSlot) -> Option<u8> {
        self.keep(worn);
        let free = (1..=OPEN_LOADOUT_SLOTS).find(|n| self.get(*n).is_none())?;
        self.put(free, worn);
        if let Some(name) = name {
            self.rename(free, name);
        }
        self.active_loadout = free;
        Some(free)
    }

    /// Copies what the character has on into another loadout.
    pub fn copy_to(&mut self, slot: u8, worn: &SavedLoadoutSlot) -> bool {
        if !(1..=OPEN_LOADOUT_SLOTS).contains(&slot) || slot == self.active_loadout {
            return false;
        }
        self.keep(worn);
        self.put(slot, worn);
        true
    }

    pub fn rename(&mut self, slot: u8, name: &str) -> bool {
        let name = name.trim();
        match self.slots.iter_mut().find(|s| s.slot == slot) {
            Some(saved) if !name.is_empty() && slot != OTHER_STYLE => {
                saved.name = name.into();
                true
            }
            _ => false,
        }
    }

    /// Changes to a saved loadout and returns it. `None`, with nothing
    /// changed, when it is empty or already in use.
    pub fn activate(&mut self, slot: u8, worn: &SavedLoadoutSlot) -> Option<SavedLoadoutSlot> {
        if slot == OTHER_STYLE || slot == self.active_loadout {
            return None;
        }
        let next = self.get(slot)?.clone();
        self.keep(worn);
        self.active_loadout = slot;
        Some(next)
    }

    /// Fights as `style` instead of `now`, in the loadout in use. The style
    /// left is put aside and the other one comes back as it was; `None` when
    /// it has not been fought with. A style the character does not have
    /// becomes their second, if they may choose one.
    pub fn take_style(
        &mut self,
        style: &str,
        now: &str,
        worn: &SavedLoadoutSlot,
        style_of: impl Fn(&SavedLoadoutSlot) -> String,
    ) -> Result<Option<SavedLoadoutSlot>, StyleRefusal> {
        let has = |chosen: &Option<String>| chosen.as_deref() == Some(style);
        if !has(&self.first_style) && !has(&self.second_style) {
            if self.second_style.is_some() {
                return Err(StyleRefusal::BothChosen);
            }
            if !self.second_style_unlocked {
                return Err(StyleRefusal::NotYet);
            }
            self.first_style = Some(now.into());
            self.second_style = Some(style.into());
        }
        let back = self
            .get(OTHER_STYLE)
            .filter(|s| style_of(s) == style)
            .cloned();
        self.keep(worn);
        self.put(OTHER_STYLE, worn);
        Ok(back)
    }

    /// Finds the first style in a save from before it was kept. `now` is the
    /// style fought with. With nothing to tell the two apart, the second can
    /// be chosen again.
    pub fn find_first_style(&mut self, now: &str, style_of: impl Fn(&SavedLoadoutSlot) -> String) {
        let Some(second) = self.second_style.as_deref() else {
            return;
        };
        if self.first_style.is_some() {
            return;
        }
        self.first_style = std::iter::once(now.to_string())
            .chain(self.slots.iter().map(style_of))
            .find(|s| s != second);
        if self.first_style.is_none() {
            self.second_style = None;
            self.second_style_unlocked = true;
        }
    }
}

/// How one worn item is kept: its equipment slot and its record.
pub fn gear_entry(slot: usize, record: &str) -> String {
    format!("{slot}={record}")
}

/// Puts on the gear a loadout was saved with, and takes off what it was saved
/// without. `worn` holds the equipment slots from slot 1 and `bag` the slots
/// that may be used. `record` names an item, `wearable` says whether this
/// wearer can use it, and `goes_in` whether it goes in an equipment slot, for
/// older saves that do not say. Nothing is ever lost: gear only changes places,
/// and with the bag full the rest stays on. Returns how many items could not
/// be put on. A loadout saved with no gear changes nothing.
pub fn change_gear<T>(
    gear: &[String],
    worn: &mut [Option<T>],
    bag: &mut [Option<T>],
    record: impl Fn(&T) -> Option<String>,
    wearable: impl Fn(&T) -> bool,
    goes_in: impl Fn(&T, usize) -> bool,
) -> usize {
    if gear.is_empty() {
        return 0;
    }
    let mut missing = 0;
    let mut settled = vec![false; worn.len()];
    let is = |item: &Option<T>, wanted: &str| {
        item.as_ref()
            .is_some_and(|i| record(i).as_deref() == Some(wanted))
    };
    // Slots already right are settled first, so that no other slot takes
    // their item.
    let mut left = Vec::new();
    for entry in gear {
        // Older saves hold the record alone.
        let (slot, wanted) = match entry.split_once('=') {
            Some((slot, wanted)) => (slot.parse::<usize>().ok(), wanted),
            None => (None, entry.as_str()),
        };
        let at = (0..worn.len())
            .find(|&at| !settled[at] && slot.is_none_or(|s| s == at + 1) && is(&worn[at], wanted));
        match at {
            Some(at) => settled[at] = true,
            None => left.push((slot, wanted)),
        }
    }
    for (slot, wanted) in left {
        let place = |item: &T, settled: &[bool]| {
            let here = |at: usize| slot.map_or_else(|| goes_in(item, at + 1), |s| s == at + 1);
            (0..settled.len()).find(|&at| !settled[at] && here(at) && wearable(item))
        };
        let carried = bag.iter().enumerate().find_map(|(from, item)| {
            let at = is(item, wanted).then(|| place(item.as_ref()?, &settled))??;
            Some((from, at))
        });
        if let Some((from, at)) = carried {
            std::mem::swap(&mut bag[from], &mut worn[at]);
            settled[at] = true;
            continue;
        }
        // Worn in the other slot of a pair.
        let moved = (0..worn.len()).find_map(|from| {
            let at = (!settled[from] && is(&worn[from], wanted))
                .then(|| place(worn[from].as_ref()?, &settled))??;
            Some((from, at))
        });
        match moved {
            Some((from, at)) => {
                worn.swap(from, at);
                settled[at] = true;
            }
            // What is worn there stays on in its place.
            None => {
                missing += 1;
                if let Some(at) = slot.and_then(|s| s.checked_sub(1))
                    && let Some(kept) = settled.get_mut(at)
                {
                    *kept = true;
                }
            }
        }
    }
    // An older save does not say which slots were empty.
    if gear.iter().all(|entry| entry.contains('=')) {
        for at in 0..worn.len() {
            if !settled[at]
                && worn[at].is_some()
                && let Some(free) = bag.iter().position(Option::is_none)
            {
                bag[free] = worn[at].take();
            }
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worn(style: &str, item: &str) -> SavedLoadoutSlot {
        SavedLoadoutSlot {
            slot: 0,
            name: String::new(),
            loadout_key: style.into(),
            discipline_key: format!("{style}_discipline"),
            utilities: [1; 8],
            quickbar: vec![format!("{style}_bar")],
            wheel: Vec::new(),
            gear: vec![gear_entry(1, item)],
            outfit: Some(2),
        }
    }

    fn style_of(slot: &SavedLoadoutSlot) -> String {
        slot.loadout_key.clone()
    }

    #[test]
    fn three_loadouts_come_back_as_they_were_left() {
        let mut all = Loadouts::default();
        let (tank, heal, damage) = (worn("a", "tank"), worn("b", "heal"), worn("a", "damage"));
        assert_eq!(all.create(None, &tank), Some(2));
        assert_eq!(all.create(Some(" Damage "), &heal), Some(3));
        // Each one shows what was on as it was left, not as it was made.
        let two = all.activate(2, &damage).unwrap();
        assert_eq!(
            (two.gear, two.quickbar),
            (heal.gear.clone(), heal.quickbar.clone())
        );
        let one = all.activate(1, &two_with(&all, 2)).unwrap();
        assert_eq!((one.gear, one.outfit), (tank.gear.clone(), Some(2)));
        let three = all.activate(3, &tank).unwrap();
        assert_eq!((three.name.as_str(), three.gear), ("Damage", damage.gear));
        assert_eq!(all.activate(3, &heal), None, "already in use");
        assert_eq!(all.activate(4, &heal), None, "empty");
        assert_eq!(all.active_loadout, 3);
    }

    fn two_with(all: &Loadouts, slot: u8) -> SavedLoadoutSlot {
        all.get(slot).unwrap().clone()
    }

    #[test]
    fn a_copy_leaves_the_loadout_in_use_alone() {
        let mut all = Loadouts::default();
        assert!(!all.copy_to(1, &worn("a", "x")), "onto itself");
        assert!(!all.copy_to(9, &worn("a", "x")), "locked");
        assert!(all.copy_to(2, &worn("a", "x")));
        assert_eq!(all.active_loadout, 1);
        assert_eq!(all.get(2).unwrap().name, "Loadout 2");
        assert!(!all.rename(2, "  "));
    }

    #[test]
    fn only_two_styles_and_each_keeps_its_own_things() {
        let mut all = Loadouts {
            second_style_unlocked: false,
            ..Default::default()
        };
        let a = worn("a", "saber");
        assert_eq!(
            all.take_style("b", "a", &a, style_of),
            Err(StyleRefusal::NotYet)
        );
        all.second_style_unlocked = true;
        // Never fought with: nothing to bring back.
        assert_eq!(all.take_style("b", "a", &a, style_of), Ok(None));
        let b = worn("b", "staff");
        assert_eq!(
            all.take_style("c", "b", &b, style_of),
            Err(StyleRefusal::BothChosen)
        );
        let back = all.take_style("a", "b", &b, style_of).unwrap().unwrap();
        assert_eq!(
            (back.gear, back.quickbar),
            (a.gear.clone(), a.quickbar.clone())
        );
        let back = all.take_style("b", "a", &a, style_of).unwrap().unwrap();
        assert_eq!(back.gear, b.gear);
        assert_eq!(all.active_loadout, 1);
    }

    #[test]
    fn an_older_save_gets_its_first_style_back() {
        let mut all = Loadouts {
            second_style: Some("b".into()),
            slots: vec![worn("b", "x"), worn("a", "y")],
            ..Default::default()
        };
        all.find_first_style("b", style_of);
        assert_eq!(all.first_style.as_deref(), Some("a"));
        all.first_style = None;
        all.slots.pop();
        all.find_first_style("b", style_of);
        assert_eq!((all.first_style, all.second_style), (None, None));
    }

    fn items(names: &[&'static str]) -> Vec<Option<&'static str>> {
        names
            .iter()
            .map(|n| (!n.is_empty()).then_some(*n))
            .collect()
    }

    /// Slot 1 takes weapons, 2 and 3 are a pair of relics.
    fn change(
        gear: &[&str],
        on: &mut [Option<&'static str>],
        bag: &mut [Option<&'static str>],
    ) -> usize {
        let gear: Vec<_> = gear.iter().map(|g| g.to_string()).collect();
        change_gear(
            &gear,
            on,
            bag,
            |i| Some(i.to_string()),
            |i| *i != "forbidden",
            |i, slot| i.starts_with("relic") == (slot > 1),
        )
    }

    #[test]
    fn gear_changes_places_with_what_is_worn() {
        let mut on = items(&["saber", "relic1", ""]);
        let mut bag = items(&["", "staff", "relic2"]);
        assert_eq!(
            change(&["1=staff", "2=relic2", "3=relic1"], &mut on, &mut bag),
            0
        );
        assert_eq!(on, items(&["staff", "relic2", "relic1"]));
        assert_eq!(bag, items(&["", "saber", ""]));
    }

    #[test]
    fn two_of_the_same_item_both_go_on() {
        let mut on = items(&["", "relic", ""]);
        let mut bag = items(&["relic"]);
        assert_eq!(change(&["2=relic", "3=relic"], &mut on, &mut bag), 0);
        assert_eq!(on, items(&["", "relic", "relic"]));
        assert_eq!(change(&["2=relic", "3=relic"], &mut on, &mut bag), 0);
        assert_eq!(on, items(&["", "relic", "relic"]));
    }

    #[test]
    fn nothing_is_lost_when_gear_is_gone_or_the_bag_is_full() {
        let mut on = items(&["saber", "relic1", ""]);
        let mut bag = items(&["forbidden"]);
        // Sold, and not for this wearer: what is worn stays on. The relic
        // the loadout does not have stays on too, with the bag full.
        assert_eq!(change(&["1=sold"], &mut on, &mut bag), 1);
        assert_eq!(change(&["1=forbidden"], &mut on, &mut bag), 1);
        assert_eq!(on, items(&["saber", "relic1", ""]));
        // With room, it comes off.
        let mut bag = items(&[""]);
        assert_eq!(change(&["1=saber"], &mut on, &mut bag), 0);
        assert_eq!((on, bag), (items(&["saber", "", ""]), items(&["relic1"])));
    }

    #[test]
    fn older_saves_put_gear_on_and_take_nothing_off() {
        let mut on = items(&["saber", "relic1", ""]);
        let mut bag = items(&["relic2", ""]);
        assert_eq!(change(&["relic2"], &mut on, &mut bag), 0);
        assert_eq!(on, items(&["saber", "relic2", ""]));
        assert_eq!(bag, items(&["relic1", ""]));
        assert_eq!(change(&[], &mut on, &mut bag), 0);
        assert_eq!(on, items(&["saber", "relic2", ""]));
    }
}
