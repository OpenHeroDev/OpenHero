//! Ability and weapon sounds.
//!
//! The program reads the sound events of each ability's scripts when it
//! reads the abilities and keeps their decoded files in [`AbilitySounds`].
//! The effects that the appearance scripts start play them, through the
//! effect sound queue.

use crate::vorbis::VorbisDecoder;
use bevy::audio::{ChannelCount, Decodable, Sample, SampleRate, Source};
use bevy::prelude::*;

/// An [`AudioSource`] wrapper that scales every decoded PCM sample by `gain`
/// starting from sample 0.
///
/// Bevy 0.19's `bevy_audio` appends a decoder to a live `rodio::Player` before
/// calling `sink.set_volume(...)`, which lets the initial 20–45 ms transient of
/// short one-shot sounds (such as footsteps) play at full `1.0` volume. Scaling
/// samples inside the decoder eliminates that full-volume transient completely.
#[derive(Asset, TypePath, Clone)]
pub struct ScaledAudio {
    pub source: AudioSource,
    pub gain: f32,
}

/// Sample-scaling wrapper around [`AudioSource`]'s Ogg/Vorbis decoder.
pub struct ScaledDecoder {
    inner: VorbisDecoder,
    gain: f32,
}

impl Iterator for ScaledDecoder {
    type Item = Sample;

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|s| s * self.gain)
    }
}

impl Source for ScaledDecoder {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<std::time::Duration> {
        self.inner.total_duration()
    }
}

impl Decodable for ScaledAudio {
    type Decoder = ScaledDecoder;

    fn decoder(&self) -> Self::Decoder {
        ScaledDecoder {
            inner: VorbisDecoder::new(&self.source),
            gain: self.gain.clamp(0.0, 1.0),
        }
    }
}

/// Gives a sound its file, at the volume of its settings. [`ScaledAudio`]
/// starts faster than the file by itself, so it plays the file when that is
/// there already.
pub fn play_file(
    sound: &mut EntityCommands,
    file: Handle<AudioSource>,
    files: &Assets<AudioSource>,
    scaled: &mut Assets<ScaledAudio>,
) {
    match files.get(&file).cloned() {
        Some(source) => sound.insert(AudioPlayer(scaled.add(ScaledAudio { source, gain: 1.0 }))),
        None => sound.insert(AudioPlayer(file)),
    };
}

/// One sound an ability plays: one of these variants, picked at random.
pub type Choices = Vec<Handle<AudioSource>>;

/// One decoded Wwise layer of an ability or FX sound event.
#[derive(Clone)]
pub struct CachedFxLayer {
    pub path: Vec<u32>,
    pub choices: Choices,
    pub repeat: swtor_world::sfx::Repeat,
    pub delay: f32,
    pub fade_in: f32,
}

/// When a layer's own event ends it. Some events play a sound that would go on
/// without end and stop it themselves a few seconds later.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerEnd {
    /// The app time at which the fade-out starts.
    pub at: f64,
    /// The length of the fade-out in seconds.
    pub fade_out: f32,
}

impl LayerEnd {
    /// The end of a layer whose event started at `started`, from the times in
    /// milliseconds that [`swtor_world::sfx::Repeat::plan`] gives.
    pub fn after(started: f64, end: Option<(u32, u32)>) -> Option<Self> {
        end.map(|(end_ms, fade_ms)| Self {
            at: started + f64::from(end_ms) / 1000.0,
            fade_out: fade_ms as f32 / 1000.0,
        })
    }

    /// The seconds of fade-out left once the end has come, and `None` before
    /// that. Zero ends the sound at once.
    pub fn due(&self, now: f64) -> Option<f32> {
        (now >= self.at).then(|| (self.fade_out - (now - self.at) as f32).max(0.0))
    }
}

/// Maximum number of non-core decoded ability/FX sound files kept in
/// [`AbilitySounds::files`] before LRU eviction drops older handles.
pub const MAX_ABILITY_SOUND_FILES: usize = 512;

/// Maximum number of `(event, switches)` entries kept in
/// [`AbilitySounds::switched_fx_layers`] and [`AbilitySounds::switched_by_event`].
pub const MAX_SWITCHED_SOUND_ENTRIES: usize = 512;

