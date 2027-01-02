//! The game state the OpenHero program and its plugin crates share: the
//! sim world with the player's controls and camera, the open conversation,
//! the area's NPCs, the player's walk through the area's collision, and the
//! cutscene that holds the actors.
//!
//! These types used to live in the program's `main.rs`. They are here so a
//! plugin crate can read and change them without depending on the program.

use crate::options::Menu;
use crate::{PLAYER, to_bevy};
use bevy::prelude::*;
use input::{Frame, Mapper};
use play::camera::Rig;
use play::queue::Queue;
use play::repeat::Repeater;
use play::rotation::Priority;
use play::targeting::Soft;
use play::{EntityId, Intent};
use sim::World;

/// Where an attack that the player made without a target goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FreeShot {
    /// The place, in Bevy's metres.
    pub point: Vec3,
    /// Whether a wall or the ground is there. Otherwise it is a place in the
    /// air, at the end of the ability's reach.
    pub surface: bool,
}

/// What lies under the crosshair of the action camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crosshair {
    /// The place, in Bevy's metres.
    pub point: Vec3,
    /// The way the camera looks there, one metre long.
    pub way: Vec3,
    /// Whether a wall, the ground or an object is there. Otherwise it is on a
    /// body, or in the air at the end of a shot's reach.
    pub surface: bool,
    /// The body that is there, whoever it is.
    pub body: Option<EntityId>,
}

/// Tracks recent directional key taps (W/A/S/D) for optional ESO-style
/// double-tap Roll Dodge.
#[derive(Debug, Default, Clone, Copy)]
pub struct DoubleTapDodge {
    last_dir: Option<(i8, i8)>,
    last_tap_ms: u64,
}

impl DoubleTapDodge {
    /// Maximum interval between two taps of the same direction, in milliseconds.
    pub const WINDOW_MS: u64 = 250;

    /// Records a directional tap `(dx, dy)` where each component is `-1`, `0`, or `1`.
    /// Returns `Some((dx as f32, dy as f32))` when the same direction is tapped
    /// twice within [`Self::WINDOW_MS`]. A tap of another direction in between
    /// starts over. `now_ms` is real time: the game's own clock slows down
    /// with the ability wheel.
    pub fn tap(&mut self, dir: (i8, i8), now_ms: u64) -> Option<(f32, f32)> {
        if dir == (0, 0) {
            return None;
        }
        if self.last_dir == Some(dir) && now_ms.saturating_sub(self.last_tap_ms) <= Self::WINDOW_MS
        {
            self.last_dir = None;
            self.last_tap_ms = 0;
            return Some((dir.0 as f32, dir.1 as f32));
        }
        self.last_dir = Some(dir);
        self.last_tap_ms = now_ms;
        None
    }

    pub fn reset(&mut self) {
        self.last_dir = None;
        self.last_tap_ms = 0;
    }
}

/// Telegraph cue category rendered by `target_ring` in Action Mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionTelegraphKind {
    YellowSparks,
    RedSparks,
    GroundArea,
    ConeArea,
}

/// Active enemy telegraph tracked for ground ring/wedge fill and spark cues.
#[derive(Debug, Clone, Copy)]
pub struct ActionTelegraph {
    pub by: EntityId,
    pub ability: play::AbilityId,
    pub kind: ActionTelegraphKind,
    pub center: [i32; 3],
    pub radius_cm: i32,
    pub started_ms: u64,
    pub until_ms: u64,
    pub yaw: f32,
}

/// Something in reach that the Interact key can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractTarget {
    /// An NPC, by its index in `Game::npcs`: one who talks or trades, or a
    /// taxi droid.
    Npc(usize),
    /// A dead enemy that can be looted.
    Corpse(EntityId),
    /// A door, chest, terminal or another object, by its index in
    /// `Game::interactables`.
    Object(usize),
}

