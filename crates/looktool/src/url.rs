//! Pure-Rust parser and canonical serializer for Jedipedia-format Outfit
//! Designer URLs and query strings.
//!
//! This module performs offline string parsing and formatting only. It never
//! opens network connections or fetches remote resources.

use std::collections::BTreeMap;
use std::fmt;

/// The canonical base URL used when formatting full Outfit Designer links.
pub const DEFAULT_BASE_URL: &str = "https://swtor.jedipedia.net/en/outfits";

/// Playable character origins supported by the Outfit Designer URL contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OriginSlug {
    #[default]
    JediKnight,
    JediConsular,
    Smuggler,
    Trooper,
    SithWarrior,
    SithInquisitor,
    BountyHunter,
    ImperialAgent,
}

impl OriginSlug {
    /// All eight playable origins in canonical order.
    pub const ALL: [OriginSlug; 8] = [
        Self::JediKnight,
        Self::JediConsular,
        Self::Smuggler,
        Self::Trooper,
        Self::SithWarrior,
        Self::SithInquisitor,
        Self::BountyHunter,
        Self::ImperialAgent,
    ];

    /// Returns the URL query slug for this origin.
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::JediKnight => "jedi-knight",
            Self::JediConsular => "jedi-consular",
            Self::Smuggler => "smuggler",
            Self::Trooper => "trooper",
            Self::SithWarrior => "sith-warrior",
            Self::SithInquisitor => "sith-inquisitor",
            Self::BountyHunter => "bounty-hunter",
            Self::ImperialAgent => "imperial-agent",
        }
    }

    /// Parses an origin slug case-insensitively.
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "jedi-knight" => Some(Self::JediKnight),
            "jedi-consular" => Some(Self::JediConsular),
            "smuggler" => Some(Self::Smuggler),
            "trooper" => Some(Self::Trooper),
            "sith-warrior" => Some(Self::SithWarrior),
            "sith-inquisitor" => Some(Self::SithInquisitor),
            "bounty-hunter" => Some(Self::BountyHunter),
            "imperial-agent" => Some(Self::ImperialAgent),
            _ => None,
        }
    }

    /// Returns the `chrBackgroundTablePrototype` origin segment for `bgd.<origin>.<species>`.
    pub const fn background_key(self) -> &'static str {
        match self {
            Self::JediKnight => "jedi_knight",
            Self::JediConsular => "jedi_wizard",
            Self::Smuggler => "smuggler",
            Self::Trooper => "trooper",
            Self::SithWarrior => "sith_warrior",
            Self::SithInquisitor => "sith_inquisitor",
            Self::BountyHunter => "bounty_hunter",
            Self::ImperialAgent => "agent",
        }
    }

    /// Returns the OpenHero class identifier used by the viewer and creator.
    pub const fn openhero_class_key(self) -> &'static str {
        match self {
            Self::JediKnight => "jedi_knight",
            Self::JediConsular => "jedi_wizard",
            Self::Smuggler => "smuggler",
            Self::Trooper => "trooper",
            Self::SithWarrior => "sith_warrior",
            Self::SithInquisitor => "sith_sorcerer",
            Self::BountyHunter => "bounty_hunter",
            Self::ImperialAgent => "spy",
        }
    }

    /// Returns true if this origin belongs to the Galactic Republic.
    pub const fn is_republic(self) -> bool {
        matches!(
            self,
            Self::JediKnight | Self::JediConsular | Self::Smuggler | Self::Trooper
        )
    }

    /// Returns the human-readable display name for UI labels.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::JediKnight => "Jedi Knight",
            Self::JediConsular => "Jedi Consular",
            Self::Smuggler => "Smuggler",
            Self::Trooper => "Trooper",
            Self::SithWarrior => "Sith Warrior",
            Self::SithInquisitor => "Sith Inquisitor",
            Self::BountyHunter => "Bounty Hunter",
            Self::ImperialAgent => "Imperial Agent",
        }
    }
}

impl fmt::Display for OriginSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_slug())
    }
}

