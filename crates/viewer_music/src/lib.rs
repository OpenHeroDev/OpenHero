//! Area music for the OpenHero program.
//!
//! An area's zone playlist plays when the area loads and moves on to the next
//! track when one ends. A cutscene's `Play Music` cue interrupts it; the zone
//! playlist comes back when that cue ends. Music is quieter while a
//! conversation is open. The volume and fade times come from
//! `data/tuning/music.txt`, and `OPENHERO_MUSIC=0` turns music off.

pub mod sfx;

use bevy::audio::{AddAudioSource, AudioSink, AudioSinkPlayback};
use bevy::prelude::*;
use viewer::tune::Tunable;
use viewer::{AreaMaterials, Game};

/// The music system. It runs in the audio stage, and the conversation crate
/// orders its voice lines before it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct MusicSet;

/// Adds the music player and its system.
pub struct MusicPlugin;

impl Plugin for MusicPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MusicPlayer>()
            .init_resource::<sfx::CombatAudioRuntime>()
            .add_audio_source::<sfx::ScaledAudio>()
            .configure_sets(Update, MusicSet.in_set(viewer::Stage::Audio))
            .init_resource::<sfx::AbilitySounds>()
            .add_systems(Update, step_music.in_set(MusicSet));
    }
}

/// Active phase of the encounter combat music layer state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EncounterMusicPhase {
    #[default]
    Ambient,
    CombatIntro,
    CombatMain,
    CombatSuccess,
}

/// Component on an active or fading-out music track entity.
#[derive(Component)]
pub struct MusicTrackPlayer {
    pub volume: f32,
    pub fading_out: bool,
}

enum PendingMusicResult {
    Cutscene {
        cue: String,
        source_id: u32,
        ogg: Result<Vec<u8>, String>,
    },
    Zone {
        result: Option<(usize, u32, Vec<u8>)>,
    },
    Encounter {
        phase: EncounterMusicPhase,
        label: String,
        source_id: u32,
        ogg: Result<Vec<u8>, String>,
    },
}

/// Manages zone background music playlists, encounter combat music layers,
/// and cutscene `Play Music` cues, with smooth crossfades and dialogue ducking.
#[derive(Resource, Default)]
pub struct MusicPlayer {
    pub bank: Option<swtor_world::music::MusicBank>,
    pub zone_tracks: Vec<swtor_world::music::TrackSource>,
    pub zone_index: usize,
    pub zone_label: Option<String>,
    pub active: Option<Entity>,
    pub in_cutscene_cue: bool,
    pub pending_cue: Option<String>,
    /// The cue whose track is playing, so a looping state can start its next
    /// track as one ends.
    pub cue_name: Option<String>,
    /// Which of the cue's tracks plays next when it loops.
    pub cue_cycle: usize,
    /// The pending cue is the same one starting its next track, not a new cue.
    pub cue_restart: bool,
    pub resume_zone: bool,
    /// Current encounter combat music phase (`Ambient` -> `CombatIntro` ->
    /// `CombatMain` -> `CombatSuccess` -> `Ambient`).
    pub encounter_phase: EncounterMusicPhase,
    /// Encounter GOM music cue specs keyed by `enc.*` FQN, populated as area
    /// encounters arm.
    pub encounter_catalog:
        std::collections::HashMap<String, swtor_world::music::EncounterMusicSpec>,
    /// Resolved encounter music tracks for the active combat engagement.
    pub active_encounter: Option<swtor_world::music::ResolvedEncounterMusic>,
    /// What the fight's music was chosen for, so that dropping out of combat
    /// for a moment does not choose again.
    engaged_with: Option<(Option<swtor_world::music::EncounterMusicSpec>, bool)>,
    /// Which of the encounter's main cues is playing.
    encounter_cue_index: usize,
    /// The last main combat track chosen, in this fight or the one before.
    last_combat_source: Option<u32>,
    /// Next track index inside the active encounter phase's track list.
    pub encounter_track_index: usize,
    /// Request to start/crossfade into the current `encounter_phase` track.
    pub start_encounter_track: bool,
    /// Hysteresis timer (seconds) after leaving combat before fading back to
    /// zone music so brief target switches do not restart combat stems.
    pub combat_exit_timer: f32,
    /// Last observed player combat state for edge detection.
    pub prev_in_combat: bool,
    /// Signature of the music bank for which combat music search failed, so
    /// we do not repeat the search every frame until the fight ends or the
    /// music bank changes.
    combat_search_failed: Option<(Option<usize>, Option<String>)>,
    pub cache: std::collections::HashMap<u32, Handle<AudioSource>>,
    cache_order: std::collections::VecDeque<u32>,
    pending_decode: Option<bevy::tasks::Task<PendingMusicResult>>,
}

