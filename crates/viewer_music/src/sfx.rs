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

/// The most ability sounds that play at once; a cue past it is dropped, so
/// a big fight cannot pile up hundreds of sounds. This is our choice.
pub const MOST_SOUNDS: usize = 48;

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
