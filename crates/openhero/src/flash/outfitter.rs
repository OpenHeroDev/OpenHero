//! SWTOR's Outfitter (the character sheet's OUTFITTER tab) and the
//! character's saved gear.
//!
//! What the tab asks and sends is `as.UI.Window.CharacterSheet.
//! PlayerOutfitterPanel` in `ui_hud`:
//! - `getsWardrobeInfo(WARDROBE_STATE_PLAYER)` → `[unlocked, unlockable]`;
//! - `getsPlayerOutfitDetails()` → `[id, label, isFavorite]` for every
//!   unlockable outfit (ids from 1; past the unlocked count a row shows
//!   locked, an empty label shows the panel's "rename" text);
//! - the GUI option `GUI_PlayerOutfitSelected` holds the outfit shown, 0 when
//!   the gear is (its "Show Gear" box), echoed through `onChangedGUIOptions`;
//! - `setOutfitStampInfo(owner, stampState, slot, iconType, name, icon,
//!   canDye, primaryDye, secondaryDye, isWeapon, tuning, canTune)` fills one
//!   of the nine outfit slots (`_outfitToGear`: head, hands, waist, legs,
//!   feet, wrists, chest, main hand, off hand); icon type 0 empties it;
//! - `onPendingOutfitChange(pending, cost)` shows Commit/Discard and the
//!   cost; `setPlayerOutfitWeaponStates(primary, secondary)` the weapon
//!   slots' overlays; `onMaxUnlockedOutfitsChanged(owner, unlocked)`
//!   rebuilds the list;
//! - commands `cmdActivateOutfit(id)`, `cmdActivateEquipment`,
//!   `cmdCommitModifiedOutfit`, `cmdDiscardModifiedOutfit`,
//!   `cmdRemoveStamp(slot)`, `cmdOutfitExpand`, the list rows'
//!   `cmdConfirmRequestSetOutfitName(id, name)`,
//!   `cmdToggleOutfitFavorite(id, favorite)` and `cmdCopyCurrentOutfit(id)`,
//!   and a drop on an outfit slot (`cmdDragIconEnd(slot,
//!   CON_DRAGGER_PLAYER_OUTFIT)`).
//!
//! Costs are the install's: `chrOutfitExpansionCostsPrototype` (credits to
//! unlock each outfit, the first free) and `chrOutfitCostsPrototype`
//! (credits per stamp, by level).

use std::sync::Mutex;

use bevy::prelude::*;
use flash_hud::Value;
use flash_hud::panels::ItemEntry;

use super::Overlay;
use super::inventory_ui::{self, PlayerInventory};

/// Outfit slots in the panel (`MAX_OUTFIT_SLOTS`).
pub(crate) const OUTFIT_SLOTS: usize = 9;
/// Each outfit slot's equipment slot (1-based, `hsl_enums::EQUIP_SLOT_*`):
/// `PlayerOutfitterPanel._outfitToGear` plus one.
pub(crate) const OUTFIT_TO_GEAR: [u8; OUTFIT_SLOTS] = [14, 12, 11, 10, 9, 4, 13, 7, 8];
/// `HSLEnums.WARDROBE_STATE_PLAYER`.
const WARDROBE_PLAYER: f64 = 2.0;
/// `HSLEnums.WARDROBE_STAMP_STATE_*`.
const STAMP_DEFAULT: f64 = 1.0;
const STAMP_PENDING: f64 = 2.0;
const STAMP_BLEEDTHROUGH: f64 = 3.0;
/// `IconButtonIdBase.ICONBUTTONID_TYPE_OUTFIT_STAMP`.
const ICON_OUTFIT_STAMP: f64 = 21.0;
/// `PlayerOutfitterPanel.STAMP_STATE_*`, for the weapon slots.
const WEAPON_VALID: f64 = 1.0;
const WEAPON_INVALID_GEAR: f64 = 4.0;
#[allow(dead_code)]
const WEAPON_NO_STAMP_AVAILABLE: f64 = 5.0;
const WEAPON_NOT_EQUIPPED: f64 = 6.0;

/// Weapon compatibility family for Outfitter main-hand and off-hand stamps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WeaponClass {
    Lightsaber,
    Vibrosword,
    DoubleBladedLightsaber,
    BlasterPistol,
    BlasterRifle,
    SniperRifle,
    AssaultCannon,
    OffhandShield,
    OffhandFocus,
    OffhandKnife,
    OffhandScattergun,
    Unknown,
}

impl WeaponClass {
    /// Classifies a weapon or off-hand item from its GOM record FQN and display name.
    pub(crate) fn classify(record: Option<&str>, name: &str) -> Self {
        let mut buf = String::with_capacity(record.map_or(0, str::len) + name.len() + 1);
        if let Some(rec) = record {
            buf.push_str(&rec.to_ascii_lowercase());
            buf.push(' ');
        }
        buf.push_str(&name.to_ascii_lowercase());

        if buf.contains("polesaber")
            || buf.contains("saberstaff")
            || buf.contains("double_bladed")
            || buf.contains("double-bladed")
            || buf.contains("electrostaff")
            || buf.contains("techstaff")
        {
            Self::DoubleBladedLightsaber
        } else if buf.contains("lightsaber") || buf.contains("saber") {
            Self::Lightsaber
        } else if buf.contains("vibrosword")
            || buf.contains("electroblade")
            || buf.contains("techblade")
            || buf.contains("vibroblade")
        {
            Self::Vibrosword
        } else if buf.contains("sniper") {
            Self::SniperRifle
        } else if buf.contains("assault_cannon")
            || buf.contains("assault cannon")
            || buf.contains("cannon")
        {
            Self::AssaultCannon
        } else if buf.contains("rifle") {
            Self::BlasterRifle
        } else if buf.contains("pistol") || buf.contains("blaster") {
            Self::BlasterPistol
        } else if buf.contains("shield") {
            Self::OffhandShield
        } else if buf.contains("focus") || buf.contains("generator") {
            Self::OffhandFocus
        } else if buf.contains("vibroknife") || buf.contains("knife") {
            Self::OffhandKnife
        } else if buf.contains("scattergun") || buf.contains("shotgun") {
            Self::OffhandScattergun
        } else {
            Self::Unknown
        }
    }

    /// Returns true if a stamped weapon of class `stamped` can legally override
    /// an equipped item of class `equipped` in SWTOR's Outfitter.
    pub(crate) fn compatible_for_stamp(equipped: Self, stamped: Self) -> bool {
        if matches!(
            equipped,
            Self::OffhandShield | Self::OffhandFocus | Self::OffhandKnife | Self::OffhandScattergun
        ) || matches!(
            stamped,
            Self::OffhandShield | Self::OffhandFocus | Self::OffhandKnife | Self::OffhandScattergun
        ) {
            return false;
        }
        if equipped == Self::Unknown || stamped == Self::Unknown {
            return true;
        }
        if equipped == stamped {
            return true;
        }
        matches!(
            (equipped, stamped),
            (Self::Lightsaber, Self::Vibrosword) | (Self::Vibrosword, Self::Lightsaber)
        )
    }
}
/// The GUI option holding the outfit shown (0: the gear).
const GUI_OUTFIT_SELECTED: &str = "GUI_PlayerOutfitSelected";
/// `chrOutfitExpansionCostsPrototype`'s list and `chrOutfitCostsPrototype`'s
/// two lists (the first is read as the stamp cost).
const EXPANSION_COSTS: u64 = 0x4000_0042_6670_2131;
const STAMP_COSTS: u64 = 0x4000_0042_4432_def0;

/// One stamped appearance: the item record it came from, and how its icon
/// shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Stamp {
    pub record: String,
    pub name: String,
    pub icon: String,
    pub quality: u32,
}

