//! The viewer's side of the animation driver (`swtor_physics::driver`).
//!
//! A body with a [`Driven`] component takes its movement clips from the
//! stance the driver picks, and plays the driver's jump, landing, turn,
//! attack, reaction and death clips over them. The fight's events reach
//! the bodies through [`Asks`]: the sim step pushes what happened, and the
//! animation system hands each body the asks that name it.
//!
//! Clips are loaded by name from the body's own animation folder the first
//! time a role asks for them, and kept in the [`ClipBank`].

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use bevy::prelude::*;
use fmt_swtor::jba::Jba;
use play::EntityId;
use play::repeat::Asked;
use play::rotation::ability;
use swtor_physics::driver::{ActionClip, Driver, Motion, Pose, Request, Sets};
use swtor_world::clipset::{Role, Stance, Weapon};

use super::AnimationSet;
use crate::cover_anim::{CoverPose, CoverSeen, RISE_LINGER_SECS, set_cover_inputs};

/// The movement sets of one skeleton, by the stance and the cover pose they
/// were built for. `None` is a stance whose clips could not be loaded.
type StanceSets = HashMap<(Stance, CoverPose), Option<Arc<AnimationSet>>>;

/// How long a stance change takes to blend the legs from the old set to the
/// new one, in seconds.
const STANCE_FADE: f32 = 0.3;

/// The built-in animation note at the start of a clip.
pub const NOTE_BEGIN: u32 = 0;
/// The built-in animation note at the end of a clip.
pub const NOTE_END: u32 = 1;
/// The built-in animation note when a clip blends out.
pub const NOTE_BLEND_OUT: u32 = 2;
/// The note of a main-hand shot in the clips that fire two guns.
pub const NOTE_FIRE_MAIN: u32 = 49;
/// The note of an off-hand shot.
pub const NOTE_FIRE_OFF_HAND: u32 = 50;

/// Whether the animation note `id` is a gun's shot, from either hand.
pub fn is_fire_note(id: u32) -> bool {
    matches!(
        id,
        fmt_swtor::aam::RIGHT_WEAPON_FIRE | NOTE_FIRE_MAIN | NOTE_FIRE_OFF_HAND
    )
}

/// A shot that a clip fires.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    /// Seconds from the clip's start.
    pub at: f32,
    /// Whether the gun in the off hand fires it.
    pub off_hand: bool,
}

/// The shots among a clip's events, which are sorted by time. These are its
/// `right_weapon_fire` events. The notes of each hand often lie between them
/// (`cb_rifle_fire_3`) and are no extra shots. A clip without any plain shot,
/// such as `cb_2pistol_fire_3`, gives the shots of both hands instead.
fn shots_of(events: &[(u32, f32)]) -> Vec<Shot> {
    let plain = |id: u32| id == fmt_swtor::aam::RIGHT_WEAPON_FIRE;
    let any_plain = events.iter().any(|(id, _)| plain(*id));
    events
        .iter()
        .filter(|(id, _)| {
            if any_plain {
                plain(*id)
            } else {
                is_fire_note(*id)
            }
        })
        .map(|&(id, at)| Shot {
            at,
            off_hand: id == NOTE_FIRE_OFF_HAND,
        })
        .collect()
}

/// The part of a burst's clip that shows one of its shots. A player who fires
/// one shot at a time sees only this part, so the clip gives out the notes of
/// this shot and of no other.
#[derive(Debug, Clone, PartialEq)]
struct ShotCut {
    clip: String,
    /// The shot, by its time in the whole clip.
    shot: Shot,
    /// Where the part starts and where it stands still, in seconds into the
    /// clip.
    start: f32,
    stop: f32,
    /// Whether the clip goes on to its own end after the shot.
    to_the_end: bool,
    /// The weight that the layer had when the part began. The part fades in
    /// from there.
    weight: f32,
}

impl ShotCut {
    /// How much of the clip is shown before its shot, in seconds. It is shorter
    /// than the least time between two shots, which is 0.14 s, so every shot
    /// leaves before the next one begins (chosen by feel).
    const LEAD: f32 = 0.08;
    /// How long the gun stays up after a shot, in seconds (chosen by feel).
    const HOLD: f32 = 0.35;
    /// How the part fades in and out, in seconds (chosen by feel).
    const FADE_IN: f32 = 0.05;
    const FADE_OUT: f32 = 0.2;
    /// Notes that are closer together than this belong to the same shot, in
    /// seconds.
    const SAME_SHOT: f32 = 0.001;

    /// The part of `clip` for the attack's shot `number`, counted from 0. An
    /// attack with more shots than its clip starts again with the clip's first
    /// shot. `None` for a clip that fires no shot.
    fn of(clip: &str, facts: &ClipFacts, number: u32) -> Option<Self> {
        let shot = *facts
            .fires
            .get(number as usize % facts.fires.len().max(1))?;
        let notes = || {
            let fires = facts.events.iter().filter(|(id, _)| is_fire_note(*id));
            fires.map(|(_, at)| *at)
        };
        // A note of the other hand can lie between two shots, and it fires too.
        let before = notes().rfind(|at| *at < shot.at - Self::SAME_SHOT);
        let after = notes().find(|at| *at > shot.at + Self::SAME_SHOT);
        let earliest = before.map_or(0.0, |at| at + Self::SAME_SHOT * 0.5);
        Some(ShotCut {
            clip: clip.to_string(),
            shot,
            start: (shot.at - Self::LEAD).max(earliest),
            stop: after.map_or(facts.length, |at| {
                (at - 0.005).max(shot.at + Self::SAME_SHOT * 0.5)
            }),
            to_the_end: after.is_none(),
            weight: 0.0,
        })
    }

    /// Makes `clip` play this part only.
    fn fit_clip(&self, clip: &mut ActionClip) {
        clip.start = self.start;
        if !self.to_the_end {
            let fade = clip
                .blend_out
                .map_or(Self::FADE_OUT, |s| s.min(Self::FADE_OUT));
            clip.blend_out = Some(fade);
            clip.length = self.stop + Self::HOLD + fade;
        }
    }

    /// Holds a layer that plays this part at the part's end. `fades_in` is for
    /// the layer that plays it now, and not for one that it replaced. The driver
    /// counts a fade from the start of the whole clip, so this part needs its
    /// own.
    fn fit_play(&self, play: &mut Option<swtor_physics::driver::Play>, fades_in: bool) {
        let Some(play) = play.as_mut().filter(|p| p.clip == self.clip) else {
            return;
        };
        if fades_in && self.start > 0.0 {
            let share = ((play.time - self.start) / Self::FADE_IN).clamp(0.0, 1.0);
            play.weight = play.weight.min(self.weight + (1.0 - self.weight) * share);
        }
        play.time = play.time.min(self.stop);
    }
}

/// A clip loaded for one skeleton, with the joint each of its bones drives.
pub struct Loaded {
    pub clip: Jba,
    pub bones: Vec<Option<usize>>,
    /// When the clip's blow lands, in seconds from its start. This is the
    /// clip's own `right_weapon_hit` event, from its folder's clip library,
    /// and it is `None` for a clip that lands no blow.
    pub strike: Option<f32>,
    /// Every shot in the clip, from either hand, in order of time.
    pub fires: Vec<Shot>,
    /// All discrete clip events from the folder's `.mph` library, as
    /// `(event_id, seconds_from_start)`, sorted by time.
    pub events: Vec<(u32, f32)>,
}

impl Loaded {
    /// Returns every event id whose timestamp lies in `(prev, now]`. When
    /// `looped` is true and `now < prev`, handles the wrap around the end of
    /// the clip.
    pub fn events_between(&self, prev: f32, now: f32, looped: bool) -> Vec<u32> {
        events_between(&self.events, prev, now, looped)
    }
}

pub(crate) fn events_between(events: &[(u32, f32)], prev: f32, now: f32, looped: bool) -> Vec<u32> {
    let wrapped = looped && now < prev;
    events
        .iter()
        .filter(|(_, t)| {
            if wrapped {
                *t > prev || *t <= now
            } else {
                *t > prev && *t <= now
            }
        })
        .map(|(id, _)| *id)
        .collect()
}

/// What the fight needs to know about a clip before its pose is decoded: its
/// length from the clip's header and its events from the folder's clip
/// library. Reading these is cheap, so an ask has them at once while the
/// bone keys still decode on another thread.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipFacts {
    /// The clip's length in seconds, never zero.
    pub length: f32,
    /// See [`Loaded::strike`].
    pub strike: Option<f32>,
    /// See [`Loaded::fires`].
    pub fires: Vec<Shot>,
    /// See [`Loaded::events`].
    pub events: Vec<(u32, f32)>,
}

/// How long a clip that plays backwards at least blends in, in seconds. This is
/// OpenHero's own number.
const BACKWARDS_BLEND_IN: f32 = 0.14;

/// The file behind a clip's name, and for a clip that plays backwards the
/// frame it starts at: `cb_swing@back9` is `cb_swing` from its frame 9 to its
/// first one.
fn backwards(name: &str) -> (&str, Option<usize>) {
    match name.split_once("@back") {
        Some((file, from)) => (file, from.parse().ok()),
        None => (name, None),
    }
}

impl ClipFacts {
    /// The facts of the same clip played backwards from `start` seconds. The
    /// blow lands when the clip comes back to it. The other notes, such as the
    /// swing's sound, keep their distance from the blow, so they stay in order.
    fn backwards(mut self, start: f32) -> Self {
        let length = start.clamp(0.001, self.length);
        let strike = self.strike.filter(|at| *at <= length);
        let moved = strike.map_or(0.0, |at| (length - at) - at);
        for (_, at) in &mut self.events {
            *at = (*at + moved).clamp(0.0, length);
        }
        ClipFacts {
            length,
            strike: strike.map(|at| length - at),
            fires: shots_of(&self.events),
            events: self.events,
        }
    }

    /// Reads the length from the clip's header and the events from its
    /// folder's clip library.
    fn read(install: &tor_vfs::Install, path: &str, back: Option<usize>) -> Option<Self> {
        let bytes = install.read(path)?.ok()?;
        let length = read_jba_length_from_bytes(&bytes)?;
        let facts = Self::with_library(install, path, length);
        Some(match back {
            Some(from) => {
                let fps = fmt_swtor::jba::read(&bytes).ok()?.fps;
                facts.backwards(from as f32 / fps.max(1.0))
            }
            None => facts,
        })
    }

    pub(crate) fn with_library(install: &tor_vfs::Install, path: &str, length: f32) -> Self {
        let library = path
            .rsplit_once('/')
            .and_then(|(folder, file)| Some((swtor_world::clips::library(install, folder)?, file)));
        let mut events: Vec<(u32, f32)> = library
            .as_ref()
            .and_then(|(lib, file)| lib.events_for(file))
            .unwrap_or(&[])
            .iter()
            .map(|e| (e.id, e.start.clamp(0.0, 1.0) * length))
            .collect();
        events.sort_by(|a, b| a.1.total_cmp(&b.1));
        ClipFacts {
            length,
            strike: library
                .as_ref()
                .and_then(|(lib, file)| lib.event_start(file, fmt_swtor::aam::RIGHT_WEAPON_HIT))
                .map(|at| at.clamp(0.0, 1.0) * length),
            fires: shots_of(&events),
            events,
        }
    }

    fn of(loaded: &Loaded) -> Self {
        ClipFacts {
            length: loaded.clip.length.max(0.001),
            strike: loaded.strike,
            fires: loaded.fires.clone(),
            events: loaded.events.clone(),
        }
    }

    /// Returns every event id whose timestamp lies in `(prev, now]`, with a
    /// looped clip's wrap handled as [`Loaded::events_between`] does.
    pub fn events_between(&self, prev: f32, now: f32, looped: bool) -> Vec<u32> {
        events_between(&self.events, prev, now, looped)
    }
}

/// Stable 64-bit identity for a skeleton's bone hierarchy and rest pose.
fn skeleton_key(skeleton: &fmt_swtor::gr2::Model) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= b as u64;
            *h = h.wrapping_mul(0x100000001b3);
        }
    };
    mix(&mut h, &(skeleton.skeleton.len() as u64).to_le_bytes());
    for bone in &skeleton.skeleton {
        mix(&mut h, bone.name.as_bytes());
        mix(&mut h, &[0xff]);
        let parent = bone.parent.unwrap_or(u32::MAX);
        mix(&mut h, &parent.to_le_bytes());
        for col in &bone.local {
            for &v in col {
                mix(&mut h, &v.to_bits().to_le_bytes());
            }
        }
    }
    h
}

/// Clips by animation folder, skeleton identity, and name, loaded the first
/// time they are asked for. A clip that could not be loaded is remembered as
/// `None`, so it is not read again every frame.
#[derive(Resource, Default)]
pub struct ClipBank {
    install: Option<Arc<tor_vfs::Install>>,
    folders: HashMap<String, Arc<BTreeSet<String>>>,
    clips: HashMap<String, HashMap<u64, HashMap<String, Option<Arc<Loaded>>>>>,
    in_flight: HashMap<(String, u64, String), bevy::tasks::Task<Option<Arc<Loaded>>>>,
    /// Each clip's length and events by folder and name. A clip the folder
    /// does not hold is remembered as `None`.
    facts: HashMap<String, HashMap<String, Option<Arc<ClipFacts>>>>,
    /// Whether any clip failed to load, so [`Self::length`] looks for a
    /// failed one only then.
    any_failed: bool,
    paths: HashMap<String, HashMap<String, String>>,
    /// Shared movement animation sets per folder, skeleton, stance and cover
    /// pose, so NPCs sharing them all reuse the same `Arc<AnimationSet>`.
    stance_sets: HashMap<String, HashMap<u64, StanceSets>>,
}

impl ClipBank {
    /// Stores the shared `Arc<tor_vfs::Install>` so uncached `.jba`/`.mph`
    /// loads can be dispatched to `AsyncComputeTaskPool` without blocking `Update`.
    pub fn set_install(&mut self, install: Arc<tor_vfs::Install>) {
        self.install = Some(install);
    }

    /// Number of clip loads currently running on `AsyncComputeTaskPool`.
    pub fn in_flight_count(&self) -> usize {
        self.in_flight.len()
    }

    /// Whether this clip's pose is still decoding.
    fn pending(&self, folder: &str, skeleton: &fmt_swtor::gr2::Model, name: &str) -> bool {
        !self.in_flight.is_empty()
            && self.in_flight.contains_key(&(
                folder.to_string(),
                skeleton_key(skeleton),
                name.to_string(),
            ))
    }

    /// Records the outcome of loading one clip, and its facts when it loaded.
    fn store(&mut self, folder: &str, skel_key: u64, name: &str, loaded: Option<Arc<Loaded>>) {
        match &loaded {
            Some(l) => {
                let facts = Some(Arc::new(ClipFacts::of(l)));
                self.facts
                    .entry(folder.to_string())
                    .or_default()
                    .insert(name.to_string(), facts);
            }
            None => self.any_failed = true,
        }
        self.clips
            .entry(folder.to_string())
            .or_default()
            .entry(skel_key)
            .or_default()
            .insert(name.to_string(), loaded);
    }

    /// Polls in-flight async clip loads and drains up to `max_per_frame`
    /// completed results into the bank.
    pub fn drain_async(&mut self, max_per_frame: usize) -> usize {
        if self.in_flight.is_empty() || max_per_frame == 0 {
            return 0;
        }
        let mut drained = 0;
        let keys: Vec<(String, u64, String)> = self.in_flight.keys().cloned().collect();
        for key in keys {
            if drained >= max_per_frame {
                break;
            }
            let Some(mut task) = self.in_flight.remove(&key) else {
                continue;
            };
            if let Some(result) =
                bevy::tasks::futures_lite::future::block_on(bevy::tasks::poll_once(&mut task))
            {
                if result.is_none() {
                    eprintln!("driver: clip {}/{} could not be loaded", key.0, key.2);
                }
                self.store(&key.0, key.1, &key.2, result);
                drained += 1;
            } else {
                self.in_flight.insert(key, task);
            }
        }
        drained
    }
    /// The bare names of the clips in `folder` (`bfnnew`, `protocol`).
    pub fn folder_clips(
        &mut self,
        install: &tor_vfs::Install,
        folder: &str,
    ) -> Arc<BTreeSet<String>> {
        if let Some(hit) = self.folders.get(folder) {
            return hit.clone();
        }
        // The run's one list ([`crate::cached_clip_names`]), which the
        // loading screen's workers already walked: a list of the bank's own
        // walked the archive index again on the arrival's frame (~0.7 s).
        let names = crate::cached_clip_names(install);

        let needle = format!("/{folder}/");
        let mut clips = BTreeSet::new();
        let folder_paths = self.paths.entry(folder.to_string()).or_default();
        for path in names.lines() {
            let Some(at) = path.find(&needle) else {
                continue;
            };
            let rest = &path[at + needle.len()..];
            if rest.contains('/') {
                continue;
            }
            if let Some(name) = rest.strip_suffix(".jba") {
                clips.insert(name.to_string());
                folder_paths.insert(name.to_string(), path.to_string());
            }
        }
        // The folder's own clip library names the clips the lists leave out.
        if let Some(library) = swtor_world::clips::body_folder(install, folder) {
            for name in swtor_world::clips::library_clip_names(install, &library) {
                if clips.insert(name.clone()) {
                    folder_paths.insert(name.clone(), format!("{library}/{name}.jba"));
                }
            }
        }
        let clips = Arc::new(clips);
        self.folders.insert(folder.to_string(), clips.clone());
        clips
    }

    /// One clip of `(folder, skeleton)`, by bare name, matched to `skeleton`.
    #[cfg(test)]
    pub(crate) fn insert_test_clip(
        &mut self,
        folder: &str,
        skeleton: &fmt_swtor::gr2::Model,
        name: &str,
        loaded: Loaded,
    ) {
        self.store(folder, skeleton_key(skeleton), name, Some(Arc::new(loaded)));
    }

    /// Read-only lookup of a previously resolved folder clip set.
    pub fn folder_clips_cached(&self, folder: &str) -> Option<&Arc<BTreeSet<String>>> {
        self.folders.get(folder)
    }

    /// Read-only lookup of a previously loaded clip in `ClipBank` for parallel
    /// pose evaluation after pre-resolution.
    pub fn clip_cached(
        &self,
        folder: &str,
        skeleton: &fmt_swtor::gr2::Model,
        name: &str,
    ) -> Option<&Arc<Loaded>> {
        let skel_key = skeleton_key(skeleton);
        self.clips.get(folder)?.get(&skel_key)?.get(name)?.as_ref()
    }

    pub fn clip(
        &mut self,
        install: &tor_vfs::Install,
        folder: &str,
        skeleton: &fmt_swtor::gr2::Model,
        name: &str,
    ) -> Option<Arc<Loaded>> {
        let skel_key = skeleton_key(skeleton);
        if let Some(hit) = self
            .clips
            .get(folder)
            .and_then(|by_skel| by_skel.get(&skel_key))
            .and_then(|m| m.get(name))
        {
            return hit.clone();
        }
        let key = (folder.to_string(), skel_key, name.to_string());
        if self.in_flight.contains_key(&key) {
            return None;
        }
        self.folder_clips(install, folder);
        let (file, back) = backwards(name);
        let Some(path) = self.paths.get(folder).and_then(|m| m.get(file)).cloned() else {
            // Cache negative lookup immediately so missing clips never re-scan.
            self.clips
                .entry(folder.to_string())
                .or_default()
                .entry(skel_key)
                .or_default()
                .insert(name.to_string(), None);
            return None;
        };
        if let Some(shared_install) = self.install.as_ref().cloned() {
            let skel = skeleton.clone();
            let task = bevy::tasks::AsyncComputeTaskPool::get()
                .spawn(async move { load_clip_from_install(&shared_install, &path, &skel, back) });
            self.in_flight.insert(key, task);
            return None;
        }
        let started = std::time::Instant::now();
        let loaded = load_clip_from_install(install, &path, skeleton, back);
        if loaded.is_none() {
            eprintln!("driver: clip {folder}/{name} could not be loaded");
        }
        if crate::hitch_log() {
            eprintln!(
                "hitch: clip {folder}/{name} read in {:.1} ms",
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
        self.clips
            .entry(folder.to_string())
            .or_default()
            .entry(skel_key)
            .or_default()
            .insert(name.to_string(), loaded.clone());
        loaded
    }

    /// The clip's length and events, read the first time they are asked for.
    /// This never waits for the clip's pose, so an ask knows when its blow
    /// lands on the frame it starts, even for a clip never played before.
    pub fn facts(
        &mut self,
        install: &tor_vfs::Install,
        folder: &str,
        name: &str,
    ) -> Option<Arc<ClipFacts>> {
        if let Some(hit) = self.facts.get(folder).and_then(|m| m.get(name)) {
            return hit.clone();
        }
        self.folder_clips(install, folder);
        let (file, back) = backwards(name);
        let facts = self
            .paths
            .get(folder)
            .and_then(|m| m.get(file))
            .and_then(|path| ClipFacts::read(install, path, back))
            .map(Arc::new);
        self.facts
            .entry(folder.to_string())
            .or_default()
            .insert(name.to_string(), facts.clone());
        facts
    }

    /// A clip's length in seconds. It is `None` only for a clip the folder
    /// does not hold or one that failed to load for this skeleton, and never
    /// because the pose is still decoding.
    fn length(
        &mut self,
        install: &tor_vfs::Install,
        folder: &str,
        skeleton: &fmt_swtor::gr2::Model,
        name: &str,
    ) -> Option<f32> {
        if self.any_failed
            && self
                .clips
                .get(folder)
                .and_then(|by_skel| by_skel.get(&skeleton_key(skeleton)))
                .and_then(|m| m.get(name))
                .is_some_and(Option::is_none)
        {
            return None;
        }
        self.facts(install, folder, name).map(|f| f.length)
    }

    /// Prewarms stance, weapon, combat, and death clips asynchronously for a
    /// fighter when its weapon/stance is assigned so first-fight triggers find
    /// both lengths and decoded clips already resident.
    pub fn prewarm_weapon_and_stance_clips(
        &mut self,
        install: &tor_vfs::Install,
        folder: &str,
        skeleton: &fmt_swtor::gr2::Model,
        sets: &Sets,
        stance: Stance,
        weapon: Weapon,
    ) {
        let mut names: Vec<String> = Vec::new();
        for s in [stance, Stance::Combat(weapon)] {
            for role in [
                Role::Idle,
                Role::WalkForward,
                Role::WalkBack,
                Role::RunForward,
                Role::RunBack,
                Role::RunLeft,
                Role::RunRight,
                Role::Sprint,
                Role::Parry,
                Role::Draw,
                Role::Sheathe,
                Role::Attack,
                Role::Special1,
                Role::Special2,
                Role::Special3,
                Role::ForcePush,
                Role::ForceLightning,
                Role::Charge,
                Role::Hurt,
                Role::HurtCrit,
                Role::Knockdown,
                Role::GetUpFromBack,
                Role::GetUpFromFront,
                Role::JumpStart,
                Role::JumpAir,
                Role::JumpLand,
                Role::RunJumpLand,
                Role::Fall,
                Role::HardLand,
                Role::TurnLeft,
                Role::TurnRight,
            ] {
                if let Some(n) = sets.clip(s, role) {
                    names.push(n.to_string());
                }
            }
        }
        for n in sets
            .deaths
            .iter()
            .chain(sets.death_pose_back.iter())
            .chain(sets.death_pose_front.iter())
        {
            names.push(n.clone());
        }
        for name in names {
            let _ = self.clip(install, folder, skeleton, &name);
        }
    }

    /// Starts decoding the clips the abilities in `bar` play on a body
    /// holding `weapon`, so the first use of each shows its animation at once.
    /// For each caster animation this takes the clip the body would pick and
    /// the other numbers of its family.
    fn prewarm_abilities(
        &mut self,
        install: &tor_vfs::Install,
        set: &AnimationSet,
        weapon: Weapon,
        bar: &[play::AbilityId],
    ) {
        // Without the shared install every load would block this frame.
        if self.install.is_none() {
            return;
        }
        let present = self.folder_clips(install, &set.folder);
        for name in ability_clip_names(&present, set, install, weapon, bar) {
            let _ = self.clip(install, &set.folder, &set.skeleton, &name);
        }
    }

    /// Starts decoding the clips a body holding `weapon` plays in cover, so
    /// its first roll into cover shows at once.
    fn prewarm_cover(&mut self, install: &tor_vfs::Install, set: &AnimationSet, weapon: Weapon) {
        use swtor_world::clipset::{
            aim_idle_clip, cover_enter_clip, cover_idle_clips, cover_roll_clip,
        };
        // Without the shared install every load would block this frame.
        if self.install.is_none() {
            return;
        }
        let present = self.folder_clips(install, &set.folder);
        let names = cover_idle_clips(weapon)
            .into_iter()
            .chain(aim_idle_clip(weapon).map(str::to_string))
            .chain(cover_enter_clip(weapon))
            .chain(
                ["forward", "back", "left", "right"]
                    .into_iter()
                    .filter_map(|dir| cover_roll_clip(weapon, dir)),
            );
        for name in names.filter(|n| present.contains(n)) {
            let _ = self.clip(install, &set.folder, &set.skeleton, &name);
        }
    }
}

/// The clips the caster animations of `bar`'s abilities can play on a body
/// of `set`'s type, out of the clips its folder holds.
fn ability_clip_names(
    present: &BTreeSet<String>,
    set: &AnimationSet,
    install: &tor_vfs::Install,
    weapon: Weapon,
    bar: &[play::AbilityId],
) -> BTreeSet<String> {
    use fmt_swtor::gom::epp::Who;
    let mut names = BTreeSet::new();
    for id in bar {
        for plan in crate::fx::ability_scripts(*id) {
            // A shot's animation can come from the script of its landing.
            if plan.start != swtor_combat_data::appearance_script::Start::Use
                && !plan.launches_projectile()
            {
                continue;
            }
            for (i, action) in plan.script.actions.iter().enumerate() {
                if action.who != Who::Caster || action.overlay {
                    continue;
                }
                let choice = plan
                    .action_clips
                    .get(i)
                    .into_iter()
                    .flatten()
                    .find(|c| clip_fits(&c.clip, weapon) && present.contains(&c.clip));
                if let Some(choice) = choice {
                    names.insert(choice.clip.clone());
                    if let Some(family) = variant_family(&choice.clip) {
                        names.extend(
                            (1..=12)
                                .map(|n| format!("{family}{n}"))
                                .filter(|n| present.contains(n)),
                        );
                    }
                    continue;
                }
                // The action names a network state, whose clip depends on the
                // swing. The body's own seed is left alone here.
                let (Some(table), Some(anim_path)) =
                    (set.actions.as_deref(), set.anim_path.as_deref())
                else {
                    continue;
                };
                // A gun's shots from cover are clips of their own.
                let covers = swtor_world::clipset::aim_idle_clip(weapon).is_some();
                let tries: u32 = if covers { 8 } else { 4 };
                for n in 0..tries {
                    let swing = n % 4;
                    let mut inputs = caster_inputs(weapon, 0.0, swing);
                    if n >= 4 {
                        set_cover_inputs(&mut inputs, weapon);
                    }
                    let mut seed = swing;
                    let resolved = swtor_combat_data::actions::resolve_action(
                        install,
                        anim_path,
                        table,
                        &action.action,
                        &inputs,
                        &mut weighted_pick(&mut seed),
                    );
                    if let Ok(resolved) = resolved
                        && present.contains(&resolved.clip)
                    {
                        names.insert(resolved.clip);
                    }
                }
            }
        }
    }
    names
}

/// Reads the clip length in seconds from the 20-byte `.jba` (32-bit) or `JAWB`
/// (64-bit) header without decoding any bone keyframes.
pub(crate) fn read_jba_length_from_bytes(bytes: &[u8]) -> Option<f32> {
    let len = if bytes.len() >= 20 && &bytes[0..4] == b"JAWB" {
        f32::from_le_bytes(bytes[0x10..0x14].try_into().ok()?)
    } else if bytes.len() >= 8 && u32::from_le_bytes(bytes[0..4].try_into().ok()?) == 0 {
        f32::from_le_bytes(bytes[4..8].try_into().ok()?)
    } else {
        return None;
    };
    len.is_finite().then(|| len.max(0.001))
}

fn load_clip_from_install(
    install: &tor_vfs::Install,
    path: &str,
    skeleton: &fmt_swtor::gr2::Model,
    back: Option<usize>,
) -> Option<Arc<Loaded>> {
    let bytes = match install.read(path) {
        Some(Ok(bytes)) => bytes,
        _ => return None,
    };
    let mut clip = fmt_swtor::jba::read(&bytes).ok()?;
    if !clip.bones.iter().all(|b| b.name.is_some()) {
        let names = swtor_world::clips::network_names(install, path)?;
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        clip.name_bones(&refs);
    }
    let bones = viewer::model::match_bones(skeleton, &clip);
    swtor_world::retarget::fit_to(&mut clip, skeleton, &bones);
    let mut facts = ClipFacts::with_library(install, path, clip.length);
    if let Some(from) = back {
        facts = facts.backwards(from as f32 / clip.fps.max(1.0));
        clip.play_backwards(from);
    }
    let ClipFacts {
        strike,
        fires,
        events,
        ..
    } = facts;
    bones.iter().any(Option::is_some).then(|| {
        Arc::new(Loaded {
            clip,
            bones,
            strike,
            fires,
            events,
        })
    })
}

/// Identifies a looping combat sound owned by one entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoopKind {
    SaberHum,
}

/// One combat or locomotion Wwise sound cue emitted by the animation driver,
/// clip event tracks or saber blades.
#[derive(Debug, Clone)]
pub struct CombatSoundEvent {
    pub event: &'static str,
    pub at: Vec3,
    pub gain: f32,
    pub owner: Option<EntityId>,
    pub start_loop: Option<(EntityId, LoopKind)>,
    pub stop_loop: Option<(EntityId, LoopKind)>,
    /// What makes the sound, where its next sound cuts this one off.
    pub voice: Option<Entity>,
}

impl CombatSoundEvent {
    pub fn one_shot(event: &'static str, at: Vec3, gain: f32) -> Self {
        Self {
            event,
            at,
            gain,
            owner: None,
            start_loop: None,
            stop_loop: None,
            voice: None,
        }
    }