impl MusicPlayer {
    /// Clears cached decoded music track handles so `.wem` overrides take effect.
    pub fn clear_cache(&mut self) {
        self.cache.clear();
        self.cache_order.clear();
    }

    fn insert_cache(&mut self, source_id: u32, handle: Handle<AudioSource>) {
        if let std::collections::hash_map::Entry::Occupied(mut e) = self.cache.entry(source_id) {
            e.insert(handle);
            return;
        }
        while self.cache.len() >= 16 {
            let Some(oldest) = self.cache_order.pop_front() else {
                break;
            };
            self.cache.remove(&oldest);
        }
        self.cache.insert(source_id, handle);
        self.cache_order.push_back(source_id);
    }

    fn combat_search_signature(&self) -> (Option<usize>, Option<String>) {
        (
            self.bank.as_ref().map(|b| b.event_count()),
            self.zone_label.clone(),
        )
    }

    /// Resolves and starts encounter combat music (crossfading from ambient
    /// zone music into `CombatIntro` or `CombatMain`). Returns `true` if a
    /// playable combat cue was resolved from `self.bank`.
    pub fn trigger_encounter_combat(
        &mut self,
        spec: Option<&swtor_world::music::EncounterMusicSpec>,
        is_boss: bool,
    ) -> bool {
        let engaged_with = Some((spec.cloned(), is_boss));
        if matches!(
            self.encounter_phase,
            EncounterMusicPhase::CombatIntro | EncounterMusicPhase::CombatMain
        ) && self.engaged_with == engaged_with
        {
            self.combat_exit_timer = 0.0;
            return true;
        }
        let sig = self.combat_search_signature();
        if self.combat_search_failed.as_ref() == Some(&sig) {
            return false;
        }
        let Some(bank) = self.bank.as_ref() else {
            self.combat_search_failed = Some(sig);
            return false;
        };
        let resolved = swtor_world::music::resolve_encounter_music(bank, spec, is_boss);
        if !resolved.has_combat_music() {
            self.combat_search_failed = Some(sig);
            return false;
        }
        self.combat_search_failed = None;
        let next_phase = if resolved.intro.is_some() {
            EncounterMusicPhase::CombatIntro
        } else {
            EncounterMusicPhase::CombatMain
        };
        self.active_encounter = Some(resolved);
        self.engaged_with = engaged_with;
        self.encounter_phase = next_phase;
        self.encounter_track_index = 0;
        self.start_encounter_track = true;
        if next_phase == EncounterMusicPhase::CombatMain {
            self.pick_combat_track(sfx::fastrand_index);
        }
        self.combat_exit_timer = 0.0;
        self.resume_zone = false;
        true
    }

    /// Chooses the main combat track to start: any track of any cue there is,
    /// but not the last one chosen when there is another. `random` gives a
    /// number below the one it is given.
    fn pick_combat_track(&mut self, random: impl FnOnce(usize) -> usize) {
        let Some(encounter) = self.active_encounter.as_ref() else {
            return;
        };
        let all: Vec<(usize, usize, u32)> = encounter
            .main
            .iter()
            .enumerate()
            .flat_map(|(cue, music)| {
                let tracks = music.tracks.iter().enumerate();
                tracks.map(move |(track, source)| (cue, track, source.source_id))
            })
            .collect();
        let mut fresh = all.clone();
        fresh.retain(|(_, _, source)| Some(*source) != self.last_combat_source);
        let choices = if fresh.is_empty() { all } else { fresh };
        if choices.is_empty() {
            return;
        }
        let (cue, track, source) = choices[random(choices.len()) % choices.len()];
        self.encounter_cue_index = cue;
        self.encounter_track_index = track;
        self.last_combat_source = Some(source);
    }

    /// Whether a track read in the background is still the one to play: a new
    /// fight may have chosen another since.
    fn wants_encounter_track(&self, phase: EncounterMusicPhase, source_id: u32) -> bool {
        self.encounter_phase == phase
            && self
                .current_encounter_tracks()
                .and_then(|(_, tracks)| tracks.get(self.encounter_track_index))
                .is_some_and(|t| t.source_id == source_id)
    }

    /// Moves on from a track that cannot be read. A main track leaves the
    /// fight's choices and another is chosen, until none are left.
    fn skip_unreadable_encounter_track(&mut self, source_id: u32) {
        if self.encounter_phase != EncounterMusicPhase::CombatMain {
            self.advance_encounter_track_on_finish();
            return;
        }
        let Some(encounter) = self.active_encounter.as_mut() else {
            return;
        };
        for cue in &mut encounter.main {
            cue.tracks.retain(|t| t.source_id != source_id);
        }
        encounter.main.retain(|cue| !cue.tracks.is_empty());
        if !encounter.main.is_empty() {
            self.pick_combat_track(sfx::fastrand_index);
            self.start_encounter_track = true;
        }
    }