#[derive(Resource)]
pub struct Game {
    pub world: World,
    pub rotation: Priority,
    pub mapper: Mapper,
    pub rig: Rig,
    pub soft: Soft,
    pub repeat: Repeater,
    /// A press held for the end of the GCD (`play::queue`).
    pub queue: Queue,
    /// The combat style in force.
    pub style: crate::options::CombatStyle,
    /// The tactical style's pause and lined-up actions; unused in the others.
    pub tactical: play::tactical::Tactical,
    pub queued: Vec<Intent>,
    /// Sim-space movement this frame, x right / y forward, length ≤ 1.
    pub movement: (f32, f32),
    pub frame: Frame,
    pub facing: f32,
    /// Whether the Sprint toggle is on. Out of combat it makes the player
    /// run faster (`data/tuning/movement.txt`).
    pub sprinting: bool,
    /// Whether the walk toggle is on. The player runs unless it is.
    pub walking: bool,
    /// The draw/put-away key was pressed (SWTOR's Z), for the player's body.
    pub holster: bool,
    /// The sit key was pressed (SWTOR's X): sit down, or stand up.
    pub sit: bool,
    /// The player left the conversation part way (Escape), rather than
    /// playing it to its end. It does not count as spoken to, and what it
    /// changed is undone ([`Game::close_talk`]).
    pub talk_left: bool,
    /// Nodes the conversation entered in the frame it closed: what they do
    /// to the quest log still happens (a fight's last silent nodes set its
    /// story flag and move the mission on).
    pub talk_tail: Vec<fmt_swtor::cnv::Node>,
    /// The conversation or cutscene in progress: what leaving it brings back,
    /// and what has to be saved once it is over.
    pub scene: Scene,
    /// Escape was pressed with the SWTOR HUD up: it closes a window, clears
    /// the target or opens the game options, in that order.
    pub escape: bool,
    /// Whether autorun is toggled on (NumLock; cancelled by pressing W or S).
    pub autorun: bool,
    /// Persistent focus target (set/cleared via `Action::FocusTarget`).
    pub focus_target: Option<EntityId>,
    /// Vertical focus height smoother (20 samples, 3.0 m snap, 20/10 rates).
    pub camera_height: play::camera::HeightSmoother,
    /// Camera boom collision pull-in / smooth pull-out state.
    pub camera_boom: play::camera::BoomState,
    /// Current mouseover hover cursor action and range state.
    pub hover: Option<play::interact::HoverResult>,
    /// Interactive placeables (doors, terminals, consoles) in the current area.
    pub interactables: Vec<play::interact::Interactable>,
    /// The script each of them runs, by its id. The same record can have
    /// another script at each place, because a spawner can give it one.
    pub object_scripts: std::collections::HashMap<u64, std::sync::Arc<swtor_story::hydra::Script>>,
    /// Active timed placeable interaction channel, if any.
    pub interact_channel: Option<play::interact::InteractChannel>,
    /// The bag item being used over time, if any.
    pub item_cast: Option<play::interact::ItemCast>,
    /// Optional SWTOR-format combat log output file (`OPENHERO_COMBAT_LOG=1`).
    pub combat_log_file: Option<std::fs::File>,
    /// The movement keys held this frame, for the classic camera's
    /// keyboard steering (`play::steer`). They are zero in the action
    /// camera, where the keys move relative to the camera.
    pub steer_keys: play::steer::Keys,
    /// Whether the keyboard steered the player this frame, so the facing
    /// is already set and does not follow the movement.
    pub steered: bool,
    /// How fast the player turned this frame, in radians a second, positive
    /// to the left. A standing turn plays the turn-in-place clip.
    pub turn_rate: f32,
    pub log: Vec<String>,
    /// The demo tour's caption for the part playing, shown under the title.
    pub caption: String,
    /// A conversation being played (`OPENHERO_CNV`), with what the panel
    /// needs: speakers' names, and each node's line.
    pub talk: Option<Talk>,
    /// Practice targets to bring back: (who, when).
    pub respawn: Vec<(EntityId, u64)>,
    /// Side choices waiting for the interface's light or dark side flash
    /// (`true` light), oldest first.
    pub alignment_flash: Vec<bool>,
    /// The player's defeat and its countdown, while it lasts (`sim::defeat`).
    pub defeat: Option<sim::defeat::Defeat>,
    /// The choice the revive window's buttons sent (`cmdRevivePlayer`),
    /// taken on the next sim tick.
    pub revive_choice: Option<sim::defeat::Choice>,
    /// The mission whose holocom call is playing (its index in the
    /// install's missions): played to its end, it does the call's task.
    pub holocall: Option<usize>,
    /// The NPC calling on that holocom (its record name): only it stands in
    /// the call, projected as a hologram on the player's holocom stage.
    pub holocall_caller: Option<String>,
    /// The object (its `plc.` record) whose use opened the conversation
    /// playing: played to its end, the use counts for the missions naming
    /// it, as the scene moves the mission rather than the click.
    pub talk_object: Option<String>,
    /// The object the player used last, if its script has yet to play a
    /// conversation to its end, and the quest log as the use found it.
    pub object_use: Option<(String, sim::quests::Log)>,
    /// Where the way back puts the player: the area's entrance, or the
    /// practice arena's starting place.
    pub return_to: [i32; 3],
    /// The area's medical centers, where a defeated player returns: the
    /// nearest is the way back when the area places any.
    pub med_centers: Vec<[i32; 3]>,
    /// A mouse button is held that turns the camera (left or right, in the
    /// classic camera).
    pub orbit: bool,
    /// The right mouse button is held: the character faces the camera, and
    /// the turn keys strafe.
    pub mouse_steer: bool,
    /// Both mouse buttons are held: the character runs forward, as in SWTOR.
    pub mouse_run: bool,
    /// The camera distance the mouse wheel asked for; the rig eases to it.
    pub zoom_target: f32,
    /// The yaw the player's body is drawn at (sim yaw, as `facing`). In the
    /// classic camera it turns toward the way the body moves, as SWTOR's
    /// does, while `facing` stays the steering direction.
    pub body_yaw: f32,
    /// Signed locomotion bearing offset from `facing` in radians (within
    /// `±95°`). Kept as a signed scalar so strafe reversals sweep smoothly
    /// through `0°` and `body_yaw = (facing + loco_bearing).rem_euclid(TAU)`.
    pub loco_bearing: f32,
    /// NPC anchors read from the area's spawners.
    pub npcs: Vec<Npc>,
    /// What each dressed practice foe is called on the target frame, from
    /// the record its look comes from.
    pub foe_names: std::collections::HashMap<EntityId, String>,
    /// The record of each companion in the world, such as `npc.companion.t7`.
    pub companion_records: std::collections::HashMap<EntityId, String>,
    /// Full-screen interface overlays a cutscene turned on or off this
    /// frame (`Fade to Overlay` / `Fade from Overlay`), for the HUD.
    pub overlay_requests: Vec<OverlayRequest>,
    /// The overlays a conversation that just began can fade to, for the
    /// HUD's overlay window to load before the first one is asked for
    /// (`initializeOverlayWindow`); taken once by the HUD.
    pub overlay_preload: Vec<swtor_story::overlays::OverlayScreen>,
    /// The record each practice foe fights and dresses as, by unit.
    pub foe_records: std::collections::HashMap<EntityId, String>,
    /// Whether each foe placed from an area spawner comes back after it is
    /// defeated (a world mob encounter's) or stays gone (a dynamic event's).
    pub foe_respawns: std::collections::HashMap<EntityId, bool>,
    /// When each foe that is down died (sim milliseconds), for its corpse.
    pub foe_died_at: std::collections::HashMap<EntityId, u64>,
    /// The corpses that hold loot for the player (`None`), or held it until
    /// it was all taken at a time (`Some(ms)`): one with loot stays, an
    /// emptied one fades away (`openhero::loot`).
    pub corpse_loot: std::collections::HashMap<EntityId, Option<u64>>,
    /// A corpse in reach the player right-clicked to loot, for the loot
    /// window to open on.
    pub loot_request: Option<EntityId>,
    /// What the Interact key would use now. Set once a frame, so the key and
    /// the marker over the target always agree.
    pub interact_target: Option<InteractTarget>,
    /// The Interact key was pressed with nothing in reach: the holocom
    /// answers a waiting call, if there is one.
    pub answer_call: bool,
    /// The character's level in an area or story: their health, ability
    /// damage and weapon follow it. Experience raises it.
    pub player_level: u8,
    /// Experience towards the next level, and what that level takes (0 at
    /// the cap, or before the tables are read).
    pub player_xp: u32,
    pub player_xp_needed: u32,
    /// Experience that doubles what kills give, until it runs out.
    pub player_rested_xp: u32,
    /// In a rest area, where more of it builds up.
    pub player_is_resting: bool,
    /// The saved character's rested experience has been read, with what the
    /// time away added: only then is it written back.
    pub player_rested_ready: bool,
    /// The saved character whose level and experience these are, once read
    /// from their file: only then are they written back to it.
    pub progress_toon: Option<u32>,
    /// An object the player has used to the end this frame (an
    /// interactable's id), for its missions to see.
    pub used_object: Option<u64>,
    /// The objects the player destroyed in this area, and where they stood
    /// (metres): out of use and out of the scene.
    pub destroyed_objects: std::collections::HashSet<u64>,
    pub destroyed_spots: Vec<[f32; 3]>,
    /// The level the player's combat numbers were last set for: the practice
    /// arena's own level there, 0 before the first arming. Level sync can
    /// hold it under `player_level`, and a flashpoint can raise it over.
    pub stats_level: u8,
    /// The character's own level when the kit was last set, which decides
    /// the abilities they have.
    pub kit_level: u8,
    /// The highest level a character fights at in this area; `None` where
    /// the area sets no limit.
    pub area_level_cap: Option<u8>,
    /// The level a lower character is raised to in this area; `None` where
    /// nobody is raised.
    pub area_level_floor: Option<u8>,
    /// The spawner (`spn.…`) and encounter (`enc.…`) records each foe placed
    /// from an area spawner comes from, which missions' steps show or hide.
    pub foe_spawners: std::collections::HashMap<EntityId, (String, Option<String>)>,
    /// Each placed NPC's attitude to the player's side, by its spawner
    /// (`spn.…`): (hostile, aggressive), for its nameplate's colour.
    pub npc_attitudes: std::collections::HashMap<String, (bool, bool)>,
    /// Foes a mission step hides, parked out of the fight (not targeted,
    /// not fighting, not counted) until a step shows them again.
    pub phased_units: Vec<sim::Unit>,
    /// The level each foe fights at, from its own record.
    pub foe_levels: std::collections::HashMap<EntityId, u8>,
    /// Each foe's toughness from its own record (`cbtToughness_*`), for the
    /// target frame's rank border.
    pub foe_toughness: std::collections::HashMap<EntityId, i64>,
    /// The player's ability bar, slot by slot. The stand-in abilities fill
    /// it until the install's class loadout is read.
    pub bar: Vec<play::AbilityId>,
    /// The bar as the player last laid it out in this loadout, kept when the
    /// kit is built again (`play::bar::arrange`). Empty for the kit's own order.
    pub bar_layout: Vec<play::AbilityId>,
    /// This frame's main-bar key changes, as (slot counted from 1, held
    /// down). The SWTOR HUD plays its press and release from them.
    pub bar_keys: Vec<(u8, bool)>,
    /// Whether the cursor is over a visible part of the SWTOR HUD, or a
    /// mouse button that went down there is still held. While it is, mouse
    /// clicks belong to the HUD and not to the world.
    pub hud_pointer: bool,
    /// Main-bar slots the player clicked on the SWTOR HUD since the last
    /// frame, counted from 0.
    pub hud_clicks: Vec<u8>,
    /// Buffs the player right-clicked off on the SWTOR HUD since the last
    /// frame, by the effect number the tray was given (`cmdRemoveEffect`).
    pub hud_cancel_effects: Vec<u32>,
    /// The ability the attack button uses.
    pub basic: play::AbilityId,
    /// Every ability the player's kit holds, on the bar or not.
    pub known: Vec<play::AbilityId>,
    /// The ground-targeted ability waiting for a click, if any.
    pub ground_aim: Option<play::AbilityId>,
    /// Where its reticle sits, in Bevy world metres.
    pub ground_point: Option<[f32; 3]>,
    /// The last ground ability pressed and when, for double-tap smart cast.
    pub ground_last_press: Option<(play::AbilityId, u64)>,
    /// The record whose weapons the player's body carries: a Jedi Knight's
    /// lightsaber or a trooper's blaster rifle, by the chosen loadout. `None`
    /// keeps the weapons of the record the player wears.
    pub player_weapons: Option<String>,
    /// The Interact action was pressed this frame.
    pub interact: bool,
    /// The NPC or interactable the player clicked, by its place in `npcs`.
    /// Interact talks to it, when it is in reach, before the nearest one.
    pub picked_npc: Option<usize>,
    /// The options screen (`crate::options`).
    pub menu: Menu,
    /// True when the SWTOR Flash HUD is running and owns the Escape menu.
    pub flash_hud: bool,
    /// Whether SWTOR's `PreferencesWindow` is currently open.
    pub flash_prefs_open: bool,
    /// Whether any other window of the Flash HUD is open: the Escape menu,
    /// the character sheet, the inventory, the map and the like. The HUD
    /// sets it each frame. An open window frees the mouse.
    pub flash_window_open: bool,
    /// The player hid the HUD with its key. Ask [`Game::hud_out_of_sight`]
    /// whether it is hidden now.
    pub hud_hidden: bool,
    /// The character creator is open ([`creator::CreatorScreen`]): its own
    /// system takes the keys, and the player stands still.
    pub creating: bool,
    /// Action Mode Light/Heavy Attack state machine (`play::attack`).
    pub attack_charge: play::attack::AttackCharge,
    /// Action Mode Dual 5+1 Action Bars (`play::bar`).
    pub action_bars: play::bar::ActionBars,
    /// Classified ability metadata for Dual 5+1 starter templates and umbrella slots.
    pub action_bar_pool: Vec<play::bar::AbilityMeta>,
    /// Smoothed vertical FOV kick for Action Sprint (+4°) and Roll Dodge (+5°).
    pub action_fov_kick: play::camera::FovKick,
    /// The zoom while a ranged character aims in the action camera.
    pub aim_zoom: play::camera::AimZoom,
    /// How the held weapon feels to aim. It follows the basic attack.
    pub weapon_feel: play::weapon_feel::WeaponFeel,
    /// How far recent shots have opened the crosshair. It is only for show.
    pub reticle_bloom: f32,
    /// The cover spot under the crosshair, by its index in the world's list.
    pub cover_mark: Option<usize>,
    /// The ring of hotbar abilities and items shown while its key is held.
    pub ability_wheel: play::wheel::Wheel,
    /// What stands in each place of that ring.
    pub wheel_places: crate::wheel_places::WheelPlaces,
    /// Damped micro-camera shake amplitude in degrees (1.5° kick on Perfect Block, Bash interrupt, Full Heavy on Off-Balance).
    pub action_camera_shake: f32,
    /// Phase accumulator for the damped camera kick oscillation.
    pub action_camera_shake_phase: f32,
    /// Remaining 35 ms animation hitstop timer in seconds.
    pub action_hitstop_secs: f32,
    /// Light-attack reticle expand pulse (0.0..=1.0, decays quickly).
    pub action_reticle_pulse: f32,
    /// Smooth soft-aim target yaw on ability cast (turns character without jerking camera).
    pub action_soft_aim_yaw: Option<f32>,
    /// Where the player's current attack goes when it has no target: the
    /// place under the crosshair, up to the ability's reach. It is `None`
    /// when the latest attack has a target.
    pub free_shot: Option<FreeShot>,
    /// What lies under the crosshair in this frame. It is `None` outside the
    /// Action combat style and in the classic camera. The player's weapon and
    /// the pictures of their shots follow it, whoever the attack strikes.
    pub crosshair: Option<Crosshair>,
    /// The player's latest attack and the unit it struck, if the attack went
    /// along the crosshair. That unit may be another than the player's target.
    pub struck_along: Option<(play::AbilityId, EntityId)>,
    /// Whether the player's weapon is currently drawn (for OOC free-orbit).
    pub action_weapon_drawn: bool,
    /// Optional double-tap W/A/S/D Roll Dodge detector.
    pub action_double_tap: DoubleTapDodge,
    /// Held ground-ability slot `(slot_idx, ability)` for `QuickCastGround::Automatic` press-and-release.
    pub action_ground_held: Option<(u8, play::AbilityId)>,
    /// Active enemy telegraphs for rising ground/cone fill rings and yellow/red cues.
    pub action_telegraphs: Vec<ActionTelegraph>,
    /// Sim timestamp until which an enemy is suspicious of the stealthed player (half-open eye).
    pub action_suspicious_until: u64,
}