    /// Cuts off the sound that `voice` made last.
    pub fn with_voice(mut self, voice: Entity) -> Self {
        self.voice = Some(voice);
        self
    }

    pub fn with_owner(mut self, owner: EntityId) -> Self {
        self.owner = Some(owner);
        self
    }

    pub fn start_loop(
        owner: EntityId,
        kind: LoopKind,
        event: &'static str,
        at: Vec3,
        gain: f32,
    ) -> Self {
        Self {
            event,
            at,
            gain,
            owner: Some(owner),
            start_loop: Some((owner, kind)),
            stop_loop: None,
            voice: None,
        }
    }

    pub fn stop_loop(owner: EntityId, kind: LoopKind) -> Self {
        Self {
            event: "",
            at: Vec3::ZERO,
            gain: 0.0,
            owner: Some(owner),
            start_loop: None,
            stop_loop: Some((owner, kind)),
            voice: None,
        }
    }
}

/// Queue of combat and locomotion sound events drained each frame by `openhero`.
#[derive(Resource, Default)]
pub struct CombatSoundQueue(pub Vec<CombatSoundEvent>);

/// What the fight asks of a body, before it is turned into a driver request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ask {
    /// The body used an ability.
    Ability(play::AbilityId),
    /// The body uses an object: its interact ability's clips play on the
    /// whole body, and the weapon stays as it is (no combat stance).
    Use(play::AbilityId),
    /// The body died.
    Die,
    /// The body is in a fight.
    Fight,
    /// The player draws their weapon, or puts it away (SWTOR's Z).
    Holster,
    /// The body's cast or channel broke off.
    Stop,
    /// The body was stunned or incapacitated with `kind` for `duration` seconds.
    Stun {
        kind: swtor_world::clipset::IncapKind,
        duration: f32,
    },
    /// Ends an active stun animation early.
    EndStun,
    /// The body was knocked down.
    KnockDown { on_back: bool },
    /// The body was staggered or interrupted.
    Stagger,
    /// Enters or exits cover posture.
    SetCover(bool),
    /// Enters or exits stealth posture.
    SetStealth(bool),
    /// The reaction on the raised guard to `Event::Blocked`. It follows the
    /// block rule.
    BlockReaction {
        by: EntityId,
        ability: play::AbilityId,
        perfect: bool,
    },
    /// The weapons are about to meet in a blocked melee blow. They are followed
    /// from now on ([`take_block_contacts`]), and no body moves for it.
    BlockContact {
        by: EntityId,
        perfect: bool,
        reels: bool,
    },
    /// Timed 500 ms Roll Dodge. It follows the dodge rule.
    RollDodge { dir: [i32; 2], duration_secs: f32 },
    /// Quick hilt-shove / pommel bash. It follows the bash rule.
    Bash,
    /// Heavy Attack release strike. It follows the light and heavy attack
    /// rule.
    HeavyRelease { full: bool },
    /// 35 ms animation hitstop pause. It follows the block, bash and heavy
    /// attack rules.
    Hitstop(f32),
}

pub use swtor_physics::driver::{HIT_DELAY, Wait};

/// The fight's asks this frame, by body, each with how long it waits.
#[derive(Resource, Default)]
pub struct Asks(pub Vec<(EntityId, Ask, Wait<EntityId>)>);

impl Asks {
    /// Lets the answer to a blocked melee blow wait for the weapons to meet. That
    /// is the clash, and after a Perfect Block also the short stop of both bodies
    /// and the stagger of the attacker. Whoever shows the contact asks for these
    /// ([`BlockContact::answers`]).
    pub fn wait_for_contact(&mut self, by: EntityId, on: EntityId, perfect: bool) {
        let mut reels = false;
        self.0.retain(|(who, ask, wait)| {
            if !perfect || *wait != Wait::Strike(by) {
                return true;
            }
            let staggers = *who == by && matches!(ask, Ask::Stagger);
            reels |= staggers;
            !staggers && !matches!(ask, Ask::Hitstop(_))
        });
        self.0.push((
            on,
            Ask::BlockContact { by, perfect, reels },
            Wait::Before(by, CONTACT_EARLY_SECS),
        ));
    }
}

/// An attachment anchor on a weapon hilt (such as `fx_saber`) that drives
/// the weapon's `.fxspec` (such as `all_lightsaber_dynamic`) on draw and stow.
/// A gun, or another weapon without a blade, has one anchor for all of it.
#[derive(Component, Clone)]
pub struct WeaponFxAnchor {
    pub fx_spec: String,
    pub hue_name: Option<String>,
    pub weapon_color: String,
    pub hand: &'static str,
    pub active_fx: Option<Entity>,
    /// The effect of a weapon tuning, and the one that plays now.
    pub tuning: Option<String>,
    pub tuning_fx: Option<Entity>,
    /// Whether the weapon is in the hand and its effect is on.
    pub lit: bool,
    /// Whether the weapon has had its effect since it was made or last shown.
    /// A weapon that is put away and has not gets the parts of the effect that
    /// always show.
    pub started: bool,
    /// Whether the weapon is not drawn, because its body or the weapon itself
    /// is hidden. The parts of its effects do not hang from the body, so
    /// `viewer_fx` removes every effect on a hidden weapon.
    pub hidden: bool,
    /// Whether this is a lightsaber's main blade. Such a blade hums, burns
    /// marks and can leave a smear.
    pub saber: bool,
    /// The named points of the weapon this anchor is on.
    pub points: crate::fx::WeaponPoints,
}

/// Whether a weapon is a lightsaber, by its model's file and its effect. The
/// practice sabers, the electroblades and the pikes whose models have "saber"
/// in their names are not.
pub fn is_lightsaber(model: Option<&str>, fx_spec: &str) -> bool {
    let named = |name: &str| {
        let name = name.to_ascii_lowercase();
        let file = name.rsplit(['/', '\\']).next().unwrap_or(&name);
        file.contains("saber")
            && !["training", "eblade", "electro", "saberstaff"]
                .iter()
                .any(|other| file.contains(other))
    };
    !fx_spec.to_ascii_lowercase().contains("training") && named(model.unwrap_or(fx_spec))
}

/// The hand a weapon slot's effects are played on, by the game's name for it.
pub fn hand_of(slot: &str) -> &'static str {
    if slot == "offhand" { "LEFT" } else { "RIGHT" }
}

impl WeaponFxAnchor {
    pub fn new(
        fx_spec: String,
        hue_name: Option<String>,
        weapon_color: String,
        hand: &'static str,
    ) -> Self {
        Self {
            saber: is_lightsaber(None, &fx_spec),
            fx_spec,
            hue_name,
            weapon_color,
            hand,
            active_fx: None,
            tuning: None,
            tuning_fx: None,
            lit: false,
            started: false,
            hidden: false,
            points: Default::default(),
        }
    }
}

/// One queued blaster bolt request for [`crate::blaster::BlasterBatchSystem`].
#[derive(Debug, Clone)]
pub struct BoltRequest {
    pub muzzle: Option<Entity>,
    pub fallback_from: Vec3,
    pub to: Vec3,
    pub wait_secs: f32,
    pub config_id: u64,
    pub speed_m: Option<f32>,
    pub crystal_color: Option<String>,
    pub projectile_name: Option<String>,
    pub caster: Option<play::EntityId>,
    pub target: Option<play::EntityId>,
    pub ability: Option<play::AbilityId>,
    /// Set for a shot without a target. The bolt then ends at this place.
    pub free: Option<viewer::state::FreeShot>,
    /// A script of the ability shows the shot, as a laser does. The bolt is then
    /// not drawn. It still flies, so that the hit has its moment, its jolt and
    /// its burn mark.
    pub unseen: bool,
}

/// Blaster bolts queued for the dedicated batched blaster bolt renderer.
#[derive(Resource, Default)]
pub struct Bolts(pub Vec<BoltRequest>);

/// How fast a drawn blaster bolt flies, in metres a second.
pub const BOLT_SPEED: f32 = 40.0;
/// How fast a bolt flies that is not drawn, in metres a second. A laser or a
/// blast reaches its target almost at once.
pub const UNSEEN_BOLT_SPEED: f32 = 200.0;

/// One blaster bolt in flight. It is only a picture: the sim has already
/// settled the shot.
#[derive(Component)]
pub struct Bolt {
    pub from: Vec3,
    pub to: Vec3,
    pub travelled: f32,
}

/// Whether a body with this weapon fires bolts.
pub fn shoots(weapon: Weapon) -> bool {
    matches!(
        weapon,
        Weapon::Pistol | Weapon::DualPistol | Weapon::Rifle | Weapon::Cannon
    )
}

/// Whether the player's driver locks movement this frame (a full-body
/// attack, a hard landing, a knockdown or a death).
#[derive(Resource, Default)]
pub struct PlayerLocked(pub bool);

/// The role a practice-arena ability plays. These abilities are OpenHero's
/// own, so no game record or appearance script names their clips; each one
/// takes the body's clip for a combat role instead. A real ability never
/// uses this.
fn arena_role(id: play::AbilityId) -> Option<(Role, bool)> {
    let roles: [(&str, Role, bool); 11] = [
        (sim::demo::BASIC_ATTACK, Role::Attack, false),
        ("demo.strike", Role::Special1, false),
        ("demo.slam", Role::Special2, true),
        ("demo.bleed", Role::Special3, false),
        ("demo.charge", Role::Charge, true),
        ("demo.blast", Role::ForcePush, false),
        ("demo.kick", Role::Kick, true),
        (sim::demo::FOE_SLASH, Role::Attack, false),
        (sim::demo::FOE_HEAVY, Role::Special2, true),
        (sim::demo::FOE_BOLT, Role::Attack, false),
        (sim::demo::FOE_ZAP, Role::ForceLightning, false),
    ];
    roles
        .iter()
        .find(|(name, _, _)| ability(name) == id)
        .map(|(_, role, full)| (*role, *full))
}

/// The stock clip role for an action that names an attack state of the
/// animation network instead of a clip (`Attack`, `Attack4`, `KillBlow`,
/// `RangeShoot`, `RangeFireBig`). Legacy, until the networks' states can
/// be read.
fn network_attack(action: &str) -> Option<Role> {
    let numbered = |prefix: &str| {
        action
            .strip_prefix(prefix)
            .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
    };
    (numbered("Attack")
        || action == "KillBlow"
        || action.starts_with("RangeShoot")
        || action.starts_with("RangeFire"))
    .then_some(Role::Attack)
}

/// The action clip for a script's clip choice. A creature plays every
/// ability on its whole body, because it has no upper body to split off. A
/// looping clip loops only while the body's unit has a cast or channel
/// running (see [`Driven::activating`]).
fn script_clip(
    choice: &swtor_combat_data::appearance_script::ClipChoice,
    name: String,
    length: f32,
    creature: bool,
    activating: bool,
) -> ActionClip {
    let mut clip = ActionClip::once(&name, length);
    clip.full_body = choice.full_body || creature;
    clip.locked = choice.locked;
    clip.looped = choice.looped && activating;
    clip.blend_in = choice.blend_in;
    clip.blend_out = choice.blend_out;
    // It starts far from the stance, where its cut ended.
    if backwards(&clip.clip).1.is_some() {
        let least = clip.blend_in.unwrap_or(0.0).max(BACKWARDS_BLEND_IN);
        clip.blend_in = Some(least);
    }
    clip
}

/// A caster animation an appearance script asked for: the body, the
/// ability, and the clips it can play in order of preference.
#[derive(Debug, Clone)]
pub struct ScriptAction {
    pub who: EntityId,
    pub ability: play::AbilityId,
    /// The action's name, as the script writes it.
    pub action: String,
    pub choices: Vec<swtor_combat_data::appearance_script::ClipChoice>,
}

/// The weapon each body holds, as the bodies last saw it. The script runner
/// reads it for the target's weapon checks, such as Strike's opening roll,
/// which picks a parry or a glance only against a target with a melee
/// weapon.
static BODY_WEAPONS: std::sync::Mutex<Option<HashMap<EntityId, Weapon>>> =
    std::sync::Mutex::new(None);

/// Records the weapon `who`'s body holds.
pub fn set_body_weapon(who: EntityId, weapon: Weapon) {
    if let Ok(mut map) = BODY_WEAPONS.lock() {
        map.get_or_insert_with(Default::default).insert(who, weapon);
    }
}

/// The weapon `who`'s body holds, once the body has reported one.
pub fn body_weapon(who: EntityId) -> Option<Weapon> {
    BODY_WEAPONS.lock().ok()?.as_ref()?.get(&who).copied()
}

/// The hue of each body's weapon in `fxhuecolors.tbl`, as the bodies last saw
/// it. The effects of a gun's shots take it.
static BODY_HUES: std::sync::Mutex<Option<HashMap<EntityId, String>>> = std::sync::Mutex::new(None);

/// Records the hue of the weapon `who`'s body holds, or that it has none.
pub fn set_body_hue(who: EntityId, hue: Option<String>) {
    if let Ok(mut map) = BODY_HUES.lock() {
        let map = map.get_or_insert_with(Default::default);
        match hue {
            Some(hue) => map.insert(who, hue),
            None => map.remove(&who),
        };
    }
}

/// The hue of the weapon `who`'s body holds.
pub fn body_hue(who: EntityId) -> Option<String> {
    BODY_HUES.lock().ok()?.as_ref()?.get(&who).cloned()
}

/// The weapon in each weapon slot of `weapon`, as the appearance scripts'
/// weapon checks read them: (`cbtSlot`, `cbtType`). The slots are 2 primary
/// ranged, 3 secondary melee, 4 secondary ranged and 5 primary melee. The
/// types are 2 blaster, 3 lightsaber, 6 rifle, 7 polesaber and 8 cannon.
pub fn weapon_slots(weapon: Weapon) -> Vec<(i64, i64)> {
    match weapon {
        Weapon::Unarmed => Vec::new(),
        Weapon::Saber => vec![(5, 3)],
        Weapon::DualSaber => vec![(5, 3), (3, 3)],
        Weapon::Staff => vec![(5, 7)],
        Weapon::Pistol => vec![(2, 2)],
        Weapon::DualPistol => vec![(2, 2), (4, 2)],
        Weapon::Rifle => vec![(2, 6)],
        Weapon::Cannon => vec![(2, 8)],
    }
}

/// The weapon slots of `who`'s body, or none when no body reported one.
pub fn body_weapon_slots(who: EntityId) -> Vec<(i64, i64)> {
    BODY_WEAPONS
        .lock()
        .ok()
        .and_then(|map| map.as_ref().and_then(|m| m.get(&who).copied()))
        .map(weapon_slots)
        .unwrap_or_default()
}

/// The caster animations the script runner asked for since the bodies last
/// looked. The runner runs before the bodies in a frame, so the animations
/// of a use reach the body with the use itself.
static SCRIPT_ACTIONS: std::sync::Mutex<Vec<ScriptAction>> = std::sync::Mutex::new(Vec::new());

/// Asks `who`'s body to play a script's caster animation.
pub fn push_script_action(action: ScriptAction) {
    SCRIPT_ACTIONS.lock().unwrap().push(action);
}

/// Takes the caster animations asked for since the last call.
pub fn take_script_actions() -> Vec<ScriptAction> {
    std::mem::take(&mut *SCRIPT_ACTIONS.lock().unwrap())
}

/// How long before a blocked blow lands its weapons are followed, in seconds.
pub const CONTACT_EARLY_SECS: f32 = 0.15;

/// A blocked melee blow whose weapons are about to meet, or have met.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockContact {
    /// Who blocks.
    pub on: EntityId,
    /// Who strikes.
    pub by: EntityId,
    pub perfect: bool,
    /// Whether the attacker staggers from it.
    pub reels: bool,
    /// Where the weapons met, when they came near each other.
    pub at: Option<Vec3>,
}

impl BlockContact {
    /// What the contact asks of the two bodies.
    pub fn answers(&self, asks: &mut Asks) {
        if !self.reels {
            return;
        }
        let now = Wait::Seconds(0.0);
        let stop = Ask::Hitstop(crate::action_anim::HITSTOP_DURATION_SECS);
        asks.0.extend([
            (self.on, stop, now),
            (self.by, stop, now),
            (self.by, Ask::Stagger, now),
        ]);
    }
}

/// The blocked blows whose weapons are about to meet.
static BLOCK_CONTACTS: std::sync::Mutex<Vec<BlockContact>> = std::sync::Mutex::new(Vec::new());
/// The blocked blows whose weapons have met since somebody last looked.
static BLADES_MET: std::sync::Mutex<Vec<BlockContact>> = std::sync::Mutex::new(Vec::new());

/// Notes the blocked blows among the asks that are due.
pub(crate) fn note_block_contacts(asked: &[(EntityId, Ask)]) {
    let contacts = asked.iter().filter_map(|(on, ask)| match *ask {
        Ask::BlockContact { by, perfect, reels } => Some(BlockContact {
            on: *on,
            by,
            perfect,
            reels,
            at: None,
        }),
        _ => None,
    });
    BLOCK_CONTACTS.lock().unwrap().extend(contacts);
}

/// Takes the blocked blows whose weapons are about to meet.
pub fn take_block_contacts() -> Vec<BlockContact> {
    std::mem::take(&mut *BLOCK_CONTACTS.lock().unwrap())
}

/// Notes that the weapons of a blocked blow have met.
pub fn note_blades_met(contact: BlockContact) {
    BLADES_MET.lock().unwrap().push(contact);
}

/// Takes the blocked blows whose weapons have met since the last call.
pub fn take_blades_met() -> Vec<BlockContact> {
    std::mem::take(&mut *BLADES_MET.lock().unwrap())
}

/// An action an appearance script asked the target to play: a defence
/// (`Parry`, `Deflect`, `Dodge`), a damage overlay (`OverlayDamage`,
/// `OverlayCritDamage`) or any other action the script names for the
/// target. The target's own body picks the clip through its action table
/// and animation networks, from where the attacker stands.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetAction {
    /// The body that plays it.
    pub who: EntityId,
    /// The attacker, whose position picks the side the reaction faces.
    pub by: EntityId,
    pub ability: play::AbilityId,
    /// The action's name, as the script writes it.
    pub action: String,
    /// True when the script plays it as an overlay.
    pub overlay: bool,
}

static TARGET_ACTIONS: std::sync::Mutex<Vec<TargetAction>> = std::sync::Mutex::new(Vec::new());

/// The target action a script's action becomes, for a run whose combat
/// result is `result` (`effResult`), or why it plays nothing. A caster
/// action that is not an overlay is not a target action. An overlay on the
/// caster plays on the caster, facing the target.
///
/// A damage overlay (`OverlayDamage`, `OverlayCritDamage`) shows a blow that
/// landed. Many scripts play one with no result gate, so a parried, dodged,
/// missed or resisted attack shows none (inferred).
pub fn target_action(
    action: &fmt_swtor::gom::epp::PlayAction,
    caster: EntityId,
    target: Option<EntityId>,
    ability: play::AbilityId,
    result: i64,
) -> Result<TargetAction, &'static str> {
    use fmt_swtor::gom::epp::Who;
    let (who, by) = match action.who {
        Who::Caster if !action.overlay => return Err("a caster action"),
        Who::Caster => (Some(caster), target.unwrap_or(caster)),
        Who::Target => (target, caster),
    };
    let who = who.ok_or("the run has no target")?;
    let damage = action.action.eq_ignore_ascii_case("OverlayDamage")
        || action.action.eq_ignore_ascii_case("OverlayCritDamage");
    if damage && !matches!(result, 1 | 32 | 63 | 111) {
        return Err("a damage overlay on a blow that did not land");
    }
    Ok(TargetAction {
        who,
        by,
        ability,
        action: action.action.clone(),
        overlay: action.overlay,
    })
}

/// Whether a target reaction name is a defensive block, parry, deflect, or dodge.
fn is_defensive_reaction(action: &str) -> bool {
    let lower = action.to_ascii_lowercase();
    lower.contains("block")
        || lower.contains("deflect")
        || lower.contains("parry")
        || lower.contains("dodge")
}

/// Whether a reaction of this name plays on a raised guard.
fn plays_on_guard(action: &str) -> bool {
    ["Deflect", "Parry", "Block"]
        .iter()
        .any(|a| action.eq_ignore_ascii_case(a))
}

/// How long after a blocked blow the script of the attack does not add its own
/// parry, in seconds. The scripts ask for it when the attack starts or when its
/// swing lands (OpenHero's own).
const SCRIPT_PARRY_SECS: f32 = 1.0;

/// Asks a target's body to play a script's target action.
pub fn push_target_action(action: TargetAction) {
    TARGET_ACTIONS.lock().unwrap().push(action);
}

/// Takes the target actions asked for since the last call.
pub fn take_target_actions() -> Vec<TargetAction> {
    std::mem::take(&mut *TARGET_ACTIONS.lock().unwrap())
}

/// A hit whose damage lands as a flurry of blows (Strike's three), sent by
/// the script runner to the attacker's body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlurryHit {
    pub who: EntityId,
    pub ability: play::AbilityId,
    /// How many blows, 2 or more.
    pub blows: u32,
}

static FLURRY_HITS: std::sync::Mutex<Vec<FlurryHit>> = std::sync::Mutex::new(Vec::new());

/// Sends a flurry hit to the attacker's body. The hits of one area attack
/// on several targets arrive as one flurry.
pub fn push_flurry_hit(hit: FlurryHit) {
    let mut queue = FLURRY_HITS.lock().unwrap();
    if !queue
        .iter()
        .any(|h| h.who == hit.who && h.ability == hit.ability)
    {
        queue.push(hit);
    }
}

/// Takes this frame's flurry hits.
pub fn take_flurry_hits() -> Vec<FlurryHit> {
    std::mem::take(&mut *FLURRY_HITS.lock().unwrap())
}

/// Whether a flurry's swings come in a random order rather than first,
/// second, third (OpenHero's own option; the game plays them in order).
static FLURRY_RANDOM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Sets whether a flurry's swings come in a random order.
pub fn set_flurry_random(on: bool) {
    FLURRY_RANDOM.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The player's attack whose later swings wait to be asked for.
struct PlayerSwings {
    ability: play::AbilityId,
    /// How many swings the attack has.
    blows: u32,
    /// How the player asked for each swing that has not played yet.
    asked: std::collections::VecDeque<Asked>,
}

static PLAYER_SWINGS: std::sync::Mutex<Option<PlayerSwings>> = std::sync::Mutex::new(None);

/// Says whether the player's attack that starts now plays one swing at a time,
/// and how many swings it has.
pub fn wait_for_player_swings(attack: Option<(play::AbilityId, u32)>) {
    *PLAYER_SWINGS.lock().unwrap() = attack.map(|(ability, blows)| PlayerSwings {
        ability,
        blows,
        asked: Default::default(),
    });
}

/// The sim made the next swing of the player's attack.
pub fn allow_player_swing(ability: play::AbilityId, asked: Asked) {
    if let Some(swings) = PLAYER_SWINGS.lock().unwrap().as_mut()
        && swings.ability == ability
    {
        swings.asked.push_back(asked);
    }
}

/// The player's attack that plays one shot at a time, and the number of the
/// shot that plays now, counted from 0.
static PLAYER_SHOT: std::sync::Mutex<Option<(play::AbilityId, u32)>> = std::sync::Mutex::new(None);

/// Says which shot of the player's attack plays now. `None` plays the whole
/// burst.
pub fn play_player_shot(shot: Option<(play::AbilityId, u32)>) {
    *PLAYER_SHOT.lock().unwrap() = shot;
}

/// The shot of the player's `ability` that plays now, when the attack plays one
/// shot at a time.
pub fn player_shot_of(ability: play::AbilityId) -> Option<u32> {
    let shot = *PLAYER_SHOT.lock().unwrap();
    shot.filter(|(of, _)| *of == ability).map(|(_, shot)| shot)
}

/// Whether the next swing of an attack can play.
enum NextSwing {
    /// It plays by itself.
    Free,
    /// The player asked for it.
    Asked(Asked),
    /// It waits for the player.
    Waits,
}

/// Takes the next swing of the player's `ability`.
fn take_player_swing(ability: play::AbilityId) -> NextSwing {
    match PLAYER_SWINGS.lock().unwrap().as_mut() {
        Some(swings) if swings.ability == ability => swings
            .asked
            .pop_front()
            .map_or(NextSwing::Waits, NextSwing::Asked),
        _ => NextSwing::Free,
    }
}

/// How many swings the player's `ability` has, when they wait to be asked for.
fn player_swings_of(ability: play::AbilityId) -> Option<u32> {
    let swings = PLAYER_SWINGS.lock().unwrap();
    swings
        .as_ref()
        .filter(|s| s.ability == ability)
        .map(|s| s.blows)
}

/// The `ChainCounter` value of each blow of a flurry of `blows` blows, in
/// the order they play: 1, 2, 3 and on, or the same values shuffled when
/// `random` is on. The server counts the blows in the game: the input is
/// synchronized and no client code sets it (inferred).
pub fn flurry_order(blows: u32, random: bool, seed: &mut u32) -> Vec<u32> {
    let mut order: Vec<u32> = (1..=blows).collect();
    if random {
        for i in (1..order.len()).rev() {
            *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let j = ((*seed >> 16) as usize) % (i + 1);
            order.swap(i, j);
        }
    }
    order
}

/// A flurry the body is playing: the action its swings replay, the
/// `ChainCounter` value of each blow still to come, and the seconds until
/// the next one.
#[derive(Clone, Debug)]
pub struct Flurry {
    pub ability: play::AbilityId,
    pub action: String,
    pub left: Vec<u32>,
    pub next_in: f32,
    pub spacing: f32,
}

/// The `EnemyQuadrant` input value for an attacker at `bearing` degrees
/// from where the body faces, positive to the body's left. Under 45 degrees
/// either way is the front (`N`), from 45 to 135 degrees is a side (`E` on
/// the right, `W` on the left), and the rest is behind (`S`). The 45 and
/// 135 degree limits are the client's. That a positive bearing is the left
/// is inferred from the networks, whose `E` clips match the right side.
pub fn enemy_quadrant(bearing: f32) -> &'static str {
    let d = bearing;
    if d.abs() < 45.0 {
        "N"
    } else if d.abs() <= 135.0 {
        if d <= 0.0 { "E" } else { "W" }
    } else {
        "S"
    }
}

/// The `ImpactDirection` control parameter for an attacker at `bearing`
/// degrees, positive to the body's left: 180 (or -180) for a blow from the
/// front, 0 from behind, -90 from the right and 90 from the left, which is
/// how the overlay network places its forward, back, right and left
/// clips. The client turns this value a further 90 degrees either way for
/// one input whose name is not known; OpenHero leaves that turn out
/// (inferred).
pub fn impact_direction(bearing: f32) -> f32 {
    (180.0 - bearing + 180.0).rem_euclid(360.0) - 180.0
}

/// A chooser for a network's random switches: it picks a child by the
/// switch's weights, from a small generator seeded by `seed`.
fn weighted_pick(seed: &mut u32) -> impl FnMut(&[f32]) -> usize + '_ {
    move |weights: &[f32]| -> usize {
        *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let total: f32 = weights.iter().map(|w| w.max(0.0)).sum();
        if total <= 0.0 || weights.is_empty() {
            return 0;
        }
        let mut r = ((*seed >> 8) as f32 / (1u32 << 24) as f32) * total;
        for (i, w) in weights.iter().enumerate() {
            r -= w.max(0.0);
            if r < 0.0 {
                return i;
            }
        }
        weights.len() - 1
    }
}

/// The inputs a body sets when it plays a reaction: its weapon, the
/// combat stance, standing, awake (or stunned), and the attacker's side from
/// `bearing`, the attacker's direction in degrees from where the body faces,
/// positive to the left.
pub fn reaction_inputs(
    weapon: Weapon,
    stunned: bool,
    bearing: f32,
) -> swtor_combat_data::actions::ActionInputs {
    let mut inputs = swtor_combat_data::actions::ActionInputs::default();
    inputs
        .set("Weapon", weapon.table_value())
        .set("Stance", "Combat")
        .set("Posture", "Posture_Upright")
        .set("BrainState", if stunned { "Stunned" } else { "Lucid" })
        .set("OverridePosture", "None")
        .set("Ballistic", "No")
        .set("EnemyQuadrant", enemy_quadrant(bearing))
        .set_control("ImpactDirection", impact_direction(bearing));
    inputs
}

