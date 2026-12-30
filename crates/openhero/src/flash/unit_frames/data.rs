//! What the cast bars and the nameplates show, and where it comes from.
//!
//! Everything here is read from the game state (`crate::Game`), not from
//! `flash::Feed`. The feed is only filled when the Flash HUD needs it, and it
//! has no cast for the companion.
//!
//! - [`UnitFrameData`] is the resource with the frames' clock and the five
//!   cast bars. [`update_unit_frame_data`] fills it once a frame, and
//!   [`note_cast_ends`] collects how casts ended after each simulation step.
//! - [`NameplateView`] is what one nameplate shows. Its `read_unit` and
//!   `read_npc` fill it, and [`unit_plate_wanted`] and [`npc_plate_wanted`]
//!   say whether a character has a plate at all. Where a plate stands on the
//!   screen, and whether a wall hides it, is not decided here.
//!
//! Times are in milliseconds of the simulation's clock. That clock stands
//! still while the tactical style is paused, so casts and fades do too.

use bevy::prelude::*;
use input::options::Gameplay;
use play::{AbilityId, EntityId};
use sim::Event;
use sim::aura::resolve_bar;
use swtor_prep::combat::{Activation, Ms};

use super::WindowId;
use crate::PLAYER;

/// Writes `value` into `slot` and answers whether it was different.
fn put<T: PartialEq>(slot: &mut T, value: T) -> bool {
    let different = *slot != value;
    if different {
        *slot = value;
    }
    different
}

/// Writes `text` into `slot`, keeping its memory, and answers whether it was
/// different.
fn put_text(slot: &mut String, text: &str) -> bool {
    let different = slot != text;
    if different {
        slot.clear();
        slot.push_str(text);
    }
    different
}

// ---------------------------------------------------------------------------
// The clock
// ---------------------------------------------------------------------------

/// The simulation's clock, carried on smoothly between its steps. The
/// simulation steps 40 times a second, so a bar that read its clock directly
/// would move in jumps at higher frame rates.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct FrameClock {
    /// The simulation's own time at the last update.
    now: Ms,
    /// The time to draw with, never more than one step ahead of `now`.
    smooth: f64,
}

impl FrameClock {
    /// Moves the clock to the simulation's time `now`. `frame_ms` is how much
    /// game time the frame took. Returns true when the simulation's clock went
    /// backwards, which means that another world was loaded.
    pub(crate) fn advance(&mut self, now: Ms, frame_ms: f64, paused: bool) -> bool {
        let restarted = now < self.now;
        self.now = now;
        let carried = if paused {
            self.smooth
        } else {
            self.smooth + frame_ms
        };
        self.smooth = carried.clamp(now as f64, (now + sim::TICK) as f64);
        restarted
    }

    /// The time to draw with.
    pub(crate) fn ms(&self) -> f64 {
        self.smooth
    }
}

// ---------------------------------------------------------------------------
// Casts
// ---------------------------------------------------------------------------

/// Whose cast a cast bar shows, in the order of SWTOR's five bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CastUnit {
    Player = 0,
    Target = 1,
    TargetOfTarget = 2,
    FocusTarget = 3,
    Companion = 4,
}

impl CastUnit {
    pub(crate) const ALL: [CastUnit; 5] = [
        CastUnit::Player,
        CastUnit::Target,
        CastUnit::TargetOfTarget,
        CastUnit::FocusTarget,
        CastUnit::Companion,
    ];

    /// The window that shows this unit's casts.
    pub(crate) fn window(self) -> WindowId {
        match self {
            CastUnit::Player => WindowId::PlayerCastbar,
            CastUnit::Target => WindowId::TargetCastbar,
            CastUnit::TargetOfTarget => WindowId::TargetOfTargetCastbar,
            CastUnit::FocusTarget => WindowId::FocusTargetCastbar,
            CastUnit::Companion => WindowId::CompanionCastbar,
        }
    }

    /// The character this is now, if there is one.
    fn find(self, game: &crate::Game) -> Option<EntityId> {
        let world = &game.world;
        let me = world.unit(PLAYER)?;
        match self {
            CastUnit::Player => Some(PLAYER),
            CastUnit::Target => me.target,
            CastUnit::TargetOfTarget => world.unit(me.target?)?.target,
            CastUnit::FocusTarget => game.focus_target,
            CastUnit::Companion => me.companion,
        }
    }
}

/// What is being cast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CastSource {
    Ability(AbilityId),
    /// The player uses an object in the world, by the object's id.
    Object(u64),
    /// The player uses an item, by the item's id.
    Item(u64),
}

/// What tells one cast from another. The start time is part of it, so the
/// same ability cast twice in a row is two casts, and a cast that was pushed
/// back is still the same one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CastKey {
    pub(crate) source: CastSource,
    pub(crate) started: Ms,
    /// A channel empties its bar, and a cast fills it.
    pub(crate) channel: bool,
}

/// A cast as the simulation has it at this moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RunningCast {
    pub(crate) key: CastKey,
    /// When it finishes. A hit that pushes the cast back moves this later.
    /// The simulation never pushes a channel.
    pub(crate) ends: Ms,
    /// Its whole length without what hits added to it.
    pub(crate) length: Ms,
}

impl RunningCast {
    /// The time shown at `clock`: the time that has passed for a cast, and the
    /// time left for a channel. It never leaves the range 0 to `length`.
    ///
    /// A hit that delays a cast moves `ends` later, which lowers the time that
    /// has passed, so the bar moves back, as in SWTOR. An `ends` that moves
    /// earlier would take a channel's bar back the same way.
    pub(crate) fn value_ms(&self, clock: f64) -> f64 {
        let left = self.ends as f64 - clock;
        let length = self.length as f64;
        if self.key.channel {
            left.clamp(0.0, length)
        } else {
            (length - left).clamp(0.0, length)
        }
    }

    /// How full the bar is at `clock`, from 0 to 1.
    pub(crate) fn fill(&self, clock: f64) -> f32 {
        (self.value_ms(clock) / self.length.max(1) as f64) as f32
    }
}

/// How a cast ended. The numbers are SWTOR's, except for `Finished`, which
/// its cast bar finds out by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CastEnd {
    /// The cast filled, or the channel ran out.
    Finished = 0,
    /// It stopped early without a reason that the bar shows.
    Stopped = 2,
    /// Nothing in OpenHero sets this yet. SWTOR sends it when an ability
    /// fails as it goes off.
    Missed = 3,
    Cancelled = 4,
    Interrupted = 5,
}

impl CastEnd {
    /// How long the bar takes to fade out, in milliseconds.
    pub(crate) fn fade_ms(self) -> f64 {
        match self {
            CastEnd::Finished => 800.0,
            CastEnd::Stopped => 0.0,
            CastEnd::Missed | CastEnd::Cancelled | CastEnd::Interrupted => 1_400.0,
        }
    }

    /// The word on the bar, as a line of SWTOR's `portraitbar` string table.
    pub(crate) fn word_id(self) -> Option<u32> {
        match self {
            CastEnd::Finished | CastEnd::Stopped => None,
            CastEnd::Cancelled => Some(51),
            CastEnd::Interrupted => Some(52),
            CastEnd::Missed => Some(53),
        }
    }
}

