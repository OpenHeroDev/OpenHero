//! HUD frame model, widget kinds, and marker components.

use bevy::prelude::*;
use viewer::options::SubtitleStyle;

/// What a slot is doing, in the order the HUD colours it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotState {
    Ready,
    /// The global cooldown or a cast is running.
    Gcd,
    /// The player's own cooldown or an interrupt's lockout.
    Cooling,
    /// Not enough resource.
    Unaffordable,
    /// The target is out of the ability's reach.
    OutOfRange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// What the keyboard profile binds it to, short.
    pub key: String,
    pub name: String,
    /// The ability's cost in the resource's own units (0: free).
    pub cost: i64,
    /// (left, total) in milliseconds.
    pub cooldown: Option<(u64, u64)>,
    pub state: SlotState,
    /// The one-button rotation's next ability.
    pub suggested: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastKind {
    Player,
    Gcd,
    /// An enemy cast an interrupt stops (purple).
    Interruptible,
    /// An enemy cast only moving avoids (orange).
    Unavoidable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cast {
    pub name: String,
    /// 0 to 100.
    pub percent: u32,
    pub left: String,
    pub kind: CastKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    /// The level the enemy fights at, from its own record.
    pub level: Option<u8>,
    /// 0 to 100.
    pub hp_percent: u32,
    pub hp_text: String,
    pub locked: bool,
    pub distance: String,
    pub cast: Option<Cast>,
    /// Debuffs on it, one short line.
    pub debuffs: String,
    /// True when it carries Boss Immunity.
    pub boss_immunity: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Talk {
    pub speaker: String,
    pub line: String,
    /// What the wheel offers, one paraphrase per wedge (not numbered).
    pub choices: Vec<String>,
    /// The focused reply, picked with Enter/Space, a click or the pad.
    pub selected: usize,
    /// The keys that move the conversation on.
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub rows: Vec<String>,
}

/// The area picker's panel: a title, one marked line per visible area, and
/// the keys under them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickList {
    pub title: String,
    pub rows: Vec<String>,
    pub hint: String,
}

/// The player's defeat, while it lasts: a title, what happens next and the
/// keys that take the way back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defeat {
    pub title: String,
    pub line: String,
    pub hint: String,
}

/// The character creator's panel: a title, one marked line per row, a note
/// about the last change and the keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatorPanel {
    pub title: String,
    pub rows: Vec<String>,
    pub note: String,
    pub hint: String,
}

/// How many rows the creator's panel has room for.
pub const CREATOR_ROWS: usize = swtor_world::creator::ROWS.len();

/// Everything the HUD draws for one frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub hp_percent: u32,
    pub hp_text: String,
    pub resource_percent: u32,
    pub resource_text: String,
    pub player_buffs: String,
    /// The player's face, rendered by the program. The disc stays rounded and
    /// empty until the program has drawn one.
    pub player_portrait: Option<Handle<Image>>,
    /// The target's face, likewise.
    pub target_portrait: Option<Handle<Image>>,
    pub target: Option<Target>,
    pub cast: Option<Cast>,
    pub state: String,
    pub slots: Vec<Slot>,
    pub threats: Vec<String>,
    pub log: Vec<String>,
    pub status: Vec<String>,
    pub help: String,
    /// A close-range interaction prompt, when one is available.
    pub interact: Option<String>,
    pub talk: Option<Talk>,
    /// Cutscene fade-to-black opacity (0.0 transparent to 1.0 solid black).
    pub fade_alpha: f32,
    pub subtitle: SubtitleStyle,
    pub menu: Option<Menu>,
    /// The area list, while the viewer waits for a map to be chosen.
    pub picker: Option<PickList>,
    /// The character creator, while it is open.
    pub creator: Option<CreatorPanel>,
    /// The player's defeat, while the way back is still closed.
    pub defeat: Option<Defeat>,
    /// True when the Scaleform Flash HUD is drawing the combat panels,
    /// so `viewer_hud` keeps `Kind::Combat` hidden without ping-ponging.
    pub hide_combat: bool,
}

/// A panel or a piece inside one, so one query can update everything.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Combat,
    CutsceneFade,
    /// The defeat panel, over whichever HUD is drawing.
    Defeat,
    DefeatTitle,
    DefeatLine,
    DefeatHint,
    Talk,
    Menu,
    Picker,
    PickerTitle,
    PickerRow(usize),
    PickerHint,
    /// The character creator's panel, down the left side so the character
    /// stays in view.
    Creator,
    CreatorTitle,
    CreatorRow(usize),
    CreatorNote,
    CreatorHint,
    PlayerHpFill,
    PlayerHpText,
    PlayerResFill,
    PlayerResText,
    PlayerBuffs,
    /// The player's face, rendered by the program into the disc.
    PlayerPortrait,
    /// The target's face, likewise.
    TargetPortrait,
    TargetPanel,
    TargetName,
    TargetHpFill,
    TargetHpText,
    TargetCastPanel,
    TargetCastFill,
    TargetCastText,
    TargetDebuffs,
    CastPanel,
    CastFill,
    CastText,
    Slot(usize),
    /// The game's own frame behind one ability slot, tinted by its state.
    SlotArt(usize),
    SlotKey(usize),
    SlotName(usize),
    SlotCool(usize),
    SlotCost(usize),
    ThreatPanel,
    ThreatText,
    LogPanel,
    LogText,
    StatusText,
    HelpPanel,
    HelpText,
    InteractPrompt,
    TalkSpeaker,
    TalkLine,
    TalkWheel,
    TalkSubtitle,
    TalkWheelArt,
    TalkWheelArtSix,
    TalkFallback,
    TalkOption(usize),
    TalkNumber(usize),
    TalkOptions,
    TalkHint,
    MenuRow(usize),
    /// The game's cell behind a settings row.
    MenuRowPlate(usize),
    /// The game's button plate, drawn behind the row the cursor is on.
    MenuRowButton(usize),
    /// The tab's point at the left of the cursor's row.
    MenuRowMark(usize),
    /// A row's own node, shown only while it is on the current page.
    MenuRowFrame(usize),
    /// The line under the rows saying which of them are on this page.
    MenuPage,
}

#[derive(Component, Clone, Copy, Debug)]
pub struct Part(pub Kind);

/// A clickable wheel reply; its index matches the conversation's order.
#[derive(Component, Clone, Copy, Debug)]
pub struct TalkChoice(pub usize);

/// The wheel's box, used to turn a pointer position into a wedge.
#[derive(Component)]
pub struct WheelArea;