/// The inputs a body sets when it plays one of its own actions that names a
/// network state, such as an NPC's `Attack` or a gun's `RangeShoot`:
/// its weapon, the combat stance, standing and awake, the side its target
/// stands on, the stroke and the hand.
///
/// - `EnemyQuadrant` is the side of the body's target, from `bearing`
///   (degrees from where the body faces, positive to the left). A body
///   facing its target uses `N`, the networks' forward swings. Without it
///   the network's default, `S`, swings behind the body.
/// - `AttackStroke` alternates `Odd` and `Even` from one swing to the next,
///   starting with `Odd`.
/// - A body with two weapons swings with its main hand (`WeaponSlot`
///   `Primary`) for two swings and its off hand (`Secondary`) for the next
///   two, so all four of the network's stroke and hand pairs play.
///
/// The game's server sets `EnemyQuadrant` and `AttackStroke` (both are
/// synchronized inputs), and the client sets `WeaponSlot`; the order of the
/// strokes and hands is OpenHero's own (inferred).
pub fn caster_inputs(
    weapon: Weapon,
    bearing: f32,
    swing: u32,
) -> swtor_combat_data::actions::ActionInputs {
    let mut inputs = swtor_combat_data::actions::ActionInputs::default();
    let two_weapons = matches!(weapon, Weapon::DualSaber | Weapon::DualPistol);
    inputs
        .set("Weapon", weapon.table_value())
        .set("Stance", "Combat")
        .set("Posture", "Posture_Upright")
        .set("BrainState", "Lucid")
        .set("OverridePosture", "None")
        .set("Ballistic", "No")
        .set("EnemyQuadrant", enemy_quadrant(bearing))
        .set(
            "AttackStroke",
            if swing.is_multiple_of(2) {
                "Odd"
            } else {
                "Even"
            },
        )
        .set(
            "WeaponSlot",
            if two_weapons && (swing / 2) % 2 == 1 {
                "Secondary"
            } else {
                "Primary"
            },
        );
    inputs
}

/// The `PlayStunAnim` incapacitation clip family recorded per ability id.
static ABILITY_STUNS: std::sync::Mutex<
    Option<HashMap<play::AbilityId, swtor_world::clipset::IncapKind>>,
> = std::sync::Mutex::new(None);

/// Abilities whose `epp` scripts trigger a knockdown (`SpecialDamageKnockDown`,
/// `BallisticKnockdown*`, `dg_knockdown_1`).
static ABILITY_KNOCKDOWNS: std::sync::Mutex<Option<std::collections::HashSet<play::AbilityId>>> =
    std::sync::Mutex::new(None);

/// Records the `IncapKind` an ability's `epp` script plays when it stuns.
pub fn set_ability_stun(id: play::AbilityId, kind: swtor_world::clipset::IncapKind) {
    if let Ok(mut map) = ABILITY_STUNS.lock() {
        map.get_or_insert_with(Default::default).insert(id, kind);
    }
}

/// Returns the recorded `IncapKind` for an ability, defaulting to `Stun`.
pub fn ability_stun(id: play::AbilityId) -> swtor_world::clipset::IncapKind {
    ABILITY_STUNS
        .lock()
        .ok()
        .and_then(|map| map.as_ref().and_then(|m| m.get(&id).copied()))
        .unwrap_or_default()
}

/// Marks an ability as causing a knockdown animation on hit.
pub fn set_ability_knockdown(id: play::AbilityId) {
    if let Ok(mut set) = ABILITY_KNOCKDOWNS.lock() {
        set.get_or_insert_with(Default::default).insert(id);
    }
}

/// Returns whether an ability causes a knockdown animation on hit.
pub fn ability_knockdown(id: play::AbilityId) -> bool {
    ABILITY_KNOCKDOWNS
        .lock()
        .ok()
        .is_some_and(|set| set.as_ref().is_some_and(|s| s.contains(&id)))
}

/// Whether a clip name fits a weapon: it names that weapon's token, or no
/// weapon at all. `cb_2saber_sp2_attack_right_12` fits only a double-bladed
/// saber, and `cb_saber_hilt_strike` only a single saber.
pub fn clip_fits(name: &str, weapon: Weapon) -> bool {
    let wrapped = format!("_{}_", name.to_ascii_lowercase().trim_matches('_'));
    let names = |w: Weapon| wrapped.contains(&format!("_{}_", w.token()));
    names(weapon) || !Weapon::ALL.iter().any(|w| names(*w))
}

/// The first choice that fits `weapon` and that `has` finds, with its
/// length.
pub fn pick_clip(
    choices: &[swtor_combat_data::appearance_script::ClipChoice],
    weapon: Weapon,
    mut has: impl FnMut(&str) -> Option<f32>,
) -> Option<(swtor_combat_data::appearance_script::ClipChoice, f32)> {
    choices
        .iter()
        .filter(|c| clip_fits(&c.clip, weapon))
        .find_map(|c| has(&c.clip).map(|length| (c.clone(), length)))
}

/// How long after a body leaves the combat stance its weapon goes onto its
/// socket, in seconds.
pub const STOW_DELAY: f32 = 0.5;

/// A weapon's kind from its model's file name (`saber_low03_a01_v01.gr2`,
/// `rifle_high03_a02_v01.gr2`). The install names weapon models by kind. A
/// name this does not recognise counts as a saber in a melee slot and a
/// pistol in the ranged slot.
pub fn weapon_from_model(path: &str, slot: &str) -> Weapon {
    let file = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    if file.contains("staff") || file.contains("pole") || file.contains("dualsaber") {
        Weapon::Staff
    } else if file.contains("saber") || file.contains("sword") || file.contains("blade") {
        Weapon::Saber
    } else if file.contains("cannon") || file.contains("bfg") {
        Weapon::Cannon
    } else if file.contains("rifle") || file.contains("sniper") || file.contains("carbine") {
        Weapon::Rifle
    } else if file.contains("pistol") || file.contains("blaster") || slot == "ranged" {
        Weapon::Pistol
    } else {
        Weapon::Saber
    }
}

/// Whether a weapon model's file name is that of a melee weapon. A name it
/// does not recognise counts as a gun.
pub fn melee_model(file: &str) -> bool {
    file.to_ascii_lowercase().contains("vibro")
        || matches!(
            weapon_from_model(file, "ranged"),
            Weapon::Saber | Weapon::Staff
        )
}

/// Whether a melee weapon is holstered on the back: one whose model is not a
/// lightsaber (`vibrosword`, `vibroknife`, `electrostaff`). A lightsaber
/// hangs from the belt.
pub fn holstered_on_back(path: &str, slot: &str) -> bool {
    let file = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    slot != "ranged"
        && !file.contains("saber")
        && [
            "vibro",
            "sword",
            "knife",
            "electro",
            "techblade",
            "blade",
            "axe",
            "club",
            "baton",
        ]
        .iter()
        .any(|w| file.contains(w))
}

/// The back socket a holstered melee weapon that is not a lightsaber goes
/// on: the right shoulder for the main hand, high on the left for the
/// off hand.
pub fn back_socket(off_hand: bool) -> &'static str {
    if off_hand {
        "socket_weapon_back_left_upper"
    } else {
        "socket_weapon_back_right"
    }
}

/// The skeleton bone a weapon is stowed on out of combat. The humanoid
/// skeletons carry these as bones of their own: two saber sockets on the
/// pelvis, two pistol sockets on the hips, and back sockets on the chest
/// for rifles, staffs and the assault cannon.
pub fn stow_socket(weapon: Weapon, off_hand: bool) -> Option<&'static str> {
    Some(match (weapon, off_hand) {
        (Weapon::Saber | Weapon::DualSaber, false) => "socket_saber_left",
        (Weapon::Saber | Weapon::DualSaber, true) => "socket_saber_right",
        (Weapon::Staff, _) => "socket_staff_back_right",
        (Weapon::Pistol | Weapon::DualPistol, false) => "socket_pistol_right",
        (Weapon::Pistol | Weapon::DualPistol, true) => "socket_pistol_left",
        // Upright on the back. The right back socket lays a rifle across the
        // shoulders.
        (Weapon::Rifle, _) => "socket_weapon_back_left",
        (Weapon::Cannon, _) => "socket_bfg_right",
        (Weapon::Unarmed, _) => return None,
    })
}

/// Where a stowed weapon hangs: the socket's bone, its place in the socket's
/// frame, and whether it is drawn there. The weapon's own data decides
/// (`itmAppearanceDatatable`). A weapon without a row, or one whose socket
/// the skeleton lacks, uses its kind's usual socket.
pub fn stow_place(
    stow: Option<&swtor_world::appearance::WeaponStow>,
    kind: Weapon,
    on_back: bool,
    off_hand: bool,
    bone: impl Fn(&str) -> Option<usize>,
) -> Option<(usize, Transform, bool)> {
    if let Some(stow) = stow {
        let socket = stow.socket.as_deref()?;
        if let Some(joint) = bone(socket) {
            let shown = !stow.hidden();
            let [x, y, z] = stow.rotation.map(f32::to_radians);
            return Some((
                joint,
                Transform {
                    translation: Vec3::from(stow.offset) * viewer::model::GR2_TO_METRES,
                    // The order the game's effects turn in.
                    rotation: Quat::from_euler(EulerRot::YXZ, y, x, z),
                    scale: if shown {
                        Vec3::from(stow.scale)
                    } else {
                        Vec3::ONE
                    },
                },
                shown,
            ));
        }
    }
    let socket = if on_back {
        back_socket(off_hand)
    } else {
        stow_socket(kind, off_hand)?
    };
    Some((bone(socket)?, Transform::IDENTITY, true))
}

/// The name shared by a basic attack's numbered variants, when `name` is
/// one: a plain swing (`cb_saber_attack_right_3`), a high deflect
/// (`cb_saber_deflect_high_right_2`) or a high or low parry
/// (`cb_saber_parry_low_right_3`). The game holds 8 saber swings, 4 high
/// deflects, 5 high parries and 4 low parries.
///
/// A gun's numbered shots give nothing, because each is an attack of its
/// own. `cb_pistol_fire_1` fires one shot and `cb_pistol_fire_4` fires nine,
/// and the animation network picks the one an ability plays.
/// Special moves (`cb_saber_sp2_attack_right_12`) are each their own move,
/// so they give nothing.
pub fn variant_family(name: &str) -> Option<&str> {
    let (stem, number) = name.rsplit_once('_')?;
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // Ranged and unarmed dodge families (`ev_pistol_dodge_1`, `ev_bfg_dodge_right_1`, `ev_dodge_right_1`).
    if let Some(ev_rest) = stem.strip_prefix("ev_") {
        let plain_ev = matches!(ev_rest, "dodge_right" | "pistol_dodge" | "bfg_dodge_right");
        return plain_ev.then_some(&name[..stem.len() + 1]);
    }
    let rest = stem.strip_prefix("cb_")?;
    // A creature's or droid's plain attack (`cb_attack_4`) names no weapon.
    if rest == "attack" {
        return Some(&name[..stem.len() + 1]);
    }
    // Class-flavored parry families (`cb_knight_saber_parry_1`, etc.).
    if matches!(
        rest,
        "knight_saber_parry"
            | "consular_saber_parry"
            | "inquisitor_saber_parry"
            | "inquisitor_pole_parry"
    ) {
        return Some(&name[..stem.len() + 1]);
    }
    let (weapon, kind) = rest.split_once('_')?;
    let plain = matches!(
        kind,
        "attack_right"
            | "deflect_high_right"
            | "parry_high_right"
            | "parry_low_right"
            | "parry_north_right"
            | "block_high_right"
    );
    (plain && !weapon.is_empty()).then_some(&name[..stem.len() + 1])
}

/// Swaps a basic attack's clip for one of its variants at random, never the
/// one played last, the way the game cycles its basic swings. Any other
/// clip is kept.
fn vary(
    name: String,
    length: f32,
    present: &BTreeSet<String>,
    lengths: &mut impl FnMut(&str) -> Option<f32>,
    seed: &mut u32,
    last: &mut Option<String>,
) -> (String, f32) {
    let Some(family) = variant_family(&name) else {
        return (name, length);
    };
    // The humanoid variants are numbered from 1 with no gaps. The creature
    // attacks skip a number (1, 2, 4, 5 and 6), so every number is tried,
    // and only the clips the folder holds are asked of the bank.
    let mut variants: Vec<(String, f32)> = vec![];
    for n in 1..=12 {
        let clip = format!("{family}{n}");
        if !present.contains(&clip) {
            continue;
        }
        let Some(l) = lengths(&clip) else { continue };
        if Some(&clip) != last.as_ref() {
            variants.push((clip, l));
        }
    }
    if variants.is_empty() {
        return (name, length);
    }
    *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
    let pick = variants[((*seed >> 16) as usize) % variants.len()].clone();
    *last = Some(pick.0.clone());
    pick
}

#[cfg(test)]
mod reaction_side_tests {
    use super::*;

    #[test]
    fn a_bodys_reported_weapon_fills_the_scripts_target_weapon_checks() {
        // Strike's opening roll checks the target's primary melee slot (5)
        // for a lightsaber (3) or a polesaber (7).
        let who = EntityId(9_001);
        assert!(body_weapon_slots(who).is_empty());
        set_body_weapon(who, Weapon::DualSaber);
        assert!(body_weapon_slots(who).contains(&(5, 3)));
        set_body_weapon(who, Weapon::Staff);
        assert_eq!(body_weapon_slots(who), vec![(5, 7)]);
        assert!(
            weapon_slots(Weapon::Rifle)
                .iter()
                .all(|(slot, _)| *slot != 5)
        );
    }

    #[test]
    fn a_body_swings_at_the_side_its_target_stands_on_and_changes_stroke_and_hand() {
        let value = |i: &swtor_combat_data::actions::ActionInputs, k: &str| {
            i.values
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
                .unwrap()
        };
        // A target in front is the forward quadrant, not the network's
        // default (behind).
        let front = caster_inputs(Weapon::DualSaber, 10.0, 0);
        assert_eq!(value(&front, "EnemyQuadrant"), "N");
        assert_eq!(
            value(&caster_inputs(Weapon::Saber, -90.0, 0), "EnemyQuadrant"),
            "E"
        );
        // Strokes alternate, and two weapons change hands every two swings.
        let swings: Vec<(String, String)> = (0..4)
            .map(|n| {
                let i = caster_inputs(Weapon::DualSaber, 0.0, n);
                (value(&i, "AttackStroke"), value(&i, "WeaponSlot"))
            })
            .collect();
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            swings,
            vec![
                pair("Odd", "Primary"),
                pair("Even", "Primary"),
                pair("Odd", "Secondary"),
                pair("Even", "Secondary"),
            ]
        );
        // One weapon always swings with the main hand.
        assert!(
            (0..4).all(|n| value(&caster_inputs(Weapon::Saber, 0.0, n), "WeaponSlot") == "Primary")
        );
    }

    #[test]
    fn a_flurry_counts_its_blows_in_order_unless_the_option_shuffles_them() {
        let mut seed = 7;
        assert_eq!(flurry_order(3, false, &mut seed), vec![1, 2, 3]);
        assert_eq!(seed, 7);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..64 {
            let mut order = flurry_order(3, true, &mut seed);
            seen.insert(order.clone());
            order.sort();
            assert_eq!(order, vec![1, 2, 3]);
        }
        // Over many uses the shuffle reaches more than one order.
        assert!(seen.len() > 1);
    }

    #[test]
    fn the_attackers_side_names_its_quadrant() {
        assert_eq!(enemy_quadrant(0.0), "N");
        assert_eq!(enemy_quadrant(44.9), "N");
        assert_eq!(enemy_quadrant(-45.0), "E");
        assert_eq!(enemy_quadrant(-135.0), "E");
        assert_eq!(enemy_quadrant(45.0), "W");
        assert_eq!(enemy_quadrant(135.0), "W");
        assert_eq!(enemy_quadrant(135.1), "S");
        assert_eq!(enemy_quadrant(-180.0), "S");
    }

    #[test]
    fn the_attackers_side_gives_the_impact_direction() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(close(impact_direction(0.0).abs(), 180.0), "front");
        assert!(close(impact_direction(180.0), 0.0), "behind");
        assert!(close(impact_direction(-90.0), -90.0), "right");
        assert!(close(impact_direction(90.0), 90.0), "left");
        assert!(close(impact_direction(-45.0), -135.0));
    }

    #[test]
    fn a_damage_overlay_shows_only_a_blow_that_landed() {
        use fmt_swtor::gom::epp::{PlayAction, Who};
        let overlay = |name: &str, who: Who| PlayAction {
            who,
            overlay: true,
            action: name.into(),
            step: 1,
            trigger: None,
            float_87: None,
            clip_end: None,
            clip_speed: None,
        };
        let (a, t, id) = (EntityId(1), EntityId(2), play::AbilityId(7));
        for landed in [1, 32, 63, 111] {
            assert!(
                target_action(
                    &overlay("OverlayDamage", Who::Target),
                    a,
                    Some(t),
                    id,
                    landed
                )
                .is_ok()
            );
        }
        for turned in [3, 10, 30, 31, 53, 62] {
            assert!(
                target_action(
                    &overlay("OverlayCritDamage", Who::Target),
                    a,
                    Some(t),
                    id,
                    turned
                )
                .is_err()
            );
        }
        let parry = target_action(&overlay("Parry", Who::Target), a, Some(t), id, 31).unwrap();
        assert_eq!((parry.who, parry.by), (t, a));
        let own = target_action(&overlay("OverlayDamage", Who::Caster), a, Some(t), id, 1).unwrap();
        assert_eq!(
            (own.who, own.by),
            (a, t),
            "a caster overlay plays on the caster"
        );
        let swing = PlayAction {
            who: Who::Caster,
            overlay: false,
            action: "Attack".into(),
            step: 1,
            trigger: None,
            float_87: None,
            clip_end: None,
            clip_speed: None,
        };
        assert!(target_action(&swing, a, Some(t), id, 1).is_err());
        assert!(target_action(&overlay("Parry", Who::Target), a, None, id, 31).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_perfect_block_answers_the_swing_when_it_lands() {
        let (on, by) = (EntityId(1), EntityId(2));
        let events = [
            sim::Event::Blocked {
                by,
                on,
                ability: play::AbilityId(10),
                amount: 0,
                perfect: true,
            },
            sim::Event::Staggered {
                who: by,
                until: 900,
            },
            sim::Event::Staggered {
                who: on,
                until: 900,
            },
        ];
        let mut asks = Asks::default();
        asks_from_events(&events, &mut asks);
        let wait = |who, of: fn(&Ask) -> bool| {
            let found = asks.0.iter().find(|(w, ask, _)| *w == who && of(ask));
            found.expect("the ask").2
        };
        let stagger = |ask: &Ask| matches!(ask, Ask::Stagger);
        assert_eq!(wait(by, stagger), Wait::Strike(by));
        assert_eq!(wait(on, stagger), Wait::Seconds(0.0));
        let stop = |ask: &Ask| matches!(ask, Ask::Hitstop(_));
        assert_eq!(wait(on, stop), Wait::Strike(by));

        // The contact takes these over, and leaves the stagger of somebody else.
        asks.wait_for_contact(by, on, true);
        let count =
            |asks: &Asks, of: fn(&Ask) -> bool| asks.0.iter().filter(|(_, ask, _)| of(ask)).count();
        assert_eq!((count(&asks, stop), count(&asks, stagger)), (0, 1));
        let reels = |ask: &Ask| matches!(ask, Ask::BlockContact { reels: true, .. });
        assert_eq!(count(&asks, reels), 1);
        let mut answers = Asks::default();
        BlockContact {
            on,
            by,
            perfect: true,
            reels: true,
            at: None,
        }
        .answers(&mut answers);
        assert_eq!((count(&answers, stop), count(&answers, stagger)), (2, 1));
    }

    #[test]
    fn network_attack_states_play_the_stock_attack() {
        for name in [
            "Attack",
            "Attack4",
            "KillBlow",
            "RangeShoot",
            "RangeFireBig",
        ] {
            assert_eq!(network_attack(name), Some(Role::Attack), "{name}");
        }
        for name in [
            "Parry",
            "OverlayDamage",
            "AttackSpecial",
            "cb_saber_attack_right_1",
        ] {
            assert_eq!(network_attack(name), None, "{name}");
        }
    }

    #[test]
    fn only_plain_swings_and_parries_have_variants() {
        assert_eq!(
            variant_family("cb_saber_attack_right_3"),
            Some("cb_saber_attack_right_")
        );
        for shot in ["cb_rifle_fire_1", "cb_pistol_fire_3", "cb_2pistol_fire_2"] {
            assert_eq!(variant_family(shot), None, "{shot}");
        }
        assert_eq!(
            variant_family("cb_saber_deflect_high_right_1"),
            Some("cb_saber_deflect_high_right_")
        );
        assert_eq!(variant_family("cb_saber_sp2_attack_right_12"), None);
        assert_eq!(variant_family("cb_rifle_fire_big_1"), None);
        assert_eq!(variant_family("cb_saber_hilt_strike"), None);
        assert_eq!(variant_family("cb_attack_4"), Some("cb_attack_"));
        assert_eq!(variant_family("cb_sp_attack_2"), None);
    }

    #[test]
    fn a_clip_fits_its_weapon_or_names_none() {
        assert!(clip_fits("cb_saber_force_sweep", Weapon::Saber));
        assert!(!clip_fits("cb_rifle_fire_1", Weapon::Saber));
        assert!(clip_fits("fp_force_push_1", Weapon::Rifle));
    }

    #[test]
    fn ability_is_attack_filters_heals_buffs_and_passives() {
        let mut atk = sim::AbilityDef::instant(ability("creature.bite"), 150, 500);
        atk.target_rule = sim::TargetRule::Enemy;
        assert!(ability_is_attack(&atk));

        let mut heal = sim::AbilityDef::healing(
            ability("creature.heal"),
            sim::Heal {
                coefficient: 1.0,
                standard_health: 1000.0,
                share: (0.1, 0.2),
            },
            500,
        );
        heal.target_rule = sim::TargetRule::Friendly;
        assert!(!ability_is_attack(&heal));

        let mut self_buff = sim::AbilityDef::instant(ability("creature.enrage"), 0, 500);
        self_buff.target_rule = sim::TargetRule::SelfOrNone;
        assert!(!ability_is_attack(&self_buff));

        let mut friendly_buff = sim::AbilityDef::instant(ability("creature.guard"), 0, 500);
        friendly_buff.target_rule = sim::TargetRule::Friendly;
        assert!(!ability_is_attack(&friendly_buff));
    }

    #[test]
    fn creature_role_attack_fallback_respects_ability_classification_and_scripts() {
        let empty = std::collections::BTreeSet::new();
        let mut sets = Sets::from_clips(&empty, Weapon::Unarmed);
        sets.creature = true;
        let basic_npc = ability(swtor_combat_data::arsenal::NPC_MELEE_BASIC);
        let generic = ability("creature.generic_ability");
        let heal_id = ability("creature.heal");
        let buff_id = ability("creature.buff");
        let use_id = ability("creature.interact");

        let mut atk = sim::AbilityDef::instant(generic, 100, 500);
        atk.target_rule = sim::TargetRule::Enemy;
        let mut heal = sim::AbilityDef::healing(
            heal_id,
            sim::Heal {
                coefficient: 1.0,
                standard_health: 1000.0,
                share: (0.1, 0.2),
            },
            500,
        );
        heal.target_rule = sim::TargetRule::Friendly;

        let mut offensive_map = HashMap::new();
        offensive_map.insert(generic, ability_is_attack(&atk));
        offensive_map.insert(heal_id, ability_is_attack(&heal));

        // 1. abl.flurry.npc.melee falls back to Role::Attack even without script actions.
        assert!(creature_attack_fallback(
            Ask::Ability(basic_npc),
            basic_npc,
            sets.creature,
            &[],
            &offensive_map,
        ));
        // 2. Creature offensive ability falls back to Role::Attack.
        assert!(creature_attack_fallback(
            Ask::Ability(generic),
            generic,
            sets.creature,
            &[],
            &offensive_map,
        ));
        // 3. Creature heal / buff / self-cast / Use does NOT fall back to Role::Attack.
        assert!(!creature_attack_fallback(
            Ask::Ability(heal_id),
            heal_id,
            sets.creature,
            &[ScriptAction {
                who: EntityId(1),
                ability: heal_id,
                action: "Heal".into(),
                choices: Vec::new(),
            }],
            &offensive_map,
        ));
        assert!(!creature_attack_fallback(
            Ask::Ability(buff_id),
            buff_id,
            sets.creature,
            &[ScriptAction {
                who: EntityId(1),
                ability: buff_id,
                action: "Buff".into(),
                choices: Vec::new(),
            }],
            &offensive_map,
        ));
        // 4. Animationless / passive trigger with no script actions and no offensive ability def does NOT fall back.
        assert!(!creature_attack_fallback(
            Ask::Ability(ability("creature.passive_aura")),
            ability("creature.passive_aura"),
            sets.creature,
            &[],
            &offensive_map,
        ));
        // 5. Ask::Use never triggers combat Role::Attack fallback.
        assert!(!creature_attack_fallback(
            Ask::Use(use_id),
            use_id,
            sets.creature,
            &[ScriptAction {
                who: EntityId(1),
                ability: use_id,
                action: "Use".into(),
                choices: Vec::new(),
            }],
            &offensive_map,
        ));
    }

    #[test]
    fn defensive_reaction_matches_block_deflect_parry_and_dodge() {
        assert!(is_defensive_reaction("Block"));
        assert!(is_defensive_reaction("Deflect"));
        assert!(is_defensive_reaction("Parry"));
        assert!(is_defensive_reaction("Dodge"));
        assert!(is_defensive_reaction("OverlayBlock"));
        assert!(!is_defensive_reaction("OverlayDamage"));
        assert!(!is_defensive_reaction("KillBlow"));
    }

    #[test]
    fn a_weapons_kind_comes_from_its_model_name() {
        let kind = |p: &str, slot: &str| weapon_from_model(p, slot);
        assert_eq!(
            kind("/art/x/saber_low03_a01_v01.gr2", "mainhand"),
            Weapon::Saber
        );
        assert_eq!(
            kind("/art/x/rifle_high03_a02_v01.gr2", "ranged"),
            Weapon::Rifle
        );
        assert_eq!(kind("/art/x/saberstaff_a01.gr2", "mainhand"), Weapon::Staff);
        assert_eq!(kind("/art/x/something.gr2", "ranged"), Weapon::Pistol);
        assert_eq!(
            stow_socket(Weapon::Rifle, false),
            Some("socket_weapon_back_left")
        );
        assert_eq!(stow_socket(Weapon::Unarmed, false), None);
    }

    #[test]
    fn the_starting_blade_and_staff_are_melee_weapons() {
        for file in [
            "electroblade_low05_a01_v01.gr2",
            "electrostaff_low01_a01_v01.gr2",
            "vibroknife_low01_a01_v01.gr2",
            "saber_low03_a01_v01.gr2",
        ] {
            assert!(melee_model(file), "{file}");
        }
        for file in [
            "blaster_low06_a01_v02.gr2",
            "rifle_sniperlow02_a01_v02.gr2",
            "assaultcannon_high36_a01_v01.gr2",
        ] {
            assert!(!melee_model(file), "{file}");
        }
    }

    #[test]
    fn a_stowed_weapon_hangs_where_its_own_data_says() {
        use fmt_swtor::gom::outfits::WeaponAppearanceEntry;
        use swtor_world::appearance::WeaponStow;
        let bones = [
            "socket_saber_left",
            "socket_staff_back_right",
            "socket_weapon_back_right",
            "socket_weapon_back_left_upper",
        ];
        let bone = |s: &str| bones.iter().position(|b| *b == s);
        // `mtx.weapon.dualsaber.mtx41_a01_v01`'s row: a dual saber at the belt.
        let dual = WeaponAppearanceEntry {
            bone_name: Some("socket_saber".into()),
            stowed_offset: [0.0, 0.0, 0.016],
            stowed_scale: [0.0, 0.0, -0.25],
            ..Default::default()
        };
        let stow = WeaponStow::from_row(&dual, false);
        let (joint, at, shown) =
            stow_place(stow.as_ref(), Weapon::Staff, false, false, bone).unwrap();
        assert_eq!(bones[joint], "socket_saber_left");
        assert!((at.translation.z - 0.16).abs() < 1e-5 && shown);
        assert_eq!(at.scale, Vec3::new(1.0, 1.0, 0.75));
        // A vibrosword's off hand has a socket of its own, and a scale of
        // -100 hides the weapon.
        let sword = WeaponAppearanceEntry {
            bone_name: Some("socket_weapon_back_right".into()),
            offhand_bone_name: Some("socket_weapon_back_left_upper".into()),
            stowed_scale: [-100.0; 3],
            ..Default::default()
        };
        let stow = WeaponStow::from_row(&sword, true);
        let (joint, _, shown) = stow_place(stow.as_ref(), Weapon::Saber, true, true, bone).unwrap();
        assert_eq!(bones[joint], "socket_weapon_back_left_upper");
        assert!(!shown);
        // Without a row the weapon's kind decides.
        let (joint, at, _) = stow_place(None, Weapon::Staff, false, false, bone).unwrap();
        assert_eq!(bones[joint], "socket_staff_back_right");
        assert_eq!(at, Transform::IDENTITY);
    }
}

/// One body's driver, its clip sets and its stance blend.
pub(crate) fn driver_log_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("OPENHERO_DRIVER_LOG").is_ok_and(|v| v == "1"))
}