/// What a cast bar draws at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct CastLook {
    /// How full the bar is, from 0 to 1.
    pub(crate) fill: f32,
    /// The first number of the text, in seconds.
    pub(crate) value: f64,
    /// The second number of the text, in seconds.
    pub(crate) total: f64,
    pub(crate) channel: bool,
    /// `None` while the cast runs. `Finished` shows the finish glow. The ends
    /// with a word show the word, the red glow and the cross, and hide the
    /// fill.
    pub(crate) end: Option<CastEnd>,
    /// 1 while the cast runs, and then down to 0 as the bar fades out.
    pub(crate) alpha: f32,
}

/// The text on a cast bar, such as `1.2/3.0`.
pub(crate) fn cast_time_text(look: &CastLook) -> String {
    format!("{:.1}/{:.1}", look.value, look.total)
}

/// One cast bar's cast: the one that runs, or the one that is fading out.
#[derive(Debug, Clone, Default)]
pub(crate) struct CastTrack {
    /// Whose casts it follows.
    unit: Option<EntityId>,
    /// The cast on the bar, which stays here while the bar fades out.
    cast: Option<RunningCast>,
    /// How that cast ended, and when.
    end: Option<(CastEnd, f64)>,
    /// How the simulation says that a cast of this unit ended, until the next
    /// update uses it.
    told: Option<(AbilityId, CastEnd)>,
    name: String,
    icon: String,
}

impl CastTrack {
    /// The ability's name, as the game writes it.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The ability's icon name. It is empty for an object in the world.
    pub(crate) fn icon(&self) -> &str {
        &self.icon
    }

    /// The cast on the bar. It changes when the bar has to load another icon
    /// and write another name.
    pub(crate) fn key(&self) -> Option<CastKey> {
        self.cast.map(|c| c.key)
    }

    /// What to draw at `clock`, or `None` when the bar is hidden.
    pub(crate) fn look(&self, clock: f64) -> Option<CastLook> {
        let cast = self.cast?;
        let (value, end, alpha) = match self.end {
            None => (cast.value_ms(clock), None, 1.0),
            Some((end, at)) => {
                let fade = end.fade_ms();
                let gone = clock - at;
                if gone >= fade {
                    return None;
                }
                let value = match end {
                    CastEnd::Finished if cast.key.channel => 0.0,
                    CastEnd::Finished => cast.length as f64,
                    _ => cast.value_ms(at),
                };
                (value, Some(end), (1.0 - gone / fade).clamp(0.0, 1.0) as f32)
            }
        };
        Some(CastLook {
            fill: (value / cast.length.max(1) as f64) as f32,
            value: value / 1_000.0,
            total: cast.length as f64 / 1_000.0,
            channel: cast.key.channel,
            end,
            alpha,
        })
    }

    /// Notes how a cast of this track's unit ended.
    fn note(&mut self, events: &[Event]) {
        let Some(unit) = self.unit else { return };
        for event in events {
            match *event {
                Event::Interrupted { who, ability, .. } if who == unit => {
                    self.told = Some((ability, CastEnd::Interrupted));
                }
                Event::CastBroken { by, ability } if by == unit => {
                    self.told = Some((ability, CastEnd::Cancelled));
                }
                _ => {}
            }
        }
    }

    /// Brings the track up to date. `cast` is what `unit` casts now, `alive`
    /// says whether the unit lives, and `label` gives the name and icon of a cast that starts. Returns whether
    /// a cast started, moved or ended.
    ///
    /// A cast can start in the same frame in which the one before it ended.
    /// The old cast is then ended first and the new one started after it, in
    /// this one call. The new cast takes the bar at once, and the old one's
    /// fade is not shown, as in SWTOR.
    fn update(
        &mut self,
        unit: Option<EntityId>,
        alive: bool,
        cast: Option<RunningCast>,
        now: Ms,
        clock: f64,
        label: impl FnOnce(CastSource) -> (String, String),
    ) -> bool {
        let mut changed = false;
        if self.unit != unit {
            // Another character's bar starts empty, without a fade.
            changed = self.cast.is_some();
            *self = CastTrack {
                unit,
                ..CastTrack::default()
            };
        }
        let told = self.told.take();
        if let Some(shown) = self.cast.as_mut().filter(|_| self.end.is_none()) {
            let same = cast.filter(|c| c.key == shown.key);
            if let Some(c) = same {
                changed |= put(&mut shown.ends, c.ends);
            }
            let told = told.filter(|(ability, _)| {
                same.is_none() && shown.key.source == CastSource::Ability(*ability)
            });
            // What the simulation said comes before the time. A frame that
            // takes several steps can pass the end of an interrupted cast.
            let end = if let Some((_, end)) = told {
                Some(end)
            } else if now >= shown.ends {
                Some(CastEnd::Finished)
            } else if same.is_some() {
                None
            } else if alive && !matches!(shown.key.source, CastSource::Ability(_)) {
                // The simulation sends no message when the use of an object
                // or an item is broken off.
                Some(CastEnd::Cancelled)
            } else {
                Some(CastEnd::Stopped)
            };
            if let Some(end) = end {
                self.end = Some((end, clock));
                changed = true;
            }
        }
        // A finished cast that the simulation still lists has the same key, so
        // it does not start again.
        if let Some(c) = cast
            && self.key() != Some(c.key)
            && c.length > 0
            && now < c.ends
        {
            (self.name, self.icon) = label(c.key.source);
            self.cast = Some(c);
            self.end = None;
            changed = true;
        }
        changed
    }
}

/// What `u` casts now. The player also casts while using an object or an item.
fn cast_of(game: &crate::Game, u: &sim::Unit) -> Option<RunningCast> {
    if !u.alive() {
        return None;
    }
    if let Some(a) = u.caster.activating {
        let def = game.world.abilities.get(a.ability as usize)?;
        let channel = matches!(a.activation, Activation::Channel { .. });
        // The simulation adds each push to the cast's end and counts the
        // pushes, so a cast first seen part way still gets its own length. It
        // never pushes a channel.
        let pushed = if channel { 0 } else { u.cast_pushed_ms };
        return Some(RunningCast {
            key: CastKey {
                source: CastSource::Ability(def.id),
                started: a.started,
                channel,
            },
            ends: a.ends,
            length: a.ends.saturating_sub(a.started).saturating_sub(pushed),
        });
    }
    if u.id != PLAYER {
        return None;
    }
    let (source, channel) = if let Some(ch) = game.interact_channel {
        game.interactables.iter().find(|i| i.id == ch.target_id)?;
        (CastSource::Object(ch.target_id), ch)
    } else {
        let ch = game.item_cast.as_ref()?.channel;
        (CastSource::Item(ch.target_id), ch)
    };
    Some(RunningCast {
        key: CastKey {
            source,
            started: channel.started_ms,
            channel: false,
        },
        ends: channel.ends_ms,
        length: channel.ends_ms.saturating_sub(channel.started_ms),
    })
}