impl Stamp {
    fn of(item: &ItemEntry, record: &str) -> Self {
        Stamp {
            record: record.to_string(),
            name: item.name.clone(),
            icon: item.icon.clone(),
            quality: item.quality,
        }
    }
}

pub(crate) type Stamps = [Option<Stamp>; OUTFIT_SLOTS];

/// The colour of one half (primary or secondary) of an armour piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum Tint {
    /// The item's own.
    #[default]
    Original,
    /// One of the game's garment hues, by its id.
    Palette(u32),
    /// A colour the player mixed (sRGB).
    Custom([u8; 3]),
}

impl Tint {
    /// The hue id the look carries it as; none for the item's own.
    pub fn hue(self) -> Option<u32> {
        match self {
            Tint::Original => None,
            Tint::Palette(id) => Some(id),
            Tint::Custom(rgb) => Some(swtor_world::appearance::custom_hue(rgb)),
        }
    }

    /// As the gear file holds it: `-`, `h<hue id>` or `c<rrggbb>`.
    fn text(self) -> String {
        match self {
            Tint::Original => "-".into(),
            Tint::Palette(id) => format!("h{id}"),
            Tint::Custom([r, g, b]) => format!("c{r:02x}{g:02x}{b:02x}"),
        }
    }

    fn parse(text: &str) -> Option<Self> {
        if text == "-" {
            return Some(Tint::Original);
        }
        if let Some(id) = text.strip_prefix('h') {
            return id.parse().ok().map(Tint::Palette);
        }
        let hex = text.strip_prefix('c').filter(|h| h.len() == 6)?;
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        Some(Tint::Custom([r, g, b]))
    }
}

/// An outfit's colours: each slot's primary and secondary (the weapons'
/// stay as they are), and whether the other pieces take the chest's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct Colours {
    pub tints: [[Tint; 2]; OUTFIT_SLOTS],
    pub match_chest: bool,
}

/// What an outfit shows: its stamps and its colours.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub(crate) struct OutfitLook {
    pub stamps: Stamps,
    pub colours: Colours,
    /// The slots showing a style the player has not collected: it can be
    /// looked at but not kept.
    pub locked: [bool; OUTFIT_SLOTS],
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Outfit {
    pub name: String,
    pub favorite: bool,
    pub stamps: Stamps,
    pub colours: Colours,
}

impl Outfit {
    fn look(&self) -> OutfitLook {
        OutfitLook {
            stamps: self.stamps.clone(),
            colours: self.colours,
            locked: [false; OUTFIT_SLOTS],
        }
    }
}

/// The character's outfits.
#[derive(Resource, Debug, Clone)]
pub(crate) struct Outfits {
    /// Every unlockable outfit, id = place + 1.
    pub list: Vec<Outfit>,
    pub unlocked: u32,
    /// The outfit worn over the gear; 0 shows the gear.
    pub active: u32,
    /// The active outfit's look as changed and not yet committed.
    pub pending: Option<OutfitLook>,
    /// Credits to unlock outfit n+1 (`chrOutfitExpansionCostsPrototype`).
    pub expansion_costs: Vec<i64>,
    /// Credits per stamp at level n+1 (`chrOutfitCostsPrototype`).
    pub stamp_costs: Vec<i64>,
    /// For which character (`inventory_ui::seed_key`) they were read.
    loaded_for: Option<String>,
    /// The HUD needs the list, the stamps and the GUI option again.
    hud_dirty: bool,
    /// What was last written to the gear file.
    saved_text: Option<String>,
}

impl Default for Outfits {
    fn default() -> Self {
        Self::new(vec![0, 20_000], Vec::new())
    }
}

/// SWTOR's own expansion list holds 50 prices; used when it is not read.
const FALLBACK_UNLOCKABLE: usize = 50;

impl Outfits {
    /// Clears the loaded marker so the next sync re-reads `gear.txt` and `outfits.txt`.
    pub(crate) fn clear_loaded(&mut self) {
        self.loaded_for = None;
        self.hud_dirty = true;
    }
    /// A new character's outfits: as many unlocked as the expansion list
    /// gives free (its leading zero prices), all empty.
    pub fn new(expansion_costs: Vec<i64>, stamp_costs: Vec<i64>) -> Self {
        let max = if expansion_costs.len() > 2 {
            expansion_costs.len()
        } else {
            FALLBACK_UNLOCKABLE
        };
        let unlocked = expansion_costs
            .iter()
            .take_while(|c| **c <= 0)
            .count()
            .max(1) as u32;
        Outfits {
            list: vec![Outfit::default(); max],
            unlocked,
            active: 0,
            pending: None,
            expansion_costs,
            stamp_costs,
            loaded_for: None,
            hud_dirty: true,
            saved_text: None,
        }
    }

    pub fn max(&self) -> u32 {
        self.list.len() as u32
    }

    fn outfit(&self, id: u32) -> Option<&Outfit> {
        (id >= 1 && id <= self.unlocked)
            .then(|| self.list.get(id as usize - 1))
            .flatten()
    }

    /// The stamps shown: the active outfit's, pending changes included;
    /// `None` while the gear shows.
    pub fn shown_stamps(&self) -> Option<Stamps> {
        self.shown_look().map(|l| l.stamps)
    }

    /// The look shown: the active outfit's, pending changes included;
    /// `None` while the gear shows.
    pub fn shown_look(&self) -> Option<OutfitLook> {
        let outfit = self.outfit(self.active)?;
        Some(self.pending.clone().unwrap_or_else(|| outfit.look()))
    }

    /// The colours shown (the items' own while the gear shows).
    pub fn shown_colours(&self) -> Colours {
        self.shown_look().map(|l| l.colours).unwrap_or_default()
    }

