//! What stands in each place of the ability wheel. The quick keys use these
//! places while the wheel is turned on, and the player can rearrange them.

use play::AbilityId;
use sim::consumables::ConsumableKind;

/// What stands in one place of the wheel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelSlot {
    Ability(AbilityId),
    /// Every usable item of one kind.
    Items(ConsumableKind),
}

/// The names of the item kinds in a save. None of them is a number in
/// hexadecimal digits, so no ability is mistaken for one.
const KINDS: [(ConsumableKind, &str); 3] = [
    (ConsumableKind::Medpac, "medpac"),
    (ConsumableKind::Stim, "stim"),
    (ConsumableKind::Adrenal, "adrenal"),
];

impl WheelSlot {
    /// How a save writes it. An ability is its number in hexadecimal digits, as
    /// on the quickbar.
    pub fn text(self) -> String {
        match self {
            WheelSlot::Ability(id) => format!("{:x}", id.0),
            WheelSlot::Items(kind) => {
                let name = KINDS.iter().find(|(k, _)| *k == kind);
                name.map_or("", |(_, name)| name).into()
            }
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        if let Some((kind, _)) = KINDS.iter().find(|(_, name)| *name == text) {
            return Some(WheelSlot::Items(*kind));
        }
        let id = u64::from_str_radix(text, 16).ok()?;
        Some(WheelSlot::Ability(AbilityId(id)))
    }
}

/// The places of the wheel, and what the player's keys ask of them.
#[derive(Debug, Clone, Default)]
pub struct WheelPlaces {
    /// The order that the player gave the wheel in this loadout. It is empty
    /// for the wheel's own order.
    pub layout: Vec<WheelSlot>,
    /// What stands in each place now. The wheel's drawing code keeps it up to
    /// date, and it is empty while the wheel is turned off.
    pub now: Vec<WheelSlot>,
    /// The kinds of item that quick keys asked for. The wheel's drawing code
    /// uses the best item of each, because it knows the bag.
    pub asked: Vec<ConsumableKind>,
    /// The player wants to rearrange the wheel, and the edit mode is not open
    /// yet.
    pub edit_asked: bool,
    /// The edit mode is open.
    pub editing: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_keeps_every_kind_of_place() {
        let places = [
            WheelSlot::Ability(AbilityId(0xe000_1234_abcd_ef01)),
            WheelSlot::Items(ConsumableKind::Medpac),
            WheelSlot::Items(ConsumableKind::Stim),
            WheelSlot::Items(ConsumableKind::Adrenal),
        ];
        for place in places {
            assert_eq!(WheelSlot::parse(&place.text()), Some(place));
        }
        assert_eq!(WheelSlot::parse("grenade"), None);
    }
}