/// Playable character species slugs supported by the Outfit Designer URL contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SpeciesSlug {
    #[default]
    Human,
    Cyborg,
    Zabrak,
    ZabrakImp,
    ZabrakRep,
    Mirialan,
    Miraluka,
    Rattataki,
    Chiss,
    Sith,
    Twilek,
    Cathar,
    Togruta,
    Nautolan,
}

impl SpeciesSlug {
    /// All fourteen species slugs in canonical order.
    pub const ALL: [SpeciesSlug; 14] = [
        Self::Human,
        Self::Cyborg,
        Self::Zabrak,
        Self::ZabrakImp,
        Self::ZabrakRep,
        Self::Mirialan,
        Self::Miraluka,
        Self::Rattataki,
        Self::Chiss,
        Self::Sith,
        Self::Twilek,
        Self::Cathar,
        Self::Togruta,
        Self::Nautolan,
    ];

    /// Returns the URL query slug for this species.
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Cyborg => "cyborg",
            Self::Zabrak => "zabrak",
            Self::ZabrakImp => "zabrak-imp",
            Self::ZabrakRep => "zabrak-rep",
            Self::Mirialan => "mirialan",
            Self::Miraluka => "miraluka",
            Self::Rattataki => "rattataki",
            Self::Chiss => "chiss",
            Self::Sith => "sith",
            Self::Twilek => "twilek",
            Self::Cathar => "cathar",
            Self::Togruta => "togruta",
            Self::Nautolan => "nautolan",
        }
    }

    /// Parses a species slug case-insensitively.
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "human" => Some(Self::Human),
            "cyborg" => Some(Self::Cyborg),
            "zabrak" => Some(Self::Zabrak),
            "zabrak-imp" => Some(Self::ZabrakImp),
            "zabrak-rep" => Some(Self::ZabrakRep),
            "mirialan" => Some(Self::Mirialan),
            "miraluka" => Some(Self::Miraluka),
            "rattataki" => Some(Self::Rattataki),
            "chiss" => Some(Self::Chiss),
            "sith" => Some(Self::Sith),
            "twilek" => Some(Self::Twilek),
            "cathar" => Some(Self::Cathar),
            "togruta" => Some(Self::Togruta),
            "nautolan" => Some(Self::Nautolan),
            _ => None,
        }
    }

    /// Returns the `chrBackgroundTablePrototype` species segment for `bgd.<origin>.<species>`.
    ///
    /// An unqualified `zabrak` resolves to `zabrak_rep` for Republic origins and
    /// `zabrak_imp` for Imperial origins.
    pub const fn background_species(self, origin: OriginSlug) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Cyborg => "cyborg",
            Self::Zabrak => {
                if origin.is_republic() {
                    "zabrak_rep"
                } else {
                    "zabrak_imp"
                }
            }
            Self::ZabrakImp => "zabrak_imp",
            Self::ZabrakRep => "zabrak_rep",
            Self::Mirialan => "mirialan",
            Self::Miraluka => "miraluka",
            Self::Rattataki => "rattataki",
            Self::Chiss => "chiss",
            Self::Sith => "sith",
            Self::Twilek => "twilek",
            Self::Cathar => "cathar",
            Self::Togruta => "togruta",
            Self::Nautolan => "nautolan",
        }
    }

    /// Returns the human-readable display name for UI labels.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Human => "Human",
            Self::Cyborg => "Cyborg",
            Self::Zabrak => "Zabrak",
            Self::ZabrakImp => "Zabrak (Imperial)",
            Self::ZabrakRep => "Zabrak (Republic)",
            Self::Mirialan => "Mirialan",
            Self::Miraluka => "Miraluka",
            Self::Rattataki => "Rattataki",
            Self::Chiss => "Chiss",
            Self::Sith => "Sith Pureblood",
            Self::Twilek => "Twi'lek",
            Self::Cathar => "Cathar",
            Self::Togruta => "Togruta",
            Self::Nautolan => "Nautolan",
        }
    }
}

impl fmt::Display for SpeciesSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_slug())
    }
}

/// Character gender selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Gender {
    Male,
    #[default]
    Female,
}