/// The name and icon of what is cast.
fn cast_label(game: &crate::Game, source: CastSource) -> (String, String) {
    match source {
        CastSource::Ability(id) => (
            crate::armory::name_of(id),
            crate::armory::icon_of(id).unwrap_or_default(),
        ),
        CastSource::Object(id) => (
            game.interactables
                .iter()
                .find(|i| i.id == id)
                .map(|i| crate::hud_bridge::title_case(&i.name))
                .unwrap_or_default(),
            String::new(),
        ),
        CastSource::Item(_) => game
            .item_cast
            .as_ref()
            .map(|i| (i.name.clone(), i.icon.clone()))
            .unwrap_or_default(),
    }
}

/// The frames' clock and the five cast bars. The resource counts as changed
/// only when a cast started, moved or ended. The clock moves without that, so
/// a bar that is on show reads [`UnitFrameData::look`] every frame.
#[derive(Resource, Debug, Default)]
pub(crate) struct UnitFrameData {
    pub(crate) clock: FrameClock,
    casts: [CastTrack; 5],
}

impl UnitFrameData {
    /// The cast bar of `unit`, for its name and icon.
    pub(crate) fn cast(&self, unit: CastUnit) -> &CastTrack {
        &self.casts[unit as usize]
    }

    /// What the cast bar of `unit` draws now, or `None` when it is hidden.
    pub(crate) fn look(&self, unit: CastUnit) -> Option<CastLook> {
        self.cast(unit).look(self.clock.ms())
    }

    /// Notes how casts ended in the simulation's last step.
    fn note(&mut self, events: &[Event]) {
        for track in &mut self.casts {
            track.note(events);
        }
    }

    /// Reads the game. Returns whether a cast started, moved or ended.
    fn update(&mut self, game: &crate::Game, frame_ms: f64) -> bool {
        let now = game.world.now;
        let mut changed = false;
        if self.clock.advance(now, frame_ms, game.tactical.paused) {
            changed = self.casts.iter().any(|t| t.cast.is_some());
            self.casts = Default::default();
        }
        self.note(&game.world.events);
        let clock = self.clock.ms();
        for which in CastUnit::ALL {
            let unit = which.find(game).and_then(|id| game.world.unit(id));
            changed |= self.casts[which as usize].update(
                unit.map(|u| u.id),
                unit.is_some_and(|u| u.alive()),
                unit.and_then(|u| cast_of(game, u)),
                now,
                clock,
                |source| cast_label(game, source),
            );
        }
        changed
    }
}

/// Collects how casts ended, after each step of the simulation. A step throws
/// away the events of the step before it. Without this system, a frame that
/// takes several steps would miss an interruption, and the bar would disappear
/// without its word.
pub(crate) fn note_cast_ends(game: Res<crate::Game>, mut data: ResMut<UnitFrameData>) {
    data.bypass_change_detection().note(&game.world.events);
}

/// Fills [`UnitFrameData`] once a frame, before anything draws it.
pub(crate) fn update_unit_frame_data(
    game: Res<crate::Game>,
    time: Res<Time<Virtual>>,
    mut data: ResMut<UnitFrameData>,
) {
    let frame_ms = time.delta_secs_f64() * 1_000.0;
    if data.bypass_change_detection().update(&game, frame_ms) {
        data.set_changed();
    }
}

// ---------------------------------------------------------------------------
// Nameplates
// ---------------------------------------------------------------------------

/// The colour of a nameplate, by what its character is to the player. The
/// numbers are SWTOR's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Relation {
    /// An enemy that attacks on sight, or any enemy that fights the player.
    #[default]
    Red = 1,
    /// A friendly character that is not a player, or a player flagged for
    /// PvP.
    Green = 2,
    /// An enemy that only fights back.
    Yellow = 4,
    /// A member of the player's group.
    LightBlue = 5,
    /// A dead character.
    Gray = 6,
    /// An enemy whose rewards belong to somebody else.
    LightGray = 7,
    /// A member of the player's group who is flagged for PvP.
    LightGreen = 11,
    /// Another player, a vanity pet, or a character that is neither a friend
    /// nor an enemy.
    DarkBlue = 12,
}

impl Relation {
    /// The colour, from 0 to 1 for red, green and blue. These are SWTOR's own
    /// values.
    pub(crate) fn rgb(self) -> [f32; 3] {
        match self {
            Relation::Red => [1.0, 0.0, 0.0],
            Relation::Green => [0.0, 1.0, 0.0],
            Relation::Yellow => [1.0, 1.0, 0.0],
            Relation::LightBlue => [0.0, 0.79, 1.0],
            Relation::Gray => [0.5, 0.5, 0.5],
            Relation::LightGray => [0.75, 0.75, 0.75],
            Relation::LightGreen => [0.51, 0.93, 0.54],
            Relation::DarkBlue => [0.0, 0.6, 1.0],
        }
    }
}

/// A combat style's badge: its number (`Class_1` to `Class_23`) and its colour
/// as 0xRRGGBB. These are SWTOR's own order and the defaults of its options.
/// The numbers left out belong to the base classes.
const CLASS_BADGES: [(&str, u8, u32); 16] = [
    ("assassin", 1, 14_564_484),
    ("sorcerer", 2, 12_396_799),
    ("shadow", 4, 62_257),
    ("sage", 5, 16_507_648),
    ("sentinel", 7, 34_559),
    ("guardian", 8, 1_114_087),
    ("marauder", 10, 16_735_011),
    ("juggernaut", 11, 13_828_096),
    ("gunslinger", 13, 8_305_589),
    ("scoundrel", 14, 12_434_002),
    ("sniper", 16, 11_558_492),
    ("operative", 17, 10_918_400),
    ("mercenary", 19, 30_208),
    ("powertech", 20, 16_765_836),
    ("commando", 22, 9_421_397),
    ("vanguard", 23, 16_777_215),
];

/// The badge and its colour, from 0 to 1, of a combat style by its key.
/// SWTOR's own records call the Sage `force_wizard` and the Vanguard
/// `specialist`, so those keys work as well.
fn class_badge(style: &str) -> Option<(u8, [f32; 3])> {
    let style = match style {
        "force_wizard" => "sage",
        "specialist" => "vanguard",
        other => other,
    };
    let &(_, badge, rgb) = CLASS_BADGES.iter().find(|(key, ..)| *key == style)?;
    let channel = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
    Some((badge, [channel(16), channel(8), channel(0)]))
}

/// What the colour rule asks about a character.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RelationFacts {
    /// The character's health is 0.
    pub(crate) dead: bool,
    /// A player, the player's own companion, or a simulated player.
    pub(crate) player: bool,
    /// The character is an enemy of the player.
    pub(crate) enemy: bool,
    /// The enemy attacks on sight.
    pub(crate) attacks_on_sight: bool,
    /// The enemy and the player's side fight each other now.
    pub(crate) fights_player: bool,
    /// Nothing sets this yet. OpenHero has no vanity pets with plates.
    pub(crate) vanity_pet: bool,
    /// Nothing sets this yet. OpenHero has no groups in normal play.
    pub(crate) group_member: bool,
    /// Nothing sets this yet. OpenHero has no PvP flag.
    pub(crate) pvp_flagged: bool,
    /// Nothing sets this yet. OpenHero has no reward lock.
    pub(crate) reward_locked: bool,
}

