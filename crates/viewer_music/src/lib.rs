//! Area music for the OpenHero program.
//!
//! An area's zone playlist plays when the area loads and moves on to the next
//! track when one ends. A cutscene's `Play Music` cue interrupts it; the zone
//! playlist comes back when that cue ends. Music is quieter while a
//! conversation is open. The volume and fade times come from
//! `data/tuning/music.txt`, and `OPENHERO_MUSIC=0` turns music off.
//!
//! A fight plays only the music its own encounter names. A fight whose
//! encounter names none leaves the area's music alone (`encounter`).

pub mod encounter;
pub mod sfx;
pub mod vorbis;

use bevy::audio::{AddAudioSource, AudioSink, AudioSinkPlayback};
use bevy::prelude::*;
use encounter::EncounterMusic;
pub use encounter::EncounterMusicPhase;
use viewer::tune::Tunable;
use viewer::{AreaMaterials, Game, SharedCatalog};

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
        cue: String,
        source_id: u32,
        ogg: Result<Vec<u8>, String>,
    },
}

type EventTableTask = bevy::tasks::Task<Result<swtor_world::music::MusicEventTable, String>>;

/// Manages zone background music playlists, encounter combat music layers,
/// and cutscene `Play Music` cues, with smooth crossfades and dialogue ducking.
#[derive(Resource, Default)]
pub struct MusicPlayer {
    pub bank: Option<swtor_world::music::MusicBank>,
    pub zone_tracks: Vec<swtor_world::music::TrackSource>,
    pub zone_index: usize,
    pub zone_label: Option<String>,
    /// How long the area stays silent after a fight's music before its own
    /// music starts again (`ZoneMusic::return_delay_ms`).
    pub zone_return_ms: u32,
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
    /// The client's table from cues to sound events, once it is read.
    pub event_table: Option<swtor_world::music::MusicEventTable>,
    /// The read of `event_table`, and whether one was started.
    event_table_task: Option<EventTableTask>,
    event_table_asked: bool,
    /// Encounter GOM music cue specs keyed by `enc.*` FQN, populated as area
    /// encounters arm.
    pub encounter_catalog:
        std::collections::HashMap<String, swtor_world::music::EncounterMusicSpec>,
    /// The music of the fight the player is in.
    pub encounter: EncounterMusic,
    pub cache: std::collections::HashMap<u32, Handle<AudioSource>>,
    cache_order: std::collections::VecDeque<u32>,
    pending_decode: Option<bevy::tasks::Task<PendingMusicResult>>,
    /// The cue `pending_decode` reads, while it reads one.
    decoding_cue: Option<String>,
}

impl MusicPlayer {
    /// Clears cached decoded music track handles so `.wem` overrides take effect.
    pub fn clear_cache(&mut self) {
        self.cache.clear();
        self.cache_order.clear();
    }

    /// Forgets a looping cue that was asked for and does not play yet. A scene
    /// that ends first would leave the cue to start after it, with nothing to
    /// end it. A stinger still plays, because it ends by itself.
    pub fn drop_waiting_cue(&mut self) {
        if self.pending_cue.as_deref().is_some_and(cue_loops) {
            self.pending_cue = None;
            self.cue_restart = false;
        }
        if self.decoding_cue.as_deref().is_some_and(cue_loops) {
            self.decoding_cue = None;
            self.pending_decode = None;
            // The cue may have taken the place of the area's own track while
            // that one was being read.
            if self.active.is_none()
                && !self.encounter.holds_music()
                && !self.zone_tracks.is_empty()
            {
                self.resume_zone = true;
            }
        }
    }