/// Each ability's sounds.
#[derive(Resource, Default)]
pub struct AbilitySounds {
    /// The sounds of each script sound event, by lowercase event name. An
    /// event plays every one of its layers, each as one of its variants
    /// picked at random.
    pub layers: std::collections::HashMap<String, Vec<Choices>>,
    /// Decoded Wwise layers with repeat, delay, fade-in, and stop-target paths
    /// indexed by lowercase event name (for FX and ability sound cues).
    pub fx_layers: std::collections::HashMap<String, Vec<CachedFxLayer>>,
    /// Switch-specific decoded Wwise layers keyed by `(event_name, switches)`.
    pub switched_fx_layers:
        std::collections::HashMap<(String, Vec<(u32, u32)>), Vec<CachedFxLayer>>,
    /// Individual Wwise event sounds indexed by lowercase event name (for built-in combat cues).
    pub by_event: std::collections::HashMap<String, Choices>,
    /// Switch-specific Wwise event sounds keyed by `(event_name, switches)`.
    pub switched_by_event: std::collections::HashMap<(String, Vec<(u32, u32)>), Choices>,
    /// GOM `itmsoundtypes` mapping from `ItemRecord::sound_type` to Wwise switch IDs.
    pub item_sound_types: swtor_world::sfx::ItemSoundTypes,
    /// GOM `sndSoundsetPackagePrototype` mapping from `nppSoundPackage` to Wwise vocal soundsets.
    pub soundset_packages: swtor_world::sfx::SoundsetPackages,
    /// Each sound file already read, or `None` when it could not be.
    pub files: std::collections::HashMap<swtor_world::sfx::SoundRef, Option<Handle<AudioSource>>>,
    /// Built-in combat/footstep sound refs preserved across area transitions.
    pub core_files: std::collections::HashSet<swtor_world::sfx::SoundRef>,
    /// LRU order of non-core `files` keys (oldest at front, newest at back).
    file_lru: std::collections::VecDeque<swtor_world::sfx::SoundRef>,
    /// How many sound files could not be read.
    pub failed: usize,
}

impl AbilitySounds {
    /// Marks `sref` as a core sound ref that is exempt from area-transition
    /// clearing and LRU eviction.
    pub fn mark_core_file(&mut self, sref: swtor_world::sfx::SoundRef) {
        self.core_files.insert(sref);
        self.file_lru.retain(|k| *k != sref);
    }

    /// Touches `sref` in the LRU queue if it is a cached non-core sound file.
    pub fn touch_file(&mut self, sref: &swtor_world::sfx::SoundRef) {
        if self.core_files.contains(sref) || !self.files.contains_key(sref) {
            return;
        }
        if let Some(pos) = self.file_lru.iter().position(|k| k == sref) {
            self.file_lru.remove(pos);
        }
        self.file_lru.push_back(*sref);
    }

    /// Inserts `handle` for `sref` into `files`, evicting the oldest non-core
    /// entries when the non-core cache reaches [`MAX_ABILITY_SOUND_FILES`].
    pub fn insert_file(
        &mut self,
        sref: swtor_world::sfx::SoundRef,
        handle: Option<Handle<AudioSource>>,
    ) {
        self.files.insert(sref, handle);
        if self.core_files.contains(&sref) {
            return;
        }
        if let Some(pos) = self.file_lru.iter().position(|k| *k == sref) {
            self.file_lru.remove(pos);
        }
        self.file_lru.push_back(sref);
        while self.file_lru.len() > MAX_ABILITY_SOUND_FILES {
            if let Some(oldest) = self.file_lru.pop_front() {
                self.files.remove(&oldest);
            }
        }
    }

    /// Inserts a switch-keyed FX layer entry while keeping the cache bounded.
    pub fn insert_switched_fx_layers(
        &mut self,
        key: (String, Vec<(u32, u32)>),
        layers: Vec<CachedFxLayer>,
    ) {
        if self.switched_fx_layers.len() >= MAX_SWITCHED_SOUND_ENTRIES
            && !self.switched_fx_layers.contains_key(&key)
        {
            self.switched_fx_layers.clear();
        }
        self.switched_fx_layers.insert(key, layers);
    }

    /// Inserts a switch-keyed combat event entry while keeping the cache bounded.
    pub fn insert_switched_by_event(&mut self, key: (String, Vec<(u32, u32)>), choices: Choices) {
        if self.switched_by_event.len() >= MAX_SWITCHED_SOUND_ENTRIES
            && !self.switched_by_event.contains_key(&key)
        {
            self.switched_by_event.clear();
        }
        self.switched_by_event.insert(key, choices);
    }