/// Lets the picture show everyone between two steps of the sim
/// ([`Walk::seen_feet`]).
pub fn draw_between_steps(app: &mut App) {
    app.add_systems(FixedFirst, remember_places).add_systems(
        RunFixedMainLoop,
        share_of_step.in_set(RunFixedMainLoopSystems::AfterFixedMainLoop),
    );
}

/// Runs before each step of the sim ([`Walk::remember`]).
fn remember_places(walk: Option<ResMut<Walk>>) {
    if let Some(mut walk) = walk {
        walk.bypass_change_detection().remember();
    }
}

/// Runs in each frame after the sim's steps and sets [`Walk::share`].
fn share_of_step(walk: Option<ResMut<Walk>>, steps: Res<Time<Fixed>>) {
    if let Some(mut walk) = walk {
        walk.bypass_change_detection().share = steps.overstep_fraction();
    }
}

/// The area's collision, and the player's capsule in it. With no geometry
/// (the practice arena, or an area that did not load) the sim's own place is
/// where the player walks.
#[derive(Resource, Default)]
pub struct Walk {
    pub collision: std::sync::Arc<crate::collision::Collision>,
    pub body: crate::collision::Body,
    pub motion: crate::collision::Motion,
    /// Each hostile unit placed in the area walks on its own capsule, the
    /// same way the player does.
    pub foes: std::collections::HashMap<EntityId, FoeWalk>,
    /// Where the player's feet were before the last step of the sim.
    pub before: Option<Vec3>,
    /// How long the platforms had run before the last step, in seconds.
    pub platforms_before: Option<f64>,
    /// How far this frame is on its way from the step before the last one to
    /// the last one. 0 is at the one before, and 1 at the last one.
    pub share: f32,
}

