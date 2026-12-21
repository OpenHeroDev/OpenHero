//! Ability and weapon sounds.
//!
//! The program reads the sound events of each ability's scripts when it
//! reads the abilities and keeps their decoded files in [`AbilitySounds`].
//! The effects that the appearance scripts start play them, through the
//! effect sound queue.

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
    inner: <AudioSource as Decodable>::Decoder,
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
            inner: self.source.decoder(),
            gain: self.gain,
        }
    }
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
    /// Individual Wwise event sounds indexed by lowercase event name (for built-in combat cues).
    pub by_event: std::collections::HashMap<String, Choices>,
    /// Each sound file already read, or `None` when it could not be.
    pub files: std::collections::HashMap<swtor_world::sfx::SoundRef, Option<Handle<AudioSource>>>,
    /// How many sound files could not be read.
    pub failed: usize,
}

/// The sound banks, kept so an enemy placed later gets its sounds too.
#[derive(Resource)]
pub struct SfxBanks(pub std::sync::Arc<swtor_world::sfx::SoundBanks>);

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
pub struct CombatAudioRuntime(pub swtor_world::combat_audio::CombatAudioState);

impl Default for CombatAudioRuntime {
    fn default() -> Self {
        Self(swtor_world::combat_audio::CombatAudioState::new())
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
    use swtor_world::combat_audio::{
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
            (e_player, AudioPriorityClass::PlayerAbility.base_priority(), 0.9, 1.0, false),
            (e_impact, AudioPriorityClass::CombatImpact.base_priority(), 0.8, 2.0, false),
            (e_foley, effective_priority(AudioPriorityClass::NpcFoley.base_priority(), 30.0, 40.0, -20), 0.3, 3.0, false),
            (e_ambient, AudioPriorityClass::Ambient.base_priority(), 0.4, 4.0, true),
        ];

        // Incoming player vocal bark steals the lowest-priority voice (distant foley = 20 or ambient = 20; non-looping foley preferred over looping ambient).
        let victim = pick_victim_for_steal(
            &active,
            AudioPriorityClass::VocalBark.base_priority(),
            0.9,
        );
        assert_eq!(victim, Some(e_foley));

        // Low-priority distant footstep cannot steal from a pool of higher-priority combat impacts.
        let high_pool = vec![
            (e_player, AudioPriorityClass::PlayerAbility.base_priority(), 0.9, 1.0, false),
            (e_impact, AudioPriorityClass::CombatImpact.base_priority(), 0.8, 2.0, false),
        ];
        assert_eq!(
            pick_victim_for_steal(&high_pool, AudioPriorityClass::NpcFoley.base_priority(), 0.25),
            None
        );

        // Runtime RTPC state evaluates volume gain curve cleanly.
        let mut rtpc = CombatAudioRuntime::default();
        rtpc.0.update_combat_telemetry(0.5, true, 2, swtor_world::combat_audio::SurfaceMaterial::Water);
        let curve = RtpcCurve {
            rtpc_id: swtor_world::music::fnv1_32(swtor_world::combat_audio::RTPC_COMBAT_INTENSITY),
            param_id: 0,
            points: vec![
                RtpcCurvePoint { x: 0.0, y: -6.0, shape: CurveShape::Linear },
                RtpcCurvePoint { x: 100.0, y: 0.0, shape: CurveShape::Linear },
            ],
        };
        let gain = rtpc.0.evaluate_rtpc_gain(&curve);
        // Intensity = 2 * 25 = 50 -> -3 dB -> ~0.708
        assert!((gain - 10.0f32.powf(-3.0 / 20.0)).abs() < 1e-3);
    }
}