    /// Whether a pending slot shows a style that is not collected.
    pub fn pending_locked(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.locked.contains(&true))
    }

    /// The outfit the wardrobe changes: the one shown or, while the gear
    /// shows, the first empty one (else the first), which is then shown.
    fn look_to_change(&mut self) -> Option<OutfitLook> {
        if self.active == 0 {
            let empty = (1..=self.unlocked).find(|id| {
                self.outfit(*id)
                    .is_some_and(|o| o.look() == OutfitLook::default())
            });
            self.activate(empty.unwrap_or(1));
        }
        self.shown_look()
    }

    /// Shows a wardrobe style in outfit slot `at` (0-based), pending;
    /// `None` clears the slot. `locked` marks a style not yet collected.
    pub fn set_style(&mut self, at: usize, stamp: Option<Stamp>, locked: bool) {
        let Some(mut look) = self.look_to_change().filter(|_| at < OUTFIT_SLOTS) else {
            return;
        };
        look.locked[at] = locked && stamp.is_some();
        look.stamps[at] = stamp;
        self.set_pending(look);
    }

    /// Changes the active outfit's colours, pending.
    pub fn set_colours(&mut self, change: impl FnOnce(&mut Colours)) {
        let Some(mut look) = self.look_to_change() else {
            return;
        };
        change(&mut look.colours);
        self.set_pending(look);
    }

    /// Shows outfit `id` (0: the gear). Uncommitted changes are dropped, as
    /// leaving an outfit drops them in SWTOR.
    pub fn activate(&mut self, id: u32) -> bool {
        if id != 0 && self.outfit(id).is_none() {
            return false;
        }
        self.pending = None;
        self.active = id;
        self.hud_dirty = true;
        true
    }

    /// Stamps `item`'s appearance into outfit slot `slot` (1..=9) of the
    /// active outfit, pending a commit. Only an item read from a record and
    /// made for that slot can be stamped.
    pub fn stamp(&mut self, slot: u32, item: &ItemEntry, record: Option<&str>) -> bool {
        let Some(at) = slot.checked_sub(1).map(|s| s as usize) else {
            return false;
        };
        let (Some(gear), Some(record)) = (OUTFIT_TO_GEAR.get(at), record) else {
            return false;
        };
        if item.equip_slot != Some(*gear) {
            return false;
        }
        let Some(mut look) = self.shown_look() else {
            return false;
        };
        look.stamps[at] = Some(Stamp::of(item, record));
        look.locked[at] = false;
        self.set_pending(look);
        true
    }

    /// Clears outfit slot `slot` (1..=9) of the active outfit, pending.
    pub fn remove_stamp(&mut self, slot: u32) -> bool {
        let Some(at) = slot.checked_sub(1).map(|s| s as usize) else {
            return false;
        };
        let Some(mut look) = self.shown_look() else {
            return false;
        };
        if at >= OUTFIT_SLOTS || look.stamps[at].is_none() {
            return false;
        }
        look.stamps[at] = None;
        look.locked[at] = false;
        self.set_pending(look);
        true
    }

    fn set_pending(&mut self, mut look: OutfitLook) {
        let saved = self.outfit(self.active).map(Outfit::look);
        // A style the outfit already keeps is no preview, collected or not.
        if let Some(saved) = &saved {
            for at in 0..OUTFIT_SLOTS {
                look.locked[at] &= look.stamps[at] != saved.stamps[at];
            }
        }
        self.pending = (saved.as_ref() != Some(&look)).then_some(look);
        self.hud_dirty = true;
    }

    /// Credits the pending changes cost: one stamp's price at `level` for
    /// each slot given a new look (clearing a slot is free, and so are
    /// colours).
    pub fn pending_cost(&self, level: u32) -> i64 {
        let (Some(pending), Some(saved)) = (&self.pending, self.outfit(self.active)) else {
            return 0;
        };
        let changed = pending
            .stamps
            .iter()
            .zip(&saved.stamps)
            .filter(|(new, old)| new.is_some() && new != old)
            .count() as i64;
        let price = self
            .stamp_costs
            .get(level.max(1) as usize - 1)
            .or(self.stamp_costs.last())
            .copied()
            .unwrap_or(0);
        changed * price
    }

    /// Keeps the pending changes if `credits` cover them, and takes their
    /// cost. Answers the credits spent, or `None` when they do not, or
    /// when a pending style is not collected.
    pub fn commit(&mut self, credits: &mut i64, level: u32) -> Option<i64> {
        let pending = self.pending.clone()?;
        if self.pending_locked() {
            return None;
        }
        let cost = self.pending_cost(level);
        if *credits < cost {
            return None;
        }
        *credits -= cost;
        let id = self.active as usize;
        if id >= 1
            && let Some(outfit) = self.list.get_mut(id - 1)
        {
            outfit.stamps = pending.stamps;
            outfit.colours = pending.colours;
        }
        self.pending = None;
        self.hud_dirty = true;
        Some(cost)
    }

    pub fn discard(&mut self) {
        self.pending = None;
        self.hud_dirty = true;
    }

    /// Unlocks the next outfit if `credits` cover its price.
    pub fn expand(&mut self, credits: &mut i64) -> bool {
        if self.unlocked >= self.max() {
            return false;
        }
        let cost = self
            .expansion_costs
            .get(self.unlocked as usize)
            .copied()
            .unwrap_or(0);
        if *credits < cost {
            return false;
        }
        *credits -= cost;
        self.unlocked += 1;
        self.hud_dirty = true;
        true
    }

    pub fn rename(&mut self, id: u32, name: &str) {
        if self.outfit(id).is_some() {
            self.list[id as usize - 1].name = name.chars().take(32).collect();
            self.hud_dirty = true;
        }
    }

    pub fn set_favorite(&mut self, id: u32, favorite: bool) {
        if self.outfit(id).is_some() {
            self.list[id as usize - 1].favorite = favorite;
            self.hud_dirty = true;
        }
    }

    /// Outfit `id` takes the look worn now: the shown outfit's stamps, or
    /// with the gear shown, the worn gear's looks.
    pub fn copy_current(&mut self, id: u32, inventory: &PlayerInventory) {
        if self.outfit(id).is_none() {
            return;
        }
        let mut look = self.shown_look().unwrap_or_else(|| OutfitLook {
            stamps: gear_stamps(inventory),
            ..Default::default()
        });
        // A style only looked at is not copied: the kept one is.
        if let Some(kept) = self.outfit(self.active) {
            for at in 0..OUTFIT_SLOTS {
                if look.locked[at] {
                    look.stamps[at] = kept.stamps[at].clone();
                }
            }
        }
        let to = &mut self.list[id as usize - 1];
        to.stamps = look.stamps;
        to.colours = look.colours;
        if id == self.active {
            self.pending = None;
        }
        self.hud_dirty = true;
    }

    /// `getsPlayerOutfitDetails`: `[id, label, isFavorite]` per outfit.
    pub fn details(&self) -> Value {
        Value::List(
            self.list
                .iter()
                .enumerate()
                .flat_map(|(i, o)| {
                    [
                        Value::Number((i + 1) as f64),
                        Value::String(o.name.clone()),
                        Value::Bool(o.favorite),
                    ]
                })
                .collect(),
        )
    }

    /// The nine `setOutfitStampInfo` argument lists for the active outfit:
    /// a stamp shows as itself (pending when not committed); an empty slot
    /// shows the equipped item greyed ("bleed through"), or nothing.
    pub fn stamp_infos(&self, inventory: &PlayerInventory) -> Vec<Vec<Value>> {
        let Some(shown) = self.shown_stamps() else {
            return Vec::new();
        };
        let saved = self.outfit(self.active).map(|o| o.stamps.clone());
        (0..OUTFIT_SLOTS)
            .map(|at| {
                let slot = Value::Number((at + 1) as f64);
                let weapon = at >= 7;
                let info = |state: f64, name: &str, icon: &str| {
                    vec![
                        Value::Number(WARDROBE_PLAYER),
                        Value::Number(state),
                        slot.clone(),
                        Value::Number(ICON_OUTFIT_STAMP),
                        Value::String(name.to_string()),
                        Value::String(icon.to_string()),
                        Value::Bool(false),
                        Value::Number(0.0),
                        Value::Number(0.0),
                        Value::Bool(weapon),
                        Value::String(String::new()),
                        Value::Bool(false),
                    ]
                };
                if let Some(stamp) = &shown[at] {
                    let committed = saved
                        .as_ref()
                        .is_some_and(|s| s[at].as_ref() == Some(stamp));
                    let state = if committed {
                        STAMP_DEFAULT
                    } else {
                        STAMP_PENDING
                    };
                    return info(state, &stamp.name, &stamp.icon);
                }
                match &inventory.equipped[OUTFIT_TO_GEAR[at] as usize - 1] {
                    Some(item) => info(STAMP_BLEEDTHROUGH, &item.name, &item.icon),
                    None => vec![
                        Value::Number(WARDROBE_PLAYER),
                        Value::Number(STAMP_DEFAULT),
                        slot.clone(),
                        Value::Number(0.0),
                    ],
                }
            })
            .collect()
    }

    /// `setPlayerOutfitWeaponStates(primary, secondary)`: evaluates each weapon
    /// hand against the equipped item and the active outfit's weapon stamp.
    pub fn weapon_states_for(&self, inventory: &PlayerInventory) -> (f64, f64) {
        let shown = self.shown_stamps();
        let state = |at: usize| {
            let gear = OUTFIT_TO_GEAR[at];
            let Some(equipped) = inventory.equipped[gear as usize - 1].as_ref() else {
                return WEAPON_NOT_EQUIPPED;
            };
            let equipped_record = inventory.item_records.get(&equipped.id).map(String::as_str);
            let equipped_class = WeaponClass::classify(equipped_record, &equipped.name);
            if let Some(stamp) = shown.as_ref().and_then(|s| s[at].as_ref()) {
                let stamped_class = WeaponClass::classify(Some(&stamp.record), &stamp.name);
                if !WeaponClass::compatible_for_stamp(equipped_class, stamped_class) {
                    return WEAPON_INVALID_GEAR;
                }
            } else if matches!(
                equipped_class,
                WeaponClass::OffhandShield
                    | WeaponClass::OffhandFocus
                    | WeaponClass::OffhandKnife
                    | WeaponClass::OffhandScattergun
            ) {
                return WEAPON_INVALID_GEAR;
            }
            WEAPON_VALID
        };
        (state(7), state(8))
    }

    /// Legacy occupancy-only signature retained for callers without an `Outfits`
    /// receiver; delegates using an empty outfit.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn weapon_states(inventory: &PlayerInventory) -> (f64, f64) {
        Outfits::default().weapon_states_for(inventory)
    }

    /// The outfit slots that show a stamp ([`Self::worn`]).
    pub fn styled(&self) -> [bool; OUTFIT_SLOTS] {
        self.shown_stamps()
            .map(|stamps| stamps.map(|s| s.is_some()))
            .unwrap_or_default()
    }

    /// What each outfit slot's body part shows: the stamp over the gear when
    /// an outfit is worn, else the equipped item. A stamp on a weapon slot
    /// shows only while a compatible weapon is equipped there.
    pub fn worn(&self, inventory: &PlayerInventory) -> [Shown; OUTFIT_SLOTS] {
        let stamps = self.shown_stamps();
        std::array::from_fn(|at| {
            let equipped = inventory.equipped[OUTFIT_TO_GEAR[at] as usize - 1].as_ref();
            let stamp = stamps.as_ref().and_then(|s| s[at].as_ref());
            match (stamp, equipped) {
                (Some(_), None) if at >= 7 => Shown::Empty,
                (Some(stamp), Some(eq)) if at >= 7 => {
                    let eq_rec = inventory.item_records.get(&eq.id).map(String::as_str);
                    let eq_class = WeaponClass::classify(eq_rec, &eq.name);
                    let st_class = WeaponClass::classify(Some(&stamp.record), &stamp.name);
                    if WeaponClass::compatible_for_stamp(eq_class, st_class) {
                        Shown::Item(stamp.record.clone())
                    } else {
                        match eq_rec {
                            Some(record) => Shown::Item(record.to_string()),
                            None => Shown::Keep,
                        }
                    }
                }
                (Some(stamp), _) => Shown::Item(stamp.record.clone()),
                (None, Some(item)) => match inventory.item_records.get(&item.id) {
                    Some(record) => Shown::Item(record.clone()),
                    None => Shown::Keep,
                },
                (None, None) => Shown::Empty,
            }
        })
    }
}