    /// Transitions active combat music to the encounter's victory stinger
    /// (`CombatSuccess`) if authored, or crossfades directly back to ambient
    /// zone music.
    pub fn trigger_encounter_victory(&mut self) -> bool {
        if self.encounter_phase == EncounterMusicPhase::Ambient {
            return false;
        }
        let has_success = self
            .active_encounter
            .as_ref()
            .is_some_and(|e| e.success.is_some());
        if has_success {
            self.encounter_phase = EncounterMusicPhase::CombatSuccess;
            self.encounter_track_index = 0;
            self.start_encounter_track = true;
            true
        } else {
            self.exit_encounter_combat();
            false
        }
    }

    /// Leaves encounter combat music immediately and resumes the ambient zone
    /// playlist via crossfade.
    pub fn exit_encounter_combat(&mut self) {
        self.combat_search_failed = None;
        if self.encounter_phase == EncounterMusicPhase::Ambient && self.active_encounter.is_none() {
            return;
        }
        self.encounter_phase = EncounterMusicPhase::Ambient;
        self.active_encounter = None;
        self.engaged_with = None;
        self.encounter_track_index = 0;
        self.start_encounter_track = false;
        self.combat_exit_timer = 0.0;
        if !self.zone_tracks.is_empty() && !self.in_cutscene_cue {
            self.resume_zone = true;
        }
    }

    /// Returns the track list and label for the active encounter phase, if any.
    pub fn current_encounter_tracks(&self) -> Option<(&str, &[swtor_world::music::TrackSource])> {
        let enc = self.active_encounter.as_ref()?;
        let zm = match self.encounter_phase {
            EncounterMusicPhase::CombatIntro => enc.intro.as_ref()?,
            EncounterMusicPhase::CombatMain => enc.main.get(self.encounter_cue_index)?,
            EncounterMusicPhase::CombatSuccess => enc.success.as_ref()?,
            EncounterMusicPhase::Ambient => return None,
        };
        (!zm.tracks.is_empty()).then_some((zm.label.as_str(), zm.tracks.as_slice()))
    }

    /// Advances the encounter music state machine when the current track ends.
    pub fn advance_encounter_track_on_finish(&mut self) {
        match self.encounter_phase {
            EncounterMusicPhase::CombatIntro => {
                if self
                    .active_encounter
                    .as_ref()
                    .is_some_and(|e| !e.main.is_empty())
                {
                    self.encounter_phase = EncounterMusicPhase::CombatMain;
                    self.pick_combat_track(sfx::fastrand_index);
                    self.start_encounter_track = true;
                } else {
                    self.exit_encounter_combat();
                }
            }
            EncounterMusicPhase::CombatMain => {
                // The cue's tracks play on in their order, then another cue.
                let next = self.encounter_track_index + 1;
                let next_source = self
                    .current_encounter_tracks()
                    .map(|(_, tracks)| tracks.get(next).map(|t| t.source_id));
                if let Some(next_source) = next_source {
                    if next_source.is_some() {
                        self.encounter_track_index = next;
                        self.last_combat_source = next_source;
                    } else {
                        self.pick_combat_track(sfx::fastrand_index);
                    }
                    self.start_encounter_track = true;
                } else {
                    self.exit_encounter_combat();
                }
            }
            EncounterMusicPhase::CombatSuccess => {
                self.exit_encounter_combat();
            }
            EncounterMusicPhase::Ambient => {}
        }
    }
}

/// Whether a cue names a state that holds until another replaces it (a
/// class theme, a background, combat music), as against a one-shot stinger
/// (`event.regalmoment_22`).
pub fn cue_loops(cue: &str) -> bool {
    let lower = cue.to_ascii_lowercase();
    !lower.starts_with("event.")
}

pub fn music_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        !std::env::var("OPENHERO_MUSIC").is_ok_and(|v| matches!(v.trim(), "0" | "false" | "off"))
    })
}

/// The music volume: `OPENHERO_MUSIC_VOLUME` when it is set, else the
/// `volume` in `data/tuning/music.txt`.
pub fn music_base_volume() -> f32 {
    static ENV_VOL: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    let env_vol = *ENV_VOL.get_or_init(|| {
        std::env::var("OPENHERO_MUSIC_VOLUME")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
    });
    env_vol
        .unwrap_or_else(|| viewer::tune::Music::current().volume)
        .clamp(0.0, 1.0)
}

