//! The walls at the entrances of story phases, and the entrances of
//! flashpoints and other phases that are areas of their own.
//!
//! A phase is a `phs.*` record. An area marks where the phase is with trigger
//! volumes that carry the record's name without `phs.`. Most of the volumes
//! cover the inside of the phase, and a gate volume stands in the entrance.
//! The record names the map note a player leaves the phase by, and that note
//! lies just outside the entrance.
//!
//! The player's class and level, the missions and the phase's script say
//! whether the player may enter. SWTOR's own green effect fills an entrance
//! that is open to the player. Its red effect fills one that is closed, and
//! the player cannot walk through that one.
//!
//! Three things open an entrance that these rules keep closed
//! ([`Pass`]). The player can always go back to the room where the story of
//! their class starts. They can go where one of their missions has something
//! for them to do. And a closed entrance does not stop anyone in a doorway
//! that it shares with an open one.
//!
//! The record can also name a script. Its "On Enter" runs when the player goes
//! into the phase, and its "On Exit" when they leave it ([`PhaseSpace`]).

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use bevy::prelude::*;
use fmt_swtor::gom::known::PhaseRecord;
use fmt_swtor::math::{Quat as AreaQuat, Transform as AreaTransform, V3};
use swtor_combat_data::fx::ResolvedFx;
use swtor_story::hydra::{
    PhaseTrigger, Script, TRIGGER_PHASE_GATE, TRIGGER_PHASE_INSIDE, TriggerBlock,
};
use swtor_story::phase_access::{Entrant, EntryRules, Refusal};
use swtor_world::collision::{Collision, Triangle};
use swtor_world::map_notes::AreaNote;
use swtor_world::platforms::{PlatformPath, Round, Stop};

/// Every phase record, by its name in lower case without `phs.`.
pub(super) type PhaseRecords = BTreeMap<String, PhaseRecord>;

/// How far a link's map note may be from the entrance it belongs to.
const LINK_REACH_M: f32 = 15.0;
/// How far under its volume a wall reaches, so that nobody walks under a volume
/// that hangs a little above the floor.
const BELOW_M: f32 = 1.0;
/// How far past a wall's ends still counts as in front of it or behind it.
const BESIDE_M: f32 = 3.0;
/// The player's height, for telling whether a volume is at their level.
const BODY_M: f32 = 1.8;
/// How far outside every volume of a phase the player has left it. The volumes
/// of one phase do not always touch, and a step over the edge and back is not
/// a second visit. The distance is an estimate.
const LEAVE_M: f32 = 2.0;
/// How close to a closed wall the player is told why it is closed. The wall
/// keeps the player's middle about half a metre away.
const TOUCH_M: f32 = 1.0;
/// Room for the player's own width beside a wall.
const CLEAR_M: f32 = 0.5;
/// How near the player must be for a closed wall to be solid.
const SOLID_REACH_M: f32 = 8.0;
/// How long a closed wall waits for a companion who is still behind it.
const COMPANION_WAIT_S: f32 = 5.0;
/// Two gates share a doorway when the middle of one is this near to the other,
/// in metres.
const DOORWAY_M: f32 = 1.0;
/// Walls nearer than this show their effect, until they are farther than
/// [`EFFECT_STOP_M`]. Few effects can run at once, so only the nearest
/// [`MOST_EFFECTS`] walls have one.
const EFFECT_START_M: f32 = 50.0;
const EFFECT_STOP_M: f32 = 60.0;
const MOST_EFFECTS: usize = 4;
/// The size the wall effects are made at, in metres.
const EFFECT_SIZE_M: f32 = 10.0;

/// Which side of a wall something is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Outside,
    Inside,
}

/// The effect a wall shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WallEffect {
    Open,
    Closed,
}

/// Why the player may pass a wall that the phase's own rules keep closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pass {
    /// The story of the player's class starts in the phase.
    OwnStart,
    /// A task of one of the player's missions is done in the phase.
    Mission,
    /// Another phase has its entrance in the same doorway, and that one is
    /// open.
    Doorway,
}

/// What a wall shows. A player can choose not to see the open ones. A closed
/// one is always seen, because it stops the player.
pub(super) fn wall_effect(open: bool, hide_open: bool) -> Option<WallEffect> {
    match (open, hide_open) {
        (false, _) => Some(WallEffect::Closed),
        (true, false) => Some(WallEffect::Open),
        (true, true) => None,
    }
}

/// A running wall effect and the marker it sits on.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    effect: WallEffect,
    marker: Entity,
    instance: Entity,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct PhaseWall {
    /// The trigger's name, or the map note's record. Only the log shows it.
    pub(super) name: String,
    /// The area the entrance leads to. `None` for a phase in this area.
    pub(super) dest_area: Option<String>,
    /// The entrance, in metres.
    shape: PhaseTrigger,
    /// The volumes inside the phase.
    inside: Vec<PhaseTrigger>,
    /// The local axis through the wall: 0 for x, 2 for z.
    axis: usize,
    /// Which way along that axis is outside. `None` where every side is.
    outward: Option<f32>,
    /// Whether a closed wall stops the player. One known only by its map note
    /// has no measured shape, and one with no known outside could trap the
    /// player, so those do not.
    can_block: bool,
    rules: EntryRules,
    /// The script of the phase, which can have its own entry rule.
    script_id: Option<u64>,
    pub(super) script: Option<Script>,
    /// Placed objects in the entrance that are solid while it is closed.
    pub(super) placed_colliders: Vec<usize>,
    /// Why the player may not enter, or `None` when they may.
    pub(super) refusal: Option<Refusal>,
    /// Why they may pass although the phase's rules refuse them.
    pass: Option<Pass>,
    /// The player was last seen outside the wall. Until then the wall lets
    /// them pass, so a player who loads a save inside a phase can leave.
    player_outside: bool,
    companion_wait_s: f32,
    collider: Option<usize>,
    solid: bool,
    shown: Option<Shown>,
}

impl PhaseWall {
    fn new(name: String, shape: PhaseTrigger, axis: usize, outward: Option<f32>) -> Self {
        Self {
            name,
            dest_area: None,
            shape,
            inside: Vec::new(),
            axis,
            outward,
            can_block: true,
            rules: EntryRules::default(),
            script_id: None,
            script: None,
            placed_colliders: Vec::new(),
            refusal: None,
            pass: None,
            player_outside: false,
            companion_wait_s: 0.0,
            collider: None,
            solid: false,
            shown: None,
        }
    }

    /// Takes the entry rules of a phase's record.
    fn with_rules(mut self, record: &PhaseRecord) -> Self {
        self.rules = EntryRules::of(record);
        self.script_id = record.conditional_hydra_script.filter(|id| *id != 0);
        self
    }

    /// The phase's script, for the caller to read into [`Self::script`].
    pub(super) fn script_id(&self) -> Option<u64> {
        self.script_id
    }