pub(crate) use super::worn_look::Part as Shown;

/// What a character wears before their bag is filled (the arrival dresses
/// them in it): their saved gear and shown outfit, else a new character's
/// starter gear.
pub(crate) fn worn_from_saved(key: String, saved: Option<SavedGear>) -> super::worn_look::Worn {
    let (equipped, hide_helmet, active, outfits, colours) = match saved {
        Some(s) => (s.equipped, s.hide_helmet, s.active, s.outfits, s.colours),
        None => (
            inventory_ui::starter_records(inventory_ui::origin(), crate::charselect::style()),
            false,
            0,
            Vec::new(),
            Vec::new(),
        ),
    };
    let colours = colours
        .into_iter()
        .find(|(id, _)| *id == active && active != 0)
        .map(|(_, c)| c)
        .unwrap_or_default();
    let stamps = outfits
        .into_iter()
        .find(|o| o.0 == active && active != 0)
        .map(|o| o.3)
        .unwrap_or_default();
    let parts = std::array::from_fn(|at| {
        let gear = OUTFIT_TO_GEAR[at];
        let equipped = equipped.iter().find(|(s, _)| *s == gear).map(|(_, r)| r);
        let stamp = stamps
            .iter()
            .find(|(s, _)| *s as usize == at + 1)
            .map(|(_, st)| &st.record);
        match (stamp, equipped) {
            (Some(_), None) if at >= 7 => Shown::Empty,
            (Some(record), _) | (None, Some(record)) => Shown::Item(record.clone()),
            (None, None) => Shown::Empty,
        }
    });
    let styled = std::array::from_fn(|at| stamps.iter().any(|(s, _)| *s as usize == at + 1));
    super::worn_look::Worn {
        key,
        parts,
        styled,
        colours,
        hide_helmet,
    }
}

/// The worn gear's looks as stamps, for "copy current outfit".
fn gear_stamps(inventory: &PlayerInventory) -> Stamps {
    std::array::from_fn(|at| {
        let item = inventory.equipped[OUTFIT_TO_GEAR[at] as usize - 1].as_ref()?;
        let record = inventory.item_records.get(&item.id)?;
        Some(Stamp::of(item, record))
    })
}

// --- Commands from the HUD ------------------------------------------------

enum Cmd {
    Named(String, Vec<Value>),
    Stamp {
        slot: u32,
        item: ItemEntry,
        record: Option<String>,
    },
}

static QUEUE: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());

const COMMANDS: [&str; 10] = [
    "cmdActivateOutfit",
    "cmdActivateEquipment",
    "cmdCommitModifiedOutfit",
    "cmdDiscardModifiedOutfit",
    "cmdRemoveStamp",
    "cmdOutfitExpand",
    "cmdConfirmRequestSetOutfitName",
    "cmdToggleOutfitFavorite",
    "cmdCopyCurrentOutfit",
    "cmdSetDynamicMountColorsEnabled",
];

/// The outfit the played character shows, for their loadout; `u32::MAX` until
/// it is read.
static SHOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);

/// The outfit shown now (0: the gear itself), once it is known.
pub(crate) fn shown_outfit() -> Option<u32> {
    let shown = SHOWN.load(std::sync::atomic::Ordering::Relaxed);
    (shown != u32::MAX).then_some(shown)
}

/// Shows outfit `id` (0: the gear itself) once [`sync`] next runs.
pub(crate) fn show_outfit(id: u32) {
    take_command("cmdActivateOutfit", &[Value::Number(f64::from(id))]);
}

/// Takes the Outfitter's commands from the HUD's queue (answers whether
/// it took `name`); [`sync`] runs them.
pub(crate) fn take_command(name: &str, args: &[Value]) -> bool {
    if !COMMANDS.contains(&name) {
        return false;
    }
    if let Ok(mut q) = QUEUE.lock() {
        q.push(Cmd::Named(name.to_string(), args.to_vec()));
    }
    true
}

/// An item dropped on outfit slot `slot` (1..=9).
pub(crate) fn queue_stamp(slot: u32, item: &ItemEntry, record: Option<&String>) {
    if let Ok(mut q) = QUEUE.lock() {
        q.push(Cmd::Stamp {
            slot,
            item: item.clone(),
            record: record.cloned(),
        });
    }
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => Some(*n),
        Value::String(s) => s.parse().ok(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => *n != 0.0,
        Some(Value::String(s)) => s == "true" || s == "1",
        _ => false,
    }
}

// --- Saved gear -------------------------------------------------------------