/// Who moves further than this in one step of the sim was put there, so the
/// picture shows nothing in between. It is 80 m/s.
const PUT_THERE_M: f32 = 2.0;

/// One hostile unit's capsule, and whether it moved on the last tick.
#[derive(Clone)]
pub struct FoeWalk {
    pub motion: crate::collision::Motion,
    pub moving: bool,
    pub walking: bool,
    pub facing_yaw: Option<f32>,
    /// Whether this foe participates in walk interpolation and avoidance.
    pub active: bool,
    /// Where its feet were before the last step of the sim.
    pub before: Option<Vec3>,
}

impl Default for FoeWalk {
    fn default() -> Self {
        Self {
            motion: crate::collision::Motion::default(),
            moving: false,
            walking: false,
            facing_yaw: None,
            active: true,
            before: None,
        }
    }
}

impl Walk {
    /// The player's feet this frame: the capsule's, or the sim's where there
    /// is nothing to stand on.
    pub fn feet(&self, world: &World) -> Option<Vec3> {
        if self.collision.is_empty() {
            world.unit(PLAYER).map(|u| to_bevy(u.position))
        } else {
            Some(area_to_bevy(self.motion.feet))
        }
    }

    /// Remembers where everyone stands, before the sim moves them. This runs
    /// before every step, also before one that moves nobody.
    pub fn remember(&mut self) {
        self.before = Some(area_to_bevy(self.motion.feet));
        self.platforms_before = Some(self.collision.platform_secs());
        for foe in self.foes.values_mut() {
            foe.before = Some(area_to_bevy(foe.motion.feet));
        }
    }

    fn on_the_way(&self, before: Option<Vec3>, now: Vec3) -> Vec3 {
        let moved = before.filter(|b| b.distance_squared(now) < PUT_THERE_M * PUT_THERE_M);
        moved.map_or(now, |before| before.lerp(now, self.share))
    }

    /// The player's feet in the picture. The sim moves everyone in 40 steps a
    /// second, and the ability wheel can slow that to 10. A frame seldom comes
    /// exactly at a step, so it shows everyone on the way from the step before
    /// to the last one. Without that they would jump from step to step.
    pub fn seen_feet(&self, world: &World) -> Option<Vec3> {
        let feet = self.feet(world)?;
        if self.collision.is_empty() {
            return Some(feet);
        }
        Some(self.on_the_way(self.before, feet))
    }

    /// The feet of a unit that walks on its own capsule in the picture, as
    /// [`Self::seen_feet`] has the player's.
    pub fn seen_foe(&self, id: EntityId) -> Option<Vec3> {
        let foe = self.foes.get(&id)?;
        Some(self.on_the_way(foe.before, area_to_bevy(foe.motion.feet)))
    }

    /// How long the platforms have run in the picture, in seconds.
    pub fn seen_platform_secs(&self) -> f64 {
        let now = self.collision.platform_secs();
        let before = self
            .platforms_before
            .filter(|b| (0.0..1.0).contains(&(now - b)));
        before.map_or(now, |b| b + (now - b) * f64::from(self.share))
    }

    /// One tick of walking: the step the sim took, made real by the area.
    pub fn step(&mut self, delta: Vec3, dt: f32) {
        self.step_with_cast_state(delta, dt, false);
    }

    /// One tick of walking with casting/channeling awareness for ground snapping.
    pub fn step_with_cast_state(&mut self, delta: Vec3, dt: f32, casting_or_channeling: bool) {
        let Walk {
            collision,
            body,
            motion,
            ..
        } = self;
        collision.step_with_cast_state(
            body,
            motion,
            bevy_to_area(delta),
            dt,
            casting_or_channeling,
        );
    }

    /// Moves the area's lifts and platforms on by `dt` seconds, with every
    /// capsule that stands on one. Populates `carried` with the units, other
    /// than the player, that were carried, and returns whether the player was.
    pub fn advance_platforms(&mut self, dt: f32, carried: &mut Vec<EntityId>) -> bool {
        carried.clear();
        if !self.collision.has_platforms() {
            return false;
        }
        let was: f64 = self.collision.platform_secs();
        let now: f64 = was + f64::from(dt.max(0.0));
        let collision = &self.collision;
        let carry = |motion: &mut crate::collision::Motion| -> bool {
            let Some(platform) = collision.platform_under(motion) else {
                return false;
            };
            let to = collision.ride_platform(platform, motion.feet, was, now);
            let moved = to != motion.feet;
            motion.feet = to;
            moved
        };
        let player: bool = carry(&mut self.motion);
        for (id, foe) in self.foes.iter_mut() {
            if carry(&mut foe.motion) {
                carried.push(*id);
            }
        }
        self.collision.set_platform_secs(now);
        player
    }