#[derive(Component)]
pub struct Driven {
    pub driver: Driver,
    sets: Arc<Sets>,
    stance: Stance,
    /// The pose the legs had before a stance change, and how far through
    /// its fade they are.
    fade: Option<(Vec<viewer::model::LocalBone>, f32)>,
    /// The last frame's pose, kept for a stance change's fade.
    last: Option<Vec<viewer::model::LocalBone>>,
    /// Whether `Driven::apply` ran on the previous frame.
    applied_last_frame: bool,
    /// Previous frame's movement blend weights, used to sample the old stance's
    /// pose when a stance change happens after `apply` was skipped.
    prev_weights: [f32; 5],
    /// Previous frame's movement phase.
    prev_phase: f32,
    last_facing: Option<f32>,
    /// The upper-body mask for this body's skeleton.
    upper_mask: Option<Vec<bool>>,
    /// The latest pose the driver returned.
    pub pose: Option<Pose>,
    /// Varies which death clip a body plays and which way it falls.
    seed: u32,
    /// The sim id the body stands for, for the log.
    id: u32,
    /// The basic attack variant played last, so the next one differs.
    last_variant: Option<String>,
    /// The reaction clip played last over the guard, so the next one differs.
    last_guard_reaction: Option<String>,
    /// The attacks this body has just blocked, and the seconds left in which
    /// their scripts' own parry is not played as well.
    blocked: Vec<(EntityId, play::AbilityId, f32)>,
    /// The last line `OPENHERO_DRIVER_LOG=1` printed for this body.
    logged: Option<String>,
    /// When the blow of the last ability's clip lands, in seconds from the
    /// clip's start. It is set by every ability ask, and `None` when the
    /// clip lands no blow.
    pub strike: Option<f32>,
    /// Every shot of the last ability's clip.
    pub fires: Vec<Shot>,
    /// Additional ranged shots queued by [`Self::advance_flurry`] this frame.
    /// Each is timed from the start of the clip that the blow replays.
    pub flurry_bolts: Vec<(play::AbilityId, Shot)>,
    /// The jolts of the blaster bolts that hit the body.
    pub jolts: crate::jolt::Jolts,
    /// Whether the body was moving on the ground on the most recent step.
    pub moving: bool,
    /// The clip the last ability ask played, for the log and for the
    /// defender's choice of defence.
    pub ability_clip: Option<String>,
    /// Last `(stance, weapon)` pair prewarmed on `ClipBank`.
    prewarmed_weapon_stance: Option<(Stance, Weapon)>,
    /// The ability bar, the weapon and the script revision that
    /// [`Self::prewarm_abilities`] last loaded clips for.
    prewarmed_abilities: Option<(Vec<play::AbilityId>, Weapon, u64)>,
    /// The legs still use the body's plain set because the clips of the
    /// stance's own set are decoding.
    set_pending: bool,
    /// The overlay the body plays on top of everything else (a damage
    /// reaction): its clip, its time and its length.
    pub overlay: Option<(String, f32, f32)>,
    /// The action of the ability the body last started, which a flurry's
    /// later blows replay.
    pub ability_action: Option<(play::AbilityId, String)>,
    /// The flurry the body is playing, if any.
    pub flurry: Option<Flurry>,
    /// Whether the body's current use already started its flurry. Each
    /// blow's hit reaches the body, and only the first one starts it.
    pub flurry_started: bool,
    /// The script caster animations sent to this body this frame, not yet
    /// played.
    pub script_actions: Vec<ScriptAction>,
    /// The body's unit has a cast or channel running this frame. A looping
    /// script clip loops only then; otherwise it plays one pass, because
    /// nothing in the fight would end it (inferred).
    pub activating: bool,
    /// The direction of the unit's target this frame, in degrees from where
    /// the body faces, positive to the left. `None` when it has no target.
    pub target_bearing: Option<f32>,
    /// How many of its own network actions the body has resolved, which
    /// picks the stroke and the hand of the next swing.
    swings: u32,
    /// The notes given out so far for the clip on the full-body layer.
    prev_full_event: Option<LayerNotes>,
    /// The notes given out so far for the clip on the upper-body layer.
    prev_upper_event: Option<LayerNotes>,
    /// The part of its clip that the player's latest shot plays, when the attack
    /// fires one shot at a time.
    shot_cut: Option<ShotCut>,
    /// The part that the shot before it played. Its layer can still be under
    /// the new one.
    cut_before: Option<ShotCut>,
    /// Previous locomotion phase time, for footstep clip-event dispatch.
    pub prev_loco_time: Option<(String, f32)>,
    /// Reusable local-pose scratch buffer for [`Driven::apply`].
    sample_scratch: Vec<viewer::model::LocalBone>,
    /// Per-ability offensive classification pushed from `sim::AbilityDef` when available.
    offensive_abilities: HashMap<play::AbilityId, bool>,
    /// The timed poses (guard, roll dodge, heavy charge, bash, cover roll, raised gun, hitstop).
    pub action: crate::action_anim::ActionAnimState,
    /// Optional body-relative roll direction computed by `animate_skinned_bodies`.
    pub roll_dir: Option<crate::action_anim::RollDir>,
    /// What the simulation last said about this body's cover and aim. `None`
    /// until the first frame.
    cover: Option<CoverSeen>,
    /// The cover pose the movement set was built for.
    cover_pose: CoverPose,
    /// The start of the leap to a cover spot that the body last rolled for,
    /// so that each leap starts one roll.
    cover_roll: Option<u64>,
    /// How many times the body has taken cover, which varies its crouch.
    covers_taken: u32,
    /// Seconds the body still stays up after its last shot.
    rise_left: f32,
    /// How far up the player's chest leans, in degrees, when the camera and
    /// not a target decides it. It eases, so an attack does not jerk the chest.
    pub chest_pitch: f32,
    /// The weapon whose cover clips were last loaded ahead of time.
    prewarmed_cover: Option<Weapon>,
    /// The set that stands in while the stance's own set decodes.
    stand_in: Option<Arc<AnimationSet>>,
}

/// Whether a [`sim::AbilityDef`] represents an offensive attack ability rather
/// than a heal, defensive cooldown, self-buff, or animationless passive.
pub fn ability_is_attack(def: &sim::AbilityDef) -> bool {
    if def.heal.is_some() || def.regen > 0 || def.guard.is_some() || def.stealth {
        return false;
    }
    if def.damage > 0 || def.formula.is_some() || !def.off_hand.is_empty() {
        return true;
    }
    if matches!(
        def.target_rule,
        sim::TargetRule::Friendly | sim::TargetRule::SelfOrNone | sim::TargetRule::SelfMovement
    ) && def.aoe == sim::AoE::None
    {
        return false;
    }
    def.target_rule == sim::TargetRule::Enemy
        || def.taunt
        || def.stun > 0
        || def.slow.is_some()
        || def.interrupts > 0
        || def.pull
        || def.debuff.is_some()
}

/// Whether the scripts of `id` make every shot of a burst themselves. They
/// launch the shots, or they play the shooting animation again for each one.
fn script_repeats_shots(id: play::AbilityId) -> bool {
    crate::fx::ability_shots_scripted(id)
        || crate::fx::ability_scripts(id)
            .iter()
            .any(|p| p.script.replays_appearance)
}

/// Whether an attack with `def` may go along the crosshair and strike nobody.
/// These are the same abilities for which the fight sets
/// [`viewer::state::Game::free_shot`].
fn goes_free(w: &sim::World, def: &sim::AbilityDef) -> bool {
    let on_the_ground = matches!(
        def.target_rule,
        sim::TargetRule::GroundAoE | sim::TargetRule::PersistentGround
    ) || matches!(def.aoe, sim::AoE::GroundCircle { .. });
    w.does_damage(def)
        && def.range > 0
        && def.heal.is_none()
        && !def.leap
        && !def.pull
        && def.target_rule != sim::TargetRule::Friendly
        && !on_the_ground
}

/// Where `who`'s attack with `ability` goes when it has no target. Only the
/// player's attacks can go without one. `Game::free_shot` stays set until the
/// player's next attack with a target, so an ability that is not such an
/// attack, for example a heal, gets `None` here.
pub fn free_shot(
    g: &viewer::state::Game,
    who: EntityId,
    ability: play::AbilityId,
) -> Option<viewer::state::FreeShot> {
    let shot = g.free_shot.filter(|_| who == viewer::PLAYER)?;
    g.world
        .ability(ability)
        .is_some_and(|def| goes_free(&g.world, def))
        .then_some(shot)
}

/// The ability that the player is using now. `asked` is one that they started
/// this frame. Without one, it is the running cast or channel, or else the one
/// whose animation still plays.
fn used_now(g: &viewer::state::Game, asked: Option<play::AbilityId>) -> Option<play::AbilityId> {
    asked
        .or_else(|| {
            let act = g.world.unit(viewer::PLAYER)?.caster.activating?;
            g.world.abilities.get(act.ability as usize).map(|d| d.id)
        })
        .or_else(|| crate::fx::caster_action(viewer::PLAYER))
}

/// The unit that the player's attack strikes when the attack went along the
/// crosshair. It takes the place of the player's target while that attack
/// plays, because the target may be somebody else.
pub fn struck_now(g: &viewer::state::Game, asked: Option<play::AbilityId>) -> Option<EntityId> {
    let (ability, struck) = g.struck_along?;
    (used_now(g, asked) == Some(ability)).then_some(struck)
}

/// Where the attack that the player is making now goes when it has no target.
/// `asked` is an ability that the player started this frame. This is `None` as
/// soon as the attack's animation is over.
pub fn free_attack(
    g: &viewer::state::Game,
    asked: Option<play::AbilityId>,
) -> Option<viewer::state::FreeShot> {
    g.free_shot?;
    free_shot(g, viewer::PLAYER, used_now(g, asked)?)
}

fn is_non_offensive_action(action: &str) -> bool {
    let lower = action.to_ascii_lowercase();
    lower.contains("heal")
        || lower.contains("buff")
        || lower.contains("meditate")
        || lower.contains("stealth")
        || lower.contains("recover")
        || lower.contains("recharge")
}

fn creature_attack_fallback(
    ask: Ask,
    id: play::AbilityId,
    creature: bool,
    mine: &[ScriptAction],
    offensive_abilities: &HashMap<play::AbilityId, bool>,
) -> bool {
    if !creature || !matches!(ask, Ask::Ability(_)) {
        return false;
    }
    let is_basic_npc = id == ability(swtor_combat_data::arsenal::NPC_MELEE_BASIC)
        || id == ability(swtor_combat_data::arsenal::NPC_RANGED_BASIC);
    if let Some(&known) = offensive_abilities.get(&id) {
        return known;
    }
    is_basic_npc || (!mine.is_empty() && !mine.iter().all(|a| is_non_offensive_action(&a.action)))
}