/// SWTOR's rule for a nameplate's colour. The first line that applies decides.
pub(crate) fn relation(f: RelationFacts) -> Relation {
    if f.dead {
        Relation::Gray
    } else if f.vanity_pet {
        Relation::DarkBlue
    } else if f.enemy && f.fights_player {
        Relation::Red
    } else if f.reward_locked {
        Relation::LightGray
    } else if !f.enemy {
        match (f.group_member, f.pvp_flagged, f.player) {
            (true, true, _) => Relation::LightGreen,
            (true, false, _) => Relation::LightBlue,
            (false, false, true) => Relation::DarkBlue,
            _ => Relation::Green,
        }
    } else if f.attacks_on_sight {
        Relation::Red
    } else {
        Relation::Yellow
    }
}

/// A character's rank, with SWTOR's numbers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Toughness {
    #[default]
    None = 1,
    Weak = 2,
    Standard = 3,
    Strong = 4,
    /// Elite.
    Boss1 = 5,
    /// Champion of an operation.
    BossRaid = 6,
    Player = 7,
    Companion = 8,
    Boss2 = 9,
    Boss3 = 10,
    Boss4 = 11,
    Conqueror = 12,
    Legendary = 13,
    LegendaryConqueror = 14,
}

impl Toughness {
    pub(crate) fn from_number(n: i64) -> Toughness {
        match n {
            2 => Toughness::Weak,
            3 => Toughness::Standard,
            4 => Toughness::Strong,
            5 => Toughness::Boss1,
            6 => Toughness::BossRaid,
            7 => Toughness::Player,
            8 => Toughness::Companion,
            9 => Toughness::Boss2,
            10 => Toughness::Boss3,
            11 => Toughness::Boss4,
            12 => Toughness::Conqueror,
            13 => Toughness::Legendary,
            14 => Toughness::LegendaryConqueror,
            _ => Toughness::None,
        }
    }

    /// The frame label of the plate's rank mark (`mc_toughnessIndicator`).
    pub(crate) fn plate_frame(self) -> &'static str {
        match self {
            Toughness::Strong => "strong",
            Toughness::Boss1 => "elite",
            Toughness::BossRaid | Toughness::Boss2 | Toughness::Boss3 | Toughness::Boss4 => "boss",
            Toughness::Conqueror => "conqueror",
            Toughness::Legendary => "legendary",
            Toughness::LegendaryConqueror => "legendary_conqueror",
            _ => "default",
        }
    }
}

/// Whether a plate's character is selected, with SWTOR's numbers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
// SWTOR has all of these, and OpenHero does not use every one yet.
#[allow(dead_code)]
pub(crate) enum Selection {
    #[default]
    None = 1,
    Target = 2,
    Focus = 3,
    /// The character that the next-target key would pick. Nothing sets this
    /// yet, because OpenHero has no option for it.
    Hint = 4,
}

impl Selection {
    /// The frame label of the plate's arrow, or `None` when it is hidden.
    pub(crate) fn arrow_frame(self) -> Option<&'static str> {
        match self {
            Selection::None => None,
            Selection::Target => Some("default"),
            Selection::Focus => Some("hollow"),
            Selection::Hint => Some("hint"),
        }
    }

    /// Whether the glow behind the arrow shows.
    pub(crate) fn glow(self) -> bool {
        self == Selection::Target
    }

    /// Whether the character is the target or the focus target. Its plate
    /// ignores the distance limits and shows even when the character is dead.
    pub(crate) fn chosen(self) -> bool {
        matches!(self, Selection::Target | Selection::Focus)
    }
}

/// The groups that SWTOR's nameplate options tell apart, with its numbers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
// SWTOR has all of these, and OpenHero does not use every one yet.
#[allow(dead_code)]
pub(crate) enum PlateKind {
    Own = 1,
    OwnCompanion = 2,
    #[default]
    FriendlyNpc = 4,
    /// OpenHero's simulated players, who fight on the player's side.
    FriendlyPlayer = 8,
    /// Nothing sets this yet.
    FriendlyCompanion = 16,
    /// OpenHero's simulated players on the other side.
    EnemyPlayer = 32,
    /// Nothing sets this yet.
    EnemyCompanion = 64,
    EnemyNpc = 128,
    /// Nothing sets this yet.
    VanityPet = 256,
}

impl PlateKind {
    fn of(game: &crate::Game, u: &sim::Unit, enemy: bool) -> PlateKind {
        let own_companion = game
            .world
            .unit(PLAYER)
            .is_some_and(|me| me.companion == Some(u.id));
        if u.id == PLAYER {
            PlateKind::Own
        } else if own_companion {
            PlateKind::OwnCompanion
        } else {
            match (u.alignment, enemy) {
                (sim::Alignment::PvpStandin, true) => PlateKind::EnemyPlayer,
                (
                    sim::Alignment::PvpStandin
                    | sim::Alignment::FriendlyPop
                    | sim::Alignment::Crowd,
                    false,
                ) => PlateKind::FriendlyPlayer,
                (_, true) => PlateKind::EnemyNpc,
                (_, false) => PlateKind::FriendlyNpc,
            }
        }
    }

    /// Whether the character is played by a person, or stands in for one.
    pub(crate) fn is_player(self) -> bool {
        matches!(
            self,
            PlateKind::Own | PlateKind::FriendlyPlayer | PlateKind::EnemyPlayer
        )
    }

    fn enemy(self) -> bool {
        matches!(
            self,
            PlateKind::EnemyNpc | PlateKind::EnemyPlayer | PlateKind::EnemyCompanion
        )
    }

    /// Whether the player's options show plates for this group. SWTOR has an
    /// option for each group. OpenHero has four, so the simulated players
    /// follow the option of the characters on their side.
    fn allowed(self, options: &Gameplay) -> bool {
        match self {
            PlateKind::Own => options.nameplate_show_self,
            PlateKind::OwnCompanion => options.nameplate_show_companion,
            kind if kind.enemy() => options.nameplate_show_enemy_npcs,
            _ => options.nameplate_show_friendly_npcs,
        }
    }
}

/// What decides whether a character has a plate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PlateState {
    pub(crate) kind: PlateKind,
    pub(crate) selection: Selection,
    pub(crate) dead: bool,
    pub(crate) damaged: bool,
    pub(crate) in_combat: bool,
}

/// Whether a character has a plate. The target and the focus target always
/// have one, and other dead characters never do. The options decide the rest.
/// The caller hides every plate during a conversation.
pub(crate) fn plate_wanted(options: &Gameplay, s: PlateState) -> bool {
    if s.selection.chosen() {
        return true;
    }
    !s.dead
        && s.kind.allowed(options)
        && (options.nameplate_always_show || s.damaged || s.in_combat)
}

/// Whether a plate keeps its health bar when nothing is missing from it. A
/// damaged character's bar shows in any case.
pub(crate) fn always_show_health(options: &Gameplay, enemy: bool, selection: Selection) -> bool {
    let option = if enemy {
        options.nameplate_enemy_health_bar
    } else {
        options.nameplate_friendly_health_bar
    };
    (option && !options.nameplate_health_only_damaged) || (enemy && selection.chosen())
}