/// The character's gear and outfits as saved beside their quest log:
/// `characters/<id>.gear`, or `gear.txt` beside the settings when no saved
/// character plays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SavedGear {
    /// (equipment slot 1..=15, item record).
    pub equipped: Vec<(u8, String)>,
    /// (bag slot 1..=50, item record).
    pub bag: Vec<(u8, String)>,
    /// (bag slot 1..=50, how many) for the stacks of more than one.
    pub counts: Vec<(u8, u32)>,
    pub hide_helmet: bool,
    pub unlocked: Option<u32>,
    pub active: u32,
    /// (outfit id, favorite, name, stamps by slot 1..=9).
    pub outfits: Vec<(u32, bool, String, Vec<(u8, Stamp)>)>,
    /// The colours of the outfits that have any, by outfit id.
    pub colours: Vec<(u32, Colours)>,
    /// Item record ids by name (`id <name> <hex>`), for records the
    /// catalog does not index by name.
    pub ids: Vec<(String, u64)>,
}

pub(crate) fn gear_path() -> Option<std::path::PathBuf> {
    gear_path_of(crate::story::current_toon())
}

/// Where character `toon`'s gear is kept (`saves/<char_id>/gear.txt`).
pub(crate) fn gear_path_of(toon: Option<u32>) -> Option<std::path::PathBuf> {
    let dir = input::settings_dir()?;
    let char_id = toon.map_or_else(
        || swtor_world::save::DEFAULT_CHAR_ID.to_string(),
        |id| id.to_string(),
    );
    Some(swtor_world::save::gear_path(&dir, &char_id))
}

impl SavedGear {
    pub fn load() -> Option<Self> {
        Self::parse(&std::fs::read_to_string(gear_path()?).ok()?)
    }

    /// Character `toon`'s own saved gear, whoever plays (character select).
    pub fn load_of(toon: u32) -> Option<Self> {
        Self::parse(&std::fs::read_to_string(gear_path_of(Some(toon))?).ok()?)
    }

    /// Lines: `equip <slot> <record>`, `bag <slot> <record>`,
    /// `count <bag slot> <n>`,
    /// `hide_helmet 0|1`, `outfits <unlocked> <active>`,
    /// `outfit <id> <favorite 0|1> <name…>`,
    /// `stamp <outfit id> <slot> <quality> <record> <icon> <name…>`,
    /// `dye <outfit id> <slot> <primary> <secondary>` ([`Tint::text`]) and
    /// `match_chest <outfit id>`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut out = SavedGear::default();
        for line in text.lines().map(str::trim) {
            let mut words = line.split_whitespace();
            match words.next() {
                Some("count") => {
                    if let (Some(slot), Some(n)) = (
                        words.next().and_then(|s| s.parse().ok()),
                        words.next().and_then(|s| s.parse().ok()),
                    ) {
                        out.counts.push((slot, n));
                    }
                }
                Some("equip" | "bag") => {
                    let (Some(slot), Some(record)) =
                        (words.next().and_then(|s| s.parse().ok()), words.next())
                    else {
                        continue;
                    };
                    let list = if line.starts_with("equip") {
                        &mut out.equipped
                    } else {
                        &mut out.bag
                    };
                    list.push((slot, record.to_string()));
                }
                Some("hide_helmet") => out.hide_helmet = words.next() == Some("1"),
                Some("id") => {
                    if let (Some(name), Some(id)) = (
                        words.next(),
                        words.next().and_then(|s| u64::from_str_radix(s, 16).ok()),
                    ) {
                        inventory_ui::remember_item_id(name, id);
                        out.ids.push((name.to_string(), id));
                    }
                }
                Some("outfits") => {
                    out.unlocked = words.next().and_then(|s| s.parse().ok());
                    out.active = words.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                }
                Some("outfit") => {
                    let (Some(id), Some(fav)) =
                        (words.next().and_then(|s| s.parse().ok()), words.next())
                    else {
                        continue;
                    };
                    let name = words.collect::<Vec<_>>().join(" ");
                    out.outfits.push((id, fav == "1", name, Vec::new()));
                }
                Some("stamp") => {
                    let (Some(id), Some(slot), Some(quality), Some(record), Some(icon)) = (
                        words.next().and_then(|s| s.parse::<u32>().ok()),
                        words.next().and_then(|s| s.parse::<u8>().ok()),
                        words.next().and_then(|s| s.parse::<u32>().ok()),
                        words.next(),
                        words.next(),
                    ) else {
                        continue;
                    };
                    let name = words.collect::<Vec<_>>().join(" ");
                    let stamp = Stamp {
                        record: record.to_string(),
                        name,
                        icon: if icon == "-" {
                            String::new()
                        } else {
                            icon.to_string()
                        },
                        quality,
                    };
                    match out.outfits.iter_mut().find(|o| o.0 == id) {
                        Some(o) => o.3.push((slot, stamp)),
                        None => out
                            .outfits
                            .push((id, false, String::new(), vec![(slot, stamp)])),
                    }
                }
                Some(kind @ ("dye" | "match_chest")) => {
                    let Some(id) = words.next().and_then(|s| s.parse::<u32>().ok()) else {
                        continue;
                    };
                    let at = match out.colours.iter().position(|c| c.0 == id) {
                        Some(at) => at,
                        None => {
                            out.colours.push((id, Colours::default()));
                            out.colours.len() - 1
                        }
                    };
                    let colours = &mut out.colours[at].1;
                    if kind == "match_chest" {
                        colours.match_chest = true;
                        continue;
                    }
                    let slot = words.next().and_then(|s| s.parse::<usize>().ok());
                    let pair = [words.next(), words.next()].map(|w| w.and_then(Tint::parse));
                    if let Some(tints) = slot
                        .and_then(|s| s.checked_sub(1))
                        .and_then(|at| colours.tints.get_mut(at))
                        && let [Some(primary), Some(secondary)] = pair
                    {
                        *tints = [primary, secondary];
                    }
                }
                _ => {}
            }
        }
        Some(out)
    }

    pub fn write(&self) -> String {
        let mut s = String::from("# OpenHero: the character's gear, bag and outfits.\n");
        for (name, id) in &self.ids {
            s += &format!("id {name} {id:x}\n");
        }
        for (slot, record) in &self.equipped {
            s += &format!("equip {slot} {record}\n");
        }
        for (slot, record) in &self.bag {
            s += &format!("bag {slot} {record}\n");
        }
        for (slot, n) in &self.counts {
            s += &format!("count {slot} {n}\n");
        }
        s += &format!("hide_helmet {}\n", u8::from(self.hide_helmet));
        if let Some(unlocked) = self.unlocked {
            s += &format!("outfits {unlocked} {}\n", self.active);
        }
        for (id, fav, name, stamps) in &self.outfits {
            s += &format!("outfit {id} {} {name}\n", u8::from(*fav));
            for (slot, st) in stamps {
                let icon = if st.icon.is_empty() { "-" } else { &st.icon };
                s += &format!(
                    "stamp {id} {slot} {} {} {icon} {}\n",
                    st.quality, st.record, st.name
                );
            }
        }
        for (id, colours) in &self.colours {
            for (at, [primary, secondary]) in colours.tints.iter().enumerate() {
                if [*primary, *secondary] != [Tint::Original; 2] {
                    s += &format!(
                        "dye {id} {} {} {}
",
                        at + 1,
                        primary.text(),
                        secondary.text()
                    );
                }
            }
            if colours.match_chest {
                s += &format!(
                    "match_chest {id}
"
                );
            }
        }
        s
    }

    /// The state of `inventory` and `outfits` as saved. Made-up items (no
    /// record) are not kept.
    pub fn of(inventory: &PlayerInventory, outfits: &Outfits) -> Self {
        let record = |item: &Option<ItemEntry>| {
            item.as_ref()
                .and_then(|it| inventory.item_records.get(&it.id).cloned())
        };
        SavedGear {
            equipped: (0..inventory.equipped.len())
                .filter_map(|i| Some(((i + 1) as u8, record(&inventory.equipped[i])?)))
                .collect(),
            bag: (0..inventory.bag.len())
                .filter_map(|i| Some(((i + 1) as u8, record(&inventory.bag[i])?)))
                .collect(),
            counts: inventory
                .bag
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    let n = item.as_ref()?.stack_count;
                    (n > 1).then_some(((i + 1) as u8, n))
                })
                .collect(),
            hide_helmet: inventory.hide_helmet,
            unlocked: Some(outfits.unlocked),
            active: outfits.active,
            outfits: outfits
                .list
                .iter()
                .enumerate()
                .filter(|(_, o)| **o != Outfit::default())
                .map(|(i, o)| {
                    let stamps = o
                        .stamps
                        .iter()
                        .enumerate()
                        .filter_map(|(s, st)| Some(((s + 1) as u8, st.clone()?)))
                        .collect();
                    ((i + 1) as u32, o.favorite, o.name.clone(), stamps)
                })
                .collect(),
            colours: outfits
                .list
                .iter()
                .enumerate()
                .filter(|(_, o)| o.colours != Colours::default())
                .map(|(i, o)| ((i + 1) as u32, o.colours))
                .collect(),
            ids: inventory_ui::known_item_ids(),
        }
    }

    /// The outfits part, onto `outfits`.
    pub(super) fn restore_outfits(&self, outfits: &mut Outfits) {
        if let Some(unlocked) = self.unlocked {
            outfits.unlocked = unlocked.clamp(1, outfits.max());
        }
        for (id, fav, name, stamps) in &self.outfits {
            let Some(o) = (*id as usize)
                .checked_sub(1)
                .and_then(|i| outfits.list.get_mut(i))
            else {
                continue;
            };
            o.favorite = *fav;
            o.name = name.clone();
            for (slot, st) in stamps {
                if let Some(s) = (*slot as usize)
                    .checked_sub(1)
                    .and_then(|i| o.stamps.get_mut(i))
                {
                    *s = Some(st.clone());
                }
            }
        }
        for (id, colours) in &self.colours {
            if let Some(o) = (*id as usize)
                .checked_sub(1)
                .and_then(|i| outfits.list.get_mut(i))
            {
                o.colours = *colours;
            }
        }
        outfits.active = if self.active <= outfits.unlocked {
            self.active
        } else {
            0
        };
    }
}