impl Driven {
    /// A driver for a body of `set`'s type, holding `weapon`.
    pub fn new(
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
        weapon: Weapon,
        seed: u32,
    ) -> Self {
        let clips = bank.folder_clips(install, &set.folder);
        let sets = Sets::from_clips(&clips, weapon);
        // A creature's or droid's reactions play on its whole body: a
        // rancor or an acklay has a spine bone, but no upper body that
        // moves on its own over walking legs.
        let upper_mask = if sets.creature {
            None
        } else {
            viewer::blend::BoneMask::UpperBody
                .resolve_compiled(&set.compiled)
                .map(|mask| mask.to_vec())
        };
        Driven {
            driver: Driver::new(weapon, seed),
            sets: Arc::new(sets),
            stance: Stance::Normal,
            fade: None,
            last: None,
            applied_last_frame: false,
            prev_weights: [1.0, 0.0, 0.0, 0.0, 0.0],
            prev_phase: 0.0,
            last_facing: None,
            upper_mask,
            pose: None,
            seed,
            id: seed,
            last_variant: None,
            last_guard_reaction: None,
            blocked: Vec::new(),
            logged: None,
            strike: None,
            fires: Vec::new(),
            flurry_bolts: Vec::new(),
            jolts: Default::default(),
            moving: false,
            ability_clip: None,
            prewarmed_weapon_stance: None,
            prewarmed_abilities: None,
            set_pending: false,
            overlay: None,
            ability_action: None,
            flurry: None,
            flurry_started: false,
            script_actions: Vec::new(),
            activating: false,
            target_bearing: None,
            swings: 0,
            prev_full_event: None,
            prev_upper_event: None,
            shot_cut: None,
            cut_before: None,
            prev_loco_time: None,
            sample_scratch: Vec::with_capacity(set.compiled.bone_count),
            offensive_abilities: HashMap::new(),
            action: crate::action_anim::ActionAnimState::default(),
            roll_dir: None,
            cover: None,
            cover_pose: CoverPose::Stand,
            cover_roll: None,
            covers_taken: seed,
            rise_left: 0.0,
            chest_pitch: 0.0,
            prewarmed_cover: None,
            stand_in: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(set: &AnimationSet, weapon: Weapon, seed: u32) -> Self {
        let upper_mask = viewer::blend::BoneMask::UpperBody
            .resolve_compiled(&set.compiled)
            .map(|mask| mask.to_vec());
        Driven {
            driver: Driver::new(weapon, seed),
            sets: Arc::new(Sets::from_clips(&BTreeSet::new(), weapon)),
            stance: Stance::Normal,
            fade: None,
            last: None,
            applied_last_frame: false,
            prev_weights: [1.0, 0.0, 0.0, 0.0, 0.0],
            prev_phase: 0.0,
            last_facing: None,
            upper_mask,
            pose: None,
            seed,
            id: seed,
            last_variant: None,
            last_guard_reaction: None,
            blocked: Vec::new(),
            logged: None,
            strike: None,
            fires: Vec::new(),
            flurry_bolts: Vec::new(),
            jolts: Default::default(),
            moving: false,
            ability_clip: None,
            prewarmed_weapon_stance: None,
            prewarmed_abilities: None,
            set_pending: false,
            overlay: None,
            ability_action: None,
            flurry: None,
            flurry_started: false,
            script_actions: Vec::new(),
            activating: false,
            target_bearing: None,
            swings: 0,
            prev_full_event: None,
            prev_upper_event: None,
            shot_cut: None,
            cut_before: None,
            prev_loco_time: None,
            sample_scratch: Vec::with_capacity(set.compiled.bone_count),
            offensive_abilities: HashMap::new(),
            action: crate::action_anim::ActionAnimState::default(),
            roll_dir: None,
            cover: None,
            cover_pose: CoverPose::Stand,
            cover_roll: None,
            covers_taken: seed,
            rise_left: 0.0,
            chest_pitch: 0.0,
            prewarmed_cover: None,
            stand_in: None,
        }
    }

    /// Records whether `ability` is an offensive attack for creature fallback gating.
    pub fn set_ability_offensive(&mut self, ability: play::AbilityId, offensive: bool) {
        self.offensive_abilities.insert(ability, offensive);
    }

    /// Returns the body's resolved clip sets.
    pub fn sets(&self) -> &Sets {
        &self.sets
    }

    /// Updates `prev_loco_time` in place for `role` without allocating when the
    /// clip name buffer already has capacity.
    pub fn record_loco_time(&mut self, role: Role, cur_t: f32) {
        let clip_name = self
            .sets
            .clip(self.driver.stance(), role)
            .unwrap_or("mv_run_forward");
        match &mut self.prev_loco_time {
            Some((prev_name, prev_t)) => {
                if prev_name != clip_name {
                    prev_name.clear();
                    prev_name.push_str(clip_name);
                }
                *prev_t = cur_t;
            }
            None => self.prev_loco_time = Some((clip_name.to_string(), cur_t)),
        }
    }

    /// Records the movement blend weights and phase used on this frame so a
    /// future stance change can reconstruct the pre-transition pose even when
    /// `Driven::apply` was skipped while idling.
    pub fn record_movement(&mut self, weights: [f32; 5], phase: f32) {
        self.prev_weights = weights;
        self.prev_phase = phase;
    }

    /// Whether any driver layer (stance fade, overlay, turn, full-body,
    /// upper-body, ragdoll, aim pitch, or combat facial expression) is
    /// currently active on this body. When false, idle bodies can share the
    /// global posed cache instead of posing into per-body scratch.
    pub fn has_active_layers(&self) -> bool {
        self.action.is_active()
            || self.fade.is_some()
            || self.overlay.is_some()
            || self.pose.as_ref().is_some_and(|p| {
                p.turn.is_some()
                    || p.full_prev.is_some()
                    || p.full.is_some()
                    || p.upper_prev.is_some()
                    || p.upper.is_some()
                    || p.ragdoll.is_some()
                    || p.ik.aim_pitch.abs() > 1e-4
                    || p.facial.intensity > 1e-3
            })
    }

    /// Whether the body fights, acts, reacts or is down, so that it cannot
    /// keep an idle the area gave it.
    pub fn is_acting(&self) -> bool {
        self.activating
            || self.action.is_active()
            || self.overlay.is_some()
            || self.driver.dead()
            || self.driver.stunned()
            || matches!(self.driver.stance(), Stance::Combat(_))
            || self
                .pose
                .as_ref()
                .is_some_and(|p| p.full.is_some() || p.upper.is_some() || p.ragdoll.is_some())
    }

    /// Starts loading the clips of the abilities in `bar`. It does the work
    /// only when the bar, the weapon or the known ability scripts changed.
    pub fn prewarm_abilities(
        &mut self,
        bar: &[play::AbilityId],
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        let weapon = self.driver.weapon;
        let revision = crate::fx::ability_scripts_revision();
        if self
            .prewarmed_abilities
            .as_ref()
            .is_some_and(|(b, w, r)| b == bar && *w == weapon && *r == revision)
        {
            return;
        }
        self.prewarmed_abilities = Some((bar.to_vec(), weapon, revision));
        bank.prewarm_abilities(install, set, weapon, bar);
    }

    /// An ability is about to play `clip`. When it is the player's attack that
    /// fires one shot at a time, only the part of that shot plays.
    fn cut_to_player_shot(
        &mut self,
        ability: play::AbilityId,
        clip: &mut ActionClip,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        folder: &str,
    ) {
        let number = (self.id == viewer::PLAYER.0 && !clip.looped)
            .then(|| player_shot_of(ability))
            .flatten();
        let mut cut = number.and_then(|number| {
            let facts = bank.facts(install, folder, &clip.clip)?;
            ShotCut::of(&clip.clip, &facts, number)
        });
        if let Some(cut) = &mut cut {
            cut.fit_clip(clip);
            let layer = self.pose.as_ref().and_then(|pose| {
                if clip.full_body {
                    pose.full.as_ref()
                } else {
                    pose.upper.as_ref()
                }
            });
            cut.weight = layer.map_or(0.0, |play| play.weight);
            // The next shot can lie later in the same clip. Its notes begin anew
            // all the same.
            for notes in [&mut self.prev_full_event, &mut self.prev_upper_event]
                .into_iter()
                .flatten()
                .filter(|notes| notes.clip == clip.clip)
            {
                notes.seen = f32::INFINITY;
            }
        }
        self.cut_before = std::mem::replace(&mut self.shot_cut, cut);
    }

    /// Makes `name` the ability clip: takes its blow and shot times at once
    /// and starts decoding its pose.
    fn set_ability_clip(
        &mut self,
        name: String,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        let facts = bank.facts(install, &set.folder, &name);
        self.strike = facts.as_ref().and_then(|f| f.strike);
        self.fires = facts.map(|f| f.fires.clone()).unwrap_or_default();
        // A part of a clip has one shot, timed from where the part starts.
        if let Some(cut) = self.shot_cut.as_ref().filter(|cut| cut.clip == name) {
            self.fires = vec![Shot {
                at: cut.shot.at - cut.start,
                ..cut.shot
            }];
            self.strike = self.strike.map(|at| (at - cut.start).max(0.0));
        }
        let _ = bank.clip(install, &set.folder, &set.skeleton, &name);
        self.ability_clip = Some(name);
    }

    /// Hands the driver one ask from the fight.
    pub fn ask(
        &mut self,
        ask: Ask,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        if matches!(ask, Ask::Fight) && matches!(self.driver.stance(), Stance::Combat(_)) {
            return;
        }
        let folder = set.folder.as_str();
        let skeleton = &set.skeleton;
        let present = bank.folder_clips(install, folder);
        // A creature or droid has no upper body to split off, so its
        // attacks play on its whole body.
        let creature = self.sets.creature;
        // The ability clip this ask plays, whose blow the target waits for.
        let mut chosen: Option<String> = None;
        let is_ability_or_use = matches!(ask, Ask::Ability(_) | Ask::Use(_));
        if is_ability_or_use {
            self.strike = None;
            self.fires.clear();
            self.ability_clip = None;
        }
        let mut request = {
            let mut lengths = |name: &str| bank.length(install, folder, skeleton, name);
            match ask {
                Ask::Fight => Request::EnterCombat,
                Ask::Holster => Request::ToggleWeapon,
                Ask::Stop => Request::StopAction,
                Ask::Die => Request::Die {
                    on_back: self.seed.is_multiple_of(2),
                    clip: None,
                },
                Ask::Stun { kind, duration } => {
                    let (s, l, e) = swtor_world::clipset::incap_clips(kind);
                    Request::Stun {
                        start: s.to_string(),
                        loop_clip: l.to_string(),
                        end: e.to_string(),
                        duration,
                    }
                }
                Ask::EndStun => Request::EndStun,
                Ask::KnockDown { on_back } => Request::KnockDown { on_back },
                Ask::Stagger => Request::Stagger,
                Ask::SetCover(on) => Request::SetCover(on),
                Ask::SetStealth(on) => Request::SetStealth(on),
                // It needs the attacker's side, so `animate_skinned_bodies` gives
                // it to [`Self::turn_bolt`] or [`Self::block_hit`].
                Ask::BlockReaction { .. } | Ask::BlockContact { .. } => return,
                Ask::RollDodge { dir, duration_secs } => {
                    let roll_dir = self
                        .roll_dir
                        .take()
                        .unwrap_or_else(|| crate::action_anim::RollDir::from_sim_dir(dir, Vec3::Z));
                    self.action.start_roll_dodge(
                        &present,
                        self.driver.weapon,
                        roll_dir,
                        duration_secs,
                    );
                    return;
                }
                Ask::Bash => {
                    self.action
                        .start_bash(&present, &self.sets, self.driver.weapon);
                    return;
                }
                Ask::HeavyRelease { full } => {
                    self.action
                        .start_heavy_release(&present, &self.sets, self.driver.weapon, full);
                    return;
                }
                Ask::Hitstop(secs) => {
                    self.action.trigger_hitstop(secs);
                    return;
                }
                Ask::Ability(id) | Ask::Use(id) => {
                    // The ability's own clip comes from its appearance scripts:
                    // the runner has already sent this use's caster animations.
                    // The first one that fits the body's weapon plays, and the
                    // rest of this use's step-one animations are dropped.
                    let mine: Vec<ScriptAction> = {
                        let (mine, rest) = std::mem::take(&mut self.script_actions)
                            .into_iter()
                            .partition(|a: &ScriptAction| a.ability == id);
                        self.script_actions = rest;
                        mine
                    };
                    // A new ability ends any flurry still playing.
                    self.flurry = None;
                    self.flurry_started = false;
                    self.ability_action = None;
                    let picked = mine
                        .iter()
                        .find_map(|a| {
                            pick_clip(&a.choices, self.driver.weapon, &mut lengths)
                                .map(|p| (p, a.action.clone()))
                        })
                        .or_else(|| {
                            mine.iter().find_map(|a| {
                                self.network_choice(&a.action, None, install, set, &mut lengths)
                                    .map(|p| (p, a.action.clone()))
                            })
                        })
                        .map(|(p, action)| {
                            self.ability_action = Some((id, action));
                            p
                        });
                    let way = self.swing_along_keys(id, None, &mut lengths);
                    // Legacy: an action that names a state of the animation
                    // network, such as the NPC flurry's `Attack`, has no clip
                    // OpenHero can read yet, so it plays the weapon's stock
                    // attack instead.
                    let stock = arena_role(id)
                        .or_else(|| {
                            mine.iter()
                                .flat_map(|a| a.choices.iter())
                                .find_map(|c| network_attack(&c.clip))
                                .map(|role| (role, false))
                        })
                        .or_else(|| {
                            creature_attack_fallback(
                                ask,
                                id,
                                creature,
                                &mine,
                                &self.offensive_abilities,
                            )
                            .then_some((Role::Attack, true))
                        });
                    match (picked, stock) {
                        (Some((choice, length)), _) => {
                            let (name, length) = match way {
                                Some(along) => along,
                                None => vary(
                                    choice.clip.clone(),
                                    length,
                                    &present,
                                    &mut lengths,
                                    &mut self.seed,
                                    &mut self.last_variant,
                                ),
                            };
                            chosen = Some(name.clone());
                            let clip =
                                script_clip(&choice, name, length, creature, self.activating);
                            if matches!(ask, Ask::Use(_)) {
                                Request::Use(clip)
                            } else {
                                Request::Action(clip)
                            }
                        }
                        (None, Some(role)) => {
                            match self.arena_clip(role, creature, &present, &mut lengths) {
                                Some((name, clip)) => {
                                    chosen = Some(name);
                                    Request::Action(clip)
                                }
                                None => return,
                            }
                        }
                        (None, None) => {
                            if driver_log_enabled() {
                                eprintln!(
                                    "driver #{}: no script clip of ability {} fits a {:?} body",
                                    self.id, id.0, self.driver.weapon
                                );
                            }
                            // An attack without a clip still draws the
                            // weapon now, and not when its first hit lands.
                            if !matches!(ask, Ask::Ability(_))
                                || self.offensive_abilities.get(&id) != Some(&true)
                            {
                                return;
                            }
                            Request::EnterCombat
                        }
                    }
                }
            }
        };
        if let Ask::Ability(id) | Ask::Use(id) = ask
            && let Request::Action(clip) | Request::Use(clip) = &mut request
        {
            self.cut_to_player_shot(id, clip, bank, install, folder);
        }
        let bank = std::cell::RefCell::new(bank);
        let known = |name: &str| bank.borrow_mut().length(install, folder, skeleton, name);
        if self.id == viewer::PLAYER.0
            && is_ability_or_use
            && !matches!(request, Request::EnterCombat)
        {
            self.overlay = None;
        }
        self.driver.request(request, &self.sets, &known);
        // The effects of an ability's appearance wait for its animation.
        match ask {
            Ask::Ability(id) | Ask::Use(id) if chosen.is_some() => {
                crate::fx::caster_action_started(play::EntityId(self.id), id);
            }
            Ask::Die | Ask::Stun { .. } | Ask::KnockDown { .. } => {
                crate::fx::caster_action_finished(play::EntityId(self.id), true);
            }
            _ => {}
        }
        if let Some(name) = chosen {
            self.set_ability_clip(name, bank.into_inner(), install, set);
        }
    }

    /// The clip a practice-arena ability plays for its combat role, with
    /// its name. A body with a gun has no Force powers or saber charge to
    /// play, so it fires its heavy shot instead. A role the body has no clip
    /// for (a creature has no Force powers) plays the plain attack.
    fn arena_clip(
        &mut self,
        (mut role, mut full_body): (Role, bool),
        creature: bool,
        present: &BTreeSet<String>,
        lengths: &mut impl FnMut(&str) -> Option<f32>,
    ) -> Option<(String, ActionClip)> {
        if shoots(self.driver.weapon)
            && matches!(role, Role::ForcePush | Role::ForceLightning | Role::Charge)
        {
            role = Role::Special1;
            full_body = false;
        }
        let stance = Stance::Combat(self.driver.weapon);
        let name = self
            .sets
            .clip(stance, role)
            .or_else(|| self.sets.clip(stance, Role::Attack))
            .map(str::to_string)?;
        full_body |= creature;
        let length = lengths(&name)?;
        let (name, length) = vary(
            name,
            length,
            present,
            lengths,
            &mut self.seed,
            &mut self.last_variant,
        );
        let mut clip = ActionClip::once(&name, length);
        clip.full_body = full_body;
        clip.locked = full_body;
        Some((name, clip))
    }

    /// Plays the script caster animations sent to this body this frame that
    /// no use took: a later step of a running script, such as a channel's
    /// loop after its start, or a cast's end. The first one that fits the
    /// body's weapon plays.
    pub fn play_script_actions(
        &mut self,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        let actions = std::mem::take(&mut self.script_actions);
        if actions.is_empty() || self.driver.dead() {
            return;
        }
        let folder = set.folder.as_str();
        let skeleton = &set.skeleton;
        let creature = self.sets.creature;
        let weapon = self.driver.weapon;
        let picked = actions.iter().find_map(|a| {
            let mut lengths = |name: &str| bank.length(install, folder, skeleton, name);
            pick_clip(&a.choices, weapon, &mut lengths)
                .or_else(|| self.network_choice(&a.action, None, install, set, &mut lengths))
                .map(|(c, l)| (a.ability, c, l))
        });
        let Some((ability, choice, length)) = picked else {
            if driver_log_enabled() {
                eprintln!(
                    "driver #{}: no later script clip fits a {weapon:?} body",
                    self.id
                );
            }
            return;
        };
        let name = choice.clip.clone();
        let mut clip = script_clip(&choice, name.clone(), length, creature, self.activating);
        self.cut_to_player_shot(ability, &mut clip, bank, install, folder);
        // The draw clip's length, for a body that is not yet in combat.
        let bank = std::cell::RefCell::new(bank);
        let known = |n: &str| bank.borrow_mut().length(install, folder, skeleton, n);
        if self.id == viewer::PLAYER.0 {
            self.overlay = None;
        }
        self.driver
            .request(Request::Action(clip), &self.sets, &known);
        crate::fx::caster_action_started(play::EntityId(self.id), ability);
        self.set_ability_clip(name, bank.into_inner(), install, set);
    }

    /// Starts a flurry for a hit of `hit.ability` that lands as `hit.blows`
    /// blows. The body replays the ability's action once for each blow
    /// after the first, with the network's `ChainCounter` input set to the
    /// blow's number, so a chain state such as `Knight|SlashChain` plays its
    /// first, second and third swing. An action without such a state plays
    /// its one clip again. The first blow is the swing already playing; with
    /// the random order on it is played again with its own number.
    ///
    /// A gun's burst whose script shoots needs none of this. Its one clip
    /// fires every shot, or the script itself plays the clip again. A player
    /// who fires one shot at a time needs none of it either, because each later
    /// shot is an ask of its own.
    pub fn start_flurry(
        &mut self,
        hit: &FlurryHit,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        let Some((ability, action)) = self.ability_action.clone() else {
            return;
        };
        if ability != hit.ability || self.driver.dead() || self.flurry_started {
            return;
        }
        self.flurry_started = true;
        if shoots(self.driver.weapon) && script_repeats_shots(ability) {
            return;
        }
        if self.id == viewer::PLAYER.0 && player_shot_of(ability).is_some() {
            return;
        }
        let (Some(table), Some(anim_path)) = (set.actions.as_deref(), set.anim_path.as_deref())
        else {
            return;
        };
        let inputs = reaction_inputs(self.driver.weapon, false, 0.0);
        if !swtor_combat_data::actions::changes_with_blows(
            install, anim_path, table, &action, &inputs,
        ) {
            if shoots(self.driver.weapon) && hit.blows > 1 {
                let covered = self.fires.len().max(1);
                if (hit.blows as usize) > covered {
                    let spacing = swtor_combat_data::effect_program::flurry_spacing_ms(hit.blows)
                        as f32
                        / 1000.0;
                    let left: Vec<u32> = ((covered + 1) as u32..=hit.blows).collect();
                    if driver_log_enabled() {
                        eprintln!(
                            "driver #{}: ranged {action} schedules {} extra flurry shots, {spacing:.2} s apart",
                            self.id,
                            left.len()
                        );
                    }
                    self.flurry = Some(Flurry {
                        ability,
                        action,
                        left,
                        next_in: spacing,
                        spacing,
                    });
                }
            } else if driver_log_enabled() {
                eprintln!(
                    "driver #{}: {action} lands {} blows in its one clip",
                    self.id, hit.blows
                );
            }
            return;
        }
        let random = FLURRY_RANDOM.load(std::sync::atomic::Ordering::Relaxed);
        let mut order = flurry_order(hit.blows, random, &mut self.seed);
        let spacing =
            swtor_combat_data::effect_program::flurry_spacing_ms(hit.blows) as f32 / 1000.0;
        let first = order.remove(0);
        if driver_log_enabled() {
            eprintln!(
                "driver #{}: {action} lands as {} blows, {spacing:.2} s apart, chain order {first} then {order:?}",
                self.id, hit.blows
            );
        }
        self.flurry = Some(Flurry {
            ability,
            action,
            left: order,
            next_in: spacing,
            spacing,
        });
        // A swing along the movement keys already plays.
        if first != 1 && !self.swings_along_keys(hit.ability) {
            self.play_blow(first, false, None, bank, install, set);
        }
    }

    /// Counts a flurry down by `dt` seconds and plays each blow that is due.
    pub fn advance_flurry(
        &mut self,
        dt: f32,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        if self.driver.dead() || self.driver.stunned() {
            self.flurry = None;
            return;
        }
        // A flurry begins with its first hit. Swings that wait for the player
        // are also made when nothing is hit.
        if self.id == viewer::PLAYER.0
            && !self.flurry_started
            && let Some(ability) = self.ability_action.as_ref().map(|(ability, _)| *ability)
            && let Some(blows) = player_swings_of(ability)
        {
            let hit = FlurryHit {
                who: viewer::PLAYER,
                ability,
                blows,
            };
            self.start_flurry(&hit, bank, install, set);
        }
        let Some(f) = self.flurry.as_mut() else {
            return;
        };
        f.next_in -= dt;
        if f.next_in > 0.0 {
            return;
        }
        if f.left.is_empty() {
            self.flurry = None;
            return;
        }
        let mut asked = None;
        if self.id == viewer::PLAYER.0 {
            match take_player_swing(f.ability) {
                NextSwing::Free => {}
                NextSwing::Asked(how) => asked = Some(how),
                NextSwing::Waits => {
                    f.next_in = 0.0;
                    return;
                }
            }
        }
        let chain = f.left.remove(0);
        f.next_in += f.spacing;
        let done = f.left.is_empty();
        self.play_blow(chain, true, asked, bank, install, set);
        if done {
            self.flurry = None;
        }
    }

    /// Whether the player's movement keys choose the swings of `ability`.
    fn swings_along_keys(&self, ability: play::AbilityId) -> bool {
        self.id == viewer::PLAYER.0 && crate::swing_ways::of(ability, None).is_some()
    }

    /// The swing that goes the way of the player's movement keys, with its
    /// length, when they choose the swings of `ability` and the body has one.
    /// Swings that go the same way take turns.
    fn swing_along_keys(
        &mut self,
        ability: play::AbilityId,
        asked: Option<Asked>,
        lengths: &mut impl FnMut(&str) -> Option<f32>,
    ) -> Option<(String, f32)> {
        if self.id != viewer::PLAYER.0 {
            return None;
        }
        let way = crate::swing_ways::of(ability, asked)?;
        let clips = crate::swing_ways::clips(self.driver.weapon, way);
        let first = self.swings as usize;
        let found = (0..clips.len()).find_map(|i| {
            let name = clips[(first + i) % clips.len()];
            lengths(name).map(|length| (name.to_string(), length))
        });
        if found.is_some() {
            self.swings = self.swings.wrapping_add(1);
        }
        if driver_log_enabled() {
            eprintln!("driver #{}: swings {way:?} with {found:?}", self.id);
        }
        found
    }

    /// Plays one blow of the flurry: the ability's action with
    /// `ChainCounter` at `chain`. `asked` is how the player asked for it, if
    /// it waited for them.
    fn play_blow(
        &mut self,
        chain: u32,
        queue_bolt: bool,
        asked: Option<Asked>,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        let Some((ability, action)) = self.ability_action.clone() else {
            return;
        };
        let folder = set.folder.as_str();
        let skeleton = &set.skeleton;
        let mut lengths = |name: &str| bank.length(install, folder, skeleton, name);
        let Some((mut choice, mut length)) =
            self.network_choice(&action, Some(chain), install, set, &mut lengths)
        else {
            return;
        };
        if let Some(along) = self.swing_along_keys(ability, asked, &mut lengths) {
            (choice.clip, length) = along;
        }
        let name = choice.clip.clone();
        let clip = script_clip(
            &choice,
            name.clone(),
            length,
            self.sets.creature,
            self.activating,
        );
        let bank = std::cell::RefCell::new(bank);
        let known = |n: &str| bank.borrow_mut().length(install, folder, skeleton, n);
        if self.id == viewer::PLAYER.0 {
            self.overlay = None;
        }
        self.driver
            .request(Request::Action(clip), &self.sets, &known);
        if driver_log_enabled() {
            eprintln!("driver #{}: blow {chain} of {action} plays {name}", self.id);
        }
        self.set_ability_clip(name, bank.into_inner(), install, set);
        if queue_bolt && shoots(self.driver.weapon) {
            let first = Shot {
                at: 0.0,
                off_hand: false,
            };
            let shot = self.fires.first().copied().unwrap_or(first);
            self.flurry_bolts.push((ability, shot));
        }
    }

    /// The clip the body's own action table and networks give one of its
    /// own actions that names a network state instead of a clip (`Attack`,
    /// `RangeShoot`, `SaberSpecial1Attack1`), with the table's flags and its
    /// length. A random switch in the network picks by its weights.
    fn network_choice(
        &mut self,
        action: &str,
        chain: Option<u32>,
        install: &tor_vfs::Install,
        set: &AnimationSet,
        lengths: &mut impl FnMut(&str) -> Option<f32>,
    ) -> Option<(swtor_combat_data::appearance_script::ClipChoice, f32)> {
        let (Some(table), Some(anim_path)) = (set.actions.as_deref(), set.anim_path.as_deref())
        else {
            return None;
        };
        let mut inputs = caster_inputs(
            self.driver.weapon,
            self.target_bearing.unwrap_or(0.0),
            self.swings,
        );
        inputs.set("MoveSpeed", if self.moving { "1.0" } else { "0.0" });
        if self.cover.is_some_and(|c| c.in_cover) {
            set_cover_inputs(&mut inputs, self.driver.weapon);
        }
        if let Some(n) = chain {
            inputs.set("ChainCounter", &n.to_string());
        }
        let mut pick = weighted_pick(&mut self.seed);
        let resolved = swtor_combat_data::actions::resolve_action(
            install, anim_path, table, action, &inputs, &mut pick,
        )
        .inspect_err(|e| {
            if driver_log_enabled() {
                eprintln!("driver #{}: {action}: {e}", self.id);
            }
        })
        .ok()?;
        let length = lengths(&resolved.clip)?;
        // Only a swing that plays moves on to the next stroke and hand.
        self.swings = self.swings.wrapping_add(1);
        if driver_log_enabled() {
            eprintln!(
                "driver #{}: {action} plays {} (target at {:?} degrees)",
                self.id, resolved.clip, self.target_bearing
            );
        }
        let e = &resolved.action;
        let short_upper = !e.full_body && !e.ambient && length <= 0.75;
        let blend_in = e.blend_in.or(if short_upper { Some(0.05) } else { None });
        let blend_out = e.blend_out.or(if short_upper { Some(0.12) } else { None });
        Some((
            swtor_combat_data::appearance_script::ClipChoice {
                clip: resolved.clip,
                full_body: e.full_body || e.locked,
                locked: e.locked,
                looped: e.ambient,
                blend_in,
                blend_out,
            },
            length,
        ))
    }

    /// Plays a target action an appearance script asked for: a defence, a
    /// damage overlay or another reaction. The clip comes from the body's
    /// own action table and animation networks (see
    /// [`swtor_combat_data::actions::resolve_action`]), for `bearing`, the
    /// attacker's direction in degrees from where the body faces, positive
    /// to the left. A random switch in the network picks by its weights.
    /// Returns the clip that plays.
    ///
    /// An overlay plays on top of every other layer. That covers the
    /// overlay network's clips and any action the script plays as an
    /// overlay, such as a parry. Any other action plays on the upper body,
    /// or the whole body when the table says so, and gives way to the
    /// body's own ability. A locked action (a saber lock's loop or end, a
    /// killing blow) replaces what the body is doing.
    pub fn react(
        &mut self,
        action: &TargetAction,
        bearing: f32,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) -> Option<String> {
        if self.driver.dead() {
            return None;
        }
        // The raised guard lies over the overlay, so a defence plays on the guard
        // itself. A blocked attack has its own reaction, and its script's parry
        // would be a second one.
        if self.action.guards() && plays_on_guard(&action.action) {
            let blocked =
                |b: &(EntityId, play::AbilityId, f32)| b.0 == action.by && b.1 == action.ability;
            if !action.action.eq_ignore_ascii_case("Deflect") && self.blocked.iter().any(blocked) {
                return None;
            }
            return self.react_on_guard(&action.action, bearing, false, 1.0, bank, install, set);
        }
        if self.id == viewer::PLAYER.0
            && is_defensive_reaction(&action.action)
            && (self.driver.swinging()
                || self.activating
                || crate::fx::caster_action_playing(play::EntityId(self.id)))
        {
            return None;
        }
        let (table, _) = (set.actions.as_deref()?, set.anim_path.as_deref()?);
        // Into the fight first, with the draw clip's length known.
        self.ask(Ask::Fight, bank, install, set);
        let resolved = self.resolve_reaction(&action.action, bearing, install, set)?;
        let folder = set.folder.as_str();
        let skeleton = &set.skeleton;
        let length = bank.length(install, folder, skeleton, &resolved.clip)?;
        let entry = &resolved.action;
        let overlay_layer = table
            .symbolics
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(&entry.provider))
            .and_then(|g| g.switch_type.as_deref())
            .is_some_and(|t| t.eq_ignore_ascii_case("overlay"));
        if driver_log_enabled() {
            eprintln!(
                "react: #{} plays {} as {} ({}), attacker #{} at {bearing:.0} degrees",
                self.id,
                action.action,
                resolved.clip,
                resolved.network.as_deref().unwrap_or("table clip"),
                action.by.0
            );
        }
        // A reaction the script plays as an overlay, such as a parry or a
        // dodge, plays on top of the body's own swing, so a body that is
        // attacking still shows it. Only a locked one (a killing blow)
        // replaces what the body is doing (inferred).
        if overlay_layer || (action.overlay && !entry.locked) {
            self.overlay = Some((resolved.clip.clone(), 0.0, length));
            return Some(resolved.clip);
        }
        let mut clip = ActionClip::once(&resolved.clip, length);
        clip.full_body = entry.full_body || self.sets.creature;
        clip.locked = entry.locked;
        clip.looped = entry.ambient;
        clip.blend_in = Some(entry.blend_in.unwrap_or(table.header.blend_in));
        clip.blend_out = Some(entry.blend_out.unwrap_or(table.header.blend_out));
        let none = |_: &str| None;
        let request = if entry.locked {
            Request::Action(clip)
        } else {
            Request::Defend { clip, after: 0.0 }
        };
        self.driver.request(request, &self.sets, &none);
        Some(resolved.clip)
    }

    /// The clip that `action` plays for an attacker at `bearing`, from the body's
    /// own action table and networks.
    fn resolve_reaction(
        &mut self,
        action: &str,
        bearing: f32,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) -> Option<swtor_combat_data::actions::ResolvedAction> {
        let (table, anim_path) = (set.actions.as_deref()?, set.anim_path.as_deref()?);
        let inputs = reaction_inputs(self.driver.weapon, self.driver.stunned(), bearing);
        let found = {
            let mut pick = weighted_pick(&mut self.seed);
            swtor_combat_data::actions::resolve_action(
                install, anim_path, table, action, &inputs, &mut pick,
            )
        };
        if let Err(e) = &found
            && driver_log_enabled()
        {
            eprintln!("react: #{} {action}: {e}", self.id);
        }
        found.ok()
    }

    /// Notes that this body blocked an attack, so the parry that the attack's own
    /// script may ask for does not play as well.
    pub fn note_block(&mut self, by: EntityId, ability: play::AbilityId) {
        self.blocked.push((by, ability, SCRIPT_PARRY_SECS));
    }

    /// Turns a blocked bolt of `ability` aside as it arrives. Most attack scripts
    /// have already asked for a `Deflect` just before, and that movement then goes
    /// on. A script without one, and a bolt of OpenHero's own, get the deflection
    /// here, from the moment at which the blade meets the bolt. Answers the clip
    /// that shows, or `None` when the body has none.
    #[allow(clippy::too_many_arguments)]
    pub fn turn_bolt(
        &mut self,
        by: EntityId,
        ability: play::AbilityId,
        bearing: f32,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) -> Option<String> {
        if self.action.guards() {
            return self.react_on_guard("Deflect", bearing, true, 1.0, bank, install, set);
        }
        // The player let go of the block while the bolt flew. The script's own
        // deflection then plays as an overlay.
        if let Some((clip, ..)) = &self.overlay
            && clip.contains("_deflect_")
        {
            return Some(clip.clone());
        }
        let action = TargetAction {
            who: EntityId(self.id),
            by,
            ability,
            action: "Deflect".into(),
            overlay: true,
        };
        self.react(&action, bearing, bank, install, set)
    }

    /// Shows a blocked blow on the raised guard: SWTOR's parry for a Perfect Block
    /// and its block for any other. A blow that has `landed`, such as a shot that
    /// waited for its bolt, shows from the moment of contact. Any other starts
    /// early enough to meet the swing. Nothing plays once the guard is down.
    #[allow(clippy::too_many_arguments)]
    pub fn block_hit(
        &mut self,
        perfect: bool,
        landed: bool,
        bearing: f32,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) -> Option<String> {
        if !self.action.guards() || self.driver.stunned() {
            return None;
        }
        let action = if perfect { "Parry" } else { "Block" };
        let strength = if perfect || enemy_quadrant(bearing) == "N" {
            1.0
        } else {
            crate::action_anim::SIDE_BLOCK_STRENGTH
        };
        self.react_on_guard(action, bearing, landed, strength, bank, install, set)
    }

    /// Plays a deflection, a block or a parry over the raised guard, from its
    /// start or, for a blow that has `landed`, from its contact. A blow close to
    /// the last one shares its movement. Answers the clip that shows.
    #[allow(clippy::too_many_arguments)]
    fn react_on_guard(
        &mut self,
        action: &str,
        bearing: f32,
        landed: bool,
        strength: f32,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) -> Option<String> {
        use crate::action_anim::{
            BLOCK_CONTACT_SECS, DEFLECT_CONTACT_SECS, ReactionClip, find_block_clip,
        };
        if self.driver.dead() {
            return None;
        }
        let deflects = action.eq_ignore_ascii_case("Deflect");
        let usual = if deflects {
            DEFLECT_CONTACT_SECS
        } else {
            BLOCK_CONTACT_SECS
        };
        if self
            .action
            .reaction_covers(if landed { 0.0 } else { usual })
        {
            return self.action.reaction.as_ref().map(|d| d.now.clip.clone());
        }
        // Into the fight first, with the draw clip's length known.
        self.ask(Ask::Fight, bank, install, set);
        let folder = set.folder.as_str();
        let skeleton = &set.skeleton;
        let present = bank.folder_clips(install, folder);
        let clip = match self.resolve_reaction(action, bearing, install, set) {
            Some(found) => found.clip,
            None if deflects => return None,
            None => find_block_clip(
                &present,
                self.driver.weapon,
                action,
                enemy_quadrant(bearing),
            )?,
        };
        let length = bank.length(install, folder, skeleton, &clip)?;
        let (clip, length) = vary(
            clip,
            length,
            &present,
            &mut |name: &str| bank.length(install, folder, skeleton, name),
            &mut self.seed,
            &mut self.last_guard_reaction,
        );
        let contact = bank
            .facts(install, folder, &clip)
            .and_then(|f| f.strike)
            .unwrap_or(usual);
        if driver_log_enabled() {
            eprintln!(
                "guard: #{} plays {action} as {clip}, attacker at {bearing:.0} degrees",
                self.id
            );
        }
        self.action.start_reaction(ReactionClip {
            clip: clip.clone(),
            time: if landed { contact.min(length) } else { 0.0 },
            contact,
            length,
            strength,
        });
        Some(clip)
    }

    /// Drains all discrete clip events crossed on the active full-body and
    /// upper-body layers this frame.
    pub fn drain_layer_events(
        &mut self,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) -> Vec<u32> {
        let mut out = Vec::new();
        let Some(pose) = self.pose.as_ref() else {
            self.prev_full_event = None;
            self.prev_upper_event = None;
            return out;
        };
        let mut out = Vec::new();
        let cut = self.shot_cut.as_ref();
        let mut check = |play: Option<&swtor_physics::driver::Play>,
                         prev_slot: &mut Option<LayerNotes>| {
            let facts = play.and_then(|p| bank.facts(install, &set.folder, &p.clip));
            let from = cut
                .filter(|cut| play.is_some_and(|p| p.clip == cut.clip))
                .map(|cut| cut.start);
            step_layer_events(play, prev_slot, facts.as_deref(), from, &mut out);
        };
        check(pose.full.as_ref(), &mut self.prev_full_event);
        check(pose.upper.as_ref(), &mut self.prev_upper_event);
        out
    }

    /// Brings a dead body back, standing, when the fight revives it.
    pub fn revive(&mut self, bank: &mut ClipBank, install: &tor_vfs::Install, set: &AnimationSet) {
        let _ = (bank, install, set);
        let none = |_: &str| None;
        self.driver.request(Request::Revive, &self.sets, &none);
        self.seed = self.seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
    }

    /// Whether the body aims, casts or shoots, or has only just stopped. In
    /// cover it stays up for as long as this is true.
    pub fn shooting(&self) -> bool {
        self.rise_left > 0.0
    }

    /// Whether the body hides in cover in one of the crouched idles.
    pub fn hiding(&self) -> bool {
        self.cover_pose.hides()
    }

    /// Takes the simulation's word on the body's cover and aim, once a frame
    /// before [`Self::step`]. It starts the dive roll to a spot or the drop
    /// into cover, and draws the weapon of a body that hides or aims. A body
    /// first seen in cover is already crouched.
    pub fn follow_cover(
        &mut self,
        seen: CoverSeen,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        use crate::action_anim::{ActionOverrideKind, find_cover_enter_clip};
        let before = self.cover.replace(seen);
        if self.driver.dead() {
            self.action.aiming = false;
            self.action.cut_cover();
            self.driver.hold_weapon(false);
            return;
        }
        let stunned = self.driver.stunned();
        // A stun and a knockdown clear the driver's own flag, and the
        // simulation may keep the unit in cover through both.
        if self.driver.in_cover() != seen.in_cover {
            self.ask(Ask::SetCover(seen.in_cover), bank, install, set);
        }
        let weapon = self.driver.weapon;
        if (seen.can_take_cover || seen.in_cover) && self.prewarmed_cover != Some(weapon) {
            self.prewarmed_cover = Some(weapon);
            bank.prewarm_cover(install, set, weapon);
        }
        let entered = seen.in_cover && before.is_some_and(|b| !b.in_cover);
        if entered || (seen.leap.is_some() && seen.leap.map(|l| l.start) != self.cover_roll) {
            self.covers_taken = self.covers_taken.wrapping_add(1);
        }
        let present = bank.folder_clips(install, &set.folder);
        let hides = CoverPose::choose(&present, weapon, seen.in_cover, false, 0).hides();
        self.action.aiming = seen.aiming && shoots(weapon) && !stunned;
        let armed = hides || self.action.aiming;
        // A raised guard keeps the weapon out too, however long the fight is calm.
        self.driver.hold_weapon(armed || self.action.guards());
        if armed && !stunned {
            self.ask(Ask::Fight, bank, install, set);
        }

        let stopped = stunned || self.pose.as_ref().is_some_and(|p| p.locked);
        if !seen.in_cover || stopped {
            self.action.cut_cover();
        }
        let playing = self.action.override_clip.as_ref().map(|ov| ov.kind);
        match seen.leap {
            Some(leap) if self.cover_roll != Some(leap.start) => {
                self.cover_roll = Some(leap.start);
                if !stopped {
                    self.action.start_cover_roll(
                        &present,
                        weapon,
                        leap.dir,
                        leap.elapsed,
                        leap.duration,
                    );
                }
            }
            Some(leap) => self.action.follow_cover_roll(leap.elapsed),
            None if playing == Some(ActionOverrideKind::CoverRoll) => self.action.cut_cover(),
            None if entered && hides && !stopped => {
                if let Some(clip) = find_cover_enter_clip(&present, weapon)
                    && let Some(facts) = bank.facts(install, &set.folder, &clip)
                {
                    self.action.start_cover_enter(clip, facts.length);
                }
            }
            // The body's own shot, cast or aim breaks off the drop into cover.
            None if playing == Some(ActionOverrideKind::CoverEnter)
                && (self.action.aiming || self.activating || self.driver.attacking()) =>
            {
                self.action.cut_cover();
            }
            None => {}
        }
    }

    /// Counts down the time the body stays up after a shot, and picks the
    /// idle it takes now in `stance`.
    fn step_cover_pose(
        &mut self,
        dt: f32,
        stance: Stance,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        folder: &str,
    ) -> CoverPose {
        let busy = !self.driver.dead()
            && !self.driver.stunned()
            && (self.action.aiming || self.activating || self.driver.attacking());
        self.rise_left = if busy {
            RISE_LINGER_SECS
        } else {
            (self.rise_left - dt).max(0.0)
        };
        let in_cover = self.cover.is_some_and(|c| c.in_cover);
        if self.driver.dead()
            || !(in_cover || self.action.aiming)
            || stance != Stance::Combat(self.driver.weapon)
        {
            return CoverPose::Stand;
        }
        let present = bank.folder_clips(install, folder);
        CoverPose::choose(
            &present,
            self.driver.weapon,
            in_cover,
            self.rise_left > 0.0,
            self.covers_taken,
        )
    }

    /// Steps the driver and returns the movement set the legs use.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        dt: f32,
        mut motion: Motion,
        facing: Option<f32>,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        base: &Arc<AnimationSet>,
    ) -> Arc<AnimationSet> {
        let dt = self.action.step_hitstop(dt);
        if self.driver.dead() || self.driver.stunned() {
            self.action.blocking = false;
            self.action.heavy_charging = false;
        }
        self.action.step(dt);
        if let (Some(now), Some(before)) = (facing, self.last_facing)
            && dt > 0.0
        {
            let turn = (now - before + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            // A facing is a bearing that grows to the right, and the driver
            // counts a left turn as positive. The other way round, the turn
            // clip steps against the body and drags it back.
            motion.turn_rate = -turn / dt;
        }
        self.last_facing = facing;
        self.blocked.retain_mut(|(.., left)| {
            *left -= dt;
            *left > 0.0
        });
        if let Some((_, time, length)) = self.overlay.as_mut() {
            *time += dt;
            if *time >= *length {
                self.overlay = None;
            }
        }
        // The ability animation finished when no action layer plays.
        if !self.driver.swinging() && crate::fx::caster_action_playing(play::EntityId(self.id)) {
            crate::fx::caster_action_finished(play::EntityId(self.id), false);
        }
        // Prewarm clips for the fighter's current stance and weapon when assigned.
        let stance = self.driver.stance();
        let cur_ws = (stance, self.driver.weapon);
        if self.prewarmed_weapon_stance != Some(cur_ws) {
            self.prewarmed_weapon_stance = Some(cur_ws);
            bank.prewarm_weapon_and_stance_clips(
                install,
                &base.folder,
                &base.skeleton,
                &self.sets,
                stance,
                self.driver.weapon,
            );
        }
        self.moving = motion.moving;
        let bank_cell = std::cell::RefCell::new(&mut *bank);
        let lengths = |name: &str| {
            bank_cell
                .borrow_mut()
                .length(install, &base.folder, &base.skeleton, name)
        };
        let applied_prev = std::mem::take(&mut self.applied_last_frame);
        let mut pose = self.driver.step(dt, motion, &self.sets, &lengths);
        if let Some(cut) = &self.shot_cut {
            cut.fit_play(&mut pose.full, true);
            cut.fit_play(&mut pose.upper, true);
        }
        if let Some(cut) = &self.cut_before {
            cut.fit_play(&mut pose.full_prev, false);
            cut.fit_play(&mut pose.upper_prev, false);
        }
        let cover_pose = self.step_cover_pose(dt, pose.stance, bank, install, &base.folder);
        if pose.stance != self.stance || cover_pose != self.cover_pose {
            let old_set = self.movement_set(bank, install, base);
            self.fade_from(applied_prev, &old_set);
            self.set_pending = false;
            self.stand_in = None;
            self.stance = pose.stance;
            self.cover_pose = cover_pose;
            self.driver.set_crouched(cover_pose.hides());
        }
        if let Some((_, t)) = self.fade.as_mut() {
            *t += dt;
            if *t >= STANCE_FADE {
                self.fade = None;
            }
        }
        if driver_log_enabled() {
            let name = |p: &Option<swtor_physics::driver::Play>| {
                p.as_ref().map_or("-".to_string(), |p| p.clip.clone())
            };
            let line = format!(
                "{:?} full {} upper {} turn {}{}",
                pose.stance,
                name(&pose.full),
                name(&pose.upper),
                name(&pose.turn),
                if pose.locked { " locked" } else { "" }
            );
            if self.logged.as_deref() != Some(line.as_str()) {
                eprintln!("driver #{}: {line}", self.id);
                self.logged = Some(line);
            }
        }
        self.pose = Some(pose);
        let stood_in = self.stand_in.take();
        let set = self.movement_set(bank, install, base);
        // The stance's own set replaces the one that stood in for it.
        if let Some(stood_in) = stood_in
            && !self.set_pending
            && !Arc::ptr_eq(&set, &stood_in)
        {
            self.fade_from(applied_prev, &stood_in);
        }
        set
    }

    /// Starts a stance fade from the last frame's pose. When the layers were
    /// not applied last frame, that pose is the movement pose of `old_set`.
    fn fade_from(&mut self, applied_prev: bool, old_set: &AnimationSet) {
        let before = match self.last.take() {
            Some(last) if applied_prev => last,
            _ => {
                let mut scratch = viewer::model::PoseScratch::default();
                crate::pose_blended_local_into(
                    old_set,
                    &self.prev_weights,
                    self.prev_phase,
                    &mut scratch,
                );
                scratch.local
            }
        };
        self.fade = Some((before, 0.0));
    }

    /// The movement set for the current stance, built from the stance's own
    /// clips the first time it is used. A stance whose clips cannot be
    /// loaded keeps the body's own set. While the stance's clips are still
    /// decoding another set stands in, and nothing is remembered, so the
    /// stance gets all of its clips once they arrive. For a cover pose that is
    /// the stance's plain set when it is ready, and otherwise the body's own.
    fn movement_set(
        &mut self,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        base: &Arc<AnimationSet>,
    ) -> Arc<AnimationSet> {
        if self.stance == Stance::Normal {
            self.set_pending = false;
            return base.clone();
        }
        let stance = self.stance;
        let pose = self.cover_pose;
        let skel_key = skeleton_key(&base.skeleton);
        if let Some(hit) = bank
            .stance_sets
            .get(&base.folder)
            .and_then(|by_skel| by_skel.get(&skel_key))
            .and_then(|m| m.get(&(stance, pose)))
        {
            self.set_pending = false;
            return hit.clone().unwrap_or_else(|| base.clone());
        }
        self.set_pending = false;
        let idle = pose.idle_clip(self.driver.weapon);
        let names = MOVEMENT_ROLES
            .into_iter()
            .filter_map(|role| self.sets.clip(stance, role))
            .chain(idle.as_deref());
        for name in names {
            if bank
                .clip(install, &base.folder, &base.skeleton, name)
                .is_none()
                && bank.pending(&base.folder, &base.skeleton, name)
            {
                self.set_pending = true;
            }
        }
        if self.set_pending {
            let plain = bank
                .stance_sets
                .get(&base.folder)
                .and_then(|by_skel| by_skel.get(&skel_key))
                .and_then(|m| m.get(&(stance, CoverPose::Stand)))
                .and_then(Option::clone);
            let stand_in = plain.unwrap_or_else(|| base.clone());
            self.stand_in = Some(stand_in.clone());
            return stand_in;
        }
        let built =
            build_set(bank, install, base, &self.sets, stance, idle.as_deref()).map(Arc::new);
        if built.is_none() {
            eprintln!("driver: no movement clips for {stance:?}; the plain set is used");
        }
        bank.stance_sets
            .entry(base.folder.clone())
            .or_default()
            .entry(skel_key)
            .or_default()
            .insert((stance, pose), built.clone());
        built.unwrap_or_else(|| base.clone())
    }

    /// Pre-resolves any clips that [`Self::apply_cached`] will sample for this
    /// frame so [`ClipBank`] can be borrowed read-only during parallel pose
    /// evaluation.
    pub fn prewarm_clips(
        &self,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        if let Some(pose) = self.pose.as_ref() {
            let folder = set.folder.as_str();
            let skeleton = &set.skeleton;
            for play in [
                &pose.turn,
                &pose.full_prev,
                &pose.full,
                &pose.upper_prev,
                &pose.upper,
            ]
            .into_iter()
            .flatten()
            {
                let _ = bank.clip(install, folder, skeleton, &play.clip);
            }
        }
        if let Some((clip, _, _)) = &self.overlay {
            let _ = bank.clip(install, &set.folder, &set.skeleton, clip);
        }
        self.action
            .prewarm_clips(&self.sets, self.driver.weapon, bank, install, set);
    }

    /// Applies active animation layers using only read-only [`ClipBank`]
    /// lookups. Call [`Self::prewarm_clips`] first on the main thread.
    ///
    /// An overlay lays its turns over the pose, and a whole-pose overlay clip
    /// blends over the upper body. It fades in and out over 0.1 s (OpenHero's
    /// own blend, inferred).
    pub fn apply_cached(
        &mut self,
        local: &mut Vec<viewer::model::LocalBone>,
        bank: &ClipBank,
        set: &AnimationSet,
    ) {
        self.applied_last_frame = true;
        if let Some((before, t)) = &self.fade {
            let w = 1.0 - viewer::blend::smoothstep(t / STANCE_FADE);
            viewer::blend::blend_local_masked(local, before, w, None);
        }
        self.action.apply_aim(
            local,
            self.upper_mask.as_deref(),
            self.driver.weapon,
            bank,
            set,
            &mut self.sample_scratch,
        );
        if let Some(pose) = self.pose.as_ref() {
            let folder = set.folder.as_str();
            let skeleton = &set.skeleton;
            let compiled = &set.compiled;
            let scratch = &mut self.sample_scratch;
            let upper_mask = self.upper_mask.as_deref();
            let mut layer = |local: &mut Vec<viewer::model::LocalBone>,
                             play: &swtor_physics::driver::Play,
                             mask: Option<&[bool]>| {
                let Some(loaded) = bank.clip_cached(folder, skeleton, &play.clip) else {
                    return;
                };
                let t = play.time.min(loaded.clip.length.max(0.0));
                viewer::model::sample_local_into(compiled, &loaded.clip, &loaded.bones, t, scratch);
                viewer::blend::blend_local_masked(local, scratch, play.weight, mask);
            };
            if let Some(turn) = &pose.turn {
                layer(local, turn, None);
            }
            if let Some(full_prev) = &pose.full_prev {
                layer(local, full_prev, None);
            }
            if let Some(full) = &pose.full {
                layer(local, full, None);
            }
            if let Some(upper_prev) = &pose.upper_prev {
                layer(local, upper_prev, upper_mask);
            }
            if let Some(upper) = &pose.upper {
                layer(local, upper, upper_mask);
            }
        }
        if self.id == viewer::PLAYER.0 && (self.driver.swinging() || self.activating) {
            self.overlay = None;
        }
        if let Some((clip, time, length)) = &self.overlay
            && let Some(loaded) = bank.clip_cached(&set.folder, &set.skeleton, clip)
        {
            let t = time.min(loaded.clip.length.max(0.0));
            let w = (time / 0.1).min((length - time) / 0.1).clamp(0.0, 1.0);
            let scratch = &mut self.sample_scratch;
            viewer::model::sample_local_into(
                &set.compiled,
                &loaded.clip,
                &loaded.bones,
                t,
                scratch,
            );
            if viewer::blend::is_additive(&loaded.clip) {
                viewer::blend::add_local(local, scratch, &loaded.bones, w);
            } else {
                viewer::blend::blend_local_masked(local, scratch, w, self.upper_mask.as_deref());
            }
        }
        self.action.apply_cached(
            local,
            self.upper_mask.as_deref(),
            &self.sets,
            self.driver.weapon,
            bank,
            set,
            &mut self.sample_scratch,
        );
        if self.has_active_layers() || self.last.is_none() {
            match &mut self.last {
                Some(buf) => buf.clone_from(local),
                None => self.last = Some(local.clone()),
            }
        }
    }

    /// Lays the driver's layers over `local`, the body's movement pose, and
    /// loads the clips they need first.
    pub fn apply(
        &mut self,
        local: &mut Vec<viewer::model::LocalBone>,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        self.prewarm_clips(bank, install, set);
        self.apply_cached(local, bank, set);
    }

    /// Blends a runtime `.mph` [`fmt_swtor::mph::BlendTreeEval`] onto `local`,
    /// normalizing non-additive base clips and layering any additive clips on top.
    pub fn apply_blend_tree(
        &mut self,
        eval: &fmt_swtor::mph::BlendTreeEval,
        local: &mut [viewer::model::LocalBone],
        phase: f32,
        bank: &mut ClipBank,
        install: &tor_vfs::Install,
        set: &AnimationSet,
    ) {
        let mut base_accum = 0.0f32;
        for wc in eval.clips.iter().filter(|c| !c.additive && c.weight > 1e-4) {
            let Some(loaded) = bank.clip(install, &set.folder, &set.skeleton, &wc.clip) else {
                continue;
            };
            let t = (phase.rem_euclid(1.0) * loaded.clip.length).min(loaded.clip.length.max(0.0));
            viewer::model::sample_local_into(
                &set.compiled,
                &loaded.clip,
                &loaded.bones,
                t,
                &mut self.sample_scratch,
            );
            let share = wc.weight / (base_accum + wc.weight);
            viewer::blend::blend_local_masked(local, &self.sample_scratch, share, None);
            base_accum += wc.weight;
        }
        for wc in eval.additives().filter(|c| c.weight > 1e-4) {
            let Some(loaded) = bank.clip(install, &set.folder, &set.skeleton, &wc.clip) else {
                continue;
            };
            let t = (phase.rem_euclid(1.0) * loaded.clip.length).min(loaded.clip.length.max(0.0));
            viewer::model::sample_local_into(
                &set.compiled,
                &loaded.clip,
                &loaded.bones,
                t,
                &mut self.sample_scratch,
            );
            viewer::blend::add_local(local, &self.sample_scratch, &loaded.bones, wc.weight);
        }
    }
}

/// The roles [`build_set`] reads.
const MOVEMENT_ROLES: [Role; 5] = [
    Role::Idle,
    Role::WalkForward,
    Role::RunForward,
    Role::WalkBack,
    Role::RunBack,
];

/// A movement set from a stance's own clips. `idle` replaces the stance's idle
/// when that clip loads.
fn build_set(
    bank: &mut ClipBank,
    install: &tor_vfs::Install,
    base: &AnimationSet,
    sets: &Sets,
    stance: Stance,
    idle: Option<&str>,
) -> Option<AnimationSet> {
    let posed = idle.and_then(|name| bank.clip(install, &base.folder, &base.skeleton, name));
    let mut get = |role: Role| -> Option<Arc<Loaded>> {
        let name = sets.clip(stance, role)?;
        bank.clip(install, &base.folder, &base.skeleton, name)
    };
    let plain = get(Role::Idle);
    let idle = posed.or_else(|| plain.clone())?;
    // A stance without a walk stands still in its own idle, not in the crouch.
    let walk = get(Role::WalkForward).unwrap_or_else(|| plain.unwrap_or_else(|| idle.clone()));
    let run = get(Role::RunForward).unwrap_or_else(|| walk.clone());
    let walk_back = get(Role::WalkBack).unwrap_or_else(|| walk.clone());
    let run_back = get(Role::RunBack).unwrap_or_else(|| run.clone());
    let rest_joint_transforms = viewer::model::joint_transforms(&viewer::model::pose_world(
        &base.skeleton,
        &idle.clip,
        &idle.bones,
        0.0,
    ));
    let base_inverse_binds = base.base_inverse_binds.clone();
    Some(AnimationSet {
        folder: base.folder.clone(),
        rig: base.rig.clone(),
        anim_path: base.anim_path.clone(),
        actions: base.actions.clone(),
        skeleton: base.skeleton.clone(),
        compiled: base.compiled.clone(),
        idle: Arc::new(idle.clip.clone()),
        walk: Arc::new(walk.clip.clone()),
        run: Arc::new(run.clip.clone()),
        walk_back: Arc::new(walk_back.clip.clone()),
        run_back: Arc::new(run_back.clip.clone()),
        idle_bone: idle.bones.clone(),
        walk_bone: walk.bones.clone(),
        run_bone: run.bones.clone(),
        walk_back_bone: walk_back.bones.clone(),
        run_back_bone: run_back.bones.clone(),
        rest_joint_transforms,
        base_inverse_binds,
    })
}

/// Turns the sim's events into asks for the bodies they name.
///
/// A hit's reaction waits for the attacker's blow to land. A death waits for
/// the blow of the hit that caused it, when that hit is among the same
/// events, and otherwise for [`HIT_DELAY`].
pub fn asks_from_events(events: &[sim::Event], asks: &mut Asks) {
    asks_from_events_at(events, 0, asks);
}

/// Like [`asks_from_events`], also computing stun durations from `now_ms`.
pub fn asks_from_events_at(events: &[sim::Event], now_ms: u64, asks: &mut Asks) {
    use sim::Event;
    const NOW: Wait<EntityId> = Wait::Seconds(0.0);
    // The attacker of each body's latest hit in these events.
    let mut hit_by: HashMap<EntityId, EntityId> = HashMap::new();
    let mut perfect_staggered: Vec<EntityId> = Vec::new();
    for e in events {
        if let Event::Staggered { who, .. } | Event::OffBalance { who, .. } = *e {
            perfect_staggered.push(who);
        }
    }
    // Whoever struck into a Perfect Block finishes the swing and reels when the
    // weapons meet.
    let parried: Vec<EntityId> = events
        .iter()
        .filter_map(|e| match *e {
            Event::Blocked {
                by, perfect: true, ..
            } => Some(by),
            _ => None,
        })
        .collect();
    for e in events {
        match *e {
            // Each later shot of a split attack plays the attack's animation
            // again, and [`Driven::cut_to_player_shot`] finds the part of it.
            Event::Used { by, ability, .. } | Event::Shot { by, ability, .. } => {
                asks.0.push((by, Ask::Ability(ability), NOW));
            }
            Event::Hit {
                by, on, ability, ..
            } => {
                // The target's defence or damage reaction comes from the
                // attacker's appearance script (`TargetAction`).
                asks.0.push((by, Ask::Fight, NOW));
                asks.0.push((on, Ask::Fight, NOW));
                if ability_knockdown(ability) {
                    asks.0
                        .push((on, Ask::KnockDown { on_back: true }, Wait::Strike(by)));
                }
                hit_by.insert(on, by);
            }
            Event::Blocked {
                by,
                on,
                ability,
                perfect,
                ..
            } => {
                asks.0.push((by, Ask::Fight, NOW));
                asks.0.push((on, Ask::Fight, NOW));
                asks.0.push((
                    on,
                    Ask::BlockReaction {
                        by,
                        ability,
                        perfect,
                    },
                    // The block starts ahead of the swing, so that the weapons
                    // meet.
                    Wait::Before(by, crate::action_anim::BLOCK_CONTACT_SECS),
                ));
                if perfect && perfect_staggered.contains(&by) {
                    let hitstop = crate::action_anim::HITSTOP_DURATION_SECS;
                    let contact = Wait::Strike(by);
                    asks.0.push((on, Ask::Hitstop(hitstop), contact));
                    asks.0.push((by, Ask::Hitstop(hitstop), contact));
                }
            }
            Event::Defended { by, on, .. } => {
                asks.0.push((by, Ask::Fight, NOW));
                asks.0.push((on, Ask::Fight, NOW));
            }
            Event::Dodged {
                who,
                dir,
                duration_ms,
            } => {
                asks.0.push((
                    who,
                    Ask::RollDodge {
                        dir,
                        duration_secs: duration_ms as f32 / 1000.0,
                    },
                    NOW,
                ));
            }
            Event::Bashed {
                by,
                on,
                interrupted,
            } => {
                asks.0.push((by, Ask::Bash, NOW));
                if interrupted {
                    let hitstop = crate::action_anim::HITSTOP_DURATION_SECS;
                    asks.0.push((by, Ask::Hitstop(hitstop), NOW));
                    asks.0.push((on, Ask::Hitstop(hitstop), NOW));
                }
            }
            Event::HeavyImpact {
                by,
                on,
                full,
                off_balance_exploit,
                ..
            } => {
                asks.0.push((by, Ask::HeavyRelease { full }, NOW));
                if full && off_balance_exploit {
                    let hitstop = crate::action_anim::HITSTOP_DURATION_SECS;
                    asks.0.push((by, Ask::Hitstop(hitstop), NOW));
                    asks.0.push((on, Ask::Hitstop(hitstop), NOW));
                }
            }
            Event::Stunned {
                who,
                by,
                ability,
                until,
            } => {
                let dur = if until > now_ms {
                    (until - now_ms) as f32 / 1000.0
                } else {
                    2.0
                };
                asks.0.push((
                    who,
                    Ask::Stun {
                        kind: ability_stun(ability),
                        duration: dur,
                    },
                    Wait::Strike(by),
                ));
            }
            Event::Staggered { who, .. } => {
                let wait = if parried.contains(&who) {
                    Wait::Strike(who)
                } else {
                    NOW
                };
                asks.0.push((who, Ask::Stagger, wait));
            }
            Event::Interrupted { who, by, .. } => {
                asks.0.push((who, Ask::Stop, NOW));
                asks.0.push((who, Ask::Stagger, Wait::Strike(by)));
            }
            Event::CoverChanged { who, in_cover } => {
                asks.0.push((who, Ask::SetCover(in_cover), NOW));
            }
            Event::StealthChanged { who, stealthed } => {
                asks.0.push((who, Ask::SetStealth(stealthed), NOW));
            }
            Event::Died { who } => {
                let wait = hit_by
                    .get(&who)
                    .map_or(Wait::Seconds(HIT_DELAY), |by| Wait::Strike(*by));
                asks.0.push((who, Ask::Die, wait));
            }
            Event::CastBroken { by, .. } => asks.0.push((by, Ask::Stop, NOW)),
            Event::Taunted { who, by, .. } => {
                asks.0.push((who, Ask::Fight, NOW));
                asks.0.push((by, Ask::Fight, NOW));
            }
            _ => {}
        }
    }
}

/// The fight's asks waiting for their time.
pub type Pending = swtor_physics::driver::Pending<EntityId, Ask>;

/// Converts a vector between Bevy Y-up (+Z forward) and `physics::ragdoll`
/// Z-up (+Y forward). This 180-degree rotation around `(0, 1, 1)/sqrt(2)` is a
/// proper right-handed involution (`Q == Q.inverse()`).
#[inline]
fn bevy_ragdoll_basis() -> Quat {
    Quat::from_axis_angle(Vec3::new(0.0, 1.0, 1.0).normalize(), std::f32::consts::PI)
}

#[inline]
pub fn bevy_to_ragdoll_vec(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.z, v.y)
}