    /// Clears non-core ability/FX sound caches on area transition so old
    /// area `AudioSource` handles are released while built-in `by_event` and
    /// `core_files` remain resident.
    pub fn clear_non_core(&mut self) {
        self.layers.clear();
        self.fx_layers.clear();
        self.switched_fx_layers.clear();
        self.switched_by_event.clear();
        self.file_lru.clear();
        let core = &self.core_files;
        self.files.retain(|k, _| core.contains(k));
    }

    /// Clears all cached ability, FX, and core sound handles so updated `.wem`
    /// overrides are decoded fresh on next use.
    pub fn clear_all(&mut self) {
        self.layers.clear();
        self.fx_layers.clear();
        self.switched_fx_layers.clear();
        self.switched_by_event.clear();
        self.by_event.clear();
        self.files.clear();
        self.core_files.clear();
        self.file_lru.clear();
        self.failed = 0;
    }
}

/// The sound banks, kept so an enemy placed later gets its sounds too.
#[derive(Resource)]
pub struct SfxBanks(pub std::sync::Arc<swtor_world::sfx::SoundBanks>);

impl SfxBanks {
    /// Clears cached decoded media banks so updated `.wem` overrides take effect.
    pub fn clear_media_cache(&self) {
        self.0.clear_media_cache();
    }
}

/// Marks a playing ability sound.
#[derive(Component)]
pub struct AbilitySound;

/// Priority and loudness metadata attached to each active [`AbilitySound`]
/// entity so voice-stealing evicts distant low-priority foley before player
/// abilities, combat impacts, or vocal barks.
#[derive(Component, Debug, Clone, Copy)]
pub struct ActiveVoiceMeta {
    pub priority: u8,
    pub effective_gain: f32,
    pub started_at: f64,
    pub is_loop: bool,
    pub is_player: bool,
}

/// Shared Bevy resource holding live Wwise RTPC, State, and Switch values
/// updated from combat simulation telemetry.
#[derive(Resource, Debug, Clone)]
pub struct CombatAudioRuntime(pub swtor_combat_data::combat_audio::CombatAudioState);

impl Default for CombatAudioRuntime {
    fn default() -> Self {
        Self(swtor_combat_data::combat_audio::CombatAudioState::new())
    }
}

/// The most ability sounds that play at once; when full, higher-priority
/// incoming sounds steal the lowest-priority active voice via
/// [`pick_victim_for_steal`].
pub const MOST_SOUNDS: usize = 48;

/// Maximum queued sound events processed per frame (matching SWTOR's 100-call
/// per-frame Wwise `PostEvent` limit).
pub const MAX_QUEUED_EVENTS_PER_FRAME: usize = 100;

/// Picks the best active voice to steal when at the polyphony cap.
///
/// Each entry in `active` is `(entity, priority, effective_gain, started_at, is_loop)`.
/// Returns `Some(victim)` only if an active voice has strictly lower priority
/// than `incoming_priority`, or equal priority with strictly lower
/// `effective_gain`. Non-looping voices are preferred over looping hums/locks
/// at the same priority.
pub fn pick_victim_for_steal(
    active: &[(Entity, u8, f32, f64, bool)],
    incoming_priority: u8,
    incoming_gain: f32,
) -> Option<Entity> {
    let mut best: Option<(Entity, u8, bool, f32, f64)> = None;
    for &(ent, prio, gain, started, is_loop) in active {
        let can_steal = prio < incoming_priority
            || (prio == incoming_priority && !is_loop && gain + 0.02 < incoming_gain);
        if !can_steal {
            continue;
        }
        let better = match best {
            None => true,
            Some((_, bp, bloop, bgain, bstart)) => {
                (prio, is_loop, gain.to_bits(), started.to_bits())
                    < (bp, bloop, bgain.to_bits(), bstart.to_bits())
            }
        };
        if better {
            best = Some((ent, prio, is_loop, gain, started));
        }
    }
    best.map(|(e, ..)| e)
}