/// A plate's Resolve bar.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct PlateResolve {
    /// The points on the bar. In SWTOR only players have any.
    pub(crate) points: f64,
    /// The points of a full bar.
    pub(crate) threshold: f64,
    /// The points that the bar loses each second while the character is
    /// immune.
    pub(crate) decay: f64,
    /// When the character's immunity ends, or 0 without one.
    pub(crate) immune_until: Ms,
    /// Nothing sets this yet. SWTOR has an option for it, which is off by
    /// default (`Nameplate_AlwaysShowStamina`).
    pub(crate) always_show: bool,
}

/// What a Resolve bar draws at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ResolveLook {
    pub(crate) fill: f32,
    /// The bar is brighter and has no notches.
    pub(crate) immune: bool,
}

impl PlateResolve {
    /// What to draw at `clock`, or `None` when the bar is hidden.
    pub(crate) fn look(&self, clock: f64) -> Option<ResolveLook> {
        let left = (self.immune_until as f64 - clock).max(0.0) / 1_000.0;
        let immune = left > 0.0;
        if self.points <= 0.0 && !immune && !self.always_show {
            return None;
        }
        let share = if immune {
            left / (self.threshold / self.decay.max(1.0)).max(0.001)
        } else {
            self.points / self.threshold.max(1.0)
        };
        Some(ResolveLook {
            fill: share.clamp(0.0, 1.0) as f32,
            immune,
        })
    }
}

/// SWTOR's distances and scales for nameplates, from its game data. Distances
/// are in metres here. The game's data has them in its own unit, which is 10
/// metres, as everywhere else in OpenHero.
///
/// They are not read from `client_settings.ini`, because SWTOR's own script
/// sets these values over the ones its program starts with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlateSettings {
    /// A plate nearer than this is hidden (`NameplateMinimumDistance`, 0.05).
    pub(crate) nearest: f32,
    /// A plate farther than this is hidden, except the target's and the focus
    /// target's (`NameplateMaximumDistance`, 30).
    pub(crate) farthest: f32,
    /// The smallest scale, where 1 is full size (`NameplateMinimumScale`, 20
    /// percent).
    pub(crate) smallest: f32,
    /// The largest scale, and the scale of every plate when plates do not
    /// scale with distance (`NameplateMaximumScale`, 100 percent).
    pub(crate) largest: f32,
    /// The distance at which the scale would reach 0
    /// (`NameplateScaleModifier`, 6).
    pub(crate) vanishing: f32,
}

/// One unit of the game's distances, in metres.
const GAME_UNIT_M: f32 = 10.0;

impl Default for PlateSettings {
    fn default() -> Self {
        PlateSettings {
            nearest: 0.05 * GAME_UNIT_M,
            farthest: 30.0 * GAME_UNIT_M,
            smallest: 0.2,
            largest: 1.0,
            vanishing: 6.0 * GAME_UNIT_M,
        }
    }
}

impl PlateSettings {
    /// Whether a plate at `depth` metres is near enough to be drawn. The depth
    /// is measured along the direction the camera looks, and is not the
    /// straight distance.
    pub(crate) fn in_range(&self, depth: f32, selection: Selection) -> bool {
        depth >= self.nearest && (depth <= self.farthest || selection.chosen())
    }

    /// The scale of a plate at `depth` metres, before the scale of the screen.
    pub(crate) fn scale(&self, depth: f32, options: &Gameplay) -> f32 {
        if options.nameplate_scale_with_distance {
            (1.0 - depth / self.vanishing).clamp(self.smallest, self.largest)
        } else {
            self.largest
        }
    }
}

/// Which character a plate belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum PlateId {
    /// A unit of the simulation.
    Unit(EntityId),
    /// A character of the area that does not fight, by its place in
    /// `Game::npcs`.
    Npc(usize),
}

/// Everything one nameplate shows.
#[derive(Debug, Clone, Default)]
pub(crate) struct NameplateView {
    /// Whose plate it is. `None` until it is first read.
    pub(crate) id: Option<PlateId>,
    /// The name without SWTOR's gender mark. An empty name shows no text.
    pub(crate) name: String,
    /// The line in angle brackets. Nothing sets it yet, because OpenHero reads
    /// no titles for characters.
    pub(crate) title: String,
    /// The line under the name for a player's legacy. Nothing sets it yet.
    pub(crate) legacy_title: String,
    pub(crate) kind: PlateKind,
    pub(crate) relation: Relation,
    /// Whole points of health, rounded up as SWTOR sends them.
    pub(crate) health: f64,
    pub(crate) max_health: f64,
    pub(crate) always_show_health: bool,
    pub(crate) toughness: Toughness,
    pub(crate) resolve: PlateResolve,
    pub(crate) selection: Selection,
    /// The badge's frame (`Class_0` to `Class_23`), for players only. SWTOR
    /// shows it by default. Simulated players have no badge, because OpenHero
    /// gives them no combat style.
    pub(crate) class_badge: Option<u8>,
    /// The badge's colour, from 0 to 1 for red, green and blue.
    pub(crate) class_color: [f32; 3],
    /// The mark for a player who looks for a group. Nothing sets it yet.
    pub(crate) looking_for_group: bool,
    /// The cast that runs. A plate shows no fade and no word after a cast.
    pub(crate) cast: Option<RunningCast>,
    /// The icon of that cast.
    pub(crate) cast_icon: String,
}

impl NameplateView {
    /// How full the health bar is, or `None` when it is hidden.
    pub(crate) fn health_fill(&self) -> Option<f32> {
        if self.max_health <= 0.0 || self.health <= 0.0 {
            return None;
        }
        let share = (self.health / self.max_health).min(1.0);
        (share < 1.0 || self.always_show_health).then_some(share as f32)
    }

    /// How full the cast bar is at `clock`, or `None` when it is hidden.
    pub(crate) fn cast_fill(&self, clock: f64) -> Option<f32> {
        self.cast
            .filter(|c| (c.ends as f64) > clock)
            .map(|c| c.fill(clock))
    }