impl Gender {
    /// Returns the URL query slug for this gender.
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Male => "male",
            Self::Female => "female",
        }
    }

    /// Parses a gender slug case-insensitively.
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "male" => Some(Self::Male),
            "female" => Some(Self::Female),
            _ => None,
        }
    }

    /// Returns the human-readable display name for UI labels.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Male => "Male",
            Self::Female => "Female",
        }
    }
}

impl fmt::Display for Gender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_slug())
    }
}

/// Equipment slots editable in the Outfit Designer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum OutfitSlot {
    Head,
    #[default]
    Chest,
    Hands,
    Wrists,
    Waist,
    Legs,
    Feet,
    Mainhand,
    Offhand,
}

impl OutfitSlot {
    /// All nine equipment slots in canonical serialization order.
    pub const ALL: [OutfitSlot; 9] = [
        Self::Head,
        Self::Chest,
        Self::Hands,
        Self::Wrists,
        Self::Waist,
        Self::Legs,
        Self::Feet,
        Self::Mainhand,
        Self::Offhand,
    ];

    /// The seven armor slots that support dyes and color unification.
    pub const ARMOR_SLOTS: [OutfitSlot; 7] = [
        Self::Head,
        Self::Chest,
        Self::Hands,
        Self::Wrists,
        Self::Waist,
        Self::Legs,
        Self::Feet,
    ];

    /// The two weapon slots that support color crystals and weapon tunings.
    pub const WEAPON_SLOTS: [OutfitSlot; 2] = [Self::Mainhand, Self::Offhand];

    /// Returns the URL query slug for this equipment slot.
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Head => "head",
            Self::Chest => "chest",
            Self::Hands => "hands",
            Self::Wrists => "wrists",
            Self::Waist => "waist",
            Self::Legs => "legs",
            Self::Feet => "feet",
            Self::Mainhand => "mainhand",
            Self::Offhand => "offhand",
        }
    }

    /// Parses an equipment slot slug case-insensitively.
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "head" => Some(Self::Head),
            "chest" => Some(Self::Chest),
            "hands" => Some(Self::Hands),
            "wrists" => Some(Self::Wrists),
            "waist" => Some(Self::Waist),
            "legs" => Some(Self::Legs),
            "feet" => Some(Self::Feet),
            "mainhand" => Some(Self::Mainhand),
            "offhand" => Some(Self::Offhand),
            _ => None,
        }
    }

    /// Maps an `appSlot` name or a URL slot slug to an `OutfitSlot`.
    ///
    /// Equipped headgear maps to `"face"` in game appearance records while
    /// biological heads stay on `"head"`.
    pub fn from_app_slot(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "face" | "head" => Some(Self::Head),
            "chest" => Some(Self::Chest),
            "hand" | "hands" => Some(Self::Hands),
            "bracer" | "bracers" | "wrists" | "wrist" => Some(Self::Wrists),
            "waist" => Some(Self::Waist),
            "leg" | "legs" => Some(Self::Legs),
            "boot" | "boots" | "feet" | "foot" => Some(Self::Feet),
            "mainhand" => Some(Self::Mainhand),
            "offhand" => Some(Self::Offhand),
            _ => None,
        }
    }

    /// Returns the game `appSlot` name used by `.look` and appearance records.
    pub const fn app_slot_name(self) -> &'static str {
        match self {
            Self::Head => "face",
            Self::Chest => "chest",
            Self::Hands => "hand",
            Self::Wrists => "bracer",
            Self::Waist => "waist",
            Self::Legs => "leg",
            Self::Feet => "boot",
            Self::Mainhand => "mainhand",
            Self::Offhand => "offhand",
        }
    }

    /// Returns the item `conSlot` numbers that can equip into this slot.
    pub const fn con_slots(self) -> &'static [u32] {
        match self {
            Self::Wrists => &[5],
            Self::Waist => &[6],
            Self::Chest => &[7],
            Self::Head => &[9],
            Self::Feet => &[10],
            Self::Hands => &[11],
            Self::Legs => &[13],
            Self::Mainhand => &[3, 29, 34, 38, 39],
            Self::Offhand => &[4, 35, 40, 50],
        }
    }

    /// Returns true if this is one of the seven armor slots.
    pub const fn is_armor(self) -> bool {
        !self.is_weapon()
    }

    /// Returns true if this is a mainhand or offhand weapon slot.
    pub const fn is_weapon(self) -> bool {
        matches!(self, Self::Mainhand | Self::Offhand)
    }

    /// Returns the human-readable display name for UI labels.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Head => "Head",
            Self::Chest => "Chest",
            Self::Hands => "Hands",
            Self::Wrists => "Wrists",
            Self::Waist => "Waist",
            Self::Legs => "Legs",
            Self::Feet => "Feet",
            Self::Mainhand => "Mainhand",
            Self::Offhand => "Offhand",
        }
    }
}