#[inline]
pub fn ragdoll_to_bevy_vec(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.z, v.y)
}

#[inline]
pub fn bevy_to_ragdoll_frame(t: Transform) -> swtor_physics::driver::ragdoll::Frame {
    let q = bevy_ragdoll_basis();
    let rot = (q * t.rotation * q).normalize();
    swtor_physics::driver::ragdoll::Frame::new(bevy_to_ragdoll_vec(t.translation), rot)
}

#[inline]
pub fn ragdoll_to_bevy_frame(f: swtor_physics::driver::ragdoll::Frame) -> Transform {
    let q = bevy_ragdoll_basis();
    let rot = (q * f.rotation * q).normalize();
    Transform::from_translation(ragdoll_to_bevy_vec(f.translation)).with_rotation(rot)
}

/// Where a ragdoll simulates a body that stands at `body`. A ragdoll's parts
/// have the size of the body type, and a larger or smaller body would be drawn
/// at that size once physics moves it. The fall is therefore simulated at the
/// size of the body type, and the body's own transform draws it at its size.
/// Both agree where the body meets the ground.
fn at_template_size(body: Transform) -> Transform {
    body.with_scale(Vec3::ONE)
}

/// How a defeated body falls as a ragdoll.
#[derive(Debug, Clone, Copy)]
pub struct Fall {
    /// The way the floor under it faces.
    pub up: Vec3,
    /// Whether its death animation moves it until it drops.
    pub acted: bool,
}

/// A body goes limp once its hips fall this fast (m/s), when they are this
/// far down (m).
const DROPS_AT: (f32, f32) = (0.7, 0.2);
/// The least and the most its death animation moves it, in seconds.
const ACTS_FOR: (f64, f64) = (0.15, 0.9);
/// How long its joints still turn as in the animation once it is limp, and
/// how strongly at first.
const EASES_FOR: f64 = 0.35;
const EASES_BY: f32 = 0.45;
/// How long the difference between the last pose of the animation and that of
/// the physics, whose joints cannot stretch, takes to go, in seconds.
const JOINS_IN: f64 = 0.2;

/// Whether a body goes limp `acted` seconds into its death animation, when
/// its hips are `down` metres lower than they were and fall at `speed` m/s.
pub fn goes_limp(acted: f64, speed: f32, down: f32) -> bool {
    let drops = speed > DROPS_AT.0 && down > DROPS_AT.1 && acted >= ACTS_FOR.0;
    drops || acted >= ACTS_FOR.1
}

/// A ragdoll that its death animation still moves.
#[derive(Clone, Copy)]
struct Acting {
    since: f64,
    last: f64,
    /// How high the hips were at first, and are now.
    hips: (f32, f32),
}

/// How long a piece of a body that landed stays silent, in seconds, unless a
/// part of it then lands this many times as loud.
const LANDS_EVERY: (f64, f32) = (0.3, 1.25);

/// How loud a part of `mass` kg is that lands at `speed` m/s. A torso that
/// falls hard is as loud as a body in SWTOR's own death animations, and a hand
/// less than half of that.
pub fn landing_gain(mass: f32, speed: f32) -> f32 {
    let weight = (mass / 12.0).clamp(0.0, 1.0).powf(0.25).max(0.35);
    let force = (speed / 3.5).clamp(0.4, 1.0);
    0.65 * weight * force
}

struct ActiveRagdoll {
    /// The pieces that landed, by their uppermost part, with when they last
    /// did and how loud that was.
    landed: Vec<(usize, f64, f32)>,
    /// Set while its death animation moves it.
    acting: Option<Acting>,
    /// When its death animation let it go.
    let_go: Option<f64>,
    /// How far each part was from its place in the animation then, in the
    /// world.
    apart: Vec<(Vec3, Quat)>,
    id: swtor_physics::driver::ragdoll::Id,
    ground_key: u32,
    template: Arc<swtor_physics::driver::ragdoll::Template>,
    /// Owning ragdoll part index for each skeleton bone, or `None` if above root.
    bone_owner: Vec<Option<usize>>,
    /// Rest offset of each non-part bone in its owning part's Bevy local frame.
    bone_rest_on_part: Vec<Transform>,
    /// Reusable target frame buffer for `World::drive`.
    targets: Vec<swtor_physics::driver::ragdoll::Frame>,
    /// Reusable simulated frame buffer for `World::places_into`.
    sim_places: Vec<swtor_physics::driver::ragdoll::Frame>,
}

/// Active defeat ragdoll physics world managed by `viewer_bodies`.
///
/// Defeated humanoid actors instantiate bodies from
/// `physics::ragdoll::humanoid::SWTOR_PLAN`, falling back to `Template::auto`
/// for creatures, droids, or rigs missing humanoid bones.
#[derive(Resource, Default)]
pub struct DefeatRagdolls {
    pub world: swtor_physics::driver::ragdoll::World,
    templates: HashMap<String, Option<Arc<swtor_physics::driver::ragdoll::Template>>>,
    active: HashMap<EntityId, ActiveRagdoll>,
    /// Those whose defeat is a ragdoll's fall. Everyone else falls with
    /// their death animation. [`crate::dismember`] puts a body here that it
    /// is about to cut.
    pub falls: HashMap<EntityId, Fall>,
    next_ground_key: u32,
}

impl DefeatRagdolls {
    pub fn count(&self) -> usize {
        self.active.len()
    }

    pub fn is_active(&self, who: EntityId) -> bool {
        self.active.contains_key(&who)
    }

    /// Steps the underlying Rapier ragdoll world when at least one ragdoll is active.
    pub fn step_world(&mut self, dt: f32) {
        if !self.active.is_empty() {
            self.world.step(dt);
        }
    }

    /// The sounds of the bodies, and of the pieces cut off them, that fell on
    /// the floor since the last call. A piece whose parts land one after the
    /// other within [`LANDS_EVERY`] makes one sound.
    pub fn landing_sounds(&mut self, seconds: f64) -> Vec<CombatSoundEvent> {
        let mut sounds = Vec::new();
        for landing in self.world.take_landings() {
            let Some((who, active)) = self.active.iter_mut().find(|(_, a)| a.id == landing.id)
            else {
                continue;
            };
            let gain = landing_gain(landing.mass, landing.speed);
            let last = active.landed.iter_mut().find(|l| l.0 == landing.piece);
            match last {
                Some((_, at, loud))
                    if seconds - *at < LANDS_EVERY.0 && gain < *loud * LANDS_EVERY.1 =>
                {
                    continue;
                }
                Some((_, at, loud)) => (*at, *loud) = (seconds, gain),
                None => active.landed.push((landing.piece, seconds, gain)),
            }
            sounds.push(
                CombatSoundEvent::one_shot(
                    swtor_combat_data::combat_audio::BODYFALL_STONE,
                    ragdoll_to_bevy_vec(landing.at),
                    gain,
                )
                .with_owner(*who),
            );
        }
        sounds
    }

    /// Whether physics moves a body, and no longer its death animation. The
    /// sounds of its fall then come from [`DefeatRagdolls::landing_sounds`].
    pub fn falls_freely(&self, who: EntityId) -> bool {
        self.active.get(&who).is_some_and(|a| a.acting.is_none())
    }

    /// Removes an active ragdoll (on revive or despawn) and its ground patch.
    pub fn remove(&mut self, who: EntityId) {
        self.falls.remove(&who);
        if let Some(active) = self.active.remove(&who) {
            self.world.remove(active.id);
            self.world.remove_ground_patch(active.ground_key);
        }
    }

    /// Removes any active ragdoll whose unit is not in `live`.
    pub fn retain_units(&mut self, live: &std::collections::HashSet<EntityId>) {
        if self.active.is_empty() {
            return;
        }
        let world = &mut self.world;
        self.active.retain(|who, active| {
            if live.contains(who) {
                true
            } else {
                world.remove(active.id);
                world.remove_ground_patch(active.ground_key);
                false
            }
        });
    }

    /// Clears every active ragdoll and its ground patch (e.g. on area change),
    /// keeping cached templates.
    pub fn clear(&mut self) {
        self.falls.clear();
        for (_, active) in self.active.drain() {
            self.world.remove(active.id);
            self.world.remove_ground_patch(active.ground_key);
        }
    }

    /// The part called `name` of a ragdoll: its number, and the skeleton
    /// joint its cut is at.
    pub fn part_named(&self, who: EntityId, name: &str) -> Option<(usize, usize)> {
        let parts = &self.active.get(&who)?.template.parts;
        let part = parts.iter().position(|p| p.name == name)?;
        Some((part, parts[part].node))
    }

    /// Whether its death animation still moves a ragdoll.
    pub fn is_acting(&self, who: EntityId) -> bool {
        self.active.get(&who).is_some_and(|a| a.acting.is_some())
    }

    /// Whether a part of the ragdoll was cut off.
    pub fn is_severed(&self, who: EntityId) -> bool {
        self.active
            .get(&who)
            .is_some_and(|a| self.world.severed(a.id) != 0)
    }

    /// Cuts `part` off a ragdoll and sends it away at `speed` (m/s), turning
    /// by `spin` (rad/s), both in Bevy's axes. A piece heavier than 5 kg is
    /// as much slower as it is heavier. False when it cannot be cut.
    pub fn sever(&mut self, who: EntityId, part: usize, speed: Vec3, spin: Vec3) -> bool {
        let Some(active) = self.active.get(&who) else {
            return false;
        };
        let parts = &active.template.parts;
        // The part and all that hangs on it. Parents come first.
        let mut loose = vec![false; parts.len()];
        for (i, p) in parts.iter().enumerate() {
            loose[i] = i == part || p.parent.is_some_and(|up| loose[up]);
        }
        let share: f32 = parts
            .iter()
            .zip(&loose)
            .filter_map(|(p, loose)| loose.then_some(p.mass))
            .sum();
        let mass = share * active.template.mass;
        let mut places = Vec::new();
        if !self.world.places_into(active.id, &mut places) {
            return false;
        }
        let Some(at) = places.get(part) else {
            return false;
        };
        let light = (5.0 / mass.max(0.1)).min(1.0);
        // The push is on the cut part alone, and its joints pull the rest
        // along. The turn is that of a ball of 10 cm and the part's mass.
        let push = bevy_to_ragdoll_vec(speed) * mass * light;
        let turn = bevy_to_ragdoll_vec(spin) * (0.4 * mass * 0.01) * light;
        self.world
            .sever(active.id, part, (push, at.translation, turn), 0.0)
    }

    /// Builds or fetches a cached ragdoll template for `skeleton`.
    ///
    /// Humanoid rigs fit `physics::ragdoll::humanoid::SWTOR_PLAN`; rigs that
    /// lack humanoid bones or non-humanoid creatures/droids fall back to
    /// `Template::auto`.
    pub fn template_for_skeleton(
        &mut self,
        cache_key: &str,
        compiled: &viewer::model::CompiledSkeleton,
        skeleton: &fmt_swtor::gr2::Model,
        humanoid: bool,
    ) -> Option<Arc<swtor_physics::driver::ragdoll::Template>> {
        if let Some(hit) = self.templates.get(cache_key) {
            return hit.clone();
        }
        use swtor_physics::driver::ragdoll::{
            Material, Node, Skeleton, Template, humanoid::SWTOR_PLAN,
        };
        let mut world_mats = Vec::new();
        viewer::model::world_from_local_into(skeleton, &compiled.rest_local, &mut world_mats);
        let mut rest_places = Vec::new();
        viewer::model::joint_transforms_into(&world_mats, &mut rest_places);
        if rest_places.is_empty() {
            self.templates.insert(cache_key.to_string(), None);
            return None;
        }
        let nodes: Vec<Node> = skeleton
            .skeleton
            .iter()
            .zip(&rest_places)
            .map(|(bone, place)| Node {
                name: bone.name.clone(),
                parent: bone
                    .parent
                    .and_then(|p| ((p as usize) < rest_places.len()).then_some(p as usize)),
                rest: bevy_to_ragdoll_frame(*place),
            })
            .collect();
        let rag_skel = Skeleton {
            nodes: &nodes,
            skin: &[],
        };
        let built = if humanoid {
            Template::fit(&SWTOR_PLAN, &rag_skel)
                .ok()
                .or_else(|| Template::auto(&rag_skel, Material::Flesh).ok())
        } else {
            Template::auto(&rag_skel, Material::Flesh).ok()
        }
        .map(Arc::new);
        self.templates.insert(cache_key.to_string(), built.clone());
        built
    }