    /// Works out whether the player may enter. `class` is the class they play,
    /// and `tasks` are the places in the area where their missions have
    /// something for them to do.
    pub(super) fn judge(&mut self, player: &Entrant, class: Option<&str>, tasks: &[[f32; 3]]) {
        self.refusal = self.rules.refusal(self.script.as_ref(), player);
        self.pass = None;
        if self.refusal.is_none() {
            return;
        }
        if class.is_some_and(|class| self.starts_story_of(class)) {
            self.pass = Some(Pass::OwnStart);
        } else if tasks.iter().any(|at| holds(&self.inside, *at, 0.0)) {
            self.pass = Some(Pass::Mission);
        }
        if self.pass.is_some() {
            self.refusal = None;
        }
    }

    /// Whether the story of `class` starts in the phase. Its script plays the
    /// intro of the class then, or its name says so, such as
    /// `kor_sith_warrior_starting_phase`.
    fn starts_story_of(&self, class: &str) -> bool {
        let name = self.name.to_ascii_lowercase();
        let intro = format!(".class.{class}.intro.");
        (name.contains(class) && name.contains("starting_phase"))
            || self
                .script
                .as_ref()
                .is_some_and(|script| script.name.to_ascii_lowercase().contains(&intro))
    }

    /// Whether the wall stops the player. One that shares its doorway with an
    /// open one does not.
    pub(super) fn stops(&self) -> bool {
        !self.open() && self.pass.is_none()
    }

    pub(super) fn centre(&self) -> Vec3 {
        Vec3::from(self.shape.centre)
    }

    pub(super) fn open(&self) -> bool {
        self.refusal.is_none()
    }

    /// What the player is told at the closed wall.
    pub(super) fn message(&self) -> Option<String> {
        self.refusal.map(Refusal::message)
    }

    /// Whether someone standing at `feet` is within `reach` of the wall.
    fn near(&self, feet: [f32; 3], reach: f32) -> bool {
        let [x, y, z] = self.shape.to_local(feet);
        let [hx, hy, hz] = self.shape.half;
        x.abs() <= hx + reach && z.abs() <= hz + reach && y <= hy && y + BODY_M >= -hy - BELOW_M
    }

    /// The side someone at `feet` is on. `None` for someone in the wall, or
    /// too far from it to tell.
    fn side(&self, feet: [f32; 3]) -> Option<Side> {
        if !self.near(feet, SOLID_REACH_M) || self.near(feet, CLEAR_M) {
            return None;
        }
        let Some(outward) = self.outward else {
            return Some(Side::Outside);
        };
        let local = self.shape.to_local(feet);
        let across = 2 - self.axis;
        if local[across].abs() > self.shape.half[across] + BESIDE_M {
            return None;
        }
        let depth = local[self.axis] * outward;
        let edge = self.shape.half[self.axis] + CLEAR_M;
        if depth > edge {
            Some(Side::Outside)
        } else if depth < -edge {
            Some(Side::Inside)
        } else {
            None
        }
    }

    /// Whether the closed wall should stop the player now. `secs` have gone
    /// by since the last time it was asked.
    fn should_block(&mut self, player: [f32; 3], companion: Option<[f32; 3]>, secs: f32) -> bool {
        match self.side(player) {
            Some(Side::Outside) => self.player_outside = true,
            Some(Side::Inside) => self.player_outside = false,
            None => {}
        }
        if !self.can_block
            || !self.stops()
            || !self.player_outside
            || !self.near(player, SOLID_REACH_M)
        {
            self.companion_wait_s = 0.0;
            return false;
        }
        let companion_behind =
            companion.is_some_and(|c| self.side(c) == Some(Side::Inside) || self.near(c, CLEAR_M));
        if companion_behind && !self.solid && self.companion_wait_s < COMPANION_WAIT_S {
            self.companion_wait_s += secs;
            return false;
        }
        true
    }

    /// The four upright sides of the wall. It has no top or bottom, so nobody
    /// can stand on it.
    fn sides(&self) -> Vec<Triangle> {
        let [hx, hy, hz] = self.shape.half;
        let (sin, cos) = self.shape.yaw_rad.sin_cos();
        let corner = |x: f32, y: f32, z: f32| V3::new(x * cos + z * sin, y, z * cos - x * sin);
        let (low, high) = (-hy - BELOW_M, hy);
        let round = [(-hx, -hz), (-hx, hz), (hx, hz), (hx, -hz)];
        (0..4)
            .flat_map(|i| {
                let ((ax, az), (bx, bz)) = (round[i], round[(i + 1) % 4]);
                let (a, b) = (corner(ax, low, az), corner(bx, low, bz));
                let (c, d) = (corner(bx, high, bz), corner(ax, high, az));
                [Triangle::new(a, b, c), Triangle::new(a, c, d)]
            })
            .collect()
    }

    /// Adds the wall to what can be walked into. Only moving colliders can be
    /// added to a finished area, so the wall is one that moves 2 mm.
    fn add_collider(&self, collision: &mut Collision) -> Option<usize> {
        let at = V3::from_array(self.shape.centre);
        let stop = |rise: f32| Stop {
            at: AreaTransform::new(at + V3::new(0.0, rise, 0.0), AreaQuat::IDENTITY),
            hold_secs: 0.0,
            speed: 0.001,
        };
        let path = PlatformPath::new(&[stop(0.0), stop(0.002)], Round::BackAndForth)?;
        let index = collision.add_platform(
            self.sides(),
            Arc::new(path),
            AreaTransform::IDENTITY,
            V3::new(1.0, 1.0, 1.0),
        )?;
        collision.set_instance_active(index, false);
        Some(index)
    }

    /// Where the wall's effect goes. The effect is an upright square in its
    /// own x and y, [`EFFECT_SIZE_M`] wide and high.
    fn effect_place(&self) -> Transform {
        let turn = if self.axis == 0 {
            std::f32::consts::FRAC_PI_2
        } else {
            0.0
        };
        let [_, hy, _] = self.shape.half;
        let width = self.shape.half[2 - self.axis] * 2.0;
        Transform::from_translation(self.centre())
            .with_rotation(Quat::from_rotation_y(self.shape.yaw_rad + turn))
            .with_scale(Vec3::new(
                width / EFFECT_SIZE_M,
                hy * 2.0 / EFFECT_SIZE_M,
                1.0,
            ))
    }
}

/// How far a point is from a volume, in metres.
fn distance_to(volume: &PhaseTrigger, p: [f32; 3]) -> f32 {
    let local = volume.to_local(p);
    let past = [0, 1, 2].map(|i| (local[i].abs() - volume.half[i]).max(0.0));
    Vec3::from(past).length()
}

/// Whether someone standing at `feet` is in one of the volumes, or within
/// `reach` of it.
fn holds(volumes: &[PhaseTrigger], feet: [f32; 3], reach: f32) -> bool {
    volumes.iter().any(|v| {
        let [x, y, z] = v.to_local(feet);
        let [hx, hy, hz] = v.half;
        x.abs() <= hx + reach
            && z.abs() <= hz + reach
            && y <= hy + reach
            && y + BODY_M >= -hy - reach
    })
}