impl fmt::Display for OutfitSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_slug())
    }
}

/// Active catalog tab in the Outfit Designer browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BrowseMode {
    #[default]
    Sets,
    Items,
    Variants,
    Similar,
    Npcs,
    Dyes,
    Crystals,
    Tunings,
}

impl BrowseMode {
    /// All eight browser tabs in display order.
    pub const ALL: [BrowseMode; 8] = [
        Self::Sets,
        Self::Items,
        Self::Variants,
        Self::Similar,
        Self::Npcs,
        Self::Dyes,
        Self::Crystals,
        Self::Tunings,
    ];

    /// Returns the URL query slug for this browse mode.
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Sets => "sets",
            Self::Items => "items",
            Self::Variants => "variants",
            Self::Similar => "similar",
            Self::Npcs => "npcs",
            Self::Dyes => "dyes",
            Self::Crystals => "crystals",
            Self::Tunings => "tunings",
        }
    }

    /// Parses a browse mode slug case-insensitively.
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sets" => Some(Self::Sets),
            "items" => Some(Self::Items),
            "variants" => Some(Self::Variants),
            "similar" => Some(Self::Similar),
            "npcs" => Some(Self::Npcs),
            "dyes" => Some(Self::Dyes),
            "crystals" => Some(Self::Crystals),
            "tunings" => Some(Self::Tunings),
            _ => None,
        }
    }

    /// Returns the human-readable display name for UI tabs.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Sets => "Sets",
            Self::Items => "Items",
            Self::Variants => "Variants",
            Self::Similar => "Similar",
            Self::Npcs => "NPCs",
            Self::Dyes => "Dyes",
            Self::Crystals => "Crystals",
            Self::Tunings => "Tunings",
        }
    }
}

impl fmt::Display for BrowseMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_slug())
    }
}

/// Lighting and backdrop presets for the 3D character viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ScenePreset {
    #[default]
    Hangar,
    Tatooine,
    Sunlight,
    Night,
    Studio,
}

impl ScenePreset {
    /// All five scene lighting presets.
    pub const ALL: [ScenePreset; 5] = [
        Self::Hangar,
        Self::Tatooine,
        Self::Sunlight,
        Self::Night,
        Self::Studio,
    ];

    /// Returns the URL query slug for this scene preset.
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Hangar => "hangar",
            Self::Tatooine => "tatooine",
            Self::Sunlight => "sunlight",
            Self::Night => "night",
            Self::Studio => "studio",
        }
    }

    /// Parses a scene preset slug case-insensitively.
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hangar" => Some(Self::Hangar),
            "tatooine" => Some(Self::Tatooine),
            "sunlight" => Some(Self::Sunlight),
            "night" => Some(Self::Night),
            "studio" => Some(Self::Studio),
            _ => None,
        }
    }

    /// Returns the human-readable display name for UI controls.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Hangar => "Hangar",
            Self::Tatooine => "Tatooine",
            Self::Sunlight => "Sunlight",
            Self::Night => "Night",
            Self::Studio => "Studio",
        }
    }
}

impl fmt::Display for ScenePreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_slug())
    }
}

/// Character weapon pose toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WeaponStance {
    Drawn,
    #[default]
    Stowed,
}

impl WeaponStance {
    /// Returns the URL query slug for this weapon stance.
    pub const fn as_slug(self) -> &'static str {
        match self {
            Self::Drawn => "drawn",
            Self::Stowed => "stowed",
        }
    }

    /// Parses a weapon stance slug case-insensitively.
    pub fn from_slug(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "drawn" => Some(Self::Drawn),
            "stowed" => Some(Self::Stowed),
            _ => None,
        }
    }

    /// Returns the human-readable display name for UI controls.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Drawn => "Drawn",
            Self::Stowed => "Stowed",
        }
    }
}