    pub fn jump(&mut self) {
        if self.motion.grounded {
            // A jump off a moving platform keeps the platform's speed.
            let platform = self.collision.platform_velocity(&self.motion);
            self.motion.velocity_xz[0] += platform.x;
            self.motion.velocity_xz[1] += platform.z;
            self.motion.velocity_y = self.body.jump + platform.y;
            self.motion.grounded = false;
        }
    }
}

/// The area's axes are Bevy's own (metres, x right, y up, -z forward); the
/// collision crate keeps them as its own vectors.
pub fn area_to_bevy(p: fmt_swtor::math::V3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

pub fn bevy_to_area(v: Vec3) -> fmt_swtor::math::V3 {
    fmt_swtor::math::V3::new(v.x, v.y, v.z)
}

/// The area chosen at start-up, after its `area.dat` and arrival path have
/// both been read. Without it the viewer keeps the practice arena.
#[derive(Resource)]
pub struct AreaPlay {
    pub id: String,
    pub area: fmt_swtor::area::Area,
}

/// An NPC anchor from the area data. Its place is in sim centimetres and
/// `conversation` is the spec its spawner's data links to, when it has one.
#[derive(Clone)]
pub struct Npc {
    pub name: String,
    /// The spawner record the room names (`spn.…`), which missions' "speak
    /// to" tasks name.
    pub record: String,
    pub position: [i32; 3],
    pub conversation: Option<String>,
    /// The name its nameplate shows ("Derrin Weller"), from the NPC record's
    /// string; `None` for a placeable or when the install names none.
    pub screen_name: Option<String>,
    /// Hidden by the player's missions (a step's phasing): not shown, not
    /// to be talked to or marked.
    pub phased_out: bool,
    /// Vendor package names from `npcVendorPackages` (`pkg.vendor.*`).
    pub vendor_packages: Vec<String>,
    /// Whether this NPC repairs equipment (`npcVendorRepair`).
    pub vendor_repair: bool,
    /// The placed encounter this NPC belongs to, by its instance in the area's
    /// files. The members of one placed group share it.
    pub encounter: Option<u64>,
    /// Where the NPC's body is while that is not at `position`: it walks a
    /// route, or a script sent it somewhere.
    pub stands: Option<[i32; 3]>,
}

impl Npc {
    /// Where the NPC is now, in sim centimetres. `position` stays the place
    /// the area data gives it, which tells the copies of one record apart.
    pub fn stands_at(&self) -> [i32; 3] {
        self.stands.unwrap_or(self.position)
    }
}

/// Live cutscene state for the open conversation: actor snapshots restored
/// when the conversation closes, the player's current stage pose, and the
/// resolved primary NPC entity.
#[derive(Resource, Default)]
pub struct CutsceneState {
    pub active: bool,
    pub conversation: String,
    /// The scene's director is still being read: who says a line is not
    /// known yet.
    pub loading: bool,
    /// Clips and effects that the scene will play soon are still being read.
    pub reading: bool,
    pub primary_npc: Option<Entity>,
    pub player_pose: Option<swtor_story::cutscene::ActorPose>,
    pub saved_player: Option<([i32; 3], f32)>,
    pub saved_npcs: std::collections::HashMap<Entity, (Transform, Visibility)>,
    /// Actors the scene itself hid (`Hide Actor`). Any other actor the scene
    /// places is shown, even one the player's missions keep out of the area
    /// (the Smuggler intro's Corso Riggs): a conversation brings its own cast.
    pub scene_hidden: std::collections::HashSet<Entity>,
    /// Director events for cast members not dressed yet (a conversation's
    /// own cast is dressed as it opens), with the scene time each came at:
    /// applied once they are, a clip started as far in as it would be by then.
    pub waiting: Vec<(swtor_story::cutscene::CutsceneEvent, f32)>,
    /// Seconds of cutscene time: the timeline's own clock, which a long
    /// frame does not run ahead of.
    pub clock: f32,
    /// Effects a scene started, by actor and effect name, so its
    /// `Stop Character VFX` or its end removes them.
    pub effects: Vec<(String, Entity)>,
    /// Camera shakes a scene asked for this frame: magnitude and seconds (a
    /// magnitude of 0 stops the custom shake).
    pub shakes: Vec<(f32, f32)>,
    /// Temporary cast actors spawned for cutscene-only / holocall speakers
    /// (such as Bengel Morr) that are not placed in the area; despawned when
    /// the conversation ends.
    pub spawned_cast: Vec<(String, Entity)>,
    /// The scene's character lighting as its actions set it (`Set CSS
    /// Enabled`, `Adjust Auto Lighting`, `Enable Auto Lighting`), applied by
    /// the lighting each frame while the scene lasts.
    pub lighting: SceneLighting,
    /// `Set Global Cloth Simulation OFF`: cloth holds still for the scene.
    pub cloth_off: bool,
    /// Placeable animation states the scene set, by actor (`Destroyed`,
    /// `Intact_Open_Empty`), newest last.
    pub placeable_states: Vec<(String, String)>,
    /// Placeable groups the scene hid (`Set Dyn Group Invisible`).
    pub hidden_dyn_groups: Vec<String>,
    /// Characters whose movement foley the scene turned off.
    pub foley_off: Vec<String>,
}

impl CutsceneState {
    /// Whether the scene of the open conversation `name` has been set up, so
    /// each line's speaker can be told.
    pub fn knows_speakers(&self, name: &str) -> bool {
        self.active && self.conversation == name && !self.loading
    }
}

/// A scene's own character lighting on top of the cutscene default.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SceneLighting {
    /// `Set CSS Enabled true`: the scene's key and ambient override is on.
    pub css: bool,
    /// Key light direction (horizontal, vertical degrees, camera-relative).
    pub key_direction: Option<[f32; 2]>,
    pub key_color: Option<[f32; 3]>,
    pub ambient_direction: Option<[f32; 2]>,
    pub ambient_color: Option<[f32; 3]>,
    /// `EnvironmentSchemeLightIntensity`: how much of the room's light stays.
    pub environment_intensity: Option<f32>,
    /// `Enable Auto Lighting false`: the camera-relative auto light is off.
    pub auto_off: bool,
    /// `Adjust Auto Lighting`: the auto light's direction (degrees) and strength.
    pub auto_adjust: Option<([f32; 2], f32)>,
}