/// A random index below `n`, from the clock: good enough to vary a swing.
pub fn fastrand_index(n: usize) -> usize {
    use std::sync::atomic::{AtomicU64, Ordering};
    static STATE: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15);
    let mut x = STATE.load(Ordering::Relaxed)
        ^ std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos() as u64);
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    STATE.store(x, Ordering::Relaxed);
    (x % n as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_combat_data::combat_audio::{
        AudioPriorityClass, CurveShape, RtpcCurve, RtpcCurvePoint, effective_priority,
    };

    #[test]
    fn wwise_voice_stealing_and_rtpc() {
        let mut world = World::new();
        let e_ambient = world.spawn_empty().id();
        let e_foley = world.spawn_empty().id();
        let e_impact = world.spawn_empty().id();
        let e_player = world.spawn_empty().id();

        let active = vec![
            (
                e_player,
                AudioPriorityClass::PlayerAbility.base_priority(),
                0.9,
                1.0,
                false,
            ),
            (
                e_impact,
                AudioPriorityClass::CombatImpact.base_priority(),
                0.8,
                2.0,
                false,
            ),
            (
                e_foley,
                effective_priority(
                    AudioPriorityClass::NpcFoley.base_priority(),
                    30.0,
                    40.0,
                    -20,
                ),
                0.3,
                3.0,
                false,
            ),
            (
                e_ambient,
                AudioPriorityClass::Ambient.base_priority(),
                0.4,
                4.0,
                true,
            ),
        ];

        // Incoming player vocal bark steals the lowest-priority voice (distant foley = 20 or ambient = 20; non-looping foley preferred over looping ambient).
        let victim =
            pick_victim_for_steal(&active, AudioPriorityClass::VocalBark.base_priority(), 0.9);
        assert_eq!(victim, Some(e_foley));

        // Low-priority distant footstep cannot steal from a pool of higher-priority combat impacts.
        let high_pool = vec![
            (
                e_player,
                AudioPriorityClass::PlayerAbility.base_priority(),
                0.9,
                1.0,
                false,
            ),
            (
                e_impact,
                AudioPriorityClass::CombatImpact.base_priority(),
                0.8,
                2.0,
                false,
            ),
        ];
        assert_eq!(
            pick_victim_for_steal(
                &high_pool,
                AudioPriorityClass::NpcFoley.base_priority(),
                0.25
            ),
            None
        );

        // Runtime RTPC state evaluates volume gain curve cleanly.
        let mut rtpc = CombatAudioRuntime::default();
        rtpc.0.update_combat_telemetry(
            0.5,
            true,
            2,
            swtor_combat_data::combat_audio::SurfaceMaterial::Water,
        );
        let curve = RtpcCurve {
            rtpc_id: swtor_world::music::fnv1_32(
                swtor_combat_data::combat_audio::RTPC_COMBAT_INTENSITY,
            ),
            param_id: 0,
            points: vec![
                RtpcCurvePoint {
                    x: 0.0,
                    y: -6.0,
                    shape: CurveShape::Linear,
                },
                RtpcCurvePoint {
                    x: 100.0,
                    y: 0.0,
                    shape: CurveShape::Linear,
                },
            ],
        };
        let gain = rtpc.0.evaluate_rtpc_gain(&curve);
        // Intensity = 2 * 25 = 50 -> -3 dB -> ~0.708
        assert!((gain - 10.0f32.powf(-3.0 / 20.0)).abs() < 1e-3);
    }

    #[test]
    fn a_layer_ends_when_its_event_says_so() {
        assert_eq!(LayerEnd::after(50.0, None), None);
        let end = LayerEnd::after(50.0, Some((5000, 2000))).unwrap();
        assert_eq!(end.due(54.9), None);
        assert_eq!(end.due(55.0), Some(2.0));
        assert_eq!(end.due(56.5), Some(0.5));
        assert_eq!(end.due(60.0), Some(0.0));
    }

    #[test]
    fn ability_sounds_lru_and_area_clear() {
        let mut sounds = AbilitySounds::default();
        let core_ref = swtor_world::sfx::SoundRef {
            source: 999999,
            media_bank: 0,
            stream_type: 0,
        };
        sounds.mark_core_file(core_ref);
        sounds.insert_file(core_ref, None);
        for i in 0..(MAX_ABILITY_SOUND_FILES as u32 + 10) {
            let sref = swtor_world::sfx::SoundRef {
                source: i,
                media_bank: 0,
                stream_type: 0,
            };
            sounds.insert_file(sref, None);
        }
        assert!(sounds.files.contains_key(&core_ref));
        assert_eq!(sounds.files.len(), MAX_ABILITY_SOUND_FILES + 1);
        sounds.fx_layers.insert("test_fx".into(), Vec::new());
        sounds.clear_non_core();
        assert!(sounds.fx_layers.is_empty());
        assert_eq!(sounds.files.len(), 1);
        assert!(sounds.files.contains_key(&core_ref));
    }
}