/// Drives zone background music playlists and cutscene `Play Music` cues with
/// smooth crossfades and dialogue volume ducking.
#[allow(clippy::too_many_arguments)]
pub fn step_music(
    mut commands: Commands,
    time: Res<Time>,
    mut game: ResMut<Game>,
    mut music: ResMut<MusicPlayer>,
    area: Option<Res<AreaMaterials>>,
    mut sources: ResMut<Assets<AudioSource>>,
    mut tracks: Query<(Entity, &mut MusicTrackPlayer, Option<&mut AudioSink>)>,
) {
    if !music_enabled() {
        return;
    }
    let dt = time.delta_secs().min(0.1);
    let base_vol = music_base_volume();
    let tune = viewer::tune::Music::current();
    let target_vol = if game.talk.is_some() {
        base_vol * tune.talk_share
    } else {
        base_vol
    };
    let fade_rate = base_vol.max(0.05) / tune.fade_seconds.max(0.01);

    // 0. Poll any background WEM->Ogg decode task in flight.
    if let Some(mut task) = music.pending_decode.take() {
        if let Some(decoded) =
            bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(&mut task))
        {
            match decoded {
                PendingMusicResult::Cutscene {
                    cue,
                    source_id,
                    ogg,
                } => match ogg {
                    Ok(bytes) => {
                        let handle = sources.add(AudioSource {
                            bytes: bytes.into(),
                        });
                        music.insert_cache(source_id, handle.clone());
                        if let Some(prev) = music.active.take()
                            && let Ok((_, mut tp, _)) = tracks.get_mut(prev)
                        {
                            tp.fading_out = true;
                        }
                        let entity = commands
                            .spawn((
                                AudioPlayer(handle),
                                PlaybackSettings::ONCE
                                    .with_volume(bevy::audio::Volume::Linear(0.0)),
                                MusicTrackPlayer {
                                    volume: 0.0,
                                    fading_out: false,
                                },
                            ))
                            .id();
                        music.active = Some(entity);
                        music.in_cutscene_cue = true;
                        music.resume_zone = false;
                        music.cue_name = Some(cue.clone());
                        let msg = format!("cutscene music: {cue} (wem {source_id})");
                        println!("{msg}");
                        game.log.push(msg);
                    }
                    Err(e) => {
                        game.log.push(format!("cutscene music {cue}: {e}"));
                    }
                },
                PendingMusicResult::Zone { result } => {
                    if let Some((idx, src_id, bytes)) = result {
                        let handle = sources.add(AudioSource {
                            bytes: bytes.into(),
                        });
                        music.insert_cache(src_id, handle.clone());
                        music.zone_index = idx;
                        if let Some(prev) = music.active.take()
                            && let Ok((_, mut tp, _)) = tracks.get_mut(prev)
                        {
                            tp.fading_out = true;
                        }
                        let entity = commands
                            .spawn((
                                AudioPlayer(handle),
                                PlaybackSettings::ONCE
                                    .with_volume(bevy::audio::Volume::Linear(0.0)),
                                MusicTrackPlayer {
                                    volume: 0.0,
                                    fading_out: false,
                                },
                            ))
                            .id();
                        music.active = Some(entity);
                    }
                }
                PendingMusicResult::Encounter {
                    phase,
                    label,
                    source_id,
                    ogg,
                } => match ogg {
                    Ok(bytes) => {
                        let handle = sources.add(AudioSource {
                            bytes: bytes.into(),
                        });
                        music.insert_cache(source_id, handle.clone());
                        // Only apply if the fight still wants this track.
                        if music.wants_encounter_track(phase, source_id) && !music.in_cutscene_cue {
                            if let Some(prev) = music.active.take()
                                && let Ok((_, mut tp, _)) = tracks.get_mut(prev)
                            {
                                tp.fading_out = true;
                            }
                            let entity = commands
                                .spawn((
                                    AudioPlayer(handle),
                                    PlaybackSettings::ONCE
                                        .with_volume(bevy::audio::Volume::Linear(0.0)),
                                    MusicTrackPlayer {
                                        volume: 0.0,
                                        fading_out: false,
                                    },
                                ))
                                .id();
                            music.active = Some(entity);
                            game.log.push(format!(
                                "encounter music ({phase:?}): {label} (wem {source_id})"
                            ));
                        }
                    }
                    Err(e) => {
                        game.log.push(format!("encounter music {label}: {e}"));
                        if music.wants_encounter_track(phase, source_id) {
                            music.skip_unreadable_encounter_track(source_id);
                        }
                    }
                },
            }
        } else {
            music.pending_decode = Some(task);
        }
    }

    // 0b. Detect player combat entry/exit to trigger or clear encounter music.
    if !music.in_cutscene_cue && game.talk.is_none() {
        let player_in_combat = game.world.in_combat(viewer::PLAYER);
        let player_alive = game.world.unit(viewer::PLAYER).is_some_and(|u| u.alive());
        if player_in_combat {
            music.combat_exit_timer = 0.0;
            if (!music.prev_in_combat
                || music.encounter_phase == EncounterMusicPhase::Ambient
                || music.encounter_phase == EncounterMusicPhase::CombatSuccess)
                && music.combat_search_failed.as_ref() != Some(&music.combat_search_signature())
            {
                // Find the engaged foe's encounter spec and boss toughness if known.
                let mut found_spec: Option<swtor_world::music::EncounterMusicSpec> = None;
                let mut is_boss = false;
                for u in &game.world.units {
                    if u.id == viewer::PLAYER || !u.alive() || !u.in_combat {
                        continue;
                    }
                    if game.foe_toughness.get(&u.id).copied().unwrap_or(0) >= 4 {
                        is_boss = true;
                    }
                    if found_spec.is_none()
                        && let Some((_, Some(enc_fqn))) = game.foe_spawners.get(&u.id)
                        && let Some(spec) = music.encounter_catalog.get(enc_fqn)
                    {
                        found_spec = Some(spec.clone());
                    }
                }
                music.trigger_encounter_combat(found_spec.as_ref(), is_boss);
            }
        } else {
            music.combat_search_failed = None;
            if music.encounter_phase == EncounterMusicPhase::CombatIntro
                || music.encounter_phase == EncounterMusicPhase::CombatMain
            {
                music.combat_exit_timer += dt;
                if music.combat_exit_timer >= 1.5 {
                    if player_alive {
                        music.trigger_encounter_victory();
                    } else {
                        music.exit_encounter_combat();
                    }
                }
            }
        }
        music.prev_in_combat = player_in_combat;
    }

    // 1. Start a pending cutscene `Play Music` cue if one arrived.
    if let Some(cue) = music.pending_cue.take()
        && let Some(area) = area.as_deref()
        && let Some(bank) = music.bank.as_ref()
    {
        let resolved = bank.resolve_cue(&cue);
        let restarting = std::mem::take(&mut music.cue_restart);
        if !restarting {
            music.cue_cycle = 0;
        }
        let pick = music.cue_cycle % resolved.len().max(1);
        if let Some(source) = resolved.get(pick).copied() {
            if let Some(handle) = music.cache.get(&source.source_id).cloned() {
                if let Some(prev) = music.active.take()
                    && let Ok((_, mut tp, _)) = tracks.get_mut(prev)
                {
                    tp.fading_out = true;
                }
                let entity = commands
                    .spawn((
                        AudioPlayer(handle),
                        PlaybackSettings::ONCE.with_volume(bevy::audio::Volume::Linear(0.0)),
                        MusicTrackPlayer {
                            volume: 0.0,
                            fading_out: false,
                        },
                    ))
                    .id();
                music.active = Some(entity);
                music.in_cutscene_cue = true;
                music.resume_zone = false;
                music.cue_name = Some(cue.clone());
                let msg = format!("cutscene music: {cue} (wem {})", source.source_id);
                println!("{msg}");
                game.log.push(msg);
            } else {
                let install = std::sync::Arc::clone(&area.install);
                music.pending_decode =
                    Some(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                        let ogg = swtor_world::music::read_track_ogg(&install, source);
                        PendingMusicResult::Cutscene {
                            cue,
                            source_id: source.source_id,
                            ogg,
                        }
                    }));
            }
        } else {
            game.log
                .push(format!("cutscene music: {cue} (no playable track in bank)"));
        }
    }

    // 2. Check if the active track finished playing.
    let mut active_finished = false;
    for (entity, mut tp, sink) in &mut tracks {
        if tp.fading_out {
            tp.volume = (tp.volume - fade_rate * dt).max(0.0);
            if let Some(mut sink) = sink {
                sink.set_volume(bevy::audio::Volume::Linear(tp.volume));
                if tp.volume <= 1e-4 || sink.empty() {
                    commands.entity(entity).despawn();
                }
            } else if tp.volume <= 1e-4 {
                commands.entity(entity).despawn();
            }
        } else {
            if tp.volume < target_vol {
                tp.volume = (tp.volume + fade_rate * dt).min(target_vol);
            } else {
                tp.volume = (tp.volume - fade_rate * dt).max(target_vol);
            }
            if let Some(mut sink) = sink {
                sink.set_volume(bevy::audio::Volume::Linear(tp.volume));
                if sink.empty() && music.active == Some(entity) {
                    active_finished = true;
                }
            }
        }
    }
    if active_finished {
        if let Some(done) = music.active.take() {
            commands.entity(done).despawn();
        }
        if music.in_cutscene_cue {
            // A cue is a music state, not a single track: a theme or
            // background state plays its tracks round while the scene holds
            // it, and a stinger gives way to the area's music. Either way
            // the music goes on.
            match music.cue_name.clone() {
                Some(name) if cue_loops(&name) => {
                    music.cue_cycle += 1;
                    music.cue_restart = true;
                    music.pending_cue = Some(name);
                }
                _ => {
                    music.in_cutscene_cue = false;
                    music.cue_name = None;
                    if music.encounter_phase != EncounterMusicPhase::Ambient {
                        music.start_encounter_track = true;
                    } else if !music.zone_tracks.is_empty() {
                        music.resume_zone = true;
                    }
                }
            }
        } else if music.encounter_phase != EncounterMusicPhase::Ambient {
            music.advance_encounter_track_on_finish();
        } else if !music.zone_tracks.is_empty() {
            music.zone_index = (music.zone_index + 1) % music.zone_tracks.len();
            music.resume_zone = true;
        }
    }

    // 2b. Start or crossfade into the active encounter combat music track.
    if music.start_encounter_track
        && !music.in_cutscene_cue
        && music.pending_decode.is_none()
        && let Some((label, enc_tracks)) = music
            .current_encounter_tracks()
            .map(|(l, t)| (l.to_string(), t.to_vec()))
    {
        music.start_encounter_track = false;
        let phase = music.encounter_phase;
        let idx = music.encounter_track_index % enc_tracks.len();
        let src = enc_tracks[idx];
        if let Some(handle) = music.cache.get(&src.source_id).cloned() {
            if let Some(prev) = music.active.take()
                && let Ok((_, mut tp, _)) = tracks.get_mut(prev)
            {
                tp.fading_out = true;
            }
            let entity = commands
                .spawn((
                    AudioPlayer(handle),
                    PlaybackSettings::ONCE.with_volume(bevy::audio::Volume::Linear(0.0)),
                    MusicTrackPlayer {
                        volume: 0.0,
                        fading_out: false,
                    },
                ))
                .id();
            music.active = Some(entity);
            game.log.push(format!(
                "encounter music ({phase:?}): {label} (wem {})",
                src.source_id
            ));
        } else if let Some(area) = area.as_deref() {
            let install = std::sync::Arc::clone(&area.install);
            music.pending_decode =
                Some(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                    let ogg = swtor_world::music::read_track_ogg(&install, src);
                    PendingMusicResult::Encounter {
                        phase,
                        label,
                        source_id: src.source_id,
                        ogg,
                    }
                }));
        }
    }

    // 3. Start or resume the area's zone music playlist when requested.
    if music.resume_zone
        && music.pending_decode.is_none()
        && !music.zone_tracks.is_empty()
        && let Some(area) = area.as_deref()
    {
        music.resume_zone = false;
        let count = music.zone_tracks.len();
        let first_idx = music.zone_index % count;
        let first_src = music.zone_tracks[first_idx];
        if let Some(handle) = music.cache.get(&first_src.source_id).cloned() {
            music.zone_index = first_idx;
            if let Some(prev) = music.active.take()
                && let Ok((_, mut tp, _)) = tracks.get_mut(prev)
            {
                tp.fading_out = true;
            }
            let entity = commands
                .spawn((
                    AudioPlayer(handle),
                    PlaybackSettings::ONCE.with_volume(bevy::audio::Volume::Linear(0.0)),
                    MusicTrackPlayer {
                        volume: 0.0,
                        fading_out: false,
                    },
                ))
                .id();
            music.active = Some(entity);
        } else {
            let install = std::sync::Arc::clone(&area.install);
            let zone_tracks = music.zone_tracks.clone();
            let start_idx = music.zone_index;
            music.pending_decode =
                Some(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                    let count = zone_tracks.len();
                    let mut result = None;
                    for step in 0..count {
                        let idx = (start_idx + step) % count;
                        let src = zone_tracks[idx];
                        if let Ok(ogg) = swtor_world::music::read_track_ogg(&install, src) {
                            result = Some((idx, src.source_id, ogg));
                            break;
                        }
                    }
                    PendingMusicResult::Zone { result }
                }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::music::{EncounterMusicSpec, MusicBank, TrackSource, fnv1_32};

    fn chunk(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        out
    }

    fn synthetic_encounter_bank() -> MusicBank {
        let mut hirc = Vec::new();
        let cues = [
            ("playmusic_action_intro_01", 101u32, 201u32, 9001u32),
            ("playmusic_action_highintensity_imperial_07", 102, 202, 9002),
            ("playmusic_action_victory_01", 103, 203, 9003),
        ];
        // 3 objects per cue: Event (kind 4), Play Action (kind 3), MusicTrack (kind 11).
        hirc.extend(((cues.len() * 3) as u32).to_le_bytes());
        for (ev_name, act_id, trk_id, src_id) in cues {
            // Event (kind 4)
            let mut ev_body = Vec::new();
            ev_body.extend(1u32.to_le_bytes());
            ev_body.extend(act_id.to_le_bytes());
            hirc.push(4);
            hirc.extend(((4 + ev_body.len()) as u32).to_le_bytes());
            hirc.extend(fnv1_32(ev_name).to_le_bytes());
            hirc.extend(ev_body);

            // Play Action (kind 3, type 0x04)
            let mut act_body = vec![0u8, 0x04];
            act_body.extend(trk_id.to_le_bytes());
            hirc.push(3);
            hirc.extend(((4 + act_body.len()) as u32).to_le_bytes());
            hirc.extend(act_id.to_le_bytes());
            hirc.extend(act_body);

            // MusicTrack (kind 11)
            let mut trk_body = vec![0u8; 8];
            trk_body.extend(1u32.to_le_bytes()); // streamed
            trk_body.extend(src_id.to_le_bytes());
            hirc.push(11);
            hirc.extend(((4 + trk_body.len()) as u32).to_le_bytes());
            hirc.extend(trk_id.to_le_bytes());
            hirc.extend(trk_body);
        }
        let mut bkhd = Vec::new();
        bkhd.extend(62u32.to_le_bytes());
        bkhd.extend(1u32.to_le_bytes());
        let mut file = Vec::new();
        file.extend(chunk(b"BKHD", &bkhd));
        file.extend(chunk(b"HIRC", &hirc));
        MusicBank::from_bytes(&file).expect("parse synthetic encounter bank")
    }

    #[test]
    fn encounter_music_cue_triggers_crossfade() {
        let mut player = MusicPlayer {
            bank: Some(synthetic_encounter_bank()),
            zone_tracks: vec![TrackSource {
                stream_type: 1,
                source_id: 5001,
            }],
            ..Default::default()
        };

        let spec = EncounterMusicSpec {
            intro: Some("action.intro.01".into()),
            main: Some("action.highintensity.imperial_07".into()),
            success: Some("action.victory.01".into()),
        };

        // 1. Entering combat transitions Ambient -> CombatIntro and requests crossfade.
        assert!(player.trigger_encounter_combat(Some(&spec), false));
        assert_eq!(player.encounter_phase, EncounterMusicPhase::CombatIntro);
        assert!(player.start_encounter_track);
        assert_eq!(
            player.current_encounter_tracks().unwrap().1[0].source_id,
            9001
        );

        // 2. Finishing CombatIntro advances seamlessly to CombatMain.
        player.start_encounter_track = false;
        player.advance_encounter_track_on_finish();
        assert_eq!(player.encounter_phase, EncounterMusicPhase::CombatMain);
        assert!(player.start_encounter_track);
        assert_eq!(
            player.current_encounter_tracks().unwrap().1[0].source_id,
            9002
        );

        // 3. Winning the encounter transitions to CombatSuccess stinger.
        player.start_encounter_track = false;
        assert!(player.trigger_encounter_victory());
        assert_eq!(player.encounter_phase, EncounterMusicPhase::CombatSuccess);
        assert!(player.start_encounter_track);
        assert_eq!(
            player.current_encounter_tracks().unwrap().1[0].source_id,
            9003
        );

        // 4. Finishing the victory stinger returns to Ambient and schedules zone crossfade.
        player.advance_encounter_track_on_finish();
        assert_eq!(player.encounter_phase, EncounterMusicPhase::Ambient);
        assert!(player.resume_zone);
    }

    fn empty_bank() -> MusicBank {
        let mut bkhd = Vec::new();
        bkhd.extend(62u32.to_le_bytes());
        bkhd.extend(1u32.to_le_bytes());
        let hirc = 0u32.to_le_bytes();
        let mut file = Vec::new();
        file.extend(chunk(b"BKHD", &bkhd));
        file.extend(chunk(b"HIRC", &hirc));
        MusicBank::from_bytes(&file).expect("parse empty bank")
    }

    #[test]
    fn failed_combat_music_search_is_remembered_until_exit_or_bank_change() {
        let mut player = MusicPlayer {
            bank: Some(empty_bank()),
            ..Default::default()
        };

        // First search fails and caches the failure for the current bank.
        assert!(!player.trigger_encounter_combat(None, false));
        assert!(player.combat_search_failed.is_some());

        // Repeated searches with the same bank remain short-circuited.
        assert!(!player.trigger_encounter_combat(None, true));
        assert!(player.combat_search_failed.is_some());

        // Leaving combat clears the cached failure.
        player.exit_encounter_combat();
        assert!(player.combat_search_failed.is_none());

        // Re-failing and then swapping to a bank with combat cues clears the
        // cached failure and resolves combat music.
        assert!(!player.trigger_encounter_combat(None, false));
        assert!(player.combat_search_failed.is_some());
        player.bank = Some(synthetic_encounter_bank());
        assert!(player.trigger_encounter_combat(None, false));
        assert!(player.combat_search_failed.is_none());
        assert_eq!(player.encounter_phase, EncounterMusicPhase::CombatMain);
    }

    fn cue(label: &str, sources: &[u32]) -> swtor_world::music::ZoneMusic {
        swtor_world::music::ZoneMusic {
            label: label.into(),
            event: label.into(),
            tracks: sources
                .iter()
                .map(|&source_id| TrackSource {
                    stream_type: 1,
                    source_id,
                })
                .collect(),
        }
    }

    fn fighting(main: Vec<swtor_world::music::ZoneMusic>) -> MusicPlayer {
        MusicPlayer {
            encounter_phase: EncounterMusicPhase::CombatMain,
            active_encounter: Some(swtor_world::music::ResolvedEncounterMusic {
                main,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn playing(player: &MusicPlayer) -> u32 {
        let (_, tracks) = player.current_encounter_tracks().expect("combat music");
        tracks[player.encounter_track_index].source_id
    }

    #[test]
    fn fights_choose_among_every_cue_and_track_without_repeats() {
        let mut player = fighting(vec![cue("a", &[1, 2]), cue("b", &[3])]);
        let mut heard = std::collections::HashSet::new();
        for n in 0..12 {
            let before = player.last_combat_source;
            player.pick_combat_track(|_| n / 2);
            assert_ne!(Some(playing(&player)), before);
            assert_eq!(Some(playing(&player)), player.last_combat_source);
            heard.insert(playing(&player));
        }
        assert_eq!(heard, [1, 2, 3].into());

        // With one track there is no choice but to repeat it.
        let mut player = fighting(vec![cue("a", &[1])]);
        for _ in 0..2 {
            player.pick_combat_track(|_| 0);
            assert_eq!(playing(&player), 1);
        }
    }

    #[test]
    fn a_long_fight_plays_a_cue_through_then_another() {
        let mut player = fighting(vec![cue("a", &[1, 2]), cue("b", &[3])]);
        player.pick_combat_track(|_| 0);
        assert_eq!(playing(&player), 1);
        player.advance_encounter_track_on_finish();
        assert_eq!(playing(&player), 2);
        player.advance_encounter_track_on_finish();
        assert_ne!(playing(&player), 2);
    }

    #[test]
    fn a_track_that_cannot_be_read_is_passed_over() {
        let mut player = fighting(vec![cue("a", &[1]), cue("b", &[3])]);
        player.pick_combat_track(|_| 0);
        let main = EncounterMusicPhase::CombatMain;
        assert!(player.wants_encounter_track(main, 1));
        assert!(!player.wants_encounter_track(main, 3));
        player.skip_unreadable_encounter_track(1);
        assert_eq!(playing(&player), 3);
        assert!(player.start_encounter_track);

        player.start_encounter_track = false;
        player.skip_unreadable_encounter_track(3);
        assert!(!player.start_encounter_track, "nothing is left to try");
    }

    #[test]
    fn a_moment_out_of_combat_keeps_the_music() {
        let mut player = MusicPlayer {
            bank: Some(synthetic_encounter_bank()),
            ..Default::default()
        };
        assert!(player.trigger_encounter_combat(None, false));
        player.start_encounter_track = false;
        player.combat_exit_timer = 1.0;
        assert!(player.trigger_encounter_combat(None, false));
        assert!(!player.start_encounter_track, "the same fight goes on");
        assert_eq!(player.combat_exit_timer, 0.0);

        // A fight with music of its own does change it.
        let own = EncounterMusicSpec {
            main: Some("action.victory.01".into()),
            ..Default::default()
        };
        assert!(player.trigger_encounter_combat(Some(&own), false));
        assert!(player.start_encounter_track);
        assert_eq!(playing(&player), 9003);
    }
}