impl fmt::Display for WeaponStance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_slug())
    }
}

/// Four-float camera descriptor stored in the `camera` query parameter.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CameraCoords {
    /// Horizontal orbit angle in degrees within `[-180.0, 180.0]`.
    pub turn: f32,
    /// Normalized zoom blend within `[0.0, 1.0]`.
    pub zoom: f32,
    /// Horizontal pan offset in metres within `[-4.0, 4.0]`.
    pub x: f32,
    /// Vertical pan offset in metres within `[-4.0, 4.0]`.
    pub y: f32,
}

impl CameraCoords {
    /// Returns true if all four coordinates are finite and within contract bounds.
    pub fn is_valid(&self) -> bool {
        self.turn.is_finite()
            && self.zoom.is_finite()
            && self.x.is_finite()
            && self.y.is_finite()
            && self.turn.abs() <= 180.0
            && (0.0..=1.0).contains(&self.zoom)
            && self.x.abs() <= 4.0
            && self.y.abs() <= 4.0
    }

    /// Clamps finite coordinates to valid bounds and replaces non-finite values with zero.
    pub fn clamped(self) -> Self {
        let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
        let clean = |value: f32| if value == 0.0 { 0.0 } else { value };
        Self {
            turn: clean(finite(self.turn).clamp(-180.0, 180.0)),
            zoom: clean(finite(self.zoom).clamp(0.0, 1.0)),
            x: clean(finite(self.x).clamp(-4.0, 4.0)),
            y: clean(finite(self.y).clamp(-4.0, 4.0)),
        }
    }

    /// Returns true when all four coordinates are zero.
    pub fn is_zero(&self) -> bool {
        self.turn == 0.0 && self.zoom == 0.0 && self.x == 0.0 && self.y == 0.0
    }

    /// Parses a comma-separated 4-float camera string, returning `None` if malformed
    /// or outside the allowed coordinate bounds.
    pub fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.trim().split(',');
        let turn = parts.next()?.trim().parse::<f32>().ok()?;
        let zoom = parts.next()?.trim().parse::<f32>().ok()?;
        let x = parts.next()?.trim().parse::<f32>().ok()?;
        let y = parts.next()?.trim().parse::<f32>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        let coords = Self { turn, zoom, x, y };
        coords.is_valid().then_some(coords)
    }

    /// Parses a camera string and falls back to `(0, 0, 0, 0)` on invalid or
    /// out-of-range inputs.
    pub fn parse_or_default(raw: &str) -> Self {
        Self::parse(raw).unwrap_or_default()
    }

    /// Formats the four coordinates using up to four decimal places with trailing
    /// zeros trimmed.
    pub fn format(&self) -> String {
        let clamped = self.clamped();
        format!(
            "{},{},{},{}",
            format_coord(clamped.turn),
            format_coord(clamped.zoom),
            format_coord(clamped.x),
            format_coord(clamped.y)
        )
    }
}

impl fmt::Display for CameraCoords {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format())
    }
}

fn format_coord(value: f32) -> String {
    let rounded = (value * 10_000.0).round() / 10_000.0;
    let clean = if rounded == 0.0 { 0.0 } else { rounded };
    let mut text = format!("{clean:.4}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" {
        return "0".to_string();
    }
    text
}

/// Optional base preset that an `outfit=` expression starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutfitBase {
    /// Collections armor set key (`s<u64>`).
    Set(u64),
    /// NPC preset GOM node ID (`n<u64>`).
    Npc(u64),
}

/// Parsed representation of the `outfit=` query expression.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OutfitSpec {
    /// Optional base armor set (`s<id>`) or NPC preset (`n<id>`).
    pub base: Option<OutfitBase>,
    /// Per-slot item overrides (`<slot>.<id>`, where `0` clears the slot).
    pub slots: BTreeMap<OutfitSlot, u64>,
    /// Per-slot dye item overrides (`d<slot>.<id>`, where `0` clears the dye).
    pub dyes: BTreeMap<OutfitSlot, u64>,
    /// Per-weapon color crystal overrides (`cmainhand.<id>`, `coffhand.<id>`).
    pub crystals: BTreeMap<OutfitSlot, u64>,
    /// Per-weapon tuning overrides (`tmainhand.<id>`, `toffhand.<id>`).
    pub tunings: BTreeMap<OutfitSlot, u64>,
    /// Whether the head gear slot is hidden (`hide`).
    pub hide_head: bool,
    /// Whether armor colors unify to the chest slot (`unify`).
    pub unify_colors: bool,
}