/// Lets the player through every closed wall that stands in the same doorway as
/// an open one. SWTOR uses one room for the phases of several missions and
/// classes, and each phase has its own gate there.
pub(super) fn share_doorways(walls: &mut [PhaseWall]) {
    let open: Vec<PhaseTrigger> = walls
        .iter()
        .filter(|w| w.open() && w.can_block)
        .map(|w| w.shape.clone())
        .collect();
    for wall in walls.iter_mut().filter(|w| !w.open()) {
        let shared = open.iter().any(|other| {
            distance_to(other, wall.shape.centre) <= DOORWAY_M
                || distance_to(&wall.shape, other.centre) <= DOORWAY_M
        });
        wall.pass = shared.then_some(Pass::Doorway);
    }
}

/// The walls in a phase's entrances, one for each gate volume. `note` is the
/// place outside the entrance where the phase's map note lies. It tells the
/// outside of the gate nearest to it and of the gates within [`LINK_REACH_M`].
/// A phase can have another gate hundreds of metres away, which the note can
/// lie behind. The outside of such a gate is the side away from the nearest
/// volume inside the phase, and so is that of every gate without a note.
fn entrances(name: &str, volumes: &[&PhaseTrigger], note: Option<[f32; 3]>) -> Vec<PhaseWall> {
    let gates = || volumes.iter().filter(|v| v.kind == TRIGGER_PHASE_GATE);
    let nearest_to_note = note.and_then(|n| {
        gates()
            .map(|gate| distance_to(gate, n))
            .min_by(f32::total_cmp)
    });
    gates()
        .map(|gate| {
            let away = |v: &PhaseTrigger| Vec3::from(v.centre).distance(Vec3::from(gate.centre));
            let by_note = note.filter(|&n| {
                let distance = distance_to(gate, n);
                distance <= LINK_REACH_M || Some(distance) == nearest_to_note
            });
            let seen_from = by_note.map(|n| (n, 1.0)).or_else(|| {
                volumes
                    .iter()
                    .filter(|v| v.kind == TRIGGER_PHASE_INSIDE)
                    .min_by(|a, b| away(a).total_cmp(&away(b)))
                    .map(|v| (v.centre, -1.0))
            });
            let axis = if gate.half[0] < gate.half[2] { 0 } else { 2 };
            let outward = seen_from.map(|(from, way)| {
                if gate.to_local(from)[axis] < 0.0 {
                    -way
                } else {
                    way
                }
            });
            let mut wall = PhaseWall::new(name.to_string(), (*gate).clone(), axis, outward);
            wall.can_block = outward.is_some();
            wall.inside = volumes
                .iter()
                .filter(|v| v.kind == TRIGGER_PHASE_INSIDE)
                .map(|v| (*v).clone())
                .collect();
            wall
        })
        .collect()
}

/// The walls of an area: one for each gate of a phase it holds, and one for
/// each map note that leads to another area. A flashpoint's entrance can be
/// found both ways, and is then one wall.
pub(super) fn build(
    area_id: &str,
    notes: &[AreaNote],
    triggers: &[PhaseTrigger],
    records: &PhaseRecords,
    area_exists: &dyn Fn(&str) -> bool,
) -> Vec<PhaseWall> {
    let mut by_name: BTreeMap<String, Vec<&PhaseTrigger>> = BTreeMap::new();
    for t in triggers {
        by_name
            .entry(t.name.to_ascii_lowercase())
            .or_default()
            .push(t);
    }
    let mut out: Vec<PhaseWall> = Vec::new();
    for (name, volumes) in &by_name {
        // Deadly falls, campfires and the like have volumes but no record.
        let Some(record) = records.get(name) else {
            continue;
        };
        // A phase that is another area is entered from this one.
        let dest = record
            .implicitly_phased_area_id
            .filter(|id| id.to_string() != area_id && area_exists(&id.to_string()));
        let note = notes
            .iter()
            .find(|n| Some(n.id) == record.exit_map_note_id)
            .or_else(|| {
                notes.iter().find(|n| {
                    dest.is_some()
                        && n.link_area == dest
                        && volumes.iter().any(|v| distance_to(v, n.at) <= LINK_REACH_M)
                })
            });
        let walls = entrances(name, volumes, note.map(|n| n.at));
        if walls.is_empty() {
            info!("phase walls: {name} has no gate volume in {area_id}");
        }
        for mut wall in walls {
            if let Some(dest) = dest {
                wall.dest_area = Some(dest.to_string());
                // The player goes to another area, so nobody comes out of the
                // wall from behind, and it is closed from every side.
                wall.outward = None;
                wall.can_block = true;
                wall.shape.half[0] = wall.shape.half[0].max(1.5);
                wall.shape.half[2] = wall.shape.half[2].max(1.5);
            }
            out.push(wall.with_rules(record));
        }
    }
    for note in notes {
        let Some(dest) = note.link_area else {
            continue;
        };
        let dest_area = dest.to_string();
        if dest_area == area_id || !area_exists(&dest_area) {
            continue;
        }
        if out.iter().any(|w| {
            w.dest_area.as_ref() == Some(&dest_area)
                && distance_to(&w.shape, note.at) <= LINK_REACH_M
        }) {
            continue;
        }
        // The note's own place, 5 m wide and 4 m high.
        let shape = PhaseTrigger {
            name: note.record.clone(),
            centre: [note.at[0], note.at[1] + 2.0, note.at[2]],
            half: [2.5, 2.0, 2.5],
            yaw_rad: 0.0,
            kind: 0,
        };
        let mut wall = PhaseWall::new(note.record.clone(), shape, 2, None);
        wall.can_block = false;
        // A link that is only the way out of a phase has no record here, so
        // it stays open.
        let record = records
            .values()
            .find(|r| r.exit_map_note_id == Some(note.id))
            .or_else(|| {
                records
                    .values()
                    .find(|r| r.implicitly_phased_area_id == Some(dest))
            });
        if let Some(record) = record {
            wall = wall.with_rules(record);
        }
        wall.dest_area = Some(dest_area);
        out.push(wall);
    }
    out
}

/// A phase with a script that the player can be in without leaving this area.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PhaseSpace {
    /// The phase's name. Only the log shows it.
    pub(super) name: String,
    /// The volumes inside the phase. A phase that fills the area has none.
    volumes: Vec<PhaseTrigger>,
    pub(super) rules: EntryRules,
    pub(super) script_id: u64,
    pub(super) script: Option<Script>,
    /// The "On Enter" moves the player, such as to a flashpoint's start or a
    /// stronghold's bind point. It is not run then. Nothing here tells a trip
    /// from a loaded save, which has to leave the player where they were. This
    /// is only looked up for a phase that fills the area.
    pub(super) moves_player: bool,
    /// The same of its "On Phase Needs Continue".
    pub(super) continue_moves_player: bool,
    /// Whether the player may enter.
    pub(super) open: bool,
    /// The player went in, and has not left since.
    entered: bool,
}