    /// Spawns an active defeat ragdoll for `who` from the current animated
    /// body-local `bone_places`, ground height `body_transform.translation.y`,
    /// and fatal-strike impulse (body-local Bevy Y-up, N·s).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_for_defeat(
        &mut self,
        who: EntityId,
        cache_key: &str,
        compiled: &viewer::model::CompiledSkeleton,
        skeleton: &fmt_swtor::gr2::Model,
        humanoid: bool,
        body_transform: Transform,
        bone_places: &[Transform],
        velocity_bevy: Vec3,
        fatal_impulse_local: Vec3,
    ) -> Option<swtor_physics::driver::ragdoll::Id> {
        if let Some(existing) = self.active.get(&who) {
            return Some(existing.id);
        }
        let template = self.template_for_skeleton(cache_key, compiled, skeleton, humanoid)?;
        let body_transform = at_template_size(body_transform);
        let body_mat = body_transform.to_matrix();
        let start_places: Vec<swtor_physics::driver::ragdoll::Frame> = template
            .parts
            .iter()
            .map(|part| {
                let local = bone_places.get(part.node).copied().unwrap_or_default();
                let world_t = Transform::from_matrix(body_mat * local.to_matrix());
                bevy_to_ragdoll_frame(world_t)
            })
            .collect();

        let id = self.world.spawn(
            template.clone(),
            &start_places,
            bevy_to_ragdoll_vec(velocity_bevy),
            false,
        );
        // Add a local ground probe patch beneath the defeated actor, owned by this ragdoll.
        self.next_ground_key = self.next_ground_key.wrapping_add(1).max(1);
        let ground_key = self.next_ground_key;
        let floor_phys = bevy_to_ragdoll_vec(body_transform.translation);
        let fall = self.falls.get(&who).copied();
        let up = fall.map_or(Vec3::Y, |f| f.up);
        let acted = fall.is_some_and(|f| f.acted);
        self.world.add_ground_slab(
            ground_key,
            floor_phys,
            bevy_to_ragdoll_vec(up),
            8.0,
            Some(id),
        );
        // A death animation has the blow in it.
        if !acted {
            let impulse_world = body_transform.rotation * fatal_impulse_local;
            // Chest is part 2 in SWTOR_PLAN; apply_fatal_impulse falls back to root part 0.
            self.world
                .apply_fatal_impulse(id, bevy_to_ragdoll_vec(impulse_world), 2);
        }

        // Precompute owning ragdoll part and rest offset for every skeleton bone.
        let n_bones = skeleton.skeleton.len();
        let mut bone_owner = vec![None; n_bones];
        let mut bone_rest_on_part = vec![Transform::IDENTITY; n_bones];
        let mut world_mats = Vec::new();
        viewer::model::world_from_local_into(skeleton, &compiled.rest_local, &mut world_mats);
        let mut rest_places = Vec::new();
        viewer::model::joint_transforms_into(&world_mats, &mut rest_places);
        for bone_idx in 0..n_bones {
            let mut cur = Some(bone_idx);
            let mut found = None;
            while let Some(idx) = cur {
                if let Some(p_idx) = template.parts.iter().position(|p| p.node == idx) {
                    found = Some(p_idx);
                    break;
                }
                cur = skeleton.skeleton[idx]
                    .parent
                    .and_then(|p| ((p as usize) < n_bones).then_some(p as usize));
            }
            // The spine and the pelvis hang from root joints of their own,
            // which are no part. Those go with the pelvis, the first part.
            let above_a_part = || {
                template.parts.iter().any(|p| {
                    let mut at = skeleton.skeleton.get(p.node).and_then(|b| b.parent);
                    let mut left = n_bones;
                    while let Some(up) = at.filter(|_| left > 0) {
                        if up as usize == bone_idx {
                            return true;
                        }
                        at = skeleton.skeleton.get(up as usize).and_then(|b| b.parent);
                        left -= 1;
                    }
                    false
                })
            };
            let found = found.or_else(|| above_a_part().then_some(0));
            bone_owner[bone_idx] = found;
            if let Some(p_idx) = found {
                let part_node = template.parts[p_idx].node;
                if let (Some(part_rest), Some(bone_rest)) =
                    (rest_places.get(part_node), rest_places.get(bone_idx))
                {
                    let rel = part_rest.to_matrix().inverse() * bone_rest.to_matrix();
                    bone_rest_on_part[bone_idx] = Transform::from_matrix(rel);
                }
            }
        }

        let sim_places = Vec::with_capacity(start_places.len());
        let hips = start_places.first().map_or(0.0, |p| p.translation.z);
        let acting = acted.then_some(Acting {
            since: f64::NAN,
            last: 0.0,
            hips: (hips, hips),
        });
        let targets = start_places;
        self.active.insert(
            who,
            ActiveRagdoll {
                landed: Vec::new(),
                acting,
                let_go: None,
                apart: Vec::new(),
                id,
                ground_key,
                template,
                bone_owner,
                bone_rest_on_part,
                targets,
                sim_places,
            },
        );
        Some(id)
    }

    /// Drives the active ragdoll toward `bone_places` with `muscles`, then
    /// writes the simulated ragdoll poses back into `bone_places`.
    pub fn drive_and_apply(
        &mut self,
        who: EntityId,
        seconds: f64,
        mut muscles: swtor_physics::driver::ragdoll::Muscles,
        body_transform: Transform,
        bone_places: &mut [Transform],
    ) -> bool {
        let Some(active) = self.active.get_mut(&who) else {
            return false;
        };
        let body_mat = at_template_size(body_transform).to_matrix();
        let body_inv = body_mat.inverse();
        if let Some(at) = active.let_go {
            let left = (1.0 - (seconds - at) / EASES_FOR).max(0.0) as f32;
            muscles.hold = 0.0;
            muscles.tone = EASES_BY * left;
        }
        if active.acting.is_some() || muscles.hold > 0.0 || muscles.tone > 0.0 {
            active.targets.clear();
            for part in &active.template.parts {
                let local = bone_places.get(part.node).copied().unwrap_or_default();
                let world_t = Transform::from_matrix(body_mat * local.to_matrix());
                active.targets.push(bevy_to_ragdoll_frame(world_t));
            }
        }
        if let Some(acting) = &mut active.acting {
            // Bones that are no part keep the place the animation has them
            // in, so nothing jumps when physics takes over.
            let first = acting.since.is_nan();
            if first {
                (acting.since, acting.last) = (seconds, seconds);
            }
            let hips = active.targets.first().map_or(0.0, |p| p.translation.z);
            let step = (seconds - acting.last) as f32;
            let falls = if step > 1e-4 {
                (acting.hips.1 - hips) / step
            } else {
                0.0
            };
            let down = acting.hips.0 - hips;
            (acting.last, acting.hips.1) = (seconds, hips);
            let acted = seconds - acting.since;
            self.world.puppet(active.id, &active.targets, seconds);
            if goes_limp(acted, falls, down) {
                self.world.let_go(active.id);
                active.acting = None;
                active.let_go = Some(seconds);
            }
            for (bone, rest) in active.bone_rest_on_part.iter_mut().enumerate() {
                let Some(part) = active.bone_owner[bone] else {
                    continue;
                };
                // A cut off part is in the hands of physics already.
                if self.world.cut_off(active.id, part) {
                    continue;
                }
                let on = active.template.parts[part].node;
                if let (Some(on), Some(own)) = (bone_places.get(on), bone_places.get(bone)) {
                    *rest = Transform::from_matrix(on.to_matrix().inverse() * own.to_matrix());
                }
            }
        } else if muscles.hold > 0.0 || muscles.tone > 0.0 {
            self.world
                .drive(active.id, &active.targets, muscles, seconds);
        }
        if !self.world.places_into(active.id, &mut active.sim_places) {
            return false;
        }
        if active.let_go == Some(seconds) {
            let world = &self.world;
            let ends = active.targets.iter().zip(&active.sim_places).enumerate();
            active.apart = ends
                .map(|(part, (acted, simulated))| {
                    if world.cut_off(active.id, part) {
                        return (Vec3::ZERO, Quat::IDENTITY);
                    }
                    let a = ragdoll_to_bevy_frame(*acted);
                    let b = ragdoll_to_bevy_frame(*simulated);
                    (
                        a.translation - b.translation,
                        a.rotation * b.rotation.inverse(),
                    )
                })
                .collect();
        }
        let left = active.let_go.map_or(0.0, |at| {
            (1.0 - (seconds - at) / JOINS_IN).clamp(0.0, 1.0) as f32
        });
        // Write simulated part transforms back to body-local Bevy space.
        // While the animation moves the body, that is only the cut off parts.
        let (world, id, acts) = (&self.world, active.id, active.acting.is_some());
        let simulated = |part: usize| !acts || world.cut_off(id, part);
        for (index, (part, sim_frame)) in active
            .template
            .parts
            .iter()
            .zip(&active.sim_places)
            .enumerate()
        {
            if part.node < bone_places.len() && simulated(index) {
                let mut world_t = ragdoll_to_bevy_frame(*sim_frame);
                if left > 0.0
                    && let Some((off, turn)) = active.apart.get(index)
                {
                    world_t.translation += *off * left;
                    world_t.rotation = Quat::IDENTITY.slerp(*turn, left) * world_t.rotation;
                }
                bone_places[part.node] = Transform::from_matrix(body_inv * world_t.to_matrix());
            }
        }
        // Carry non-part bones rigidly on their owning ragdoll part.
        for bone_idx in 0..bone_places.len().min(active.bone_owner.len()) {
            let Some(p_idx) = active.bone_owner[bone_idx] else {
                continue;
            };
            let part_node = active.template.parts[p_idx].node;
            if bone_idx == part_node || part_node >= bone_places.len() || !simulated(p_idx) {
                continue;
            }
            let part_t = bone_places[part_node];
            let rel = active.bone_rest_on_part[bone_idx];
            bone_places[bone_idx] = Transform::from_matrix(part_t.to_matrix() * rel.to_matrix());
        }
        true
    }
}

#[cfg(test)]
mod defeat_ragdoll_tests {
    use super::*;
    use fmt_swtor::gr2::{Bone, Kind, Model};

    fn test_swtor_humanoid_skeleton() -> Model {
        let mk = |name: &str, parent: Option<u32>, local_pos: [f32; 3]| {
            // GR2 skeleton local matrices are in decimetres (GR2_TO_METRES = 0.1).
            // Here we place bones directly using metre-scaled local translations
            // via `LocalBone::to_gr2_matrix` (10x for GR2 units).
            let m = bevy::math::Mat4::from_translation(Vec3::from_array(local_pos) * 10.0)
                .to_cols_array_2d();
            Bone {
                name: name.to_string(),
                parent,
                local: m,
                inverse_bind: bevy::math::Mat4::IDENTITY.to_cols_array_2d(),
            }
        };
        // Parent-relative positions in Bevy Y-up space (metres):
        // Pelvis at (0, 0.95, 0), spine up +Y, left arm -X/+X, legs down -Y.
        let skeleton = vec![
            mk("Pelvis", None, [0.0, 0.95, 0.0]),
            mk("LowerBack", Some(0), [0.0, 0.17, 0.0]),
            mk("Chest", Some(1), [0.0, 0.26, 0.0]),
            mk("Neck", Some(2), [0.0, 0.16, 0.0]),
            mk("Head", Some(3), [0.0, 0.12, 0.0]),
            mk("LeftShoulder", Some(2), [0.20, 0.06, 0.0]),
            mk("LeftElbow", Some(5), [0.26, -0.04, 0.0]),
            mk("LeftHand", Some(6), [0.24, -0.02, 0.0]),
            mk("RightShoulder", Some(2), [-0.20, 0.06, 0.0]),
            mk("RightElbow", Some(8), [-0.26, -0.04, 0.0]),
            mk("RightHand", Some(9), [-0.24, -0.02, 0.0]),
            mk("LeftHip", Some(0), [0.11, -0.05, 0.0]),
            mk("LeftKnee", Some(11), [0.0, -0.42, 0.02]),
            mk("LeftAnkle", Some(12), [0.0, -0.40, -0.02]),
            mk("RightHip", Some(0), [-0.11, -0.05, 0.0]),
            mk("RightKnee", Some(14), [0.0, -0.42, 0.02]),
            mk("RightAnkle", Some(15), [0.0, -0.40, -0.02]),
        ];
        Model {
            kind: Kind::Skeleton,
            meshes: Vec::new(),
            skeleton,
            attachments: Vec::new(),
            materials: Vec::new(),
            bounds: fmt_swtor::gr2::Bounds {
                min: [0.0; 3],
                max: [0.0; 3],
            },
        }
    }

    #[test]
    fn defeated_actor_spawns_swtor_ragdoll_plan() {
        let skeleton = test_swtor_humanoid_skeleton();
        let compiled = viewer::model::CompiledSkeleton::new(&skeleton);
        let mut world_mats = Vec::new();
        viewer::model::world_from_local_into(&skeleton, &compiled.rest_local, &mut world_mats);
        let mut places = Vec::new();
        viewer::model::joint_transforms_into(&world_mats, &mut places);

        // Step the driver into defeat via Request::Die.
        let sets = Sets::default();
        let none = |_: &str| None;
        let mut driver = Driver::new(Weapon::Saber, 2);
        driver.set_fatal_impulse([0.0, 20.0, -120.0]);
        driver.request(
            Request::Die {
                on_back: true,
                clip: None,
            },
            &sets,
            &none,
        );
        assert!(driver.dead());
        assert!(driver.ragdoll_active());
        let pose = driver.step(1.0 / 60.0, Motion::default(), &sets, &none);
        let rag_pose = pose.ragdoll.expect("defeat pose must carry ragdoll state");

        let mut ragdolls = DefeatRagdolls::default();
        let who = EntityId(42);
        let body_t = Transform::from_translation(Vec3::new(3.0, 0.0, -5.0));
        let start_pelvis_y = places[0].translation.y;

        let id = ragdolls
            .spawn_for_defeat(
                who,
                "bfnnew",
                &compiled,
                &skeleton,
                true,
                body_t,
                &places,
                Vec3::ZERO,
                Vec3::from_array(rag_pose.impulse),
            )
            .expect("SWTOR_PLAN ragdoll must spawn for humanoid skeleton");
        assert!(ragdolls.is_active(who));
        assert_eq!(ragdolls.count(), 1);
        assert_eq!(ragdolls.world.places(id).unwrap().len(), 14);

        for i in 1..=90 {
            let t = i as f32 / 60.0;
            let p = driver.step(1.0 / 60.0, Motion::default(), &sets, &none);
            let rp = p.ragdoll.unwrap();
            ragdolls.step_world(1.0 / 60.0);
            assert!(ragdolls.drive_and_apply(who, t as f64, rp.muscles, body_t, &mut places));
        }

        assert!(
            places[0].translation.y < start_pelvis_y - 0.15,
            "pelvis should drop toward floor under ragdoll gravity (start={start_pelvis_y}, end={})",
            places[0].translation.y
        );

        // Revive clears the driver ragdoll state and removes the physics body.
        driver.request(Request::Revive, &sets, &none);
        assert!(!driver.dead());
        assert!(!driver.ragdoll_active());
        ragdolls.remove(who);
        assert!(!ragdolls.is_active(who));
        assert_eq!(ragdolls.count(), 0);
    }

    #[test]
    fn a_larger_body_keeps_its_size_as_a_ragdoll() {
        let skeleton = test_swtor_humanoid_skeleton();
        let compiled = viewer::model::CompiledSkeleton::new(&skeleton);
        let mut world_mats = Vec::new();
        viewer::model::world_from_local_into(&skeleton, &compiled.rest_local, &mut world_mats);
        let mut places = Vec::new();
        viewer::model::joint_transforms_into(&world_mats, &mut places);
        let mut ragdolls = DefeatRagdolls::default();
        let who = EntityId(43);
        let body =
            Transform::from_translation(Vec3::new(3.0, 0.0, -5.0)).with_scale(Vec3::splat(1.25));
        ragdolls
            .spawn_for_defeat(
                who,
                "bfnnew",
                &compiled,
                &skeleton,
                true,
                body,
                &places,
                Vec3::ZERO,
                Vec3::ZERO,
            )
            .expect("a humanoid skeleton has a ragdoll");
        for i in 1..=30 {
            ragdolls.step_world(1.0 / 60.0);
            let muscles = swtor_physics::driver::ragdoll::Muscles::LIMP;
            let seconds = f64::from(i) / 60.0;
            assert!(ragdolls.drive_and_apply(who, seconds, muscles, body, &mut places));
        }
        for place in &places {
            assert!(
                (place.scale - Vec3::ONE).abs().max_element() < 1e-3,
                "a joint shrank to {}",
                place.scale
            );
        }
        assert!(ragdolls.falls_freely(who));
        ragdolls.remove(who);
        assert!(!ragdolls.falls_freely(who));
    }

    #[test]
    fn a_clip_played_backwards_keeps_its_notes_around_the_blow() {
        use fmt_swtor::aam;
        assert_eq!(backwards("cb_a@back9"), ("cb_a", Some(9)));
        assert_eq!(backwards("cb_a"), ("cb_a", None));
        let clip = ClipFacts {
            events: vec![
                (aam::RIGHT_WEAPON_SWING_START, 0.1),
                (aam::RIGHT_WEAPON_HIT, 0.2),
                (aam::RIGHT_WEAPON_HANDLING_FOLEY, 0.8),
            ],
            strike: Some(0.2),
            ..(*facts(1.0, None, &[])).clone()
        }
        .backwards(0.6);
        assert!((clip.length - 0.6).abs() < 1e-5);
        assert!((clip.strike.unwrap() - 0.4).abs() < 1e-5);
        for (note, at) in clip.events.iter().zip([0.3, 0.4, 0.6]) {
            assert!((note.1 - at).abs() < 1e-5, "{note:?}");
        }
    }

