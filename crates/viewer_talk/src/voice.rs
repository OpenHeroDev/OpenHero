//! Voices with the effect of their speaker's helmet, hologram or radio on
//! them. [`swtor_story::voice_effects`] has the styles and the effects.

use std::sync::{Arc, Mutex};

use bevy::audio::{AudioSource, ChannelCount, Decodable, Sample, SampleRate, Source};
use bevy::prelude::*;
use swtor_story::voice_effects::{self, Processor, Settings, Speaker, VoiceEffects};
use swtor_world::catalog::PrototypeCatalog;
use viewer_music::vorbis::VorbisDecoder;

/// A voice that is played with an effect. A clean voice is a plain
/// [`AudioSource`].
#[derive(Asset, TypePath, Clone)]
pub struct VoiceAudio {
    pub source: AudioSource,
    pub effect: Arc<Settings>,
    /// What each sample is scaled by, after the effect.
    pub gain: f32,
}

/// Decodes a [`VoiceAudio`]. The effects run on each sample as it is played,
/// so the line keeps its length and stays in step with the face.
pub struct VoiceDecoder {
    inner: VorbisDecoder,
    processor: Processor,
    gain: f32,
}

impl Iterator for VoiceDecoder {
    type Item = Sample;

    fn next(&mut self) -> Option<Self::Item> {
        let sample = self.inner.next()?;
        Some(self.processor.process(sample) * self.gain)
    }
}

impl Source for VoiceDecoder {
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

impl Decodable for VoiceAudio {
    type Decoder = VoiceDecoder;

    fn decoder(&self) -> Self::Decoder {
        let inner = VorbisDecoder::new(&self.source);
        let processor = Processor::new(
            &self.effect,
            inner.channels().get(),
            inner.sample_rate().get(),
        );
        VoiceDecoder {
            inner,
            processor,
            gain: self.gain.clamp(0.0, 1.0),
        }
    }
}

/// A helmet or mask: its item record's name, and the class whose version of
/// the item is worn.
pub type Helmet = (String, Option<u64>);

/// The helmet the player's body shows.
static PLAYER_HELMET: Mutex<Option<Helmet>> = Mutex::new(None);

/// Tells the voices which helmet the player's body shows. `None` is a bare
/// head or a helmet that the player's settings hide.
pub fn set_player_helmet(helmet: Option<Helmet>) {
    if let Ok(mut worn) = PLAYER_HELMET.lock() {
        *worn = helmet;
    }
}

pub(crate) fn player_helmet() -> Option<Helmet> {
    PLAYER_HELMET.lock().ok().and_then(|worn| worn.clone())
}

/// Who says a line, for the styles that the game's records give them.
pub(crate) enum Voice {
    /// The player, with the helmet they show.
    Player(Option<Helmet>),
    /// A character, by the name of their record.
    Character(String),
}

/// Reads the styles that the speaker's helmet and appearance give their voice.
/// It also reads the effects themselves the first time, so it belongs on a
/// worker thread.
pub(crate) fn read_styles(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    voice: &Voice,
) -> Speaker {
    let effects = VoiceEffects::shared(install, catalog);
    match voice {
        Voice::Player(helmet) => Speaker {
            helmet: helmet
                .as_ref()
                .and_then(|(item, class)| effects.item_style(install, catalog, item, *class)),
            ..Speaker::default()
        },
        Voice::Character(record) => Speaker {
            look: voice_effects::look_style(install, catalog, record),
            ..Speaker::default()
        },
    }
}

/// The effect a line is played with, or `None` for a clean voice.
pub(crate) fn effect(speaker: &Speaker) -> Option<Arc<Settings>> {
    let style = voice_effects::choose(speaker)?;
    VoiceEffects::ready()?.settings(style).map(Arc::new)
}