/// What the voice player knows about the line being played.
#[derive(Debug, Clone, Copy, Default)]
pub struct VoiceState {
    /// The node whose line was last prepared.
    pub node: Option<i64>,
    /// Whether its audio is still playing.
    pub playing: bool,
    /// The node whose audio has finished since the last check.
    pub finished: Option<i64>,
}

/// The conversation or cutscene in progress.
#[derive(Debug, Default)]
pub struct Scene {
    /// The number the scene began with ([`next_cause`]). What was asked for
    /// since has a higher one.
    id: u64,
    /// What leaving the scene brings back. `None` when no scene is open.
    start: Option<Box<SceneStart>>,
    /// The scene that was left last. What it asked for is still to be dropped
    /// wherever it waits.
    cancelled: Option<CancelledScene>,
    /// A story's opening scene waits for its cast, so nothing is saved yet.
    pub intro_waits: bool,
    /// The quest log was to be saved while saving was held.
    pub quests_unsaved: bool,
}

impl Scene {
    /// The number of the scene that is open.
    pub fn open(&self) -> Option<u64> {
        self.start.as_ref().map(|_| self.id)
    }

    /// The scene the player left last.
    pub fn cancelled(&self) -> Option<CancelledScene> {
        self.cancelled
    }
}

/// How the character stood just before a scene.
#[derive(Debug)]
struct SceneStart {
    /// The missions with their variables, the alignment, and the companions
    /// with their influence.
    quests: sim::quests::Log,
    /// How many alignment gains the HUD had yet to show.
    alignment_flash: usize,
}

/// A scene the player left part way, by the numbers of what it asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CancelledScene {
    /// The number the scene began with. No two scenes share one.
    pub from: u64,
    until: u64,
}

impl CancelledScene {
    /// Whether the scene asked for what has the number `cause`.
    pub fn asked_for(&self, cause: u64) -> bool {
        (self.from..self.until).contains(&cause)
    }
}

static CAUSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