impl OutfitSpec {
    /// Returns the armor set ID if the base preset is a set.
    pub const fn set_id(&self) -> Option<u64> {
        match self.base {
            Some(OutfitBase::Set(id)) => Some(id),
            _ => None,
        }
    }

    /// Returns the NPC node ID if the base preset is an NPC.
    pub const fn npc_id(&self) -> Option<u64> {
        match self.base {
            Some(OutfitBase::Npc(id)) => Some(id),
            _ => None,
        }
    }

    /// Returns true if no base, overrides, dyes, crystals, tunings, or flags are set.
    pub fn is_empty(&self) -> bool {
        self.base.is_none()
            && self.slots.is_empty()
            && self.dyes.is_empty()
            && self.crystals.is_empty()
            && self.tunings.is_empty()
            && !self.hide_head
            && !self.unify_colors
    }

    /// Parses a tilde-separated `outfit=` value without panicking on malformed tokens.
    pub fn parse(raw: &str) -> Self {
        let mut spec = Self::default();
        for raw_token in raw.split('~') {
            let token = raw_token.trim();
            if token.is_empty() {
                continue;
            }
            if token.eq_ignore_ascii_case("hide") {
                spec.hide_head = true;
                continue;
            }
            if token.eq_ignore_ascii_case("unify") {
                spec.unify_colors = true;
                continue;
            }
            if let Some((key_raw, val_raw)) = token.split_once('.') {
                let Ok(value) = val_raw.trim().parse::<u64>() else {
                    continue;
                };
                let key = key_raw.trim().to_ascii_lowercase();
                if let Some(slot) = OutfitSlot::from_slug(&key) {
                    spec.slots.insert(slot, value);
                } else if let Some(rest) = key.strip_prefix('d') {
                    if let Some(slot) = OutfitSlot::from_slug(rest)
                        && slot.is_armor()
                    {
                        spec.dyes.insert(slot, value);
                    }
                } else if key == "cmainhand" {
                    spec.crystals.insert(OutfitSlot::Mainhand, value);
                } else if key == "coffhand" {
                    spec.crystals.insert(OutfitSlot::Offhand, value);
                } else if key == "tmainhand" {
                    spec.tunings.insert(OutfitSlot::Mainhand, value);
                } else if key == "toffhand" {
                    spec.tunings.insert(OutfitSlot::Offhand, value);
                }
                continue;
            }
            if let Some(rest) = token.strip_prefix(['s', 'S']) {
                if let Ok(id) = rest.trim().parse::<u64>() {
                    spec.base = Some(OutfitBase::Set(id));
                }
                continue;
            }
            if let Some(rest) = token.strip_prefix(['n', 'N']) {
                if let Ok(id) = rest.trim().parse::<u64>() {
                    spec.base = Some(OutfitBase::Npc(id));
                }
            }
        }
        spec
    }

    /// Serializes the outfit specification into canonical tilde-separated tokens.
    pub fn format(&self) -> String {
        let mut tokens = Vec::new();
        match self.base {
            Some(OutfitBase::Set(id)) => tokens.push(format!("s{id}")),
            Some(OutfitBase::Npc(id)) => tokens.push(format!("n{id}")),
            None => {}
        }
        for slot in OutfitSlot::ALL {
            if let Some(&id) = self.slots.get(&slot) {
                tokens.push(format!("{}.{id}", slot.as_slug()));
            }
        }
        for slot in OutfitSlot::ARMOR_SLOTS {
            if let Some(&id) = self.dyes.get(&slot) {
                tokens.push(format!("d{}.{id}", slot.as_slug()));
            }
        }
        for slot in OutfitSlot::WEAPON_SLOTS {
            if let Some(&id) = self.crystals.get(&slot) {
                tokens.push(format!("c{}.{id}", slot.as_slug()));
            }
        }
        for slot in OutfitSlot::WEAPON_SLOTS {
            if let Some(&id) = self.tunings.get(&slot) {
                tokens.push(format!("t{}.{id}", slot.as_slug()));
            }
        }
        if self.hide_head {
            tokens.push("hide".to_string());
        }
        if self.unify_colors {
            tokens.push("unify".to_string());
        }
        tokens.join("~")
    }
}