    /// Fills the view from a unit of the simulation, and answers whether
    /// anything changed. `scratch` is a buffer that the caller keeps between
    /// calls, so that reading a name needs no new memory.
    pub(crate) fn read_unit(
        &mut self,
        game: &crate::Game,
        u: &sim::Unit,
        scratch: &mut String,
    ) -> bool {
        let options = &game.menu.gameplay;
        let state = unit_plate_state(game, u);
        let enemy = state.kind.enemy();
        let mut changed = self.start(PlateId::Unit(u.id));
        crate::hud_bridge::write_unit_name(scratch, u, &game.foe_names);
        changed |= put_text(&mut self.name, without_gender_mark(scratch));
        changed |= put(&mut self.kind, state.kind);
        changed |= put(&mut self.selection, state.selection);
        changed |= put(
            &mut self.relation,
            relation(RelationFacts {
                dead: state.dead,
                // A companion takes its master's colour.
                player: state.kind.is_player() || state.kind == PlateKind::OwnCompanion,
                enemy,
                attacks_on_sight: u.brain.as_ref().is_some_and(|b| b.aggro > 0),
                fights_player: state.in_combat && fights_player(game, u),
                ..RelationFacts::default()
            }),
        );
        changed |= put(&mut self.health, points_up(u.hp));
        changed |= put(&mut self.max_health, points_up(u.max_hp));
        changed |= put(
            &mut self.always_show_health,
            always_show_health(options, enemy, state.selection),
        );
        let toughness = game
            .foe_toughness
            .get(&u.id)
            .copied()
            .unwrap_or(i64::from(u.toughness));
        changed |= put(&mut self.toughness, Toughness::from_number(toughness));
        let mut resolve = PlateResolve {
            threshold: f64::from(resolve_bar::FULL),
            decay: f64::from(resolve_bar::WHITE_BAR_DRAIN_PER_SECOND),
            ..PlateResolve::default()
        };
        if state.kind.is_player() && !state.dead {
            resolve.points = f64::from(u.resolve);
            if u.resolve_immune_until > game.world.now {
                resolve.immune_until = u.resolve_immune_until;
            }
        }
        changed |= put(&mut self.resolve, resolve);
        let badge = (u.id == PLAYER)
            .then(|| class_badge(options.advanced_key()))
            .flatten();
        changed |= put(&mut self.class_badge, badge.map(|(frame, _)| frame));
        changed |= put(
            &mut self.class_color,
            badge.map(|(_, colour)| colour).unwrap_or_default(),
        );
        let cast = cast_of(game, u).filter(|c| c.length > 0 && c.ends > game.world.now);
        if self.cast.map(|c| c.key.source) != cast.map(|c| c.key.source) {
            self.cast_icon = cast
                .map(|c| cast_label(game, c.key.source).1)
                .unwrap_or_default();
        }
        changed | put(&mut self.cast, cast)
    }

    /// Fills the view from a character of the area that does not fight, and
    /// answers whether anything changed. `index` is its place in `Game::npcs`.
    ///
    /// Such a character has no health, rank, Resolve or casts in OpenHero. Its
    /// health counts as full.
    pub(crate) fn read_npc(&mut self, game: &crate::Game, index: usize) -> bool {
        let Some(npc) = game.npcs.get(index) else {
            return false;
        };
        let (enemy, attacks_on_sight) = npc_attitude(game, npc);
        let state = npc_plate_state(game, index, enemy);
        let mut changed = self.start(PlateId::Npc(index));
        let name = npc.screen_name.as_deref().unwrap_or_default();
        changed |= put_text(&mut self.name, without_gender_mark(name));
        changed |= put(&mut self.kind, state.kind);
        changed |= put(&mut self.selection, state.selection);
        changed |= put(
            &mut self.relation,
            relation(RelationFacts {
                enemy,
                attacks_on_sight,
                ..RelationFacts::default()
            }),
        );
        changed |= put(&mut self.health, 100.0);
        changed |= put(&mut self.max_health, 100.0);
        changed
            | put(
                &mut self.always_show_health,
                always_show_health(&game.menu.gameplay, enemy, state.selection),
            )
    }

    /// Empties the view when it was another character's.
    fn start(&mut self, id: PlateId) -> bool {
        let other = self.id != Some(id);
        if other {
            *self = NameplateView {
                id: Some(id),
                ..NameplateView::default()
            };
        }
        other
    }
}

/// Whole points of a health amount in hundredths, rounded up. A character with
/// any health left never shows 0.
fn points_up(hundredths: i64) -> f64 {
    (hundredths.max(0) as f64 / 100.0).ceil()
}

/// A name without the mark for the grammatical gender that SWTOR's texts carry
/// after a `^`.
pub(crate) fn without_gender_mark(name: &str) -> &str {
    name.rfind('^').map_or(name, |at| &name[..at])
}

/// Whether `u` fights the player or the player's companion.
fn fights_player(game: &crate::Game, u: &sim::Unit) -> bool {
    let companion = game.world.unit(PLAYER).and_then(|me| me.companion);
    let ours = |id: EntityId| id == PLAYER || Some(id) == companion;
    u.target.is_some_and(ours)
        || u.brain
            .as_ref()
            .is_some_and(|b| b.threat.iter().any(|&(id, _)| ours(id)))
}

fn unit_plate_state(game: &crate::Game, u: &sim::Unit) -> PlateState {
    let me = game.world.unit(PLAYER);
    let enemy = me.is_some_and(|me| game.world.opposes(me, u));
    let selection = if me.and_then(|me| me.target) == Some(u.id) {
        Selection::Target
    } else if game.focus_target == Some(u.id) {
        Selection::Focus
    } else {
        Selection::None
    };
    PlateState {
        kind: PlateKind::of(game, u, enemy),
        selection,
        dead: !u.alive(),
        damaged: u.hp < u.max_hp,
        in_combat: u.in_combat,
    }
}

/// Whether a unit of the simulation has a plate. See [`plate_wanted`].
pub(crate) fn unit_plate_wanted(game: &crate::Game, u: &sim::Unit) -> bool {
    plate_wanted(&game.menu.gameplay, unit_plate_state(game, u))
}

/// Whether the character is an enemy, and whether it attacks on sight.
fn npc_attitude(game: &crate::Game, npc: &viewer::Npc) -> (bool, bool) {
    game.npc_attitudes
        .get(&npc.record)
        .copied()
        .unwrap_or_default()
}

fn npc_plate_state(game: &crate::Game, index: usize, enemy: bool) -> PlateState {
    let no_target = game.world.unit(PLAYER).is_none_or(|me| me.target.is_none());
    PlateState {
        kind: if enemy {
            PlateKind::EnemyNpc
        } else {
            PlateKind::FriendlyNpc
        },
        selection: if no_target && game.picked_npc == Some(index) {
            Selection::Target
        } else {
            Selection::None
        },
        ..PlateState::default()
    }
}

