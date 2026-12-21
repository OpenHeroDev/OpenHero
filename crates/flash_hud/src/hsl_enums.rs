//! Verified ActionScript enum constants from `as.HSLEnums.Enums` (`ui_hud.swf`).
//!
//! Every constant in this module was extracted directly from the shipped
//! Scaleform HUD movie rather than inferred.

/// `Dragger` container target enums (`CON_DRAGGER_*`).
pub const CON_DRAGGER_NONE: u32 = 1;
pub const CON_DRAGGER_INVENTORY: u32 = 2;
pub const CON_DRAGGER_QUICKBAR: u32 = 3;
pub const CON_DRAGGER_BANK: u32 = 4;
pub const CON_DRAGGER_ABILITY_PANEL: u32 = 5;
pub const CON_DRAGGER_INVENTORY_QUEST: u32 = 6;
pub const CON_DRAGGER_VENDOR_SALE: u32 = 7;
pub const CON_DRAGGER_VENDOR_BUYBACK: u32 = 8;
pub const CON_DRAGGER_MAIL_SEND_ATTACHMENTS: u32 = 9;
pub const CON_DRAGGER_ITEM_MODIFICATION: u32 = 10;
pub const CON_DRAGGER_TRADE: u32 = 11;
pub const CON_DRAGGER_AUCTION_HOUSE: u32 = 12;
pub const CON_DRAGGER_CREW_SKILL: u32 = 13;
pub const CON_DRAGGER_PLAYER_EQUIPMENT: u32 = 14;
pub const CON_DRAGGER_COMPANION_EQUIPMENT: u32 = 15;
pub const CON_DRAGGER_GUILD_BANK: u32 = 16;
pub const CON_DRAGGER_QUEST_TRACKER: u32 = 18;
pub const CON_DRAGGER_LEGACY_BANK: u32 = 19;
pub const CON_DRAGGER_GUILD_BANK_DONATION: u32 = 20;
pub const CON_DRAGGER_PLAYER_OUTFIT: u32 = 21;
pub const CON_DRAGGER_STAMP_MODIFICATION: u32 = 22;
pub const CON_DRAGGER_TEMPORARY_QUICKBAR: u32 = 23;
pub const CON_DRAGGER_GUILD_PERK_ROOM: u32 = 24;
pub const CON_DRAGGER_DISASSEMBLE: u32 = 25;
pub const CON_DRAGGER_CRAFTING_STASH: u32 = 26;
pub const CON_DRAGGER_DESTROY: u32 = 27;

/// Mission type bits (`QUEST_TYPE_*`), as `MathUtility.isBitSet` numbers
/// them: bit n is `1 << (n - 1)`.
pub const QUEST_TYPE_CLASS: u32 = 1;
pub const QUEST_TYPE_REPEATABLE: u32 = 6;

/// Mission icon kinds (`QUEST_ICON_*`).
pub const QUEST_ICON_STANDARD: u32 = 1;
pub const QUEST_ICON_STORY: u32 = 2;
pub const QUEST_ICON_REPEATABLE: u32 = 3;

/// How the mission tracker words a task (`TaskRenderer.TASK_TYPE_*`).
pub const TASK_TYPE_HIDECOUNT: u32 = 2;
pub const TASK_TYPE_SHOWCOUNT: u32 = 3;

/// `IconButtonIdBase` type enums (`ICONBUTTONID_TYPE_*`).
pub const ICONBUTTONID_TYPE_ABILITY: f64 = 1.0;
pub const ICONBUTTONID_TYPE_EFFECT: f64 = 5.0;
pub const ICONBUTTONID_TYPE_ITEM: f64 = 6.0;

/// The numbers of the stats an item's tooltip lists first (`CBTDAMAGEMAX`,
/// `CBTDAMAGEMIN`, `RTG_ARMOR`, `CBT_MELEE_GLANCE_*`).
pub const CBT_DAMAGE_MAX: u32 = 12;
pub const CBT_DAMAGE_MIN: u32 = 13;
pub const RTG_ARMOR: u32 = 48;
pub const CBT_MELEE_GLANCE_CHANCE: u32 = 118;
pub const CBT_MELEE_GLANCE_ABSORB: u32 = 119;