    /// A standing body of SWTOR's that goes limp makes a sound when it hits
    /// the floor, and then lies silent. Without an install it does nothing.
    #[test]
    fn live_a_limp_body_lands_with_a_sound() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let names = swtor_world::clips::game_clip_names(&install);
        let set = crate::body_type_set(&install, &names, "bmn").expect("the bmn body set");
        let mut world_mats = Vec::new();
        let rest = &set.compiled.rest_local;
        viewer::model::world_from_local_into(&set.skeleton, rest, &mut world_mats);
        let mut places = Vec::new();
        viewer::model::joint_transforms_into(&world_mats, &mut places);
        let mut ragdolls = DefeatRagdolls::default();
        let who = EntityId(44);
        let body = Transform::from_translation(Vec3::new(3.0, 1.0, -5.0));
        ragdolls
            .spawn_for_defeat(
                who,
                "bmnnew",
                &set.compiled,
                &set.skeleton,
                true,
                body,
                &places,
                Vec3::ZERO,
                Vec3::ZERO,
            )
            .expect("a ragdoll");
        assert!(ragdolls.falls_freely(who));
        let mut sounds = Vec::new();
        for i in 1..=360 {
            let seconds = f64::from(i) / 60.0;
            ragdolls.step_world(1.0 / 60.0);
            let limp = swtor_physics::driver::ragdoll::Muscles::LIMP;
            assert!(ragdolls.drive_and_apply(who, seconds, limp, body, &mut places));
            for s in ragdolls.landing_sounds(seconds) {
                sounds.push((seconds, s));
            }
        }
        assert!((1..=5).contains(&sounds.len()), "{} sounds", sounds.len());
        for (at, sound) in &sounds {
            assert!(*at < 4.0, "a sound at {at}");
            assert!(sound.at.distance(body.translation) < 3.0, "{}", sound.at);
            assert!((0.05..=0.65).contains(&sound.gain), "{}", sound.gain);
        }
    }

    /// The swings that OpenHero plays backwards start after the cut and end in
    /// the stance that the clip starts from. Without an install it does nothing.
    #[test]
    fn live_backwards_swings_end_where_the_clip_begins() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).unwrap();
        let names = swtor_world::clips::game_clip_names(&install);
        let set = crate::body_type_set(&install, &names, "bmn").expect("the bmn body set");
        for (clip, from) in [
            ("cb_pole_attack_right_1", 7),
            ("cb_2saber_attack_right_1", 8),
            ("cb_2saber_attack_right_2", 8),
            ("cb_2saber_attack_right_3", 8),
        ] {
            let mut bank = ClipBank::default();
            let mut load = |name: &str| {
                let loaded = bank.clip(&install, &set.folder, &set.skeleton, name);
                loaded.unwrap_or_else(|| panic!("{name}"))
            };
            let plain = load(clip);
            let back = load(&format!("{clip}@back{from}"));
            let start = from as f32 / plain.clip.fps;
            assert!((back.clip.length - start).abs() < 1e-4);
            for (at, was) in [(0.0, start), (start, 0.0)] {
                let (now, then) = (back.clip.pose_at(at), plain.clip.pose_at(was));
                for ((q, p), (r, o)) in now.iter().zip(&then) {
                    let same = q.x * r.x + q.y * r.y + q.z * r.z + q.w * r.w;
                    let off = (p.x - o.x).abs() + (p.y - o.y).abs() + (p.z - o.z).abs();
                    assert!(same.abs() > 0.999 && off < 0.05, "{clip} at {at}");
                }
            }
            let (hit, was) = (back.strike.unwrap(), plain.strike.unwrap());
            assert!((hit + was - start).abs() < 1e-4, "{hit} {was}");
            assert!(hit < 0.35, "{clip} lands at {hit}");
        }
    }

    #[test]
    fn a_hand_lands_more_quietly_than_a_body() {
        assert!((landing_gain(70.0, 4.0) - 0.65).abs() < 1e-3);
        assert!(landing_gain(0.4, 4.0) < 0.3);
        assert!(landing_gain(70.0, 1.3) < landing_gain(70.0, 3.0));
    }

    #[test]
    fn clip_bank_deduplicates_in_flight_requests_and_drains_cleanly() {
        let _pool = bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let skeleton = fmt_swtor::gr2::Model {
            kind: fmt_swtor::gr2::Kind::Skeleton,
            bounds: fmt_swtor::gr2::Bounds::default(),
            materials: Vec::new(),
            skeleton: Vec::new(),
            meshes: Vec::new(),
            attachments: Vec::new(),
        };
        let skel_key = skeleton_key(&skeleton);
        let mut bank = ClipBank::default();
        let key = ("bfnnew".to_string(), skel_key, "missing_clip".to_string());
        let task = bevy::tasks::AsyncComputeTaskPool::get().spawn(async { None });
        bank.in_flight.insert(key, task);
        assert_eq!(bank.in_flight_count(), 1);

        // Concurrent request for the same key deduplicates and returns None without panicking.
        let tmp = std::env::temp_dir().join("openhero_clip_bank_dedup");
        let _ = std::fs::create_dir_all(tmp.join("Assets"));
        let install = tor_vfs::Install::open(&tmp).expect("open empty temp install");
        assert!(
            bank.clip(&install, "bfnnew", &skeleton, "missing_clip")
                .is_none()
        );
        assert_eq!(bank.in_flight_count(), 1);

        for _ in 0..50 {
            bank.drain_async(8);
            if bank.in_flight_count() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(bank.in_flight_count(), 0);
        // Negative lookup is cached in `clips` so it won't retry.
        assert!(
            bank.clips
                .get("bfnnew")
                .and_then(|s| s.get(&skel_key))
                .and_then(|m| m.get("missing_clip"))
                .is_some_and(Option::is_none)
        );
    }

    #[test]
    fn clip_bank_caches_missing_path_immediately_without_spawning() {
        let skeleton = fmt_swtor::gr2::Model {
            kind: fmt_swtor::gr2::Kind::Skeleton,
            bounds: fmt_swtor::gr2::Bounds::default(),
            materials: Vec::new(),
            skeleton: Vec::new(),
            meshes: Vec::new(),
            attachments: Vec::new(),
        };
        let skel_key = skeleton_key(&skeleton);
        let mut bank = ClipBank::default();
        bank.folders
            .insert("bfnnew".to_string(), Arc::new(BTreeSet::new()));
        let tmp = std::env::temp_dir().join("openhero_clip_bank_missing");
        let _ = std::fs::create_dir_all(tmp.join("Assets"));
        let install = tor_vfs::Install::open(&tmp).expect("open empty temp install");
        assert!(
            bank.clip(&install, "bfnnew", &skeleton, "no_such_clip")
                .is_none()
        );
        assert_eq!(bank.in_flight_count(), 0);
        assert!(
            bank.clips
                .get("bfnnew")
                .and_then(|s| s.get(&skel_key))
                .and_then(|m| m.get("no_such_clip"))
                .is_some_and(Option::is_none)
        );
    }

    #[test]
    fn clip_bank_keeps_the_facts_of_a_drained_clip_and_fails_a_broken_one() {
        let _pool = bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let skeleton = empty_skeleton();
        let skel_key = skeleton_key(&skeleton);
        let mut bank = ClipBank::default();
        let install = empty_install("openhero_clip_bank_drain");
        let loaded = loaded_clip(0.75, Some(0.25), &[]);
        for (name, result) in [("ability_hit", Some(loaded)), ("broken", None)] {
            bank.in_flight.insert(
                ("bfnnew".to_string(), skel_key, name.to_string()),
                bevy::tasks::AsyncComputeTaskPool::get().spawn(async move { result }),
            );
        }
        // The broken clip has a readable header, but no pose for this body.
        bank.facts
            .entry("bfnnew".to_string())
            .or_default()
            .insert("broken".to_string(), Some(facts(1.0, None, &[])));
        drain_all(&mut bank);
        assert_eq!(
            bank.length(&install, "bfnnew", &skeleton, "ability_hit"),
            Some(0.75)
        );
        let hit = bank.facts(&install, "bfnnew", "ability_hit").unwrap();
        assert_eq!(hit.strike, Some(0.25));
        assert_eq!(bank.length(&install, "bfnnew", &skeleton, "broken"), None);
    }

    #[test]
    fn drain_layer_events_does_not_skip_weapon_on_while_clip_in_flight() {
        let play1 = swtor_physics::driver::Play {
            clip: "draw_saber".to_string(),
            time: 0.15,
            looped: false,
            weight: 1.0,
        };
        let mut prev_slot = None;
        let mut ev1 = Vec::new();
        // Frame 1: the clip's facts are not known, play.time has reached 0.15s.
        step_layer_events(Some(&play1), &mut prev_slot, None, None, &mut ev1);
        assert!(!ev1.contains(&fmt_swtor::aam::RIGHT_WEAPON_ON));

        // Frame 2: the facts arrive and carry RIGHT_WEAPON_ON at 0.10s.
        let loaded = ClipFacts {
            events: vec![(fmt_swtor::aam::RIGHT_WEAPON_ON, 0.10)],
            ..(*facts(0.5, None, &[])).clone()
        };
        let play2 = swtor_physics::driver::Play {
            time: 0.20,
            ..play1
        };
        let mut ev2 = Vec::new();
        step_layer_events(Some(&play2), &mut prev_slot, Some(&loaded), None, &mut ev2);
        assert!(
            ev2.contains(&fmt_swtor::aam::RIGHT_WEAPON_ON),
            "RIGHT_WEAPON_ON must not be skipped while clip was in-flight: {ev2:?}"
        );
    }

    #[test]
    fn a_clip_that_starts_again_gives_its_notes_again() {
        let clip = ClipFacts {
            events: vec![(fmt_swtor::aam::RIGHT_WEAPON_FIRE, 0.1)],
            ..(*facts(0.5, None, &[])).clone()
        };
        let mut slot = None;
        let mut step = |time: f32| {
            let play = swtor_physics::driver::Play {
                clip: "cb_rifle_fire".to_string(),
                time,
                looped: false,
                weight: 1.0,
            };
            let mut out = Vec::new();
            step_layer_events(Some(&play), &mut slot, Some(&clip), None, &mut out);
            out
        };
        let fire = fmt_swtor::aam::RIGHT_WEAPON_FIRE;
        assert_eq!(step(0.0), vec![NOTE_BEGIN]);
        assert_eq!(step(0.2), vec![fire]);
        assert_eq!(step(0.5), vec![NOTE_END, NOTE_BLEND_OUT]);
        assert!(step(0.5).is_empty());
        // The script plays the clip again after its end.
        assert_eq!(step(0.0), vec![NOTE_BEGIN]);
        assert_eq!(step(0.2), vec![fire]);
        // A new use cuts the clip short.
        assert_eq!(step(0.0), vec![NOTE_END, NOTE_BLEND_OUT, NOTE_BEGIN]);
        assert_eq!(step(0.2), vec![fire]);
    }

    #[test]
    fn a_clips_shots_come_from_both_hands() {
        let shot = |at: f32, off_hand: bool| Shot { at, off_hand };
        let both = [(48, 0.0), (49, 0.1), (50, 0.2), (49, 0.3), (2, 0.5)];
        assert_eq!(
            shots_of(&both),
            vec![shot(0.1, false), shot(0.2, true), shot(0.3, false)]
        );
        // The hands' notes are no shots of their own beside the plain ones.
        let plain = [(49, 0.1), (7, 0.15), (50, 0.2), (7, 0.4)];
        assert_eq!(shots_of(&plain), vec![shot(0.15, false), shot(0.4, false)]);
        assert!(shots_of(&[(12, 0.2)]).is_empty());
    }

    #[test]
    fn the_players_later_swings_wait_to_be_asked_for() {
        let base = empty_set();
        let install = empty_install("openhero_driven_one_swing");
        let mut bank = ClipBank::default();
        // No other test uses this ability, so they can run at the same time.
        let id = play::AbilityId(990_080);
        let flurry = || Flurry {
            ability: id,
            action: "MeleeFlurry".into(),
            left: vec![2, 3],
            next_in: 0.3,
            spacing: 0.3,
        };
        let left = |d: &Driven| d.flurry.as_ref().map_or(0, |f| f.left.len());
        let mut player = Driven::new_for_test(&base, Weapon::Rifle, 1);
        player.id = viewer::PLAYER.0;
        wait_for_player_swings(Some((id, 3)));
        player.flurry = Some(flurry());
        player.advance_flurry(1.0, &mut bank, &install, &base);
        assert_eq!(left(&player), 2, "nobody asked for the second swing");
        allow_player_swing(id, Asked::Press);
        player.advance_flurry(0.01, &mut bank, &install, &base);
        assert_eq!(left(&player), 1);
        player.advance_flurry(1.0, &mut bank, &install, &base);
        assert_eq!(left(&player), 1);
        wait_for_player_swings(None);
        player.advance_flurry(1.0, &mut bank, &install, &base);
        assert_eq!(left(&player), 0);
        // Another character's flurry plays through.
        wait_for_player_swings(Some((id, 3)));
        let mut other = Driven::new_for_test(&base, Weapon::Rifle, 1);
        other.id = 77;
        other.flurry = Some(flurry());
        other.advance_flurry(1.0, &mut bank, &install, &base);
        assert_eq!(left(&other), 1);
        wait_for_player_swings(None);
    }

    /// A burst of three shots of the right hand. The left hand's note lies
    /// between the first two.
    fn burst() -> ClipFacts {
        let events = vec![
            (fmt_swtor::aam::RIGHT_WEAPON_FIRE, 0.3),
            (NOTE_FIRE_OFF_HAND, 0.4),
            (fmt_swtor::aam::RIGHT_WEAPON_FIRE, 0.45),
            (fmt_swtor::aam::RIGHT_WEAPON_FIRE, 0.7),
        ];
        ClipFacts {
            length: 1.5,
            strike: None,
            fires: shots_of(&events),
            events,
        }
    }

    #[test]
    fn a_part_of_a_burst_has_the_note_of_its_own_shot_only() {
        let facts = burst();
        for (number, at) in [(0, 0.3), (1, 0.45), (2, 0.7), (3, 0.3)] {
            let cut = ShotCut::of("burst", &facts, number).unwrap();
            assert_eq!(cut.shot.at, at, "shot {number}");
            assert!(cut.start < at && at < cut.stop && at - cut.start <= 0.081);
            let mut slot = None;
            let mut out = Vec::new();
            // The layer stands still at the end of the part.
            for time in [cut.start + 0.01, at + 0.001, cut.stop, cut.stop] {
                let mut play = Some(swtor_physics::driver::Play {
                    clip: "burst".into(),
                    time,
                    looped: false,
                    weight: 1.0,
                });
                cut.fit_play(&mut play, true);
                let from = Some(cut.start);
                step_layer_events(play.as_ref(), &mut slot, Some(&facts), from, &mut out);
            }
            assert_eq!(out[0], NOTE_BEGIN);
            let fired = out.iter().filter(|id| is_fire_note(**id)).count();
            assert_eq!(fired, 1, "shot {number}: {out:?}");
        }
        let silent = ClipFacts {
            fires: Vec::new(),
            events: Vec::new(),
            ..facts
        };
        assert!(ShotCut::of("burst", &silent, 0).is_none());
    }

    #[test]
    fn a_part_of_a_burst_stops_before_the_next_shot() {
        let facts = burst();
        let first = ShotCut::of("burst", &facts, 0).unwrap();
        let mut clip = ActionClip::once("burst", facts.length);
        first.fit_clip(&mut clip);
        assert_eq!(clip.start, first.start);
        assert!(clip.length < facts.length && first.stop < 0.4);
        let play = |time| {
            Some(swtor_physics::driver::Play {
                clip: "burst".into(),
                time,
                looped: false,
                weight: 1.0,
            })
        };
        let mut late = play(0.9);
        first.fit_play(&mut late, true);
        assert_eq!(late.unwrap().time, first.stop);
        // The part fades in by itself.
        let mut early = play(first.start);
        first.fit_play(&mut early, true);
        assert_eq!(early.unwrap().weight, 0.0);
        // The last shot goes on to the end of the clip.
        let last = ShotCut::of("burst", &facts, 2).unwrap();
        let mut clip = ActionClip::once("burst", facts.length);
        last.fit_clip(&mut clip);
        assert_eq!((last.stop, clip.length), (facts.length, facts.length));
    }

    #[test]
    fn the_player_plays_one_shot_for_each_ask() {
        let base = empty_set();
        let install = empty_install("openhero_driven_one_shot");
        let mut bank = ClipBank::default();
        bank.folders
            .insert("bfnnew".to_string(), Arc::new(BTreeSet::new()));
        bank.facts
            .entry("bfnnew".to_string())
            .or_default()
            .insert("burst".to_string(), Some(Arc::new(burst())));
        // No other test uses this ability or this static.
        let id = play::AbilityId(990_081);
        let mut player = Driven::new_for_test(&base, Weapon::Rifle, 1);
        player.id = viewer::PLAYER.0;
        let mut cut = |player: &mut Driven| {
            let mut clip = ActionClip::once("burst", 1.5);
            player.cut_to_player_shot(id, &mut clip, &mut bank, &install, "bfnnew");
            player.shot_cut.as_ref().map(|cut| cut.shot.at)
        };
        play_player_shot(Some((id, 1)));
        assert_eq!(cut(&mut player), Some(0.45));
        let mut other = Driven::new_for_test(&base, Weapon::Rifle, 1);
        other.id = 77;
        assert_eq!(cut(&mut other), None, "another character fires the burst");
        // A charged attack fires the whole burst.
        play_player_shot(None);
        assert_eq!(cut(&mut player), None);
        assert!(player.cut_before.is_some());
    }

    #[test]
    fn a_later_shot_asks_for_the_attack_again() {
        let (by, ability) = (EntityId(1), play::AbilityId(990_082));
        let mut asks = Asks::default();
        let number = 1;
        asks_from_events(
            &[sim::Event::Shot {
                by,
                ability,
                number,
            }],
            &mut asks,
        );
        assert!(matches!(asks.0[..], [(who, Ask::Ability(a), _)] if who == by && a == ability));
    }

    #[test]
    fn a_gun_does_not_replay_a_burst_that_its_script_shoots() {
        use fmt_swtor::gom::epp::Script;
        use swtor_combat_data::appearance_script::{ScriptPlan, Start};
        let base = empty_set();
        let install = empty_install("openhero_driven_scripted_burst");
        let mut bank = ClipBank::default();
        let id = play::AbilityId(990_078);
        crate::fx::set_ability_scripts(
            id,
            vec![ScriptPlan {
                name: "epp.test_burst".into(),
                start: Start::Hit,
                script: Script {
                    replays_appearance: true,
                    ..Default::default()
                },
                effects: Vec::new(),
                voices: Vec::new(),
                weapons: Vec::new(),
                caster_weapons: Vec::new(),
                gate: None,
                action_clips: Vec::new(),
            }],
        );
        assert!(script_repeats_shots(id));
        assert!(!script_repeats_shots(play::AbilityId(990_079)));
        let hit = FlurryHit {
            who: EntityId(1),
            ability: id,
            blows: 7,
        };
        let mut gun = Driven::new_for_test(&base, Weapon::Rifle, 1);
        gun.ability_action = Some((id, "RangeShoot".to_string()));
        gun.start_flurry(&hit, &mut bank, &install, &base);
        assert!(gun.flurry_started && gun.flurry.is_none());
        gun.advance_flurry(1.0, &mut bank, &install, &base);
        assert!(gun.flurry_bolts.is_empty());
    }

    #[test]
    fn read_jba_length_from_bytes_parses_32bit_and_64bit_headers() {
        // 32-bit .jba header: u32(0) at 0..4, f32 length at 4..8.
        let mut buf32 = [0u8; 20];
        buf32[4..8].copy_from_slice(&1.35f32.to_le_bytes());
        let len32 = read_jba_length_from_bytes(&buf32).expect("32-bit length");
        assert!((len32 - 1.35).abs() < 1e-5);

        // 64-bit JAWB header: b"JAWB" at 0..4, f32 length at 0x10..0x14.
        let mut buf64 = [0u8; 20];
        buf64[0..4].copy_from_slice(b"JAWB");
        buf64[0x10..0x14].copy_from_slice(&2.25f32.to_le_bytes());
        let len64 = read_jba_length_from_bytes(&buf64).expect("64-bit length");
        assert!((len64 - 2.25).abs() < 1e-5);
    }

    fn empty_skeleton() -> fmt_swtor::gr2::Model {
        fmt_swtor::gr2::Model {
            kind: fmt_swtor::gr2::Kind::Skeleton,
            bounds: fmt_swtor::gr2::Bounds::default(),
            materials: Vec::new(),
            skeleton: Vec::new(),
            meshes: Vec::new(),
            attachments: Vec::new(),
        }
    }

    fn empty_install(name: &str) -> Arc<tor_vfs::Install> {
        let tmp = std::env::temp_dir().join(name);
        let _ = std::fs::create_dir_all(tmp.join("Assets"));
        Arc::new(tor_vfs::Install::open(&tmp).expect("open empty temp install"))
    }

    fn jba(length: f32) -> Jba {
        Jba {
            length,
            fps: 30.0,
            frames: 0,
            bones: Vec::new(),
            root_motion: fmt_swtor::jba::RootMotion::default(),
        }
    }

    /// Main-hand shots at these times.
    fn shots_at(times: &[f32]) -> Vec<Shot> {
        let shot = |&at: &f32| Shot {
            at,
            off_hand: false,
        };
        times.iter().map(shot).collect()
    }

    fn loaded_clip(length: f32, strike: Option<f32>, fires: &[f32]) -> Arc<Loaded> {
        Arc::new(Loaded {
            clip: jba(length),
            bones: Vec::new(),
            strike,
            fires: shots_at(fires),
            events: Vec::new(),
        })
    }

    fn facts(length: f32, strike: Option<f32>, fires: &[f32]) -> Arc<ClipFacts> {
        Arc::new(ClipFacts::of(&loaded_clip(length, strike, fires)))
    }

    fn drain_all(bank: &mut ClipBank) {
        for _ in 0..200 {
            bank.drain_async(8);
            if bank.in_flight_count() == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("the clip loads never finished");
    }

    fn empty_set() -> Arc<AnimationSet> {
        let skeleton = empty_skeleton();
        let clip = Arc::new(jba(1.0));
        Arc::new(AnimationSet {
            folder: "bfnnew".to_string(),
            rig: "bfnnew_skeleton".to_string(),
            anim_path: None,
            actions: None,
            compiled: Arc::new(viewer::model::CompiledSkeleton::new(&skeleton)),
            skeleton: Arc::new(skeleton),
            idle: clip.clone(),
            walk: clip.clone(),
            run: clip.clone(),
            walk_back: clip.clone(),
            run_back: clip,
            idle_bone: Vec::new(),
            walk_bone: Vec::new(),
            run_bone: Vec::new(),
            walk_back_bone: Vec::new(),
            run_back_bone: Vec::new(),
            rest_joint_transforms: Vec::new(),
            base_inverse_binds: Vec::new(),
        })
    }

    fn slash_action(ability: play::AbilityId, clip: &str) -> ScriptAction {
        ScriptAction {
            who: EntityId(1),
            ability,
            action: "Slash".to_string(),
            choices: vec![swtor_combat_data::appearance_script::ClipChoice {
                clip: clip.to_string(),
                full_body: false,
                locked: false,
                looped: false,
                blend_in: None,
                blend_out: None,
            }],
        }
    }

    #[test]
    fn an_ability_starts_with_its_blow_times_while_its_pose_still_decodes() {
        let _pool = bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let base = empty_set();
        let install = empty_install("openhero_driven_late_clip");
        let mut bank = ClipBank::default();
        bank.set_install(install.clone());
        bank.folders
            .insert("bfnnew".to_string(), Arc::new(BTreeSet::new()));
        bank.facts.entry("bfnnew".to_string()).or_default().insert(
            "late_slash".to_string(),
            Some(facts(1.0, Some(0.35), &[0.1, 0.4])),
        );
        // A load that never finishes stands for a slow decode.
        bank.in_flight.insert(
            (
                "bfnnew".to_string(),
                skeleton_key(&base.skeleton),
                "late_slash".to_string(),
            ),
            bevy::tasks::AsyncComputeTaskPool::get().spawn(std::future::pending()),
        );
        let id = play::AbilityId(77);
        let mut driven = Driven::new_for_test(&base, Weapon::Saber, 1);
        driven.script_actions.push(slash_action(id, "late_slash"));
        driven.ask(Ask::Ability(id), &mut bank, &install, &base);

        assert_eq!(bank.in_flight_count(), 1, "the pose is still decoding");
        assert_eq!(driven.ability_clip.as_deref(), Some("late_slash"));
        assert_eq!(driven.strike, Some(0.35));
        assert_eq!(driven.fires, shots_at(&[0.1, 0.4]));
        assert!(driven.driver.swinging(), "the action must start at once");

        // A script's later step brings its own clip's times.
        driven.strike = None;
        driven.fires.clear();
        driven.script_actions.push(slash_action(id, "late_slash"));
        driven.play_script_actions(&mut bank, &install, &base);
        assert_eq!(driven.strike, Some(0.35));
        assert_eq!(driven.fires, shots_at(&[0.1, 0.4]));
    }

    #[test]
    fn the_ability_bars_clips_are_named_for_the_weapon_in_hand() {
        use fmt_swtor::gom::epp::{PlayAction, Script, Who};
        use swtor_combat_data::appearance_script::{ScriptPlan, Start};
        let id = play::AbilityId(990_077);
        let before = crate::fx::ability_scripts_revision();
        let mut choices = slash_action(id, "cb_rifle_fire_big").choices;
        choices.extend(slash_action(id, "cb_saber_slash").choices);
        crate::fx::set_ability_scripts(
            id,
            vec![ScriptPlan {
                name: "epp.test".into(),
                start: Start::Use,
                script: Script {
                    actions: vec![PlayAction {
                        action: "Slash".into(),
                        overlay: false,
                        who: Who::Caster,
                        step: 1,
                        trigger: None,
                        float_87: None,
                        clip_end: None,
                        clip_speed: None,
                    }],
                    ..Default::default()
                },
                effects: Vec::new(),
                voices: Vec::new(),
                weapons: Vec::new(),
                caster_weapons: Vec::new(),
                gate: None,
                action_clips: vec![choices],
            }],
        );
        assert!(crate::fx::ability_scripts_revision() > before);
        let present: BTreeSet<String> = ["cb_rifle_fire_big", "cb_saber_slash", "cb_saber_idle"]
            .into_iter()
            .map(String::from)
            .collect();
        let install = empty_install("openhero_driven_bar_clips");
        let set = empty_set();
        let names = |weapon| ability_clip_names(&present, &set, &install, weapon, &[id]);
        assert_eq!(
            names(Weapon::Saber),
            BTreeSet::from(["cb_saber_slash".to_string()])
        );
        assert_eq!(
            names(Weapon::Rifle),
            BTreeSet::from(["cb_rifle_fire_big".to_string()])
        );
    }

    #[test]
    fn a_stance_set_waits_for_every_movement_clip() {
        let _pool = bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let base = empty_set();
        let install = empty_install("openhero_driven_stance_set");
        let mut bank = ClipBank::default();
        bank.set_install(install.clone());
        let mut driven = Driven::new_for_test(&base, Weapon::Saber, 1);
        let stance = Stance::Combat(Weapon::Saber);
        let names: BTreeSet<String> = ["cb_saber_idle", "mv_cb_saber_run_forward"]
            .into_iter()
            .map(String::from)
            .collect();
        driven.sets = Arc::new(Sets::from_clips(&names, Weapon::Saber));
        let idle = driven
            .sets
            .clip(stance, Role::Idle)
            .expect("the combat idle")
            .to_string();
        bank.insert_test_clip(
            "bfnnew",
            &base.skeleton,
            &idle,
            Loaded {
                clip: jba(2.0),
                bones: Vec::new(),
                strike: None,
                fires: Vec::new(),
                events: Vec::new(),
            },
        );
        let key = skeleton_key(&base.skeleton);
        let run = driven
            .sets
            .clip(stance, Role::RunForward)
            .expect("the combat run")
            .to_string();
        assert_ne!(idle, run);
        bank.in_flight.insert(
            ("bfnnew".to_string(), key, run),
            bevy::tasks::AsyncComputeTaskPool::get()
                .spawn(async move { Some(loaded_clip(3.0, None, &[])) }),
        );
        bank.folders.insert("bfnnew".to_string(), Arc::new(names));
        driven.stance = stance;

        let early = driven.movement_set(&mut bank, &install, &base);
        assert!(Arc::ptr_eq(&early, &base));
        assert!(driven.set_pending);
        drain_all(&mut bank);
        let late = driven.movement_set(&mut bank, &install, &base);
        assert!(!driven.set_pending);
        assert_eq!(late.idle.length, 2.0);
        assert_eq!(late.run.length, 3.0, "the run must not fall back to idle");
    }

    const HIDE: &str = "cb_rifle_cover_crouch_hide_idle_1";
    const AIM: &str = "cb_rifle_sniper_idle_1";
    const ENTER: &str = "cb_rifle_cover_crouch_enter_far";
    const ROLL: &str = "cb_dive_roll_rifle_crouch_left_01";

    /// A body with a rifle, and a bank whose folder holds the cover clips.
    /// Each clip has a length of its own.
    fn cover_body(name: &str) -> (Arc<AnimationSet>, Arc<tor_vfs::Install>, ClipBank, Driven) {
        let base = empty_set();
        let install = empty_install(name);
        let mut bank = ClipBank::default();
        let lengths = [
            ("cb_rifle_idle", 2.0),
            (HIDE, 4.0),
            (AIM, 5.0),
            (ENTER, 1.5),
            (ROLL, 1.0),
        ];
        let names: BTreeSet<String> = lengths.iter().map(|(n, _)| n.to_string()).collect();
        for (clip, length) in lengths {
            let loaded = Loaded {
                clip: jba(length),
                bones: Vec::new(),
                strike: None,
                fires: Vec::new(),
                events: Vec::new(),
            };
            bank.insert_test_clip("bfnnew", &base.skeleton, clip, loaded);
        }
        let mut driven = Driven::new_for_test(&base, Weapon::Rifle, 0);
        driven.sets = Arc::new(Sets::from_clips(&names, Weapon::Rifle));
        bank.folders.insert("bfnnew".to_string(), Arc::new(names));
        (base, install, bank, driven)
    }

    /// A guarding body with a single lightsaber or none, whose folder holds the
    /// block and parry clips of both.
    fn guarding_body(
        name: &str,
        weapon: Weapon,
    ) -> (Arc<AnimationSet>, Arc<tor_vfs::Install>, ClipBank, Driven) {
        let base = empty_set();
        let install = empty_install(name);
        let mut bank = ClipBank::default();
        let clips = [
            ("cb_saber_block_high_right_1", 0.93, None),
            ("cb_saber_block_high_right_2", 0.93, None),
            ("cb_saber_parry_east_right", 1.07, Some(0.3)),
            ("cb_saber_parry_high_right_1", 1.07, Some(0.3)),
            ("cb_saber_parry_high_right_2", 1.07, Some(0.3)),
            ("cb_unarmed_parry_high_right_1", 1.07, None),
            ("cb_unarmed_parry_north_right_1", 1.07, None),
        ];
        let names: BTreeSet<String> = clips.iter().map(|(n, ..)| n.to_string()).collect();
        bank.folders.insert("bfnnew".to_string(), Arc::new(names));
        bank.facts.insert(
            "bfnnew".to_string(),
            clips
                .iter()
                .map(|&(n, length, strike)| (n.to_string(), Some(facts(length, strike, &[]))))
                .collect(),
        );
        let mut d = Driven::new_for_test(&base, weapon, 7);
        d.action.set_rules(sim::Rules::all_extras());
        d.action.blocking = true;
        for _ in 0..12 {
            d.action.step(0.016);
        }
        (base, install, bank, d)
    }

    #[test]
    fn a_perfect_block_parries_and_any_other_blocks() {
        let (set, install, mut bank, mut d) =
            guarding_body("openhero_driven_block_kinds", Weapon::Saber);
        let mut hit = |d: &mut Driven, perfect, landed, bearing| {
            d.action.reaction = None;
            let clip = d.block_hit(perfect, landed, bearing, &mut bank, &install, &set);
            let now = d.action.reaction.as_ref().map(|r| r.now.clone());
            assert_eq!(clip, now.as_ref().map(|r| r.clip.clone()));
            now.expect("a reaction")
        };
        let block = hit(&mut d, false, false, 0.0);
        assert!(block.clip.starts_with("cb_saber_block_high_right_"));
        assert_eq!((block.time, block.contact, block.strength), (0.0, 0.3, 1.0));
        let parry = hit(&mut d, true, false, 0.0);
        assert!(parry.clip.starts_with("cb_saber_parry_high_right_"));
        // The next one is another clip, and a blow that has landed starts at its
        // contact.
        let next = hit(&mut d, true, true, 0.0);
        assert_ne!(next.clip, parry.clip);
        assert_eq!(next.time, 0.3);
        // From the side both use one clip, and the plain block shows less of it.
        let (plain, perfect) = (
            hit(&mut d, false, false, -90.0),
            hit(&mut d, true, false, -90.0),
        );
        assert_eq!(plain.clip, perfect.clip);
        assert!(plain.strength < perfect.strength);
        // No guard, no reaction.
        d.action.reaction = None;
        d.action.blocking = false;
        let none = d.block_hit(true, false, 0.0, &mut bank, &install, &set);
        assert!(none.is_none() && d.action.reaction.is_none() && d.overlay.is_none());
    }

    #[test]
    fn bare_hands_block_over_the_guard_too() {
        let (set, install, mut bank, mut d) =
            guarding_body("openhero_driven_block_unarmed", Weapon::Unarmed);
        let plain = d.block_hit(false, false, 0.0, &mut bank, &install, &set);
        d.action.reaction = None;
        let perfect = d.block_hit(true, false, 0.0, &mut bank, &install, &set);
        assert_eq!(plain.as_deref(), Some("cb_unarmed_parry_north_right_1"));
        assert_eq!(perfect.as_deref(), Some("cb_unarmed_parry_high_right_1"));
    }

    #[test]
    fn a_blocked_attack_plays_one_reaction_and_not_its_scripts_parry_too() {
        let (set, install, mut bank, mut d) =
            guarding_body("openhero_driven_block_once", Weapon::Saber);
        let (by, ability) = (EntityId(2), play::AbilityId(5));
        let parry = |ability| TargetAction {
            who: EntityId(7),
            by,
            ability,
            action: "Parry".into(),
            overlay: true,
        };
        d.note_block(by, ability);
        // The script asks first, on the same frame.
        let script = d.react(&parry(ability), 0.0, &mut bank, &install, &set);
        assert!(script.is_none() && d.action.reaction.is_none() && d.overlay.is_none());
        let block = d.block_hit(false, false, 0.0, &mut bank, &install, &set);
        assert!(block.unwrap().contains("_block_"));
        // It can also ask when the swing lands.
        d.action.step(0.4);
        d.react(&parry(ability), 0.0, &mut bank, &install, &set);
        let shown = d.action.reaction.as_ref().unwrap();
        assert!(shown.now.clip.contains("_block_"));
        // A parry that is no block, such as a defence roll, shows on the guard.
        d.action.step(0.4);
        let other = d.react(&parry(play::AbilityId(6)), 0.0, &mut bank, &install, &set);
        assert!(other.unwrap().contains("_parry_"));
        assert!(d.overlay.is_none());
    }

    fn in_cover() -> CoverSeen {
        CoverSeen {
            in_cover: true,
            can_take_cover: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_body_in_cover_crouches_rises_to_aim_and_stands_up_after() {
        let (base, install, mut bank, mut d) = cover_body("openhero_driven_cover_pose");
        let mut frame = |d: &mut Driven, seen: CoverSeen| -> Arc<AnimationSet> {
            d.follow_cover(seen, &mut bank, &install, &base);
            d.step(0.02, Motion::default(), None, &mut bank, &install, &base)
        };
        let out = CoverSeen::default();
        frame(&mut d, out);
        assert!(!d.hiding());

        // Taking cover on the spot draws the weapon, drops and crouches.
        let set = frame(&mut d, in_cover());
        assert_eq!(set.idle.length, 4.0);
        assert!(d.hiding() && d.fade.is_some());
        assert_eq!(d.driver.stance(), Stance::Combat(Weapon::Rifle));
        let entry = d.action.override_clip.clone().expect("the drop into cover");
        assert_eq!(entry.clip.as_deref(), Some(ENTER));
        assert_eq!(entry.duration, 1.5);

        // The weapon stays out for as long as the cover lasts.
        for _ in 0..500 {
            frame(&mut d, in_cover());
        }
        assert_eq!(d.driver.stance(), Stance::Combat(Weapon::Rifle));
        assert!(d.action.override_clip.is_none() && d.hiding());

        // Aiming raises the body, and it ducks again a moment later.
        let aims = CoverSeen {
            aiming: true,
            ..in_cover()
        };
        assert_eq!(frame(&mut d, aims).idle.length, 5.0);
        assert!(!d.hiding() && d.shooting());
        assert_eq!(frame(&mut d, in_cover()).idle.length, 5.0);
        for _ in 0..40 {
            frame(&mut d, in_cover());
        }
        assert!(d.hiding());

        // Leaving cover goes back to the stance's own idle with a fade.
        let set = frame(&mut d, out);
        assert_eq!(set.idle.length, 2.0);
        assert!(!d.hiding() && d.fade.is_some());
        assert!(d.action.override_clip.is_none());
        // The crouch, the aim and the plain stance are three sets.
        let key = skeleton_key(&base.skeleton);
        assert_eq!(bank.stance_sets["bfnnew"][&key].len(), 3);
    }

    #[test]
    fn a_leap_to_a_spot_rolls_once_and_ends_with_cover() {
        let (base, install, mut bank, mut d) = cover_body("openhero_driven_cover_roll");
        let leap = |elapsed: f32| CoverSeen {
            leap: Some(crate::cover_anim::CoverLeap {
                start: 1_000,
                elapsed,
                duration: 0.5,
                dir: crate::action_anim::RollDir::Left,
            }),
            ..in_cover()
        };
        d.follow_cover(CoverSeen::default(), &mut bank, &install, &base);
        d.follow_cover(leap(0.0), &mut bank, &install, &base);
        let roll = d.action.override_clip.clone().expect("the roll");
        assert_eq!(roll.clip.as_deref(), Some(ROLL));
        assert_eq!(roll.duration, 0.5);
        // The same leap does not start a second roll.
        d.follow_cover(leap(0.3), &mut bank, &install, &base);
        assert_eq!(d.action.override_clip.as_ref().unwrap().elapsed, 0.3);
        // A stun in the middle breaks the roll off, and it does not come back.
        let stun = Request::Stun {
            start: "none".into(),
            loop_clip: "none".into(),
            end: "none".into(),
            duration: 1.0,
        };
        let none = |_: &str| None;
        d.driver.request(stun, &d.sets, &none);
        assert!(!d.driver.in_cover());
        d.follow_cover(leap(0.35), &mut bank, &install, &base);
        assert!(d.action.override_clip.as_ref().unwrap().cut.is_some());
        // The simulation still holds the cover, so the driver does too.
        assert!(d.driver.in_cover());
        d.follow_cover(CoverSeen::default(), &mut bank, &install, &base);
        assert!(!d.driver.in_cover());
    }

    #[test]
    fn a_body_without_cover_clips_keeps_its_stance() {
        let (base, install, mut bank, mut d) = cover_body("openhero_driven_cover_none");
        d.driver.weapon = Weapon::Saber;
        d.follow_cover(CoverSeen::default(), &mut bank, &install, &base);
        d.follow_cover(in_cover(), &mut bank, &install, &base);
        d.step(0.02, Motion::default(), None, &mut bank, &install, &base);
        assert!(!d.hiding());
        assert!(d.action.override_clip.is_none());
        assert_eq!(d.driver.stance(), Stance::Normal);
        assert!(d.driver.in_cover());
    }

    /// Reads real clips, so it does nothing on a machine without the game.
    #[test]
    fn live_facts_match_the_decoded_clip() {
        let Some(root) = tor_vfs::Install::find() else {
            eprintln!("skipping live clip facts: no SWTOR install found");
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        // The run's shared cache may hold a set another test made from an
        // install without files, so this builds its own.
        let clip_names = swtor_world::clips::game_clip_names(&install);
        let set = crate::body_type_set(&install, &clip_names, "bmn").expect("the bmn body set");
        let mut bank = ClipBank::default();
        let names = bank.folder_clips(&install, &set.folder);
        let (mut blows, mut shots) = (0, 0);
        for name in names
            .iter()
            .filter(|n| n.contains("saber") || n.contains("pistol") || n.contains("rifle"))
            .take(400)
        {
            let Some(early) = bank.facts(&install, &set.folder, name) else {
                continue;
            };
            let blow = early.strike.is_some() && blows < 3;
            let shot = !early.fires.is_empty() && shots < 3;
            if !blow && !shot {
                continue;
            }
            // The bank has no shared install, so this decodes at once.
            let Some(loaded) = bank.clip(&install, &set.folder, &set.skeleton, name) else {
                continue;
            };
            assert_eq!(*early, ClipFacts::of(&loaded), "{name}");
            blows += blow as u32;
            shots += shot as u32;
        }
        assert!(blows > 0, "no clip with a blow was checked");
    }
}

/// How far the notes of a layer's clip have been given out.
#[derive(Clone, Debug)]
struct LayerNotes {
    clip: String,
    /// The clip time up to which the notes are out. It is infinite once the
    /// clip has ended.
    told: f32,
    /// The clip time of the last frame, which goes back when the same clip
    /// starts again.
    seen: f32,
}

/// Gives out the notes that a layer's clip reached since the last frame. A
/// clip that starts again, as in an enemy's burst, gives all its notes again.
/// `from` is where a clip begins that does not play from its start, and its
/// earlier notes are left out.
fn step_layer_events(
    play: Option<&swtor_physics::driver::Play>,
    prev_slot: &mut Option<LayerNotes>,
    facts: Option<&ClipFacts>,
    from: Option<f32>,
    out: &mut Vec<u32>,
) {
    let Some(play) = play else {
        if prev_slot.as_ref().is_some_and(|p| p.told.is_finite()) {
            out.extend([NOTE_END, NOTE_BLEND_OUT]);
        }
        *prev_slot = None;
        return;
    };
    let prev_t = match prev_slot {
        Some(p) if p.clip == play.clip && (play.looped || play.time >= p.seen) => p.told,
        _ => {
            if prev_slot.as_ref().is_some_and(|p| p.told.is_finite()) {
                out.extend([NOTE_END, NOTE_BLEND_OUT]);
            }
            out.push(NOTE_BEGIN);
            from.filter(|at| *at > 0.0).unwrap_or(-0.001)
        }
    };
    let mut ended = !prev_t.is_finite();
    if let Some(facts) = facts {
        if prev_t.is_finite() {
            out.extend(facts.events_between(prev_t, play.time, play.looped));
        }
        if !play.looped && !ended && play.time >= facts.length - 1e-3 {
            out.extend([NOTE_END, NOTE_BLEND_OUT]);
            ended = true;
        }
    }
    let t = if ended {
        f32::INFINITY
    } else if facts.is_some() {
        play.time
    } else {
        prev_t
    };
    match prev_slot {
        Some(p) => {
            if p.clip != play.clip {
                p.clip.clone_from(&play.clip);
            }
            p.told = t;
            p.seen = play.time;
        }
        None => {
            *prev_slot = Some(LayerNotes {
                clip: play.clip.clone(),
                told: t,
                seen: play.time,
            });
        }
    }
}