fn read_costs(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> (Vec<i64>, Vec<i64>) {
    use fmt_swtor::gom::fields::Value as V;
    let list = |record: &str, field: u64| -> Vec<i64> {
        let Ok(fields) = catalog.fields_by_name(install, record) else {
            return Vec::new();
        };
        match fields
            .fields
            .iter()
            .find(|f| f.id == field)
            .map(|f| &f.value)
        {
            Some(V::List(items)) => items
                .iter()
                .filter_map(|v| match v {
                    V::Int(n) => Some(*n),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    };
    (
        list("chrOutfitExpansionCostsPrototype", EXPANSION_COSTS),
        list("chrOutfitCostsPrototype", STAMP_COSTS),
    )
}

// --- The system ---------------------------------------------------------------

/// Loads the character's outfits, runs the Outfitter's commands, keeps the
/// HUD's answers current, saves the gear and outfits when they change, and
/// hands the worn look to [`super::worn_look`].
#[allow(clippy::too_many_arguments)]
pub(super) fn sync(
    overlay: Option<ResMut<Overlay>>,
    mut outfits: ResMut<Outfits>,
    mut inventory: ResMut<PlayerInventory>,
    mut taxis: Option<ResMut<crate::taxi::Taxis>>,
    game: Res<crate::Game>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    mut collection: ResMut<super::wardrobe::Collection>,
    mut last_inventory: Local<Option<u64>>,
    mut to_collect: Local<bool>,
) {
    let key = inventory_ui::seed_key();
    let shown = |id| SHOWN.store(id, std::sync::atomic::Ordering::Relaxed);
    if outfits.loaded_for.as_deref() != Some(key.as_str()) {
        shown(u32::MAX);
    }
    // Read once a character's gear is in the bag: their outfits, and the
    // install's prices.
    if outfits.loaded_for.as_deref() != Some(key.as_str())
        && inventory.seeded_key() == Some(key.as_str())
    {
        let (Some(inst), Some(cat)) = (install.as_deref(), catalog.as_deref()) else {
            return;
        };
        let (expansion, stamp) = read_costs(&inst.0, &cat.0);
        info!(
            "outfitter: {} outfit prices (first {:?}), {} stamp prices (level 1: {:?})",
            expansion.len(),
            expansion.iter().take(3).collect::<Vec<_>>(),
            stamp.len(),
            stamp.first()
        );
        let mut fresh = Outfits::new(expansion, stamp);
        if let Some(saved) = SavedGear::load() {
            saved.restore_outfits(&mut fresh);
            fresh.saved_text = Some(saved.write());
        }
        fresh.loaded_for = Some(key.clone());
        *outfits = fresh;
        *last_inventory = None;
    }
    if outfits.loaded_for.as_deref() != Some(key.as_str()) {
        return;
    }
    let level = u32::from(game.player_level.max(1));
    let queued: Vec<Cmd> = QUEUE
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();
    let mut credits_changed = false;
    for cmd in queued {
        match cmd {
            Cmd::Stamp { slot, item, record } => {
                if !outfits.stamp(slot, &item, record.as_deref()) {
                    info!("outfitter: {} cannot be stamped in slot {slot}", item.name);
                }
            }
            Cmd::Named(name, args) => {
                let first = number(args.first());
                match name.as_str() {
                    "cmdActivateOutfit" => {
                        outfits.activate(first.unwrap_or(0.0) as u32);
                    }
                    "cmdActivateEquipment" => {
                        outfits.activate(0);
                        inventory.dirty = true;
                    }
                    "cmdRemoveStamp" => {
                        outfits.remove_stamp(first.unwrap_or(0.0) as u32);
                    }
                    "cmdDiscardModifiedOutfit" => outfits.discard(),
                    "cmdCommitModifiedOutfit" => {
                        let Some(taxis) = taxis.as_deref_mut() else {
                            continue;
                        };
                        let mut credits = taxis.credits();
                        match outfits.commit(&mut credits, level) {
                            Some(spent) => {
                                info!(
                                    "outfitter: outfit {} kept for {spent} credits",
                                    outfits.active
                                );
                                taxis.set_credits(credits);
                                credits_changed = true;
                            }
                            None if outfits.pending_locked() => {
                                info!("outfitter: a style shown is not collected")
                            }
                            None if outfits.pending.is_some() => {
                                info!("outfitter: not enough credits for the changes")
                            }
                            None => info!("outfitter: no changes to keep"),
                        }
                    }
                    "cmdOutfitExpand" => {
                        let Some(taxis) = taxis.as_deref_mut() else {
                            continue;
                        };
                        let mut credits = taxis.credits();
                        if outfits.expand(&mut credits) {
                            info!("outfitter: outfit {} unlocked", outfits.unlocked);
                            taxis.set_credits(credits);
                            credits_changed = true;
                            if let Some(o) = overlay.as_deref() {
                                o.thread.invoke(
                                    "onMaxUnlockedOutfitsChanged",
                                    vec![
                                        Value::Number(WARDROBE_PLAYER),
                                        Value::Number(f64::from(outfits.unlocked)),
                                    ],
                                );
                            }
                        }
                    }
                    "cmdConfirmRequestSetOutfitName" => {
                        if let (Some(id), Some(Value::String(name))) = (first, args.get(1)) {
                            outfits.rename(id as u32, name);
                        }
                    }
                    "cmdToggleOutfitFavorite" => {
                        if let Some(id) = first {
                            outfits.set_favorite(id as u32, truthy(args.get(1)));
                        }
                    }
                    "cmdCopyCurrentOutfit" => {
                        if let Some(id) = first {
                            outfits.copy_current(id as u32, &inventory);
                        }
                    }
                    // Mounts are not in the game.
                    _ => {}
                }
            }
        }
    }
    let _ = credits_changed;
    shown(outfits.active);

    // The worn gear changed: the outfit slots' bleed-through and the body.
    let signature = inventory_signature(&inventory);
    if *last_inventory != Some(signature) {
        *last_inventory = Some(signature);
        outfits.hud_dirty = true;
        *to_collect = true;
    }
    // Everything worn or carried has its look collected. Nothing is written
    // during a scene.
    let held = game.saves_held();
    if *to_collect && !held {
        *to_collect = false;
        collection.collect(
            inventory
                .equipped
                .iter()
                .chain(&inventory.bag)
                .flatten()
                .filter_map(|item| inventory.item_records.get(&item.id).map(String::as_str)),
        );
    }

    // The body wears the gear, or the outfit over it.
    super::worn_look::set_worn(super::worn_look::Worn {
        key: key.clone(),
        parts: outfits.worn(&inventory),
        styled: outfits.styled(),
        colours: outfits.shown_colours(),
        hide_helmet: inventory.hide_helmet,
    });

    // Saved whenever it changes.
    let text = SavedGear::of(&inventory, &outfits).write();
    if !held
        && outfits.saved_text.as_deref() != Some(&text)
        && let Some(path) = gear_path()
    {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match std::fs::write(&path, &text) {
            Ok(()) => outfits.saved_text = Some(text),
            Err(e) => {
                warn!("outfitter: {}: {e}", path.display());
                outfits.saved_text = Some(text);
            }
        }
    }

    let Some(overlay) = overlay else { return };
    if !overlay.shown || !outfits.hud_dirty {
        return;
    }
    outfits.hud_dirty = false;
    let thread = &overlay.thread;
    flash_hud::set_answer(
        "getsWardrobeInfo",
        Value::List(vec![
            Value::Number(f64::from(outfits.unlocked)),
            Value::Number(f64::from(outfits.max())),
        ]),
    );
    flash_hud::set_answer("getsPlayerOutfitDetails", outfits.details());
    flash_hud::set_answer("getsPlayerIsMountColorMatchEnabled", Value::Bool(false));
    thread.invoke(
        "onChangedGUIOptions",
        vec![Value::List(vec![
            Value::String(GUI_OUTFIT_SELECTED.into()),
            Value::Number(f64::from(outfits.active)),
        ])],
    );
    for args in outfits.stamp_infos(&inventory) {
        thread.invoke("setOutfitStampInfo", args);
    }
    let (primary, secondary) = outfits.weapon_states_for(&inventory);
    thread.invoke(
        "setPlayerOutfitWeaponStates",
        vec![Value::Number(primary), Value::Number(secondary)],
    );
    let cost = outfits.pending_cost(level);
    thread.invoke(
        "onPendingOutfitChange",
        vec![
            Value::Bool(outfits.pending.is_some()),
            Value::Number(cost as f64),
        ],
    );
}

/// A hash of what the character wears and carries.
fn inventory_signature(inventory: &PlayerInventory) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for item in inventory.equipped.iter().chain(inventory.bag.iter()) {
        item.as_ref().map(|it| it.id).hash(&mut h);
    }
    inventory.hide_helmet.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32, slot: u8, name: &str) -> ItemEntry {
        ItemEntry {
            id,
            name: name.into(),
            icon: format!("icon_{id}"),
            quality: 2,
            equip_slot: Some(slot),
            ..Default::default()
        }
    }

    fn inventory_with_chest() -> PlayerInventory {
        let mut inv = PlayerInventory::default();
        inv.equipped[12] = Some(item(1, 13, "Initiate's Robe"));
        inv.item_records.insert(1, "itm.chest.a".into());
        inv
    }

    #[test]
    fn a_new_character_has_the_free_outfits_unlocked() {
        let o = Outfits::new(vec![0, 20_000, 30_000], vec![50, 60]);
        assert_eq!((o.unlocked, o.max(), o.active), (1, 3, 0));
        assert_eq!(Outfits::new(vec![0, 0, 9], vec![]).unlocked, 2);
        // The details list every unlockable outfit, ids from 1.
        let Value::List(d) = o.details() else {
            panic!()
        };
        assert_eq!(d.len(), 9);
        assert_eq!(d[0], Value::Number(1.0));
        assert_eq!(d[6], Value::Number(3.0));
    }

    #[test]
    fn stamping_is_pending_until_committed_and_costs_credits() {
        let mut o = Outfits::new(vec![0, 100], vec![50, 75]);
        let robe = item(7, 13, "Battle Robe");
        // Nothing is stamped while the gear shows.
        assert!(!o.stamp(7, &robe, Some("itm.chest.b")));
        assert!(o.activate(1));
        assert!(!o.activate(2)); // locked
        // Wrong slot, and an item with no record, are refused.
        assert!(!o.stamp(1, &robe, Some("itm.chest.b")));
        assert!(!o.stamp(7, &robe, None));
        assert!(o.stamp(7, &robe, Some("itm.chest.b")));
        assert_eq!(o.pending_cost(2), 75);
        let mut credits = 50;
        assert_eq!(o.commit(&mut credits, 2), None);
        assert!(o.pending.is_some());
        credits = 100;
        assert_eq!(o.commit(&mut credits, 2), Some(75));
        assert_eq!(credits, 25);
        assert_eq!(o.list[0].stamps[6].as_ref().unwrap().record, "itm.chest.b");
        // Removing is pending too, and free; discarding brings it back.
        assert!(o.remove_stamp(7));
        assert_eq!(o.pending_cost(2), 0);
        o.discard();
        assert!(o.shown_stamps().unwrap()[6].is_some());
        // Stamping the same look again is no change.
        assert!(o.stamp(7, &robe, Some("itm.chest.b")));
        assert!(o.pending.is_none());
    }

    #[test]
    fn the_outfit_shows_over_the_gear_and_empty_slots_bleed_through() {
        let inv = inventory_with_chest();
        let mut o = Outfits::new(vec![0, 100], vec![10]);
        // Gear shown: the equipped chest's record, empty elsewhere.
        let worn = o.worn(&inv);
        assert_eq!(worn[6], Shown::Item("itm.chest.a".into()));
        assert_eq!(worn[0], Shown::Empty);
        o.activate(1);
        assert!(o.stamp(1, &item(9, 14, "Hood"), Some("itm.head.h")));
        let worn = o.worn(&inv);
        assert_eq!(worn[0], Shown::Item("itm.head.h".into()));
        assert_eq!(worn[6], Shown::Item("itm.chest.a".into()));
        // The HUD: the hood pending, the chest bleeding through, the hands empty.
        let infos = o.stamp_infos(&inv);
        assert_eq!(infos.len(), 9);
        assert_eq!(infos[0][1], Value::Number(STAMP_PENDING));
        assert_eq!(infos[0][4], Value::String("Hood".into()));
        assert_eq!(infos[6][1], Value::Number(STAMP_BLEEDTHROUGH));
        assert_eq!(infos[1][3], Value::Number(0.0));
        // A weapon stamp needs a weapon in hand.
        assert!(o.stamp(8, &item(5, 7, "Saber"), Some("itm.saber")));
        assert_eq!(o.worn(&inv)[7], Shown::Empty);
        assert_eq!(
            Outfits::weapon_states(&inv),
            (WEAPON_NOT_EQUIPPED, WEAPON_NOT_EQUIPPED)
        );
    }

    #[test]
    fn colours_are_free_and_saved_with_the_outfit() {
        let mut inv = inventory_with_chest();
        inv.equipped[12] = None;
        let mut o = Outfits::new(vec![0, 0, 100], vec![50]);
        // The gear shows: the first empty outfit takes the change.
        o.list[0].stamps[6] = Some(Stamp::of(&item(1, 13, "Robe"), "itm.robe"));
        let red = Tint::Custom([0xc0, 0x10, 0x20]);
        o.set_colours(|c| {
            c.tints[6] = [Tint::Palette(1_000_696), red];
            c.match_chest = true;
        });
        assert_eq!(o.active, 2);
        assert_eq!(o.pending_cost(1), 0);
        assert_eq!(o.shown_colours().tints[6][1], red);
        assert_eq!(o.commit(&mut 0, 1), Some(0));
        let saved = SavedGear::of(&inv, &o);
        let text = saved.write();
        assert!(text.contains("dye 2 7 h1000696 cc01020\n"), "{text}");
        assert!(text.contains("match_chest 2\n"));
        let back = SavedGear::parse(&text).unwrap();
        assert_eq!(back, saved);
        let mut fresh = Outfits::new(vec![0, 0, 100], vec![50]);
        back.restore_outfits(&mut fresh);
        assert_eq!(fresh.list[1].colours, o.list[1].colours);
        assert_eq!(fresh.list[0].colours, Colours::default());
        assert_eq!(
            worn_from_saved("k".into(), Some(back)).colours,
            o.list[1].colours
        );
        // A damaged colour is left as the item's own.
        let odd = SavedGear::parse("dye 1 7 h1 cxyz\ndye 1 99 - -\n").unwrap();
        assert_eq!(odd.colours[0].1, Colours::default());
    }

    #[test]
    fn a_style_not_collected_shows_but_is_not_kept() {
        let mut o = Outfits::new(vec![0, 0], vec![50]);
        let robe = Stamp::of(&item(7, 13, "Robe"), "itm.robe");
        o.set_style(6, Some(robe.clone()), true);
        assert!(o.shown_stamps().unwrap()[6].is_some());
        let mut credits = 1000;
        assert_eq!(o.commit(&mut credits, 1), None);
        assert_eq!(credits, 1000);
        // Nor does copying the outfit keep it.
        o.copy_current(2, &PlayerInventory::default());
        assert!(o.list[1].stamps[6].is_none());
        // Once collected it is kept, at one stamp's price.
        o.set_style(6, Some(robe), false);
        assert_eq!(o.commit(&mut credits, 1), Some(50));
    }

    #[test]
    fn expanding_buys_the_next_outfit() {
        let mut o = Outfits::new(vec![0, 100, 200], vec![]);
        let mut credits = 150;
        assert!(o.expand(&mut credits));
        assert_eq!((o.unlocked, credits), (2, 50));
        assert!(!o.expand(&mut credits));
        credits = 500;
        assert!(o.expand(&mut credits));
        assert!(!o.expand(&mut credits)); // all three unlocked
    }

    #[test]
    fn gear_and_outfits_round_trip_through_the_file() {
        let mut inv = inventory_with_chest();
        inv.bag[2] = Some(item(3, 9, "Boots"));
        inv.item_records.insert(3, "itm.feet.c".into());
        inv.bag[3] = Some(item(4, 9, "Made-up boots")); // no record: not kept
        inv.hide_helmet = true;
        let mut o = Outfits::new(vec![0, 0, 100], vec![10]);
        o.activate(2);
        o.stamp(7, &item(8, 13, "Robe of Ages"), Some("itm.chest.z"));
        o.commit(&mut 100, 1);
        o.rename(2, "Formal Wear");
        o.set_favorite(2, true);
        let saved = SavedGear::of(&inv, &o);
        assert_eq!(saved.equipped, vec![(13, "itm.chest.a".to_string())]);
        assert_eq!(saved.bag, vec![(3, "itm.feet.c".to_string())]);
        let back = SavedGear::parse(&saved.write()).unwrap();
        assert_eq!(back, saved);
        let mut fresh = Outfits::new(vec![0, 0, 100], vec![10]);
        back.restore_outfits(&mut fresh);
        assert_eq!(fresh.active, 2);
        assert_eq!(fresh.list[1].name, "Formal Wear");
        assert!(fresh.list[1].favorite);
        assert_eq!(
            fresh.list[1].stamps[6].as_ref().unwrap().name,
            "Robe of Ages"
        );
    }

    #[test]
    fn outfitter_weapon_class_validation() {
        let mut inv = PlayerInventory::default();
        // Equip a single-bladed lightsaber in main hand (slot 7) and a shield generator in off hand (slot 8).
        inv.equipped[6] = Some(item(10, 7, "Jedi Lightsaber"));
        inv.item_records
            .insert(10, "itm.gen.weapon.lightsaber.mainhand".into());
        inv.equipped[7] = Some(item(11, 8, "Vanguard Shield Generator"));
        inv.item_records
            .insert(11, "itm.gen.offhand.shield_generator".into());

        let mut o = Outfits::new(vec![0, 100], vec![10]);
        assert!(o.activate(1));

        // No stamp yet: main hand lightsaber is valid, off-hand shield cannot take a weapon stamp.
        assert_eq!(
            o.weapon_states_for(&inv),
            (WEAPON_VALID, WEAPON_INVALID_GEAR)
        );

        // Stamping a vibrosword over a lightsaber is valid in SWTOR Outfitter.
        assert!(o.stamp(
            8,
            &item(20, 7, "Cathar Honor Vibrosword"),
            Some("itm.gen.weapon.vibrosword.mainhand")
        ));
        assert_eq!(
            o.weapon_states_for(&inv),
            (WEAPON_VALID, WEAPON_INVALID_GEAR)
        );
        assert_eq!(
            o.worn(&inv)[7],
            Shown::Item("itm.gen.weapon.vibrosword.mainhand".into())
        );

        // Stamping a blaster pistol over a lightsaber is incompatible -> STAMP_STATE_INVALID_GEAR (4).
        assert!(o.stamp(
            8,
            &item(21, 7, "Smuggler's Blaster Pistol"),
            Some("itm.gen.weapon.pistol.mainhand")
        ));
        assert_eq!(
            o.weapon_states_for(&inv),
            (WEAPON_INVALID_GEAR, WEAPON_INVALID_GEAR)
        );
        // Incompatible weapon stamp falls back to showing the equipped lightsaber.
        assert_eq!(
            o.worn(&inv)[7],
            Shown::Item("itm.gen.weapon.lightsaber.mainhand".into())
        );

        // Sniper rifle vs blaster pistol is incompatible.
        assert!(!WeaponClass::compatible_for_stamp(
            WeaponClass::BlasterPistol,
            WeaponClass::SniperRifle
        ));
        // Double-bladed lightsaber vs electrostaff is compatible.
        assert_eq!(
            WeaponClass::classify(Some("itm.gen.electrostaff"), "Electrostaff"),
            WeaponClass::DoubleBladedLightsaber
        );
        assert!(WeaponClass::compatible_for_stamp(
            WeaponClass::DoubleBladedLightsaber,
            WeaponClass::DoubleBladedLightsaber
        ));
    }
}