/// Combat cast-end outcome enums (`CBT_OUTCOME_*`).
pub const CBT_OUTCOME_STOP_CAST: f64 = 2.0;
pub const CBT_OUTCOME_CANCELLED: f64 = 4.0;
pub const CBT_OUTCOME_INTERRUPTED: f64 = 5.0;

/// Map note icon display states (`MPN_IDS_*`).
pub const MPN_IDS_NORMAL: u32 = 1;
pub const MPN_IDS_GHOSTED: u32 = 2;
pub const MPN_IDS_NODRAW: u32 = 3;

/// `GearPanel` 1-based equipment slot indices (`nSlotOffset = 1`, `nNumEquipment = 15`).
pub const EQUIP_SLOT_EAR: u8 = 1;
pub const EQUIP_SLOT_IMPLANT_1: u8 = 2;
pub const EQUIP_SLOT_IMPLANT_2: u8 = 3;
pub const EQUIP_SLOT_WRISTS: u8 = 4;
pub const EQUIP_SLOT_RELIC_1: u8 = 5;
pub const EQUIP_SLOT_RELIC_2: u8 = 6;
pub const EQUIP_SLOT_MAIN_HAND: u8 = 7;
pub const EQUIP_SLOT_OFFHAND: u8 = 8;
pub const EQUIP_SLOT_FEET: u8 = 9;
pub const EQUIP_SLOT_LEGS: u8 = 10;
pub const EQUIP_SLOT_WAIST: u8 = 11;
pub const EQUIP_SLOT_HANDS: u8 = 12;
pub const EQUIP_SLOT_CHEST: u8 = 13;
pub const EQUIP_SLOT_HEAD: u8 = 14;
pub const EQUIP_SLOT_TACTICAL: u8 = 15;

/// `QST_DIFFICULTY_*`: a mission's difficulty, as the log's drop-down lists
/// them (`JournalTop.populateDifficultyDropDown` selects `difficulty - 1`).
pub const QST_DIFFICULTY_STORY: f64 = 1.0;

/// Resource bar style enums (`ENERGY_STYLE_*`), verified from `as.HSLEnums.Enums`.
pub const ENERGY_STYLE_FORCE: f64 = 1.0;
pub const ENERGY_STYLE_FOCUS: f64 = 2.0;
pub const ENERGY_STYLE_RAGE: f64 = 3.0;
pub const ENERGY_STYLE_ENERGY: f64 = 4.0;
pub const ENERGY_STYLE_HEAT: f64 = 5.0;
pub const ENERGY_STYLE_AMMO_PLASMA: f64 = 6.0;
pub const ENERGY_STYLE_AMMO_ION: f64 = 7.0;
pub const ENERGY_STYLE_AMMO_AP: f64 = 8.0;
pub const ENERGY_STYLE_AMMO_NORMAL: f64 = 9.0;

/// Resource regeneration rate tier enums (`ENERGY_REGEN_*`), verified from `as.HSLEnums.Enums`.
pub const ENERGY_REGEN_VERY_SLOW: f64 = 1.0;
pub const ENERGY_REGEN_SLOW: f64 = 2.0;
pub const ENERGY_REGEN_MODERATE: f64 = 3.0;
pub const ENERGY_REGEN_FAST: f64 = 4.0;
pub const ENERGY_REGEN_INVALID: f64 = 5.0;

/// Ability timer type enums (`TMRTIMERTYPE_*`), verified from `as.HSLEnums.Enums`.
pub const TMRTIMERTYPE_NONE: f64 = 1.0;
pub const TMRTIMERTYPE_ABILITYCOOLDOWN: f64 = 2.0;
pub const TMRTIMERTYPE_ABILITYCHARGERECHARGE: f64 = 3.0;