/// The player goes into a phase.
pub(super) const ENTER: &str = "On Enter";
/// The player is in the phase and the loading screen is gone. Many chapters
/// start their first scene with it.
pub(super) const CONTINUE: &str = "On Phase Needs Continue";

/// The events that the phase's script gets for `crossing`, in order.
pub(super) fn events_of(crossing: &'static str) -> Vec<&'static str> {
    match crossing {
        ENTER => vec![ENTER, CONTINUE],
        other => vec![other],
    }
}

impl PhaseSpace {
    fn new(name: &str, record: &PhaseRecord, volumes: Vec<PhaseTrigger>) -> Option<Self> {
        Some(Self {
            name: name.to_string(),
            volumes,
            rules: EntryRules::of(record),
            script_id: record.conditional_hydra_script.filter(|id| *id != 0)?,
            script: None,
            moves_player: false,
            continue_moves_player: false,
            open: false,
            entered: false,
        })
    }

    /// Whether the phase is the whole area.
    pub(super) fn fills_area(&self) -> bool {
        self.volumes.is_empty()
    }

    /// Whether someone standing at `feet` is in the phase, or within `reach`
    /// of it.
    fn holds(&self, feet: [f32; 3], reach: f32) -> bool {
        self.fills_area() || holds(&self.volumes, feet, reach)
    }

    /// Whether one of the places in `tasks` is in the phase. A phase that fills
    /// the area holds every place, so it has no say.
    pub(super) fn has_task(&self, tasks: &[[f32; 3]]) -> bool {
        !self.fills_area() && tasks.iter().any(|at| self.holds(*at, 0.0))
    }

    /// Whether the player went in, and has not left since.
    pub(super) fn is_entered(&self) -> bool {
        self.entered
    }

    /// Whether the phase's script does something for the player on `event`.
    /// Groups without actions are the phase's entry rule, and not something to
    /// run. An event that moves the player who arrives is left out.
    pub(super) fn answers(&self, event: &str) -> bool {
        if (self.moves_player && event == ENTER)
            || (self.continue_moves_player && event == CONTINUE)
        {
            return false;
        }
        self.script
            .as_ref()
            .and_then(|s| s.event_named(event))
            .is_some_and(|e| {
                e.groups.iter().any(|g| !g.actions.is_empty())
                    && e.trigger.as_ref().is_none_or(TriggerBlock::allows_player)
            })
    }
}

/// The phases of an area that have a script: `whole`, which fills the area, and
/// those whose inside its volumes mark.
pub(super) fn spaces(
    area_id: &str,
    triggers: &[PhaseTrigger],
    records: &PhaseRecords,
    whole: Option<&(String, PhaseRecord)>,
) -> Vec<PhaseSpace> {
    let mut by_name: BTreeMap<String, Vec<PhaseTrigger>> = BTreeMap::new();
    for t in triggers.iter().filter(|t| t.kind == TRIGGER_PHASE_INSIDE) {
        by_name
            .entry(t.name.to_ascii_lowercase())
            .or_default()
            .push(t.clone());
    }
    let parts = by_name.into_iter().filter_map(|(name, volumes)| {
        // The phase that fills the area can have volumes as well.
        if whole.is_some_and(|(filling, _)| *filling == name) {
            return None;
        }
        let record = records.get(&name)?;
        // A phase that is another area is entered there.
        let elsewhere = record
            .implicitly_phased_area_id
            .is_some_and(|id| id.to_string() != area_id);
        if elsewhere {
            return None;
        }
        PhaseSpace::new(&name, record, volumes)
    });
    whole
        .and_then(|(name, record)| PhaseSpace::new(name, record, Vec::new()))
        .into_iter()
        .chain(parts)
        .collect()
}

/// The phases the player has just left and entered, by their place in `spaces`,
/// with the event each one's script gets. The ones left come first.
///
/// A player who is in a phase when the area has loaded enters it then. Loading
/// forgets what the scripts had started, such as music. The missions keep which
/// scenes have played, and the scripts test that. A player in a phase that is
/// closed to them has not entered it, and does so if it opens. A phase that
/// closes behind the player still gets its "On Exit".
///
/// Nothing is entered or left while the player is `riding` a taxi. Where they
/// land is compared with where they got on.
pub(super) fn crossings(
    spaces: &mut [PhaseSpace],
    feet: [f32; 3],
    riding: bool,
) -> Vec<(usize, &'static str)> {
    if riding {
        return Vec::new();
    }
    let enters = |s: &PhaseSpace| !s.entered && s.open && s.holds(feet, 0.0);
    let into_another = spaces.iter().any(enters);
    let mut out = Vec::new();
    for (i, space) in spaces.iter_mut().enumerate() {
        // Beside another phase the edge counts at once, so that the end of
        // this one does not come after the start of the other.
        let reach = if into_another { 0.0 } else { LEAVE_M };
        if space.entered && !space.holds(feet, reach) {
            space.entered = false;
            out.push((i, "On Exit"));
        }
    }
    for (i, space) in spaces.iter_mut().enumerate() {
        if enters(space) {
            space.entered = true;
            out.push((i, "On Enter"));
        }
    }
    out
}

/// The wall the player has just come to: one that leads to another area and
/// is open, or a closed one they touch from outside. The first call only
/// notes where the player stands, so arriving in an entrance does nothing.
pub(super) fn step(
    walls: &[PhaseWall],
    at: &mut HashSet<usize>,
    seeded: &mut bool,
    feet: [f32; 3],
) -> Option<usize> {
    let now: HashSet<usize> = walls
        .iter()
        .enumerate()
        .filter(|(_, w)| {
            if w.open() {
                w.dest_area.is_some() && w.near(feet, 0.0)
            } else {
                w.stops() && (w.player_outside || !w.can_block) && w.near(feet, TOUCH_M)
            }
        })
        .map(|(i, _)| i)
        .collect();
    let came = now.difference(at).copied().min().filter(|_| *seeded);
    *seeded = true;
    *at = now;
    came
}

/// Makes the closed walls near the player solid, and the others not.
pub(super) fn update_solid(
    walls: &mut [PhaseWall],
    collision: &mut Arc<Collision>,
    player: [f32; 3],
    companion: Option<[f32; 3]>,
    secs: f32,
) {
    // The area's own colliders come first, once it is built.
    if collision.is_empty() {
        return;
    }
    for wall in walls {
        let solid = wall.should_block(player, companion, secs);
        if solid == wall.solid {
            continue;
        }
        let collision = Arc::make_mut(collision);
        if wall.collider.is_none() {
            wall.collider = wall.add_collider(collision);
        }
        if let Some(index) = wall.collider {
            collision.set_instance_active(index, solid);
        }
        wall.solid = solid;
    }
}

/// The two wall effects, read when first needed. The inner `None` is an
/// effect the game files do not have.
#[derive(Default)]
pub(super) struct WallEffects {
    open: Option<Option<ResolvedFx>>,
    closed: Option<Option<ResolvedFx>>,
}

impl WallEffects {
    fn get(&mut self, install: &tor_vfs::Install, effect: WallEffect) -> Option<ResolvedFx> {
        let (slot, name) = match effect {
            WallEffect::Open => (&mut self.open, "env_all_phasing_door_green_1x1"),
            WallEffect::Closed => (&mut self.closed, "env_all_phasing_door_red_1x1"),
        };
        slot.get_or_insert_with(|| {
            let resolved = swtor_combat_data::fx::resolve(install, name, false);
            if resolved.is_none() {
                warn!("phase walls: effect {name} did not resolve");
            }
            resolved
        })
        .clone()
    }
}

/// Starts, swaps and stops the walls' effects.
pub(super) fn update_effects(
    commands: &mut Commands,
    install: &tor_vfs::Install,
    effects: &mut WallEffects,
    walls: &mut [PhaseWall],
    player: Vec3,
    hide_open: bool,
) {
    let mut near: Vec<(f32, usize)> = walls
        .iter()
        .enumerate()
        .filter(|(_, w)| w.pass != Some(Pass::Doorway))
        .filter(|(_, w)| wall_effect(w.open(), hide_open).is_some())
        .map(|(i, w)| (distance_to(&w.shape, player.to_array()), i))
        .filter(|&(d, i)| {
            d <= if walls[i].shown.is_some() {
                EFFECT_STOP_M
            } else {
                EFFECT_START_M
            }
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.truncate(MOST_EFFECTS);
    for (i, wall) in walls.iter_mut().enumerate() {
        let wanted =
            wall_effect(wall.open(), hide_open).filter(|_| near.iter().any(|&(_, n)| n == i));
        if wall.shown.as_ref().map(|s| s.effect) == wanted {
            continue;
        }
        stop_effect(commands, wall);
        let Some(effect) = wanted else {
            continue;
        };
        let Some(resolved) = effects.get(install, effect) else {
            continue;
        };
        let marker = commands.spawn(wall.effect_place()).id();
        let id = viewer_bodies::fx::actor_fx_id(commands, marker, None);
        let instance = viewer_bodies::fx::spawn_room_fx(commands, resolved, id);
        wall.shown = Some(Shown {
            effect,
            marker,
            instance,
        });
    }
}

/// Stops a wall's effect. Leaving the area may have taken it already.
pub(super) fn stop_effect(commands: &mut Commands, wall: &mut PhaseWall) {
    let Some(shown) = wall.shown.take() else {
        return;
    };
    if let Ok(mut e) = commands.get_entity(shown.instance) {
        e.try_insert(viewer_bodies::fx::FxStopNow);
    }
    if let Ok(mut e) = commands.get_entity(shown.marker) {
        e.try_despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use fmt_swtor::gom::fields::{Field, Fields, Value};
    use fmt_swtor::qst::{BRANCH_NUMBER, BRANCHES, STEP_NUMBER, STEPS};
    use swtor_story::hydra::{Action, Event, Group};
    use swtor_story::phase_access::PhaseAccess;

    const WARRIOR: u64 = 0x1111;
    const FLASHPOINT: u64 = 4611686033507370314;

    fn inside(name: &str, centre: [f32; 3], size: [f32; 3]) -> PhaseTrigger {
        PhaseTrigger {
            name: name.into(),
            centre,
            half: size.map(|s| s / 2.0),
            yaw_rad: 0.0,
            kind: TRIGGER_PHASE_INSIDE,
        }
    }

    fn gate(name: &str, centre: [f32; 3], size: [f32; 3]) -> PhaseTrigger {
        PhaseTrigger {
            kind: TRIGGER_PHASE_GATE,
            ..inside(name, centre, size)
        }
    }

    fn judge_as(wall: &mut PhaseWall, level: u8, class: Option<u64>, log: &sim::quests::Log) {
        let access = None;
        wall.judge(
            &Entrant {
                level,
                class,
                log,
                access,
            },
            None,
            &[],
        );
    }

    fn note(id: u64, at: [f32; 3], link_area: Option<u64>) -> AreaNote {
        AreaNote {
            id,
            at,
            pages: vec![],
            record: "mpn.test.entrance".into(),
            icon: "DefaultMapLink".into(),
            hidden: false,
            hidden_on_minimap: false,
            offmap_arrow: false,
            breadcrumb_only: false,
            do_not_breadcrumb: false,
            show_ghosted: false,
            rotation_y: 0.0,
            text: None,
            taxi: None,
            link_area,
            link_map: None,
            metadata_int: None,
            metadata_id: None,
        }
    }

    fn records(list: Vec<(&str, PhaseRecord)>) -> PhaseRecords {
        list.into_iter().map(|(n, r)| (n.to_string(), r)).collect()
    }

    /// A chamber in this area: a gate in the doorway, a large one
    /// inside at +z, and the note outside at -z.
    fn chamber(record: PhaseRecord) -> Vec<PhaseWall> {
        build(
            "1",
            &[note(7, [0.0, 0.0, -5.0], None)],
            &[
                inside("Chamber", [0.0, 2.0, 15.0], [12.0, 8.0, 12.0]),
                gate("chamber", [0.0, 2.9, 0.0], [6.0, 4.0, 1.5]),
            ],
            &records(vec![(
                "chamber",
                PhaseRecord {
                    exit_map_note_id: Some(7),
                    ..record
                },
            )]),
            &|_| true,
        )
    }

    fn warrior_only() -> PhaseRecord {
        PhaseRecord {
            required_classes: vec![WARRIOR],
            ..Default::default()
        }
    }

    #[test]
    fn a_phase_in_the_same_area_has_a_wall_and_no_trip() {
        let walls = chamber(warrior_only());
        assert_eq!(walls.len(), 1);
        assert_eq!(walls[0].dest_area, None);
        assert_eq!(walls[0].shape.half, [3.0, 2.0, 0.75]);
        assert_eq!(walls[0].side([0.0, 0.0, -4.0]), Some(Side::Outside));
        assert_eq!(walls[0].side([0.0, 0.0, 4.0]), Some(Side::Inside));
        // Walking through the open wall goes nowhere else.
        let (mut at, mut seeded) = (HashSet::new(), false);
        assert_eq!(step(&walls, &mut at, &mut seeded, [0.0, 0.0, -4.0]), None);
        assert_eq!(step(&walls, &mut at, &mut seeded, [0.0, 0.0, 0.0]), None);
    }

    #[test]
    fn a_phase_without_a_map_note_opens_away_from_its_inside() {
        let door = gate("chamber", [0.0, 2.0, 0.0], [1.5, 4.0, 6.0]);
        // A thin volume inside the phase is not an entrance.
        let hall = inside("chamber", [9.0, 2.0, 0.0], [1.5, 4.0, 6.0]);
        let known = records(vec![("chamber", PhaseRecord::default())]);
        let walls = build("1", &[], &[hall.clone(), door], &known, &|_| true);
        assert_eq!(walls.len(), 1);
        assert_eq!(walls[0].side([-4.0, 0.0, 0.0]), Some(Side::Outside));
        assert_eq!(walls[0].side([4.0, 0.0, 0.0]), Some(Side::Inside));

        // Each gate gets a wall, and a phase with none gets no wall.
        let two = [
            gate("chamber", [0.0, 2.0, 0.0], [1.5, 4.0, 6.0]),
            gate("chamber", [18.0, 2.0, 0.0], [1.5, 4.0, 6.0]),
            hall.clone(),
        ];
        assert_eq!(build("1", &[], &two, &known, &|_| true).len(), 2);
        assert!(build("1", &[], &[hall], &known, &|_| true).is_empty());
    }

    #[test]
    fn a_far_gate_takes_its_outside_from_the_volume_inside() {
        // A phase between two gates. The note lies outside the first one, and
        // so on the inner side of the second one.
        let list = [
            gate("chamber", [0.0, 2.0, 0.0], [6.0, 4.0, 1.5]),
            gate("chamber", [0.0, 2.0, 60.0], [6.0, 4.0, 1.5]),
            inside("chamber", [0.0, 2.0, 10.0], [6.0, 4.0, 18.0]),
            inside("chamber", [0.0, 2.0, 50.0], [6.0, 4.0, 18.0]),
        ];
        let known = records(vec![(
            "chamber",
            PhaseRecord {
                exit_map_note_id: Some(7),
                ..Default::default()
            },
        )]);
        let build_with = |z: f32| {
            let notes = [note(7, [0.0, 0.0, z], None)];
            build("1", &notes, &list, &known, &|_| true)
        };
        // The nearest gate uses the note however far away it is.
        for z in [-5.0, -40.0] {
            let walls = build_with(z);
            assert_eq!(walls[0].side([0.0, 0.0, -4.0]), Some(Side::Outside));
            assert_eq!(walls[0].side([0.0, 0.0, 4.0]), Some(Side::Inside));
            assert_eq!(walls[1].side([0.0, 0.0, 56.0]), Some(Side::Inside));
            assert_eq!(walls[1].side([0.0, 0.0, 64.0]), Some(Side::Outside));
        }
    }

    /// A phase with a script that has `events`, each with one action.
    fn space(name: &str, volumes: Vec<PhaseTrigger>, events: &[&str]) -> PhaseSpace {
        let record = PhaseRecord {
            conditional_hydra_script: Some(9),
            ..Default::default()
        };
        let mut space = PhaseSpace::new(name, &record, volumes).unwrap();
        space.open = true;
        space.script = Some(Script {
            events: events
                .iter()
                .map(|event| Event {
                    name: event.to_string(),
                    groups: vec![Group {
                        actions: vec![Action::default()],
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        space
    }

    #[test]
    fn a_phase_is_entered_once_for_all_its_volumes() {
        // Two rooms with a gap of 1 m between them.
        let rooms = vec![
            inside("chamber", [0.0, 2.0, 5.0], [10.0, 4.0, 10.0]),
            inside("chamber", [0.0, 2.0, 16.0], [10.0, 4.0, 10.0]),
        ];
        let mut all = [space("chamber", rooms, &["On Enter"])];
        let mut at = |z: f32| crossings(&mut all, [0.0, 0.0, z], false);
        assert!(at(-3.0).is_empty());
        assert_eq!(at(1.0), [(0, "On Enter")]);
        assert!(at(10.5).is_empty());
        assert!(at(16.0).is_empty());
        // A step over the edge is not a way out.
        assert!(at(22.0).is_empty());
        assert!(at(20.0).is_empty());
        // A teleport is, and coming back is a second visit.
        assert_eq!(at(500.0), [(0, "On Exit")]);
        assert!(at(500.0).is_empty());
        assert_eq!(at(16.0), [(0, "On Enter")]);
    }

    #[test]
    fn a_closed_phase_is_entered_when_it_opens() {
        let room = inside("chamber", [0.0, 2.0, 0.0], [10.0, 4.0, 10.0]);
        let mut all = [space("chamber", vec![room], &["On Enter"])];
        all[0].open = false;
        assert!(crossings(&mut all, [0.0; 3], false).is_empty());
        // Leaving a phase that was never entered is nothing.
        assert!(crossings(&mut all, [0.0, 0.0, 50.0], false).is_empty());
        assert!(crossings(&mut all, [0.0; 3], false).is_empty());
        all[0].open = true;
        assert_eq!(crossings(&mut all, [0.0; 3], false), [(0, "On Enter")]);
        // A finished mission closes the phase around the player.
        all[0].open = false;
        assert!(crossings(&mut all, [0.0; 3], false).is_empty());
        assert_eq!(
            crossings(&mut all, [0.0, 0.0, 50.0], false),
            [(0, "On Exit")]
        );
    }

    #[test]
    fn the_phase_left_comes_before_the_phase_entered() {
        let room = |z: f32| vec![inside("room", [0.0, 2.0, z], [10.0, 4.0, 10.0])];
        let mut all = [
            space("a", room(10.0), &["On Enter"]),
            space("b", room(0.0), &["On Enter"]),
        ];
        assert_eq!(
            crossings(&mut all, [0.0, 0.0, 4.0], false),
            [(1, "On Enter")]
        );
        assert_eq!(
            crossings(&mut all, [0.0, 0.0, 6.0], false),
            [(1, "On Exit"), (0, "On Enter")]
        );
    }

    #[test]
    fn a_taxi_ride_through_a_phase_does_not_enter_it() {
        let room = |z: f32| vec![inside("room", [0.0, 2.0, z], [10.0, 4.0, 10.0])];
        let mut all = [
            space("start", room(0.0), &["On Enter"]),
            space("between", room(50.0), &["On Enter"]),
            space("end", room(100.0), &["On Enter"]),
        ];
        assert_eq!(crossings(&mut all, [0.0; 3], false), [(0, "On Enter")]);
        for z in [0.0, 25.0, 50.0, 75.0, 100.0] {
            assert!(crossings(&mut all, [0.0, 0.0, z], true).is_empty());
        }
        assert_eq!(
            crossings(&mut all, [0.0, 0.0, 100.0], false),
            [(0, "On Exit"), (2, "On Enter")]
        );
    }

    #[test]
    fn a_phase_that_fills_the_area_is_entered_once() {
        let mut all = [space("flashpoint", vec![], &["On Enter"])];
        assert_eq!(crossings(&mut all, [0.0; 3], false), [(0, "On Enter")]);
        assert!(crossings(&mut all, [900.0, 0.0, 0.0], false).is_empty());
    }

    #[test]
    fn the_phases_of_an_area_are_the_ones_with_a_script_here() {
        let scripted = |area: Option<u64>| PhaseRecord {
            conditional_hydra_script: Some(9),
            implicitly_phased_area_id: area,
            ..Default::default()
        };
        let known = records(vec![
            ("here", scripted(None)),
            ("elsewhere", scripted(Some(2))),
            ("silent", PhaseRecord::default()),
            ("filling", scripted(Some(1))),
        ]);
        let volumes: Vec<PhaseTrigger> = ["Here", "elsewhere", "silent", "filling", "campfire"]
            .iter()
            .map(|name| inside(name, [0.0; 3], [4.0; 3]))
            .chain([gate("here", [9.0; 3], [4.0; 3])])
            .collect();
        let whole = ("filling".to_string(), scripted(Some(1)));
        let all = spaces("1", &volumes, &known, Some(&whole));
        let found: Vec<(&str, usize)> = all
            .iter()
            .map(|s| (s.name.as_str(), s.volumes.len()))
            .collect();
        assert_eq!(found, [("filling", 0), ("here", 1)]);
    }

    #[test]
    fn groups_without_actions_are_nothing_to_run() {
        let mut chamber = space("chamber", vec![], &["On Enter"]);
        assert!(chamber.answers("On Enter"));
        assert!(!chamber.answers("On Exit"));
        chamber.moves_player = true;
        assert!(!chamber.answers("On Enter"));
        chamber.moves_player = false;
        chamber.script.as_mut().unwrap().events[0].groups[0].actions = vec![];
        assert!(!chamber.answers("On Enter"));
    }

    #[test]
    fn a_trigger_that_is_no_phase_has_no_wall() {
        let fall = gate("falling_death", [0.0, 2.0, 0.0], [6.0, 4.0, 1.5]);
        let known = records(vec![("chamber", PhaseRecord::default())]);
        assert!(build("1", &[], &[fall], &known, &|_| true).is_empty());
    }

    #[test]
    fn another_class_is_refused_even_where_missions_are_waived() {
        let log = sim::quests::Log::default();
        let mut wall = chamber(PhaseRecord {
            always_enter: true,
            access_quests: vec![5],
            ..warrior_only()
        })
        .remove(0);
        judge_as(&mut wall, 1, Some(WARRIOR), &log);
        assert!(wall.open());
        judge_as(&mut wall, 1, Some(0x9999), &log);
        assert_eq!(
            wall.message().as_deref(),
            Some("Your class cannot enter this area.")
        );
    }

    #[test]
    fn a_low_level_and_a_missing_mission_are_refused() {
        let mut log = sim::quests::Log::default();
        let mut wall = chamber(PhaseRecord {
            required_level: Some(10),
            access_quests: vec![0x2222],
            ..Default::default()
        })
        .remove(0);
        judge_as(&mut wall, 9, None, &log);
        assert_eq!(
            wall.message().as_deref(),
            Some("You must be level 10 to enter this area.")
        );
        judge_as(&mut wall, 10, None, &log);
        assert!(!wall.open());
        log.take(0x2222);
        judge_as(&mut wall, 10, None, &log);
        assert!(wall.open());
    }

    #[test]
    fn a_phase_a_mission_lists_opens_on_that_step() {
        const MISSION: u64 = 5;
        const PHASE: i64 = -7;
        let step = Value::Object(vec![
            Field {
                id: STEP_NUMBER,
                kind: 0,
                value: Value::Int(2),
            },
            Field {
                id: 0x4000_000c_d3b8_816f,
                kind: 0,
                value: Value::Map(vec![(Value::Int(PHASE), Value::Enum(1))]),
            },
        ]);
        let branch = Value::Object(vec![
            Field {
                id: BRANCH_NUMBER,
                kind: 0,
                value: Value::Int(1),
            },
            Field {
                id: STEPS,
                kind: 0,
                value: Value::List(vec![step]),
            },
        ]);
        let mut access = PhaseAccess::default();
        access.add(
            MISSION,
            &Fields {
                header_ids: vec![],
                class: 0,
                fields: vec![Field {
                    id: BRANCHES,
                    kind: 0,
                    value: Value::List(vec![branch]),
                }],
            },
        );
        let mut log = sim::quests::Log::default();
        log.take(MISSION);
        let opens = |always_enter: bool, phase: i64, log: &sim::quests::Log| {
            let mut wall = chamber(PhaseRecord {
                always_enter,
                name_id: Some(phase),
                ..warrior_only()
            })
            .remove(0);
            wall.judge(
                &Entrant {
                    level: 1,
                    class: Some(WARRIOR),
                    log,
                    access: Some(&access),
                },
                None,
                &[],
            );
            wall.open()
        };
        log.set_step(MISSION, 1);
        assert!(!opens(false, PHASE, &log));
        // A class hangar asks for no mission, and nor does an unlisted phase.
        assert!(opens(true, PHASE, &log));
        assert!(opens(false, 8, &log));
        log.set_step(MISSION, 2);
        assert!(opens(false, PHASE, &log));
    }

    #[test]
    fn a_flashpoint_entrance_found_both_ways_is_one_wall() {
        let trigger = gate(
            "flashpoint_transition_rep_act1",
            [-4815.5, 8.19, -2646.0],
            [4.4, 4.0, 4.4],
        );
        let link = note(1, [-4815.5, 5.4, -2646.8], Some(FLASHPOINT));
        let known = records(vec![(
            "flashpoint_transition_rep_act1",
            PhaseRecord {
                exit_map_note_id: Some(1),
                implicitly_phased_area_id: Some(FLASHPOINT),
                ..Default::default()
            },
        )]);
        let both = build("1", &[link.clone()], &[trigger], &known, &|_| true);
        assert_eq!(both.len(), 1);
        let dest = FLASHPOINT.to_string();
        assert_eq!(both[0].dest_area.as_ref(), Some(&dest));

        // Arriving inside does nothing. Walking out and in again enters once.
        let (mut at, mut seeded) = (HashSet::new(), false);
        let (inside, outside) = ([-4815.5, 5.4, -2646.0], [-4815.5, 5.4, -2660.0]);
        assert_eq!(step(&both, &mut at, &mut seeded, inside), None);
        assert_eq!(step(&both, &mut at, &mut seeded, outside), None);
        assert_eq!(step(&both, &mut at, &mut seeded, inside), Some(0));
        assert_eq!(step(&both, &mut at, &mut seeded, inside), None);

        // The note alone still makes an entrance.
        let by_note = build("1", &[link], &[], &records(vec![]), &|_| true);
        assert_eq!(by_note.len(), 1);
        assert_eq!(by_note[0].dest_area.as_ref(), Some(&dest));
        assert!(by_note[0].near(inside, 0.0));
    }

    #[test]
    fn a_closed_wall_stops_only_a_player_outside_it() {
        let mut wall = chamber(warrior_only()).remove(0);
        judge_as(&mut wall, 1, None, &sim::quests::Log::default());
        // A save loaded in the doorway or inside: the way out is free.
        assert!(!wall.should_block([0.0, 0.0, 0.0], None, 0.1));
        assert!(!wall.should_block([0.0, 0.0, 6.0], None, 0.1));
        assert!(!wall.should_block([0.0, 0.0, 0.0], None, 0.1));
        assert!(wall.should_block([0.0, 0.0, -3.0], None, 0.1));
        // Touching it keeps it solid. Walking away frees it for others.
        assert!(wall.should_block([0.0, 0.0, -1.2], None, 0.1));
        assert!(!wall.should_block([0.0, 0.0, -30.0], None, 0.1));
        // It waits a while for a companion still inside.
        let behind = Some([0.0, 0.0, 3.0]);
        assert!(!wall.should_block([0.0, 0.0, -3.0], behind, 0.1));
        assert!(!wall.should_block([0.0, 0.0, -3.0], behind, COMPANION_WAIT_S));
        assert!(wall.should_block([0.0, 0.0, -3.0], behind, 0.1));

        judge_as(&mut wall, 1, Some(WARRIOR), &sim::quests::Log::default());
        assert!(!wall.should_block([0.0, 0.0, -3.0], None, 0.1));
    }

    #[test]
    fn touching_a_closed_wall_is_told_once() {
        let mut walls = chamber(warrior_only());
        judge_as(&mut walls[0], 1, None, &sim::quests::Log::default());
        let (mut at, mut seeded) = (HashSet::new(), false);
        let mut go = |walls: &mut Vec<PhaseWall>, z: f32| {
            walls[0].should_block([0.0, 0.0, z], None, 0.1);
            step(walls, &mut at, &mut seeded, [0.0, 0.0, z])
        };
        assert_eq!(go(&mut walls, -5.0), None);
        assert_eq!(go(&mut walls, -1.3), Some(0));
        assert_eq!(go(&mut walls, -1.3), None);
    }

    #[test]
    fn open_walls_can_be_hidden_and_closed_ones_cannot() {
        assert_eq!(wall_effect(true, false), Some(WallEffect::Open));
        assert_eq!(wall_effect(true, true), None);
        assert_eq!(wall_effect(false, false), Some(WallEffect::Closed));
        assert_eq!(wall_effect(false, true), Some(WallEffect::Closed));
    }

    #[test]
    fn a_walls_sides_and_effect_fit_its_turned_volume() {
        let mut shape = gate("chamber", [5.0, 2.0, 1.0], [1.0, 4.0, 6.0]);
        shape.yaw_rad = 0.7;
        let wall = PhaseWall::new("chamber".into(), shape, 0, Some(1.0));
        let sides = wall.sides();
        assert_eq!(sides.len(), 8);
        for t in &sides {
            for p in [t.a, t.b, t.c] {
                let local = wall.shape.to_local([p.x + 5.0, p.y + 2.0, p.z + 1.0]);
                assert!((local[0].abs() - 0.5).abs() < 1e-3);
                assert!((local[2].abs() - 3.0).abs() < 1e-3);
            }
            // Each side faces away from the middle.
            let n = t.normal();
            assert!(n.x * t.a.x + n.z * t.a.z > 0.0);
        }
        // The effect's right edge is an edge of the volume.
        let place = wall.effect_place();
        let edge = place.transform_point(Vec3::new(EFFECT_SIZE_M / 2.0, 0.0, 0.0));
        let local = wall.shape.to_local(edge.to_array());
        assert!(local[0].abs() < 1e-3 && (local[2].abs() - 3.0).abs() < 1e-3);
    }

    /// Judges a wall for a character without missions, who plays `class`.
    fn judge_without_missions(wall: &mut PhaseWall, class: &str, id: u64, tasks: &[[f32; 3]]) {
        let log = sim::quests::Log::default();
        let player = Entrant {
            level: 1,
            class: Some(id),
            log: &log,
            access: None,
        };
        wall.judge(&player, Some(class), tasks);
    }

    /// A room that asks for a class and a mission, with its gate at the origin.
    fn story_room(name: &str) -> PhaseWall {
        let record = PhaseRecord {
            access_quests: vec![77],
            ..warrior_only()
        };
        let volumes = vec![
            inside(name, [0.0, 2.0, 10.0], [16.0, 8.0, 16.0]),
            gate(name, [0.0, 2.0, 0.0], [7.0, 8.0, 0.5]),
        ];
        let walls = build("1", &[], &volumes, &records(vec![(name, record)]), &|_| {
            false
        });
        walls.into_iter().next().expect("one wall")
    }

    #[test]
    fn everyone_can_go_back_to_the_room_where_their_story_starts() {
        let mut wall = story_room("kor_sith_warrior_starting_phase");
        // Without any mission, as after leaving the first conversation early.
        judge_without_missions(&mut wall, "sith_warrior", WARRIOR, &[]);
        assert!(wall.open() && !wall.stops());
        assert_eq!(wall.pass, Some(Pass::OwnStart));
        // Everyone else stays outside.
        judge_without_missions(&mut wall, "sith_sorcerer", WARRIOR + 1, &[]);
        assert_eq!(wall.refusal, Some(Refusal::Class));
        assert!(wall.stops());
        // A later room of the same class still asks for its mission.
        let mut later = story_room("kor_sith_warrior_final_trial");
        judge_without_missions(&mut later, "sith_warrior", WARRIOR, &[]);
        assert_eq!(later.refusal, Some(Refusal::Mission));
    }

    #[test]
    fn a_task_inside_a_phase_opens_it_for_any_class() {
        let mut wall = story_room("kor_sith_warrior_starting_phase");
        let inside_it = [[2.0, 0.0, 12.0]];
        judge_without_missions(&mut wall, "sith_sorcerer", WARRIOR + 1, &inside_it);
        assert_eq!(wall.pass, Some(Pass::Mission));
        assert!(!wall.stops());
        let beside_it = [[40.0, 0.0, 12.0]];
        judge_without_missions(&mut wall, "sith_sorcerer", WARRIOR + 1, &beside_it);
        assert!(wall.stops());
    }

    #[test]
    fn a_closed_gate_does_not_stop_anyone_beside_an_open_one() {
        let closed = || story_room("kor_sith_warrior_final_trial");
        let mut open = story_room("kor_sith_warrior_starting_phase");
        judge_without_missions(&mut open, "sith_warrior", WARRIOR, &[]);
        let mut same = closed();
        judge_without_missions(&mut same, "sith_warrior", WARRIOR, &[]);
        let mut next_door = closed();
        next_door.shape.centre = [12.0, 2.0, 0.0];
        judge_without_missions(&mut next_door, "sith_warrior", WARRIOR, &[]);
        let mut walls = [open, same, next_door];
        share_doorways(&mut walls);
        assert_eq!(walls.each_ref().map(PhaseWall::stops), [false, false, true]);
        // It still leads nowhere, and it says nothing to the player.
        assert!(!walls[1].open());
        assert!(!walls[1].should_block([0.0, 0.0, -3.0], None, 0.1));
        // When the open one closes, both do.
        judge_without_missions(&mut walls[0], "sith_sorcerer", WARRIOR + 1, &[]);
        share_doorways(&mut walls);
        assert!(walls.iter().all(PhaseWall::stops));
    }
}