thread_local! {
    static CAUSE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// A new number, higher than every one before it.
pub fn next_cause() -> u64 {
    CAUSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The number for something that is asked for now and done later, such as a
/// script to run or an item to give. It tells whether a scene asked for it. A
/// script passes its own number on to all it asks for ([`caused_by`]).
pub fn cause() -> u64 {
    CAUSE.get().unwrap_or_else(next_cause)
}

/// Gives everything this thread asks for the number `cause`, until the answer
/// is dropped.
#[must_use]
pub fn caused_by(cause: u64) -> CausedBy {
    CausedBy(CAUSE.replace(Some(cause)))
}

/// Puts the number from before [`caused_by`] back when it is dropped.
pub struct CausedBy(Option<u64>);

impl Drop for CausedBy {
    fn drop(&mut self) {
        CAUSE.set(self.0);
    }
}

pub struct Talk {
    pub walk: crate::talk::Walk,
    /// The reply the wheel has focused.
    pub selected: usize,
    /// The node whose reply `selected` the gamepad has lit ([`Talk::lit`]).
    pub lit_at: Option<i64>,
    /// The conversation's name, and the file with its voices if the install
    /// has it.
    pub name: String,
    pub bank: Option<String>,
    /// The node last voiced, so each is spoken once.
    pub voiced: Option<i64>,
    /// What the voice player knows about the current line, so a line with no
    /// timeline can move the conversation on when its audio ends.
    pub voice: VoiceState,
    /// Seconds the current line has waited with no audio to play.
    pub unvoiced: f32,
    /// Set when the player skips ahead to the dialogue wheel on a choice node
    /// so the current voice line and lip sync stop immediately.
    pub stop_voice: bool,
    pub speakers: std::collections::HashMap<u64, String>,
    /// Full GOM names of speakers, used to match cast entries to area NPCs.
    pub speaker_fqns: std::collections::HashMap<u64, String>,
    /// Per node: its spoken line text (shown only with `OPENHERO_CNV_TEXT=1`;
    /// otherwise a stand-in with the line's number and length).
    pub lines: std::collections::HashMap<i64, String>,
    /// Per node: the short dialogue wheel paraphrase from the string table,
    /// when one is present.
    pub wheel_lines: std::collections::HashMap<i64, String>,
    /// Player replies spoken with a shared generic line (`cnvGenericNodeNumber`):
    /// the node of `cnv.misc.generic_lines` this class and gender say for
    /// each, whose text is the reply's subtitle and whose sound is in
    /// [`Talk::generic_bank`].
    pub generic: std::collections::HashMap<i64, i64>,
    /// The file with the class and gender's generic lines, when a reply uses
    /// it.
    pub generic_bank: Option<String>,
    /// The player's class tag (`jedi_knight`, `sith_warrior`, ...), used to
    /// filter class-specific conversation branches and voice lines.
    pub class: String,
    /// Whether the player body uses female voice and FaceFX lines.
    pub female: bool,
    /// The timed cutscene director driving stages, cameras, gestures, and fades.
    pub director: Option<swtor_story::cutscene::Director>,
    /// Fallback camera from the older single-stage path when no director shot exists.
    pub film: Option<crate::talk::Camera>,
    /// The fallback shot playing and the second it started.
    pub shot: Option<(crate::talk::Shot, f32)>,
    /// The node whose fallback camera instructions were last applied.
    pub framed: Option<i64>,
    /// The spawner the player talked to, whose body speaks its lines.
    pub npc: Option<String>,
    /// World position (in sim centimetres) of the spawner the player talked to,
    /// used to disambiguate multi-slot encounters whose members share `npc`.
    pub npc_position: Option<[i32; 3]>,
    /// The node whose face was last started, so each line starts once.
    pub faced: Option<i64>,
    /// It opened behind the loading screen, and its scene stands still at its
    /// first moment until the screen goes. Nobody would see or hear what the
    /// scene plays before that. Only the system that takes the screen away
    /// changes this.
    pub held: bool,
}

impl Game {
    /// Whether the ability wheel is on the screen, also in its edit mode.
    pub fn wheel_is_up(&self) -> bool {
        self.ability_wheel.open || self.wheel_places.editing
    }

    /// Whether the HUD is hidden now. A window, a menu, a text field, a
    /// conversation or the character creator brings the HUD back while it is
    /// open.
    pub fn hud_out_of_sight(&self) -> bool {
        self.hud_hidden
            && !self.menu.open
            && !self.flash_prefs_open
            && !self.flash_window_open
            && !self.creating
            && self.talk.is_none()
            && self.scene.open().is_none()
    }

    /// The level a character of `level` fights at in this area.
    pub fn synced_level(&self, level: u8) -> u8 {
        let raised = level.max(self.area_level_floor.unwrap_or(0));
        self.area_level_cap
            .map_or(raised, |cap| raised.min(cap))
            .max(1)
    }

    /// The level the player fights at in this area: their own, the area's
    /// limit when they are over it, or the level a flashpoint raises them to.
    /// Experience, loot, ability unlocks and missions keep to `player_level`.
    pub fn combat_level(&self) -> u8 {
        self.synced_level(self.player_level)
    }

    /// Notes how the character stands, because a conversation or cutscene is
    /// about to open. It is called before anything the scene brings with it is
    /// recorded, such as the greeting. Calling it again before the scene is
    /// over changes nothing, so scenes that follow each other without a break
    /// are left together.
    pub fn begin_scene(&mut self) {
        if self.scene.start.is_some() {
            return;
        }
        self.scene.id = next_cause();
        self.scene.start = Some(Box::new(SceneStart {
            quests: self.world.quests.clone(),
            alignment_flash: self.alignment_flash.len(),
        }));
    }

    /// Whether the character's progress must not be written to disk now. It
    /// waits while a scene plays, and while a story's opening scene waits for
    /// its cast. A character file that names an area would keep the opening
    /// scene from ever playing again.
    pub fn saves_held(&self) -> bool {
        self.talk.is_some()
            || self.talk_left
            || self.scene.start.is_some()
            || self.scene.intro_waits
    }

    /// Ends the scene once everything it leads to has been done. What it
    /// changed stays. Answers whether the quest log has to be saved now.
    pub fn finish_scene(&mut self) -> bool {
        self.scene.start = None;
        !self.saves_held() && std::mem::take(&mut self.scene.quests_unsaved)
    }

    /// Closes the conversation. `left` means that the player left it part way
    /// (Escape). Everything the scene changed is undone then, as if it had
    /// never opened. Otherwise it was played to its end. Nodes it entered and
    /// the story has not read yet go to [`Game::talk_tail`], so their quest
    /// actions still apply.
    pub fn close_talk(&mut self, left: bool) {
        if left {
            self.talk = None;
            self.talk_tail.clear();
            self.holocall = None;
            self.holocall_caller = None;
            self.talk_object = None;
            self.object_use = None;
            if let Some(start) = self.scene.start.take() {
                self.world.quests = start.quests;
                self.alignment_flash.truncate(start.alignment_flash);
                self.scene.cancelled = Some(CancelledScene {
                    from: self.scene.id,
                    until: next_cause(),
                });
            }
        } else if let Some(mut t) = self.talk.take() {
            let entered = std::mem::take(&mut t.walk.entered);
            self.talk_tail.extend(
                entered
                    .iter()
                    .filter_map(|id| t.walk.conversation.node(*id).cloned()),
            );
        }
        self.talk_left = left;
    }

    /// Cuts an open conversation short because the area is about to be built
    /// again. It does not count as spoken to, and what it had yet to do is
    /// dropped. What it has done stays, because the caller has already changed
    /// the quest log since. A caller that wants it undone closes the
    /// conversation as left first.
    pub fn cut_talk(&mut self) {
        if self.talk.take().is_some() {
            self.talk_tail.clear();
            self.scene.start = None;
            self.talk_left = true;
        }
    }

    /// Drops the scene, because the character is no longer played. What was
    /// waiting to be saved is dropped too, so the files stay as they were
    /// before the scene.
    pub fn forget_scene(&mut self) {
        if self.talk.is_some() || self.scene.start.is_some() {
            self.close_talk(true);
        }
        self.scene.intro_waits = false;
        self.scene.quests_unsaved = false;
    }
}

impl Talk {
    /// The conversation or shared bank whose files voice `node`, and the
    /// line's number there: a generic player line, a shared alien line, or
    /// the conversation's own.
    pub fn voice_source(&self, node: i64) -> (String, i64) {
        if let Some(&said) = self.generic.get(&node) {
            return (fmt_swtor::cnv::GENERIC_LINES.to_string(), said);
        }
        self.walk
            .conversation
            .resolve(node)
            .and_then(|n| n.shared_voice())
            .map_or_else(
                || (self.name.clone(), node),
                |(bank, sound)| (bank.to_string(), sound),
            )
    }

    /// The reply the gamepad has lit. A takes this one, and none before one is
    /// lit, so that skipping through the lines does not give an answer.
    pub fn lit(&self) -> Option<usize> {
        let here = self.walk.node()?.id;
        (self.lit_at == Some(here)).then_some(self.selected)
    }

    /// Lights a reply of the node that is up.
    pub fn light(&mut self, reply: usize) {
        self.selected = reply;
        self.lit_at = self.walk.node().map(|n| n.id);
    }

    /// Lights the next reply, or the one before for a negative `step`. The
    /// first time that is the first one, or the last.
    pub fn light_next(&mut self, step: isize) {
        let count = self.walk.options_for(&self.class, self.female).len() as isize;
        if count == 0 || step == 0 {
            return;
        }
        let next = match self.lit() {
            Some(now) => now as isize + step,
            None if step > 0 => 0,
            None => -1,
        };
        self.light(next.rem_euclid(count) as usize);
    }

    /// Whether the dialogue wheel should be shown right now: on choice nodes,
    /// SWTOR waits until the NPC's line reaches its final ~0.85 s (or the
    /// player taps Space to skip ahead to the wheel).
    pub fn wheel_visible(&self) -> bool {
        self.walk.is_choice_for(&self.class, self.female)
            && self.director.as_ref().is_none_or(|d| d.wheel_ready())
    }

    /// Current fullscreen fade-to-black opacity, from 0.0 to 1.0.
    pub fn fade_alpha(&self) -> f32 {
        self.director.as_ref().map_or(0.0, |d| d.fade.alpha)
    }
}

/// One opened game install shared across startup, area loading, audio, and UI.
#[derive(Resource, Clone)]
pub struct SharedInstall(pub std::sync::Arc<tor_vfs::Install>);

/// One built prototype/bucket catalog shared between `arm`, `show_area`, and
/// conversation loading so the install is only scanned once per run.
#[derive(Resource, Clone)]
pub struct SharedCatalog(pub std::sync::Arc<swtor_world::catalog::PrototypeCatalog>);

/// An area's install and the materials decoded for it so far, for the props
/// that come into view after it is assembled.
#[derive(Resource)]
pub struct AreaMaterials {
    pub install: std::sync::Arc<tor_vfs::Install>,
    pub library: crate::materials::Library,
    /// What the log line last said, so it is only rewritten when the library
    /// has decoded something new.
    pub reported: usize,
    /// Whether the occlusion pass over the props' own boxes runs: only
    /// `OPENHERO_OCCLUSION=boxes` turns it on.
    pub enabled: bool,
    /// Maximum draw distance in metres for placed props (0 disables).
    pub draw_distance: f32,
    /// Maximum number of placed props kept visible in one frame (0 disables).
    pub prop_budget: usize,
    /// Maximum deferred prop materials decoded per frame (0 disables).
    pub decode_budget: usize,
    /// What the pass last made of the frame — hidden, in view, off frame —
    /// so its log line is only rewritten when the count changes.
    pub counts: (usize, usize, usize),
    /// What the pass and the first-sight decoding have cost so far.
    pub cost: crate::PassCost,
    /// When the log line was last written: a figure that changes every
    /// frame is no easier to read than none, so it is rewritten twice a
    /// second besides when something changes.
    pub last_report: std::time::Instant,
    /// Prop materials whose textures and Bevy [`Image`] mip chains are being
    /// decoded on a worker (`materials::decode_named_maps_with_images`), by
    /// name: the props wait, grey, instead of the frame decoding them.
    pub decoding:
        std::collections::HashMap<String, bevy::tasks::Task<crate::materials::DecodedPropMaterial>>,
    /// Prop materials that a worker has decoded for the library.
    pub decoded: std::collections::HashSet<String>,
}

/// Placed cutscene `.stg` instances read from the active area's rooms.
#[derive(Resource, Default)]
pub struct AreaStages(pub Vec<swtor_story::cutscene::PlacedStage>);

/// The area's placeable spawners, by spawner name (in `fqn`), where they
/// stand and how they turn: the anchors a cutscene's own placeables play
/// their clips from (the Knight's arrival dropship from Tython's
/// `rep_dropship` spawner below the landing pad). The spawners that mark a
/// medical center or a respawn place are here too, whatever their kind, so
/// that a script can open and close them.
#[derive(Resource, Default)]
pub struct AreaPropSpawners(pub Vec<swtor_story::cutscene::PlacedStage>);

/// A cutscene's request to fade a full-screen interface overlay in or out.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayRequest {
    pub overlay: swtor_story::overlays::OverlayScreen,
    pub on: bool,
    pub seconds: f32,
}

#[cfg(test)]
mod between_steps_tests {
    use super::*;
    use crate::collision::{Collision, Triangle};
    use bevy::time::{TimePlugin, TimeUpdateStrategy};
    use std::time::Duration;

    const FOE: EntityId = EntityId(7);

    /// A walk over a floor, because without one the sim's own place counts.
    fn on_a_floor() -> Walk {
        let v = |x: f32, z: f32| bevy_to_area(Vec3::new(x, 0.0, z));
        let floor = Triangle::new(v(-9.0, -9.0), v(9.0, 9.0), v(9.0, -9.0));
        let mut walk = Walk {
            collision: std::sync::Arc::new(Collision::from_triangles([floor])),
            ..default()
        };
        walk.foes.insert(FOE, FoeWalk::default());
        walk
    }

    fn world() -> World {
        World::default()
    }

    #[test]
    fn a_frame_shows_everyone_between_the_last_two_steps() {
        let world = world();
        let mut walk = on_a_floor();
        let now = Vec3::new(0.2, 0.0, 0.4);
        // Nothing is known of a step before the first one.
        assert_eq!(walk.seen_feet(&world), Some(Vec3::ZERO));
        walk.remember();
        walk.motion.feet = bevy_to_area(now);
        walk.foes.get_mut(&FOE).unwrap().motion.feet = bevy_to_area(now * 2.0);
        for share in [0.0, 0.25, 1.0] {
            walk.share = share;
            let apart = walk.seen_feet(&world).unwrap().distance(now * share);
            assert!(apart < 1e-5, "{share}: {apart}");
            let apart = walk.seen_foe(FOE).unwrap().distance(now * 2.0 * share);
            assert!(apart < 1e-5, "{share}: {apart}");
        }
        // After a step that moves nobody they stand still.
        walk.remember();
        for share in [0.0, 0.5] {
            walk.share = share;
            assert!(walk.seen_feet(&world).unwrap().distance(now) < 1e-5);
        }
        // Who was put somewhere else is there at once.
        walk.motion.feet = bevy_to_area(now + Vec3::X * 3.0);
        let apart = walk.seen_feet(&world).unwrap() - now;
        assert!((apart.x - 3.0).abs() < 1e-5);
        assert_eq!(walk.seen_foe(EntityId(8)), None);
    }

    #[test]
    fn platforms_move_between_the_steps_too_and_jump_with_a_new_clock() {
        let mut walk = on_a_floor();
        walk.collision.set_platform_secs(10.0);
        walk.remember();
        walk.collision.set_platform_secs(10.1);
        walk.share = 0.5;
        assert!((walk.seen_platform_secs() - 10.05).abs() < 1e-6);
        walk.collision.set_platform_secs(500.0);
        assert_eq!(walk.seen_platform_secs(), 500.0);
        walk.collision.set_platform_secs(2.0);
        assert_eq!(walk.seen_platform_secs(), 2.0);
    }

    #[test]
    fn a_character_moves_by_the_same_way_in_every_frame_also_in_slow_motion() {
        // 4 m/s in steps of 25 ms, and a frame every 10 ms.
        for speed in [1.0, 0.25] {
            let mut app = App::new();
            app.add_plugins(TimePlugin)
                .insert_resource(Time::<Fixed>::from_duration(Duration::from_millis(25)))
                .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                    10,
                )))
                .insert_resource(on_a_floor())
                .add_systems(FixedUpdate, |mut walk: ResMut<Walk>| {
                    let to = area_to_bevy(walk.motion.feet) + Vec3::X * 0.1;
                    walk.motion.feet = bevy_to_area(to);
                });
            draw_between_steps(&mut app);
            app.world_mut()
                .resource_mut::<Time<Virtual>>()
                .set_relative_speed(speed);
            let world = world();
            let mut last = None;
            for frame in 0..80 {
                app.update();
                let x = app.world().resource::<Walk>().seen_feet(&world).unwrap().x;
                // The first steps have to come before there is a way.
                if let Some(last) = last.filter(|_| frame > 25) {
                    let moved: f32 = x - last;
                    assert!((moved - 0.04 * speed).abs() < 1e-4, "{frame}: {moved}");
                }
                last = Some(x);
            }
        }
    }
}

#[cfg(test)]
mod scene_tests {
    use super::*;

    #[test]
    fn a_left_scene_owns_what_was_asked_for_while_it_was_open() {
        let before = cause();
        let scene = CancelledScene {
            from: next_cause(),
            until: u64::MAX,
        };
        let (own, passed_on) = (cause(), {
            let _script = caused_by(before);
            cause()
        });
        assert!(scene.asked_for(own));
        assert!(!scene.asked_for(before));
        assert_eq!(passed_on, before, "a script's requests keep its number");
        assert!(scene.asked_for(cause()), "the number is put back");

        let over = CancelledScene {
            until: next_cause(),
            ..scene
        };
        assert!(over.asked_for(own));
        assert!(!over.asked_for(cause()));
    }
}