impl fmt::Display for OutfitSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format())
    }
}

/// Complete Outfit Designer URL query state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DesignerQuery {
    pub origin: OriginSlug,
    pub species: SpeciesSlug,
    pub gender: Gender,
    pub look: Vec<u16>,
    pub slot: OutfitSlot,
    pub browse: BrowseMode,
    pub outfit: OutfitSpec,
    pub camera: Option<CameraCoords>,
    pub scene: Option<ScenePreset>,
    pub stance: Option<WeaponStance>,
    pub focus: bool,
    pub compare: bool,
    pub wearer: Option<String>,
    pub filter: Option<String>,
    pub like: Option<String>,
    pub sort: Option<String>,
    pub tint: Option<String>,
    pub weapon_type: Option<String>,
    pub group: Option<String>,
    pub model: Option<String>,
    pub match_mode: Option<String>,
}

impl DesignerQuery {
    /// Parses a full Jedipedia-format URL or a bare query string without panicking.
    ///
    /// Unknown keys, unknown tokens, invalid numbers, and out-of-range camera or
    /// slider values are ignored or clamped cleanly.
    pub fn parse(input: &str) -> Self {
        let mut query = Self::default();
        let trimmed = input.trim();
        let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
        let raw_query = if let Some((_, q)) = without_fragment.split_once('?') {
            q
        } else if without_fragment.contains("://") {
            return query;
        } else {
            without_fragment
        };

        for pair in raw_query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (raw_key, raw_val) = pair.split_once('=').unwrap_or((pair, ""));
            let key = percent_decode(raw_key);
            let val = percent_decode(raw_val);
            match key.as_str() {
                "origin" => {
                    if let Some(origin) = OriginSlug::from_slug(&val) {
                        query.origin = origin;
                    }
                }
                "species" => {
                    if let Some(species) = SpeciesSlug::from_slug(&val) {
                        query.species = species;
                    }
                }
                "gender" => {
                    if let Some(gender) = Gender::from_slug(&val) {
                        query.gender = gender;
                    }
                }
                "look" => {
                    let parsed = parse_look_vector(&val);
                    if !parsed.is_empty() {
                        query.look = parsed;
                    }
                }
                "slot" => {
                    if let Some(slot) = OutfitSlot::from_slug(&val) {
                        query.slot = slot;
                    }
                }
                "browse" => {
                    if let Some(browse) = BrowseMode::from_slug(&val) {
                        query.browse = browse;
                    }
                }
                "outfit" => {
                    query.outfit = OutfitSpec::parse(&val);
                }
                "camera" => {
                    query.camera = Some(CameraCoords::parse_or_default(&val));
                }
                "scene" => {
                    if let Some(scene) = ScenePreset::from_slug(&val) {
                        query.scene = Some(scene);
                    }
                }
                "stance" => {
                    if let Some(stance) = WeaponStance::from_slug(&val) {
                        query.stance = Some(stance);
                    }
                }
                "focus" => {
                    if let Some(flag) = parse_bool_flag(&val) {
                        query.focus = flag;
                    }
                }
                "compare" => {
                    if let Some(flag) = parse_bool_flag(&val) {
                        query.compare = flag;
                    }
                }
                "wearer" => {
                    if !val.is_empty() {
                        query.wearer = Some(val);
                    }
                }
                "filter" => {
                    if !val.is_empty() {
                        query.filter = Some(val);
                    }
                }
                "like" => {
                    if !val.is_empty() {
                        query.like = Some(val);
                    }
                }
                "sort" => {
                    if !val.is_empty() {
                        query.sort = Some(val);
                    }
                }
                "tint" => {
                    if !val.is_empty() {
                        query.tint = Some(val);
                    }
                }
                "weaponType" => {
                    if !val.is_empty() {
                        query.weapon_type = Some(val);
                    }
                }
                "group" => {
                    if !val.is_empty() {
                        query.group = Some(val);
                    }
                }
                "model" => {
                    if !val.is_empty() {
                        query.model = Some(val);
                    }
                }
                "match" => {
                    if !val.is_empty() {
                        query.match_mode = Some(val);
                    }
                }
                _ => {}
            }
        }
        query
    }

    /// Returns the active camera coordinates, defaulting to `(0, 0, 0, 0)`.
    pub fn effective_camera(&self) -> CameraCoords {
        self.camera.unwrap_or_default().clamped()
    }

    /// Serializes the query state into a canonical query string with unencoded
    /// `~` and `,` delimiters.
    pub fn to_query(&self) -> String {
        let mut params = Vec::new();
        params.push(format!("origin={}", self.origin.as_slug()));
        params.push(format!("species={}", self.species.as_slug()));
        params.push(format!("gender={}", self.gender.as_slug()));
        if !self.look.is_empty() {
            let look_str: Vec<String> = self.look.iter().map(|v| v.max(&1).to_string()).collect();
            params.push(format!("look={}", look_str.join(".")));
        }
        params.push(format!("slot={}", self.slot.as_slug()));
        params.push(format!("browse={}", self.browse.as_slug()));
        if !self.outfit.is_empty() {
            params.push(format!("outfit={}", self.outfit.format()));
        }
        if let Some(camera) = self.camera {
            let clamped = camera.clamped();
            if !clamped.is_zero() {
                params.push(format!("camera={}", clamped.format()));
            }
        }
        if let Some(scene) = self.scene {
            params.push(format!("scene={}", scene.as_slug()));
        }
        if let Some(stance) = self.stance {
            params.push(format!("stance={}", stance.as_slug()));
        }
        if self.focus {
            params.push("focus=1".to_string());
        }
        if self.compare {
            params.push("compare=1".to_string());
        }
        push_optional_param(&mut params, "wearer", self.wearer.as_deref());
        push_optional_param(&mut params, "filter", self.filter.as_deref());
        push_optional_param(&mut params, "like", self.like.as_deref());
        push_optional_param(&mut params, "sort", self.sort.as_deref());
        push_optional_param(&mut params, "tint", self.tint.as_deref());
        push_optional_param(&mut params, "weaponType", self.weapon_type.as_deref());
        push_optional_param(&mut params, "group", self.group.as_deref());
        push_optional_param(&mut params, "model", self.model.as_deref());
        push_optional_param(&mut params, "match", self.match_mode.as_deref());
        params.join("&")
    }

    /// Serializes the query state into a full Jedipedia-format URL.
    pub fn to_url(&self) -> String {
        self.to_url_with_base(DEFAULT_BASE_URL)
    }

    /// Serializes the query state onto a caller-supplied base URL.
    pub fn to_url_with_base(&self, base_url: &str) -> String {
        let base = base_url.trim_end_matches('?');
        let query = self.to_query();
        if query.is_empty() {
            base.to_string()
        } else {
            format!("{base}?{query}")
        }
    }
}

impl fmt::Display for DesignerQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_url())
    }
}

fn push_optional_param(out: &mut Vec<String>, key: &str, value: Option<&str>) {
    if let Some(text) = value
        && !text.is_empty()
    {
        out.push(format!("{key}={}", percent_encode(text)));
    }
}

fn parse_look_vector(raw: &str) -> Vec<u16> {
    let mut out = Vec::new();
    for part in raw.split('.') {
        let token = part.trim();
        if token.is_empty() {
            continue;
        }
        if let Ok(value) = token.parse::<i64>() {
            let clamped = value.clamp(1, i64::from(u16::MAX)) as u16;
            out.push(clamped);
        }
    }
    out
}

fn parse_bool_flag(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Decodes percent-encoded bytes and `+` spaces into UTF-8 lossily.
pub fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Percent-encodes reserved query bytes while preserving unreserved characters.
pub fn percent_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if matches!(
            byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~'
        ) {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