    /// Whether the track `source_id` is still number `index` of the area's
    /// playlist. The player may have changed areas while it was read.
    fn is_zone_track(&self, index: usize, source_id: u32) -> bool {
        self.zone_tracks
            .get(index)
            .is_some_and(|t| t.source_id == source_id)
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

    /// Reads the table of music events once, on a worker.
    fn read_event_table(&mut self, area: Option<&AreaMaterials>, catalog: Option<&SharedCatalog>) {
        if let Some(task) = self.event_table_task.as_mut()
            && let Some(read) =
                bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(task))
        {
            self.event_table_task = None;
            match read {
                Ok(table) => self.event_table = Some(table),
                Err(e) => warn!("music: fights have no music, because {e}"),
            }
        }
        if let (false, Some(area), Some(catalog)) = (self.event_table_asked, area, catalog) {
            self.event_table_asked = true;
            let install = std::sync::Arc::clone(&area.install);
            let catalog = std::sync::Arc::clone(&catalog.0);
            self.event_table_task =
                Some(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                    swtor_world::music::MusicEventTable::load(&install, &catalog)
                }));
        }
    }

    /// The tracks of a cutscene's cue. The table names the cue's event. A cue
    /// that is an event's own name is not in the table.
    fn cue_tracks(&self, cue: &str) -> Vec<swtor_world::music::TrackSource> {
        let Some(bank) = self.bank.as_ref() else {
            return Vec::new();
        };
        let listed = self.event_table.as_ref().and_then(|table| table.get(cue));
        let tracks = listed.map_or_else(Vec::new, |entry| bank.resolve_cue(&entry.event));
        if tracks.is_empty() {
            bank.resolve_cue(cue)
        } else {
            tracks
        }
    }

    /// Starts the music of the player's fight, moves it on, or ends it.
    fn step_encounter(&mut self, game: &Game, dt: f32) {
        // Fights wait for a conversation to end.
        if game.talk.is_some() {
            return;
        }
        self.encounter.step(dt, self.zone_return_ms);
        let (Some(bank), Some(table)) = (self.bank.as_ref(), self.event_table.as_ref()) else {
            return;
        };
        let in_combat = game.world.in_combat(viewer::PLAYER);
        let foes = game.world.units.iter().filter_map(|unit| {
            let (_, encounter) = game.foe_spawners.get(&unit.id)?;
            Some(encounter::Foe {
                id: unit.id.0,
                encounter: encounter.as_deref()?,
                alive: unit.alive(),
                fighting: unit.in_combat,
                unhurt: unit.hp >= unit.max_hp,
            })
        });
        let player = encounter::Player {
            in_combat,
            alive: game.world.unit(viewer::PLAYER).is_some_and(|u| u.alive()),
        };
        self.encounter
            .watch(dt, player, foes, &self.encounter_catalog, |cue| {
                swtor_world::music::EncounterCue::find(bank, table, cue)
            });
        // A cue that a script played outside a conversation gives way to the
        // fight's, as it would to any later cue.
        if self.encounter.take_new_music() && self.in_cutscene_cue {
            self.in_cutscene_cue = false;
            self.cue_name = None;
            if std::mem::take(&mut self.cue_restart) {
                self.pending_cue = None;
            }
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

/// Starts a track silent, to fade in, and fades out the one it replaces.
fn start_track(
    commands: &mut Commands,
    tracks: &mut Query<(Entity, &mut MusicTrackPlayer, Option<&mut AudioSink>)>,
    active: &mut Option<Entity>,
    handle: Handle<AudioSource>,
) {
    fade_out(tracks, active);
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
    *active = Some(entity);
}

fn fade_out(
    tracks: &mut Query<(Entity, &mut MusicTrackPlayer, Option<&mut AudioSink>)>,
    active: &mut Option<Entity>,
) {
    if let Some(playing) = active.take()
        && let Ok((_, mut track, _)) = tracks.get_mut(playing)
    {
        track.fading_out = true;
    }
}

/// Drives zone background music playlists, fights' music and cutscene
/// `Play Music` cues with smooth crossfades and dialogue volume ducking.
#[allow(clippy::too_many_arguments)]
pub fn step_music(
    mut commands: Commands,
    time: Res<Time>,
    mut game: ResMut<Game>,
    mut music: ResMut<MusicPlayer>,
    area: Option<Res<AreaMaterials>>,
    catalog: Option<Res<SharedCatalog>>,
    mut sources: ResMut<Assets<AudioSource>>,
    mut tracks: Query<(Entity, &mut MusicTrackPlayer, Option<&mut AudioSink>)>,
) {
    if !music_enabled() {
        return;
    }
    let music = &mut *music;
    music.read_event_table(area.as_deref(), catalog.as_deref());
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
            music.decoding_cue = None;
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
                        // The cue took the place of whatever was being read,
                        // so the area's music is asked for again.
                        if music.active.is_none() {
                            music.in_cutscene_cue = false;
                            music.cue_name = None;
                            music.resume_zone =
                                !music.encounter.holds_music() && !music.zone_tracks.is_empty();
                        }
                    }
                },
                PendingMusicResult::Zone { result } => {
                    if let Some((idx, src_id, bytes)) = result {
                        if !music.is_zone_track(idx, src_id) {
                            // The track is the last area's. This one starts
                            // its own.
                            music.resume_zone = !music.zone_tracks.is_empty();
                            return;
                        }
                        let handle = sources.add(AudioSource {
                            bytes: bytes.into(),
                        });
                        music.insert_cache(src_id, handle.clone());
                        music.zone_index = idx;
                        if music.encounter.holds_music() {
                            // A fight began meanwhile. The area's music starts
                            // from the cache once the fight gives it back.
                            return;
                        }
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
                    cue,
                    source_id,
                    ogg,
                } => match ogg {
                    Ok(bytes) => {
                        let handle = sources.add(AudioSource {
                            bytes: bytes.into(),
                        });
                        // The fight picks it up from here if it still wants it.
                        music.insert_cache(source_id, handle);
                    }
                    Err(e) => {
                        game.log.push(format!("encounter music {cue}: {e}"));
                        music.encounter.skip_unreadable(source_id);
                    }
                },
            }
        } else {
            music.pending_decode = Some(task);
        }
    }

    // 0b. Follow the player's fight.
    music.step_encounter(&game, dt);

    // 1. Start a pending cutscene `Play Music` cue if one arrived.
    if let Some(cue) = music.pending_cue.take()
        && let Some(area) = area.as_deref()
        && music.bank.is_some()
    {
        let resolved = music.cue_tracks(&cue);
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
                music.decoding_cue = Some(cue.clone());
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
                    if !music.encounter.holds_music() && !music.zone_tracks.is_empty() {
                        music.resume_zone = true;
                    }
                }
            }
        } else if music.encounter.holds_music() {
            // The area's track may end while the fight's first one is read.
            if music.encounter.wanted_track().is_none() {
                music.encounter.track_finished();
            }
        } else if !music.zone_tracks.is_empty() {
            music.zone_index = (music.zone_index + 1) % music.zone_tracks.len();
            music.resume_zone = true;
        }
    }

    // 2b. Play what the fight asks for, unless a cue plays over it.
    if music.in_cutscene_cue {
        music.encounter.interrupted();
    } else {
        if music.encounter.take_silence() {
            fade_out(&mut tracks, &mut music.active);
        }
        if music.encounter.take_area_return() && !music.zone_tracks.is_empty() {
            music.resume_zone = true;
        }
        if let Some((cue, source)) = music.encounter.wanted_track() {
            if let Some(handle) = music.cache.get(&source.source_id).cloned() {
                let phase = music.encounter.phase();
                game.log.push(format!(
                    "encounter music ({phase:?}): {cue} (wem {})",
                    source.source_id
                ));
                music.encounter.track_started();
                start_track(&mut commands, &mut tracks, &mut music.active, handle);
            } else if music.pending_decode.is_none()
                && let Some(area) = area.as_deref()
            {
                let cue = cue.to_string();
                let install = std::sync::Arc::clone(&area.install);
                music.pending_decode =
                    Some(bevy::tasks::AsyncComputeTaskPool::get().spawn(async move {
                        let ogg = swtor_world::music::read_track_ogg(&install, source);
                        PendingMusicResult::Encounter {
                            cue,
                            source_id: source.source_id,
                            ogg,
                        }
                    }));
            }
        }
    }

    // 3. Start or resume the area's zone music playlist when requested. It
    //    waits while a fight's music plays.
    if music.resume_zone
        && !music.encounter.holds_music()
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

    fn track(source_id: u32) -> swtor_world::music::TrackSource {
        swtor_world::music::TrackSource {
            stream_type: 1,
            source_id,
        }
    }

    #[test]
    fn a_scene_that_ends_takes_its_waiting_theme_along() {
        let mut music = MusicPlayer {
            pending_cue: Some("bkg.tension".into()),
            cue_restart: true,
            decoding_cue: Some("bkg.tension".into()),
            zone_tracks: vec![track(7)],
            ..Default::default()
        };
        music.drop_waiting_cue();
        assert!(music.pending_cue.is_none() && !music.cue_restart);
        assert!(music.decoding_cue.is_none() && music.pending_decode.is_none());
        assert!(music.resume_zone, "the area's music comes back");
    }

    #[test]
    fn a_stinger_asked_for_as_the_scene_ends_still_plays() {
        let mut music = MusicPlayer {
            pending_cue: Some("event.regalmoment_22".into()),
            ..Default::default()
        };
        music.drop_waiting_cue();
        assert!(music.pending_cue.is_some());
    }

    #[test]
    fn a_track_read_for_the_last_area_is_not_this_areas() {
        let mut music = MusicPlayer {
            zone_tracks: vec![track(7), track(8)],
            ..Default::default()
        };
        assert!(music.is_zone_track(1, 8));
        music.zone_tracks = vec![track(9)];
        assert!(!music.is_zone_track(1, 8) && !music.is_zone_track(0, 7));
    }
}