/// Whether a character of the area that does not fight has a plate. One that a
/// mission hides has none, and neither has one without a name.
pub(crate) fn npc_plate_wanted(game: &crate::Game, index: usize) -> bool {
    let Some(npc) = game.npcs.get(index) else {
        return false;
    };
    let (enemy, _) = npc_attitude(game, npc);
    !npc.phased_out
        && npc.screen_name.is_some()
        && plate_wanted(&game.menu.gameplay, npc_plate_state(game, index, enemy))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHO: Option<EntityId> = Some(EntityId(7));
    const BOLT: AbilityId = AbilityId(77);

    fn cast(started: Ms, ends: Ms, length: Ms, channel: bool) -> RunningCast {
        RunningCast {
            key: CastKey {
                source: CastSource::Ability(BOLT),
                started,
                channel,
            },
            ends,
            length,
        }
    }

    fn step(track: &mut CastTrack, cast: Option<RunningCast>, now: Ms) -> bool {
        track.update(WHO, true, cast, now, now as f64, |_| {
            ("Bolt".into(), "bolt".into())
        })
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-4, "{a} is not {b}");
    }

    #[test]
    fn a_cast_fills_and_a_channel_empties() {
        let mut track = CastTrack::default();
        assert!(step(
            &mut track,
            Some(cast(1_000, 3_000, 2_000, false)),
            1_000
        ));
        assert_eq!((track.name(), track.icon()), ("Bolt", "bolt"));
        let look = track.look(1_500.0).unwrap();
        close(look.value, 0.5);
        close(f64::from(look.fill), 0.25);
        assert_eq!(cast_time_text(&look), "0.5/2.0");

        let mut track = CastTrack::default();
        step(&mut track, Some(cast(1_000, 3_000, 2_000, true)), 1_000);
        let look = track.look(1_500.0).unwrap();
        close(look.value, 1.5);
        close(f64::from(look.fill), 0.75);
    }

    #[test]
    fn a_hit_moves_both_bars_back() {
        let mut track = CastTrack::default();
        step(&mut track, Some(cast(0, 2_000, 2_000, false)), 0);
        // The cast now ends half a second later.
        assert!(step(&mut track, Some(cast(0, 2_500, 2_000, false)), 1_000));
        let look = track.look(1_000.0).unwrap();
        close(look.value, 0.5);
        close(look.total, 2.0);
        assert_eq!(look.end, None);

        let mut track = CastTrack::default();
        step(&mut track, Some(cast(0, 2_000, 2_000, true)), 0);
        // The channel now ends half a second sooner.
        step(&mut track, Some(cast(0, 1_500, 2_000, true)), 1_000);
        close(track.look(1_000.0).unwrap().value, 0.5);
    }

    #[test]
    fn a_push_right_after_the_start_keeps_the_time_at_zero() {
        let pushed = cast(0, 2_500, 2_000, false);
        close(pushed.value_ms(100.0), 0.0);
    }

    #[test]
    fn a_finished_cast_glows_and_fades_and_does_not_restart() {
        let mut track = CastTrack::default();
        let c = cast(0, 2_000, 2_000, false);
        step(&mut track, Some(c), 0);
        assert!(step(&mut track, Some(c), 2_000));
        // The simulation still lists the cast one frame later.
        assert!(!step(&mut track, Some(c), 2_000));
        let look = track.look(2_400.0).unwrap();
        assert_eq!(look.end, Some(CastEnd::Finished));
        close(f64::from(look.fill), 1.0);
        close(f64::from(look.alpha), 0.5);
        assert_eq!(track.look(2_800.0), None);
        // A late message about it changes nothing.
        track.note(&[Event::CastBroken {
            by: EntityId(7),
            ability: BOLT,
        }]);
        assert!(!step(&mut track, None, 2_100));
        assert_eq!(track.look(2_100.0).unwrap().end, Some(CastEnd::Finished));
    }

    #[test]
    fn a_broken_cast_shows_its_word_and_any_other_stop_hides_the_bar() {
        for (event, end, word) in [
            (
                Event::CastBroken {
                    by: EntityId(7),
                    ability: BOLT,
                },
                CastEnd::Cancelled,
                51,
            ),
            (
                Event::Interrupted {
                    who: EntityId(7),
                    ability: BOLT,
                    by: EntityId(1),
                },
                CastEnd::Interrupted,
                52,
            ),
        ] {
            let mut track = CastTrack::default();
            step(&mut track, Some(cast(0, 2_000, 2_000, false)), 0);
            track.note(&[event]);
            step(&mut track, None, 1_000);
            let look = track.look(1_700.0).unwrap();
            assert_eq!(look.end, Some(end));
            assert_eq!(end.word_id(), Some(word));
            close(f64::from(look.alpha), 0.5);
            assert_eq!(track.look(2_400.0), None);
        }
        let mut track = CastTrack::default();
        step(&mut track, Some(cast(0, 2_000, 2_000, false)), 0);
        assert!(step(&mut track, None, 1_000));
        assert_eq!(track.look(1_000.0), None);
    }

    #[test]
    fn an_interruption_counts_even_when_the_frame_passes_the_end() {
        let mut track = CastTrack::default();
        step(&mut track, Some(cast(0, 2_000, 2_000, false)), 0);
        track.note(&[Event::Interrupted {
            who: EntityId(7),
            ability: BOLT,
            by: EntityId(1),
        }]);
        step(&mut track, None, 2_010);
        assert_eq!(track.look(2_010.0).unwrap().end, Some(CastEnd::Interrupted));
    }

    #[test]
    fn a_broken_use_of_an_object_is_cancelled_unless_the_user_died() {
        for (alive, end) in [(true, Some(CastEnd::Cancelled)), (false, None)] {
            let mut track = CastTrack::default();
            let mut using = cast(0, 2_000, 2_000, false);
            using.key.source = CastSource::Object(5);
            step(&mut track, Some(using), 0);
            let label = |_| (String::new(), String::new());
            track.update(WHO, alive, None, 1_000, 1_000.0, label);
            assert_eq!(track.look(1_000.0).and_then(|look| look.end), end);
        }
    }

    #[test]
    fn another_units_events_do_not_count() {
        let mut track = CastTrack::default();
        step(&mut track, Some(cast(0, 2_000, 2_000, false)), 0);
        track.note(&[Event::CastBroken {
            by: EntityId(8),
            ability: BOLT,
        }]);
        step(&mut track, None, 1_000);
        assert_eq!(track.look(1_000.0), None);
    }

    #[test]
    fn a_cast_that_starts_as_the_last_one_ends_is_not_lost() {
        let mut track = CastTrack::default();
        step(&mut track, Some(cast(0, 2_000, 2_000, false)), 0);
        // The same ability again, seen for the first time in the frame in
        // which the first cast ended.
        let next = cast(2_000, 4_000, 2_000, false);
        assert!(step(&mut track, Some(next), 2_010));
        assert_eq!(track.key(), Some(next.key));
        let look = track.look(2_500.0).unwrap();
        assert_eq!(look.end, None);
        close(look.value, 0.5);
    }

    #[test]
    fn a_new_unit_takes_over_a_cast_part_way_and_without_the_old_fade() {
        let mut track = CastTrack::default();
        step(&mut track, Some(cast(0, 2_000, 2_000, false)), 0);
        let label = |_| (String::new(), String::new());
        assert!(track.update(None, false, None, 500, 500.0, label));
        assert_eq!(track.look(500.0), None);
        let running = cast(0, 4_000, 4_000, false);
        track.update(
            Some(EntityId(9)),
            true,
            Some(running),
            1_000,
            1_000.0,
            label,
        );
        close(track.look(1_000.0).unwrap().value, 1.0);
    }

    #[test]
    fn the_clock_is_smooth_and_stops_in_a_pause() {
        let mut clock = FrameClock::default();
        clock.advance(1_000, 0.0, false);
        clock.advance(1_000, 8.0, false);
        close(clock.ms(), 1_008.0);
        clock.advance(1_000, 100.0, true);
        close(clock.ms(), 1_008.0);
        // It never runs more than one step ahead.
        clock.advance(1_000, 100.0, false);
        close(clock.ms(), (1_000 + sim::TICK) as f64);
        assert!(clock.advance(0, 8.0, false));
        assert!(clock.ms() <= sim::TICK as f64);
    }

    #[test]
    fn the_game_state_reaches_the_bars_and_the_plates() {
        let mut g = openhero_state::new_game(false);
        g.world.units.retain(|u| u.id == PLAYER);
        g.world.abilities.push(sim::AbilityDef::instant(BOLT, 0, 0));
        let index = g.world.abilities.len() as u32 - 1;
        let foe = EntityId(900);
        g.world
            .units
            .push(sim::Unit::new(foe, 10_050, [0, 0, 0], true));
        let now = g.world.now;
        for u in &mut g.world.units {
            if u.id == PLAYER {
                u.target = Some(foe);
            } else {
                u.caster
                    .start(now, index, None, Activation::Cast { ms: 2_000 }, true, 100)
                    .unwrap();
            }
        }
        let mut data = UnitFrameData::default();
        assert!(data.update(&g, 0.0));
        assert!(!data.update(&g, 0.0), "nothing changed the second time");
        assert_eq!(data.look(CastUnit::Player), None);
        close(data.look(CastUnit::Target).unwrap().total, 2.0);

        let unit = g.world.unit(foe).unwrap();
        assert!(unit_plate_wanted(&g, unit));
        let (mut view, mut scratch) = (NameplateView::default(), String::new());
        assert!(view.read_unit(&g, unit, &mut scratch));
        assert!(!view.read_unit(&g, unit, &mut scratch));
        assert_eq!(view.selection, Selection::Target);
        assert_eq!(view.kind, PlateKind::EnemyNpc);
        close(view.health, 101.0);
        assert_eq!(view.health_fill(), Some(1.0));
        assert_eq!(view.cast_fill(now as f64), Some(0.0));
        assert_eq!(view.cast_fill(now as f64 + 2_000.0), None);
    }

    #[test]
    fn a_plates_colour_follows_the_relation() {
        let f = RelationFacts::default();
        let enemy = RelationFacts { enemy: true, ..f };
        assert_eq!(relation(f), Relation::Green);
        assert_eq!(
            relation(RelationFacts { player: true, ..f }),
            Relation::DarkBlue
        );
        assert_eq!(relation(enemy), Relation::Yellow);
        assert_eq!(
            relation(RelationFacts {
                attacks_on_sight: true,
                ..enemy
            }),
            Relation::Red
        );
        assert_eq!(
            relation(RelationFacts {
                fights_player: true,
                reward_locked: true,
                ..enemy
            }),
            Relation::Red
        );
        assert_eq!(
            relation(RelationFacts {
                reward_locked: true,
                ..enemy
            }),
            Relation::LightGray
        );
        assert_eq!(
            relation(RelationFacts {
                group_member: true,
                player: true,
                ..f
            }),
            Relation::LightBlue
        );
        assert_eq!(
            relation(RelationFacts {
                dead: true,
                ..enemy
            }),
            Relation::Gray
        );
    }

    #[test]
    fn the_options_and_the_selection_decide_who_has_a_plate() {
        let mut o = Gameplay::default();
        o.nameplate_show_enemy_npcs = false;
        o.nameplate_always_show = true;
        let enemy = PlateState {
            kind: PlateKind::EnemyNpc,
            ..PlateState::default()
        };
        assert!(!plate_wanted(&o, enemy));
        let dead_target = PlateState {
            selection: Selection::Target,
            dead: true,
            ..enemy
        };
        assert!(plate_wanted(&o, dead_target));
        o.nameplate_show_enemy_npcs = true;
        assert!(plate_wanted(&o, enemy));
        assert!(!plate_wanted(
            &o,
            PlateState {
                dead: true,
                ..enemy
            }
        ));
        o.nameplate_always_show = false;
        assert!(!plate_wanted(&o, enemy));
        assert!(plate_wanted(
            &o,
            PlateState {
                damaged: true,
                ..enemy
            }
        ));
    }

    #[test]
    fn a_full_health_bar_needs_the_option_or_an_enemy_target() {
        let mut o = Gameplay::default();
        o.nameplate_friendly_health_bar = false;
        o.nameplate_enemy_health_bar = false;
        o.nameplate_health_only_damaged = false;
        assert!(!always_show_health(&o, true, Selection::None));
        assert!(always_show_health(&o, true, Selection::Target));
        assert!(!always_show_health(&o, false, Selection::Target));
        let mut view = NameplateView {
            health: 100.0,
            max_health: 100.0,
            ..NameplateView::default()
        };
        assert_eq!(view.health_fill(), None);
        view.health = 50.0;
        assert_eq!(view.health_fill(), Some(0.5));
        view.health = 0.0;
        assert_eq!(view.health_fill(), None);
    }

    #[test]
    fn the_resolve_bar_shows_points_and_then_the_immunity_time() {
        let mut r = PlateResolve {
            threshold: 1_000.0,
            decay: 100.0,
            ..PlateResolve::default()
        };
        assert_eq!(r.look(0.0), None);
        r.points = 250.0;
        let look = r.look(0.0).unwrap();
        assert!(!look.immune);
        close(f64::from(look.fill), 0.25);
        r.immune_until = 5_000;
        let look = r.look(0.0).unwrap();
        assert!(look.immune);
        close(f64::from(look.fill), 0.5);
    }

    #[test]
    fn plates_shrink_and_vanish_at_swtors_distances() {
        let s = PlateSettings::default();
        let mut o = Gameplay::default();
        o.nameplate_scale_with_distance = true;
        close(f64::from(s.scale(0.0, &o)), 1.0);
        close(f64::from(s.scale(30.0, &o)), 0.5);
        close(f64::from(s.scale(48.0, &o)), 0.2);
        close(f64::from(s.scale(200.0, &o)), 0.2);
        o.nameplate_scale_with_distance = false;
        close(f64::from(s.scale(200.0, &o)), 1.0);
        assert!(!s.in_range(0.4, Selection::Target));
        assert!(s.in_range(299.0, Selection::None));
        assert!(!s.in_range(301.0, Selection::None));
        assert!(s.in_range(301.0, Selection::Focus));
    }

    #[test]
    fn names_lose_their_gender_mark() {
        assert_eq!(without_gender_mark("Corso Riggs^m"), "Corso Riggs");
        assert_eq!(without_gender_mark("Corso Riggs"), "Corso Riggs");
    }

    #[test]
    fn ranks_pick_the_plates_mark() {
        assert_eq!(Toughness::from_number(4).plate_frame(), "strong");
        assert_eq!(Toughness::from_number(5).plate_frame(), "elite");
        assert_eq!(Toughness::from_number(10).plate_frame(), "boss");
        assert_eq!(Toughness::from_number(7).plate_frame(), "default");
        assert_eq!(Toughness::from_number(99), Toughness::None);
    }

    #[test]
    fn every_combat_style_has_its_own_badge() {
        let styles = input::options::DISCIPLINES
            .iter()
            .flat_map(|list| list.iter())
            .map(|d| d.advanced);
        let mut badges: Vec<u8> = Vec::new();
        for style in styles {
            let (badge, _) = class_badge(style).unwrap_or_else(|| panic!("{style} has no badge"));
            badges.push(badge);
        }
        badges.sort_unstable();
        badges.dedup();
        assert_eq!(badges.len(), 16);
        assert_eq!(class_badge("force_wizard"), class_badge("sage"));
        assert_eq!(
            class_badge("sage"),
            Some((5, [251.0 / 255.0, 227.0 / 255.0, 0.0]))
        );
        assert_eq!(class_badge("rancor"), None);
    }
}
