//! The effects voices are played with: a helmet, a radio, a hologram.
//!
//! The game records each line once and without any effect. When a line is
//! said, a voice style is chosen ([`choose`]) and the style's number sets four
//! effects that the voice runs through, one after the other: a radio's
//! distortion, a tremolo, a flanger and a three-band equalizer. The settings
//! of the four are curves over that number in one of the game's sound banks.
//! They are read from the installed game ([`VoiceEffects::load`]), and
//! [`Processor`] applies them to the samples.
//!
//! A voice style's id is the 64-bit FNV-1a hash of its name in capitals.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::sync::OnceLock;

use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::{ItemAppearanceRecord, ItemRecord, NppSoundsets};
use fmt_swtor::wwise::{self, EffectCurve};
use swtor_world::catalog::PrototypeCatalog;

/// The style of a speaker who is shown as a hologram.
pub const HOLOGRAM: i64 = style_id("Hologram");
/// The style that keeps a voice clean, whatever the speaker looks like. The
/// game's table gives it the number 0.
pub const UNPROCESSED: i64 = style_id("Unprocessed");

/// The record that gives each voice style its number.
const STYLES_RECORD: &str = "sndVoiceEffectsTablePrototype";
/// A map from a style's id to its number.
const STYLE_NUMBERS: u64 = 0x4000_000a_ce00_f95c;
/// The record that lists what each kind of item sounds like.
const ITEM_SOUNDS_RECORD: &str = "itmsoundtypes";
const ITEM_SOUNDS: u64 = 0x4000_0000_0069_c692;
/// The cell of an item kind's row that names the wearer's voice style.
const VOICE_STYLE_CELL: usize = 7;
/// The bank with the mixer that voices play through.
const VOICE_BANK: &str = "/resources/bnk2/swtor_startup.bnk";
/// The game parameter that carries the style's number to the mixer.
const STYLE_PARAMETER: u32 = 1_568_097_053;
/// The first of a mixer's settings that turn its effects off, one for each of
/// its four places. The effect is on while the setting is 0.
const FIRST_BYPASS: u32 = 0x18;

/// The id of the voice style `name`.
pub const fn style_id(name: &str) -> i64 {
    crate::hydra::fnv1a_64_upper(name) as i64
}

/// What decides a line's voice style.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Speaker {
    /// The style the conversation's node names itself.
    pub node: Option<i64>,
    /// Whether the speaker is shown as a hologram.
    pub hologram: bool,
    /// The style of the helmet or mask the speaker is seen to wear.
    pub helmet: Option<i64>,
    /// The style the speaker's appearance record names.
    pub look: Option<i64>,
}

/// The voice style a line is said with. The node's own style comes first,
/// then the hologram's, then the helmet's, then the appearance record's.
pub fn choose(speaker: &Speaker) -> Option<i64> {
    let hologram = speaker.hologram.then_some(HOLOGRAM);
    [speaker.node, hologram, speaker.helmet, speaker.look]
        .into_iter()
        .flatten()
        .find(|style| *style != 0)
}

/// The voice styles and the settings of their effects, as the installed game
/// has them.
#[derive(Debug, Clone, Default)]
pub struct VoiceEffects {
    /// Each style's number.
    numbers: HashMap<i64, u32>,
    /// The style each kind of item gives its wearer's voice, by the item's
    /// sound type in small letters.
    items: HashMap<String, i64>,
    mixer: Option<Mixer>,
}

impl VoiceEffects {
    /// The effects of the installed game, read once.
    pub fn shared(install: &tor_vfs::Install, catalog: &PrototypeCatalog) -> &'static Self {
        SHARED.get_or_init(|| Self::load(install, catalog))
    }

    /// The effects, once [`shared`](Self::shared) has read them.
    pub fn ready() -> Option<&'static Self> {
        SHARED.get()
    }

    /// Reads the styles and the settings. Where something is missing, the
    /// voices that need it stay clean and the log says so.
    pub fn load(install: &tor_vfs::Install, catalog: &PrototypeCatalog) -> Self {
        let numbers = catalog
            .fields_by_name(install, STYLES_RECORD)
            .map(|fields| style_numbers(&fields))
            .unwrap_or_default();
        if numbers.is_empty() {
            println!("voice effects: the game's voice styles could not be read");
        }
        let items = catalog
            .fields_by_name(install, ITEM_SOUNDS_RECORD)
            .map(|fields| item_styles(&fields))
            .unwrap_or_default();
        if items.is_empty() {
            println!("voice effects: the helmets' voice styles could not be read");
        }
        let mixer = install
            .read(VOICE_BANK)
            .and_then(Result::ok)
            .and_then(|file| Mixer::read(&file));
        if mixer.is_none() {
            println!("voice effects: the settings could not be read, so voices stay clean");
        }
        Self {
            numbers,
            items,
            mixer,
        }
    }

    /// The effects `style` plays a voice with. `None` leaves the voice as it
    /// was recorded.
    pub fn settings(&self, style: i64) -> Option<Settings> {
        let number = *self.numbers.get(&style)?;
        self.mixer.as_ref()?.settings(number)
    }

    /// The style an item gives its wearer's voice. The item's appearance for
    /// the class `class` can replace the item's own sound type.
    pub fn item_style(
        &self,
        install: &tor_vfs::Install,
        catalog: &PrototypeCatalog,
        item: &str,
        class: Option<u64>,
    ) -> Option<i64> {
        let item = ItemRecord::from_fields(&catalog.fields_by_name(install, item).ok()?);
        let look = item
            .appearance_for_class(class)
            .and_then(|id| catalog.fields_and_name_by_id(install, id).ok())
            .map(|(_, fields)| ItemAppearanceRecord::from_fields(&fields));
        let kind = sound_type(&item, look.as_ref())?;
        self.items.get(&kind.to_ascii_lowercase()).copied()
    }
}

static SHARED: OnceLock<VoiceEffects> = OnceLock::new();

/// The style the appearance of the character `record` (an `npc.` or `npp.`
/// record) names.
pub fn look_style(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    record: &str,
) -> Option<i64> {
    let look = if record.starts_with("npp.") {
        catalog.fields_by_name(install, record).ok()?
    } else {
        catalog.npp_fields_for_npc(install, record)?
    };
    NppSoundsets::from_fields(&look).voice_effect
}

/// The kind of sound an item makes: its appearance's, when that names one,
/// else its own.
fn sound_type<'a>(item: &'a ItemRecord, look: Option<&'a ItemAppearanceRecord>) -> Option<&'a str> {
    look.and_then(|look| look.vo_sound_type_override.as_deref())
        .into_iter()
        .chain(item.sound_type.as_deref())
        .map(str::trim)
        .find(|kind| !kind.is_empty())
}

fn style_numbers(fields: &Fields) -> HashMap<i64, u32> {
    let Some(Value::Map(entries)) = value_of(fields, STYLE_NUMBERS) else {
        return HashMap::new();
    };
    entries
        .iter()
        .filter_map(|(style, number)| match (style, number) {
            (Value::Int(style), Value::Int(number)) => Some((*style, u32::try_from(*number).ok()?)),
            _ => None,
        })
        .collect()
}

fn item_styles(fields: &Fields) -> HashMap<String, i64> {
    let Some(Value::List(rows)) = value_of(fields, ITEM_SOUNDS) else {
        return HashMap::new();
    };
    rows.iter()
        .filter_map(|row| {
            let Value::List(cells) = row else {
                return None;
            };
            let text = |at: usize| match cells.get(at) {
                Some(Value::Str(text)) => Some(text.trim()).filter(|text| !text.is_empty()),
                _ => None,
            };
            Some((
                text(0)?.to_ascii_lowercase(),
                style_id(text(VOICE_STYLE_CELL)?),
            ))
        })
        .collect()
}

fn value_of(fields: &Fields, id: u64) -> Option<&Value> {
    fields.fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

/// The four kinds of effect, in the order a voice goes through them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Radio,
    Tremolo,
    Flanger,
    Equalizer,
}

impl Kind {
    fn from_id(id: u32) -> Option<Self> {
        match id {
            0x006e_1003 => Some(Self::Radio),
            0x0083_0003 => Some(Self::Tremolo),
            0x007d_0003 => Some(Self::Flanger),
            0x0069_0003 => Some(Self::Equalizer),
            _ => None,
        }
    }
}

/// One effect of the mixer, with its settings by the style's number.
#[derive(Debug, Clone)]
struct Effect {
    kind: Kind,
    /// Turns the effect off where it is not 0.
    bypass: Option<EffectCurve>,
    curves: Vec<EffectCurve>,
    /// The first of its stored settings, which no curve changes.
    first: f32,
}

impl Effect {
    /// Setting `setting` for the style `number`, or `other` when the game has
    /// no curve for it.
    fn get(&self, setting: u32, number: u32, other: f32) -> f64 {
        let value = self
            .curves
            .iter()
            .find(|curve| curve.setting == setting)
            .map_or(other, |curve| curve.value_at(number as f32));
        f64::from(value)
    }

    fn is_on(&self, number: u32) -> bool {
        self.bypass
            .as_ref()
            .is_none_or(|curve| curve.value_at(number as f32) < 0.5)
    }
}

/// The mixer that voices play through.
#[derive(Debug, Clone)]
struct Mixer {
    effects: Vec<Effect>,
}

impl Mixer {
    /// Finds the mixer in a bank. It is the one whose four effects the voice
    /// style turns on and off.
    fn read(file: &[u8]) -> Option<Self> {
        let bank = wwise::read_bank(file).ok()?;
        let bytes = |object: &wwise::Object| file.get(object.offset..object.offset + object.len);
        bank.objects_of(wwise::KIND_MIXER).find_map(|mixer| {
            let mixer = bytes(mixer)?;
            let bypasses = wwise::effect_curves(mixer, STYLE_PARAMETER);
            let effects: Vec<Effect> = wwise::mixer_effects(mixer)
                .into_iter()
                .filter_map(|(place, id)| {
                    let object = bank
                        .objects_of(wwise::KIND_EFFECT)
                        .find(|object| object.id == id)?;
                    let object = bytes(object)?;
                    let (kind, stored) = wwise::effect_settings(object)?;
                    let first: [u8; 4] = stored.get(..4)?.try_into().ok()?;
                    Some(Effect {
                        kind: Kind::from_id(kind)?,
                        bypass: bypasses
                            .iter()
                            .find(|curve| curve.setting == FIRST_BYPASS + u32::from(place))
                            .cloned(),
                        curves: wwise::effect_curves(object, STYLE_PARAMETER),
                        first: f32::from_le_bytes(first),
                    })
                })
                .collect();
            let whole = effects.len() == 4 && effects.iter().all(|e| e.bypass.is_some());
            whole.then_some(Self { effects })
        })
    }

    /// The effects for the style `number`. Number 0 is a clean voice.
    fn settings(&self, number: u32) -> Option<Settings> {
        if number == 0 {
            return None;
        }
        let mut out = Settings::default();
        for effect in self.effects.iter().filter(|e| e.is_on(number)) {
            let get = |setting: u32, other: f32| effect.get(setting, number, other);
            match effect.kind {
                Kind::Radio => {
                    out.radio = Some(Radio {
                        low_cut: get(55, 20.0),
                        high_cut: get(52, 20_000.0),
                        drive: [2, 3, 4]
                            .into_iter()
                            .map(|setting| get(setting, 0.0))
                            .fold(0.0, f64::max)
                            / 100.0,
                        mix: get(42, 0.0) / 100.0,
                    })
                }
                Kind::Tremolo => {
                    out.tremolo = Some(Tremolo {
                        depth: get(1, 0.0) / 100.0,
                        wave: Wave {
                            hertz: get(2, 1.0),
                            shape: Shape::from_number(get(3, 0.0)),
                            smooth: get(4, 0.0) / 100.0,
                            width: get(5, 50.0) / 100.0,
                        },
                        output: gain(get(9, 0.0)),
                    })
                }
                Kind::Flanger => {
                    out.flanger = Some(Flanger {
                        delay: f64::from(effect.first) / 1000.0,
                        dry: get(5, 1.0),
                        forward: get(6, 0.0),
                        back: get(7, 0.0),
                        depth: get(10, 0.0) / 100.0,
                        wave: Wave {
                            hertz: get(9, 1.0),
                            shape: Shape::from_number(get(8, 0.0)),
                            smooth: get(18, 0.0) / 100.0,
                            width: get(19, 50.0) / 100.0,
                        },
                        mix: get(1, 0.0) / 100.0,
                        output: gain(get(16, 0.0)),
                    })
                }
                Kind::Equalizer => {
                    let band = |first: u32| {
                        (get(first + 4, 0.0) >= 0.5).then(|| Band {
                            shape: BandShape::from_number(get(first, 6.0)),
                            decibels: get(first + 1, 0.0),
                            hertz: get(first + 2, 1000.0),
                            q: get(first + 3, 1.0),
                        })
                    };
                    out.equalizer = Some(Equalizer {
                        bands: [band(0), band(5), band(10)],
                        output: gain(get(15, 0.0)),
                    })
                }
            }
        }
        (out != Settings::default()).then_some(out)
    }
}

/// The factor of a gain in decibels.
fn gain(decibels: f64) -> f64 {
    10f64.powf(decibels / 20.0)
}

/// The effects one style plays a voice with. An effect that is off is `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    pub radio: Option<Radio>,
    pub tremolo: Option<Tremolo>,
    pub flanger: Option<Flanger>,
    pub equalizer: Option<Equalizer>,
}

/// A small, overdriven loudspeaker, such as a radio's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Radio {
    /// Sounds under this frequency are cut, in hertz.
    pub low_cut: f64,
    /// Sounds over this frequency are cut, in hertz.
    pub high_cut: f64,
    /// How hard the loudspeaker is overdriven, 0 to 1.
    pub drive: f64,
    /// How much of the voice comes from the loudspeaker, 0 to 1.
    pub mix: f64,
}

/// A voice that swells and fades quickly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tremolo {
    /// How far the voice fades, 0 to 1.
    pub depth: f64,
    pub wave: Wave,
    pub output: f64,
}

/// A voice mixed with a copy of itself that is a few milliseconds late.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flanger {
    /// How late the copy is, in seconds.
    pub delay: f64,
    pub dry: f64,
    /// How loud the copy is.
    pub forward: f64,
    /// How much of the copy is delayed again.
    pub back: f64,
    /// How far the wave moves the delay, as a part of it.
    pub depth: f64,
    pub wave: Wave,
    /// How much of the result is mixed with the voice, 0 to 1.
    pub mix: f64,
    pub output: f64,
}

/// Three filters and a gain.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Equalizer {
    pub bands: [Option<Band>; 3],
    pub output: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    pub shape: BandShape,
    pub decibels: f64,
    pub hertz: f64,
    pub q: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandShape {
    LowPass,
    HighPass,
    BandPass,
    Notch,
    LowShelf,
    HighShelf,
    Peak,
}

impl BandShape {
    fn from_number(number: f64) -> Self {
        match number.round() as i64 {
            0 => Self::LowPass,
            1 => Self::HighPass,
            2 => Self::BandPass,
            3 => Self::Notch,
            4 => Self::LowShelf,
            5 => Self::HighShelf,
            _ => Self::Peak,
        }
    }
}

/// A slow wave that moves another setting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wave {
    pub hertz: f64,
    pub shape: Shape,
    /// How far the wave's corners are rounded, 0 to 1.
    pub smooth: f64,
    /// The part of its time that a square wave is up, 0 to 1.
    pub width: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Sine,
    Triangle,
    Square,
    SawUp,
    SawDown,
}

impl Shape {
    fn from_number(number: f64) -> Self {
        match number.round() as i64 {
            1 => Self::Triangle,
            2 => Self::Square,
            3 => Self::SawUp,
            4 => Self::SawDown,
            _ => Self::Sine,
        }
    }
}

impl Wave {
    /// The wave's height, -1 to 1, `seconds` after it began.
    fn at(&self, seconds: f64) -> f64 {
        let phase = (seconds * self.hertz).rem_euclid(1.0);
        let sine = (phase * TAU).sin();
        let plain = match self.shape {
            Shape::Sine => return sine,
            Shape::Triangle => 1.0 - 4.0 * ((phase + 0.25).fract() - 0.5).abs(),
            Shape::Square if phase < self.width.clamp(0.01, 0.99) => 1.0,
            Shape::Square => -1.0,
            Shape::SawUp => 2.0 * phase - 1.0,
            Shape::SawDown => 1.0 - 2.0 * phase,
        };
        plain + (sine - plain) * self.smooth.clamp(0.0, 1.0)
    }
}

/// Plays one voice's samples through the effects of its style.
pub struct Processor {
    channels: Vec<Channel>,
    /// The channel of the next sample.
    next: usize,
}

impl Processor {
    /// A processor for samples that come `channels` at a time, `rate` times a
    /// second.
    pub fn new(settings: &Settings, channels: u16, rate: u32) -> Self {
        let channel = Channel::new(settings, f64::from(rate.max(1)));
        Self {
            channels: vec![channel; usize::from(channels.max(1))],
            next: 0,
        }
    }

    /// The next sample with the effects on it. Each channel keeps its own
    /// echoes and filters.
    pub fn process(&mut self, sample: f32) -> f32 {
        let at = self.next;
        self.next = (at + 1) % self.channels.len();
        let out = self.channels[at].process(f64::from(sample));
        out.clamp(-1.0, 1.0) as f32
    }
}

/// The state of the effects on one channel.
#[derive(Clone)]
struct Channel {
    rate: f64,
    /// How many samples have gone through.
    count: u64,
    radio: Option<RadioState>,
    tremolo: Option<Tremolo>,
    flanger: Option<FlangerState>,
    equalizer: Option<(Vec<Filter>, f64)>,
}

impl Channel {
    fn new(settings: &Settings, rate: f64) -> Self {
        Self {
            rate,
            count: 0,
            radio: settings.radio.map(|radio| RadioState::new(radio, rate)),
            tremolo: settings.tremolo,
            flanger: settings
                .flanger
                .map(|flanger| FlangerState::new(flanger, rate)),
            equalizer: settings.equalizer.map(|equalizer| {
                let filters = equalizer
                    .bands
                    .iter()
                    .flatten()
                    .map(|band| Filter::new(band, rate))
                    .collect();
                (filters, equalizer.output)
            }),
        }
    }

    fn process(&mut self, sample: f64) -> f64 {
        let seconds = self.count as f64 / self.rate;
        self.count += 1;
        let mut out = sample;
        if let Some(radio) = &mut self.radio {
            out = radio.process(out);
        }
        if let Some(tremolo) = &self.tremolo {
            let fade = tremolo.depth * (1.0 - tremolo.wave.at(seconds)) / 2.0;
            out *= (1.0 - fade) * tremolo.output;
        }
        if let Some(flanger) = &mut self.flanger {
            out = flanger.process(out, seconds);
        }
        if let Some((filters, output)) = &mut self.equalizer {
            for filter in filters {
                out = filter.process(out);
            }
            out *= *output;
        }
        out
    }
}

/// An approximation of the game's radio distortion.
///
/// The game uses another company's effect, whose workings are not public. This
/// one cuts the low and the high sounds, overdrives what is left and mixes it
/// with the voice. It leaves out the effect's noise, its gate, its own
/// equalizer and its input and output gains.
#[derive(Clone)]
struct RadioState {
    radio: Radio,
    filters: Vec<Filter>,
}

impl RadioState {
    fn new(radio: Radio, rate: f64) -> Self {
        let cut = |shape, hertz| Band {
            shape,
            decibels: 0.0,
            hertz,
            q: std::f64::consts::FRAC_1_SQRT_2,
        };
        let mut filters = Vec::new();
        // The ends of the range stand for no cut at all.
        if radio.low_cut > 20.0 {
            filters.push(Filter::new(&cut(BandShape::HighPass, radio.low_cut), rate));
        }
        if radio.high_cut < 20_000.0 {
            filters.push(Filter::new(&cut(BandShape::LowPass, radio.high_cut), rate));
        }
        Self { radio, filters }
    }

    fn process(&mut self, sample: f64) -> f64 {
        /// The height of a voice's usual peaks, which the overdrive keeps.
        const VOICE: f64 = 0.25;
        /// How much a full drive raises the voice before it is clipped.
        const MOST_DRIVE: f64 = 9.0;
        let mut wet = sample;
        for filter in &mut self.filters {
            wet = filter.process(wet);
        }
        if self.radio.drive > 0.0 {
            let push = 1.0 + MOST_DRIVE * self.radio.drive.min(1.0);
            wet = (push * wet).tanh() * VOICE / (push * VOICE).tanh();
        }
        sample + (wet - sample) * self.radio.mix.clamp(0.0, 1.0)
    }
}

#[derive(Clone)]
struct FlangerState {
    flanger: Flanger,
    rate: f64,
    /// The last samples, in a ring.
    past: Vec<f64>,
    at: usize,
}

impl FlangerState {
    fn new(flanger: Flanger, rate: f64) -> Self {
        // The wave can at most double the delay.
        let longest = (flanger.delay.clamp(0.0, 0.1) * 2.0 * rate).ceil() as usize;
        Self {
            flanger,
            rate,
            past: vec![0.0; longest + 3],
            at: 0,
        }
    }

    fn process(&mut self, sample: f64, seconds: f64) -> f64 {
        let f = &self.flanger;
        let len = self.past.len();
        let moved = 1.0 + f.depth.clamp(0.0, 1.0) * f.wave.at(seconds);
        let delay = (f.delay * moved * self.rate).clamp(1.0, (len - 2) as f64);
        let (whole, part) = (delay.floor() as usize, delay.fract());
        let ago = |samples: usize| self.past[(self.at + len - samples) % len];
        let late = ago(whole) * (1.0 - part) + ago(whole + 1) * part;
        let into = sample + f.back.clamp(-0.95, 0.95) * late;
        let wet = f.dry * into + f.forward * late;
        let out = (sample + (wet - sample) * f.mix.clamp(0.0, 1.0)) * f.output;
        self.past[self.at] = into;
        self.at = (self.at + 1) % len;
        out
    }
}

/// A filter with two poles, in the form of Robert Bristow-Johnson's public
/// audio equalizer cookbook.
#[derive(Debug, Clone)]
struct Filter {
    b: [f64; 3],
    a: [f64; 2],
    state: [f64; 2],
}

impl Filter {
    fn new(band: &Band, rate: f64) -> Self {
        // A filter cannot work at or over half the sample rate.
        let hertz = band.hertz.clamp(1.0, rate * 0.49);
        let turn = 2.0 * PI * hertz / rate;
        let (sin, cos) = turn.sin_cos();
        let alpha = sin / (2.0 * band.q.max(0.01));
        let lift = 10f64.powf(band.decibels / 40.0);
        let slope = 2.0 * lift.sqrt() * alpha;
        let (b, a) = match band.shape {
            BandShape::LowPass => (
                [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            BandShape::HighPass => (
                [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            BandShape::BandPass => ([alpha, 0.0, -alpha], [1.0 + alpha, -2.0 * cos, 1.0 - alpha]),
            BandShape::Notch => (
                [1.0, -2.0 * cos, 1.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            BandShape::Peak => (
                [1.0 + alpha * lift, -2.0 * cos, 1.0 - alpha * lift],
                [1.0 + alpha / lift, -2.0 * cos, 1.0 - alpha / lift],
            ),
            BandShape::LowShelf => (
                [
                    lift * ((lift + 1.0) - (lift - 1.0) * cos + slope),
                    2.0 * lift * ((lift - 1.0) - (lift + 1.0) * cos),
                    lift * ((lift + 1.0) - (lift - 1.0) * cos - slope),
                ],
                [
                    (lift + 1.0) + (lift - 1.0) * cos + slope,
                    -2.0 * ((lift - 1.0) + (lift + 1.0) * cos),
                    (lift + 1.0) + (lift - 1.0) * cos - slope,
                ],
            ),
            BandShape::HighShelf => (
                [
                    lift * ((lift + 1.0) + (lift - 1.0) * cos + slope),
                    -2.0 * lift * ((lift - 1.0) + (lift + 1.0) * cos),
                    lift * ((lift + 1.0) + (lift - 1.0) * cos - slope),
                ],
                [
                    (lift + 1.0) - (lift - 1.0) * cos + slope,
                    2.0 * ((lift - 1.0) - (lift + 1.0) * cos),
                    (lift + 1.0) - (lift - 1.0) * cos - slope,
                ],
            ),
        };
        Self {
            b: b.map(|part| part / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            state: [0.0; 2],
        }
    }

    fn process(&mut self, sample: f64) -> f64 {
        let out = self.b[0] * sample + self.state[0];
        self.state[0] = self.b[1] * sample - self.a[0] * out + self.state[1];
        self.state[1] = self.b[2] * sample - self.a[1] * out;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::Field;
    use fmt_swtor::wwise::{CurveScale, CurveShape, RtpcCurvePoint};

    const RATE: u32 = 48_000;

    fn steps(setting: u32, points: &[(f32, f32)]) -> EffectCurve {
        EffectCurve {
            setting,
            scale: CurveScale::Plain,
            points: points
                .iter()
                .map(|&(x, y)| RtpcCurvePoint {
                    x,
                    y,
                    shape: CurveShape::Constant,
                })
                .collect(),
        }
    }

    /// An equalizer that cuts everything under 100 Hz for the number 1 and is
    /// off for the number 2.
    fn mixer() -> Mixer {
        Mixer {
            effects: vec![Effect {
                kind: Kind::Equalizer,
                bypass: Some(steps(0x1b, &[(0.0, 0.0), (2.0, 1.0)])),
                curves: vec![
                    steps(0, &[(0.0, 1.0)]),
                    steps(2, &[(0.0, 100.0)]),
                    steps(3, &[(0.0, 0.5)]),
                    steps(4, &[(0.0, 1.0)]),
                    steps(15, &[(0.0, 6.0)]),
                ],
                first: 0.0,
            }],
        }
    }

    fn band(shape: BandShape, decibels: f64, hertz: f64, q: f64) -> Option<Band> {
        Some(Band {
            shape,
            decibels,
            hertz,
            q,
        })
    }

    fn only(bands: [Option<Band>; 3], decibels: f64) -> Settings {
        Settings {
            equalizer: Some(Equalizer {
                bands,
                output: gain(decibels),
            }),
            ..Settings::default()
        }
    }

    /// How much louder a steady tone is after the effects, in decibels.
    fn response(settings: &Settings, hertz: f64) -> f64 {
        let mut processor = Processor::new(settings, 1, RATE);
        let (mut before, mut after) = (0.0, 0.0);
        for i in 0..RATE * 2 {
            let tone = (0.1 * (TAU * hertz * f64::from(i) / f64::from(RATE)).sin()) as f32;
            let out = processor.process(tone);
            // The filters settle in the first second.
            if i >= RATE {
                before += f64::from(tone).powi(2);
                after += f64::from(out).powi(2);
            }
        }
        10.0 * (after / before).log10()
    }

    fn near(value: f64, wanted: f64, by: f64) {
        assert!((value - wanted).abs() < by, "{value} is not near {wanted}");
    }

    #[test]
    fn a_styles_id_is_the_hash_of_its_name() {
        assert_eq!(HOLOGRAM, 5120481407138531906);
        assert_eq!(UNPROCESSED, 5651938604703015782);
        assert_eq!(style_id("Helmet 01"), 3607290764753809267);
        assert_eq!(style_id("HOLOGRAM"), HOLOGRAM);
    }

    #[test]
    fn the_node_comes_first_and_the_record_last() {
        let mut speaker = Speaker {
            node: Some(1),
            hologram: true,
            helmet: Some(3),
            look: Some(4),
        };
        assert_eq!(choose(&speaker), Some(1));
        speaker.node = Some(0);
        assert_eq!(choose(&speaker), Some(HOLOGRAM), "0 names no style");
        speaker.node = None;
        assert_eq!(choose(&speaker), Some(HOLOGRAM));
        speaker.hologram = false;
        assert_eq!(choose(&speaker), Some(3));
        speaker.helmet = None;
        assert_eq!(choose(&speaker), Some(4));
        speaker.look = None;
        assert_eq!(choose(&speaker), None);
    }

    #[test]
    fn an_unprocessed_line_is_clean_for_a_hologram_with_a_helmet() {
        let effects = VoiceEffects {
            numbers: HashMap::from([(UNPROCESSED, 0), (HOLOGRAM, 1), (7, 2)]),
            items: HashMap::new(),
            mixer: Some(mixer()),
        };
        let mut speaker = Speaker {
            node: Some(UNPROCESSED),
            hologram: true,
            helmet: Some(HOLOGRAM),
            look: None,
        };
        assert_eq!(effects.settings(choose(&speaker).unwrap()), None);
        speaker.node = None;
        assert!(effects.settings(choose(&speaker).unwrap()).is_some());
        // Every effect is off for this one, and nothing knows the other.
        assert_eq!(effects.settings(7), None);
        assert_eq!(effects.settings(8), None);
        // Without the game's bank every voice is clean.
        let bare = VoiceEffects {
            mixer: None,
            ..effects
        };
        assert_eq!(bare.settings(HOLOGRAM), None);
    }

    #[test]
    fn a_styles_number_picks_its_settings() {
        let settings = mixer().settings(1).unwrap();
        let equalizer = settings.equalizer.unwrap();
        assert_eq!(
            equalizer.bands,
            [band(BandShape::HighPass, 0.0, 100.0, 0.5), None, None]
        );
        near(equalizer.output, 1.995, 0.001);
        assert_eq!(settings.radio, None);
    }

    #[test]
    fn the_game_tables_give_numbers_and_helmet_styles() {
        let record = |id: u64, value: Value| Fields {
            header_ids: Vec::new(),
            class: 0,
            fields: vec![Field { id, kind: 0, value }],
        };
        let numbers = style_numbers(&record(
            STYLE_NUMBERS,
            Value::Map(vec![
                (Value::Int(HOLOGRAM), Value::Int(1)),
                (Value::Int(9), Value::Int(-1)),
            ]),
        ));
        assert_eq!(numbers, HashMap::from([(HOLOGRAM, 1)]));
        let row = |kind: &str, style: &str| {
            let mut cells = vec![Value::Str(String::new()); 8];
            cells[0] = Value::Str(kind.into());
            cells[VOICE_STYLE_CELL] = Value::Str(style.into());
            Value::List(cells)
        };
        let items = item_styles(&record(
            ITEM_SOUNDS,
            Value::List(vec![
                row("Helmet.Standard01", "Helmet 01"),
                row("helmet.cloth", ""),
            ]),
        ));
        assert_eq!(
            items,
            HashMap::from([("helmet.standard01".to_string(), style_id("Helmet 01"))])
        );
    }

    #[test]
    fn an_items_look_can_replace_its_sound_type() {
        let item = ItemRecord {
            sound_type: Some("helmet.cloth".into()),
            ..Default::default()
        };
        let look = |kind: &str| ItemAppearanceRecord {
            vo_sound_type_override: Some(kind.into()),
            ..Default::default()
        };
        assert_eq!(sound_type(&item, None), Some("helmet.cloth"));
        assert_eq!(sound_type(&item, Some(&look(""))), Some("helmet.cloth"));
        assert_eq!(sound_type(&item, Some(&look("helmet.a"))), Some("helmet.a"));
        assert_eq!(sound_type(&ItemRecord::default(), None), None);
    }

    #[test]
    fn the_number_zero_and_no_effects_leave_the_samples_alone() {
        assert_eq!(mixer().settings(0), None);
        let mut processor = Processor::new(&Settings::default(), 2, RATE);
        for sample in [0.0f32, 0.3, -0.7, 1.0, -1.0, 0.123_456] {
            assert_eq!(processor.process(sample), sample);
        }
    }

    #[test]
    fn a_holograms_equalizer_cuts_the_low_sounds() {
        let hologram = only(
            [band(BandShape::HighPass, 0.0, 100.0, 0.5), None, None],
            6.0,
        );
        // A filter of this width is 6 dB down at its own frequency.
        near(response(&hologram, 100.0), 0.0, 0.1);
        near(response(&hologram, 3000.0), 6.0, 0.1);
        assert!(response(&hologram, 20.0) < -20.0);
    }

    #[test]
    fn a_helmets_equalizer_lifts_its_peak() {
        let helmet = only(
            [
                band(BandShape::HighPass, 0.0, 43.8, 0.5),
                band(BandShape::Peak, 1.5, 161.0, 32.0),
                band(BandShape::LowPass, 0.0, 13_500.0, 0.5),
            ],
            2.0,
        );
        let lifted = response(&helmet, 161.0) - response(&helmet, 150.0);
        near(lifted, 1.5, 0.25);
        near(response(&helmet, 1000.0), 2.0, 0.2);
        near(response(&helmet, 13_500.0), -4.0, 0.2);
    }

    #[test]
    fn a_shelf_lifts_one_side_only() {
        let low = only(
            [band(BandShape::LowShelf, 6.0, 500.0, 0.7), None, None],
            0.0,
        );
        near(response(&low, 30.0), 6.0, 0.2);
        near(response(&low, 10_000.0), 0.0, 0.2);
        let high = only(
            [band(BandShape::HighShelf, 6.0, 500.0, 0.7), None, None],
            0.0,
        );
        near(response(&high, 30.0), 0.0, 0.2);
        near(response(&high, 10_000.0), 6.0, 0.2);
    }

    #[test]
    fn a_flanger_adds_its_late_copy() {
        let settings = Settings {
            flanger: Some(Flanger {
                delay: 0.01,
                dry: 1.0,
                forward: 0.5,
                back: 0.0,
                depth: 0.0,
                wave: Wave {
                    hertz: 1.0,
                    shape: Shape::Sine,
                    smooth: 0.0,
                    width: 0.5,
                },
                mix: 1.0,
                output: 1.0,
            }),
            ..Settings::default()
        };
        // Ten milliseconds are ten samples at this rate.
        let mut processor = Processor::new(&settings, 1, 1000);
        let out: Vec<f32> = (0..15)
            .map(|i| processor.process(if i == 0 { 0.8 } else { 0.0 }))
            .collect();
        for (i, sample) in out.iter().enumerate() {
            let wanted = match i {
                0 => 0.8,
                10 => 0.4,
                _ => 0.0,
            };
            assert!((sample - wanted).abs() < 1e-4, "sample {i} is {sample}");
        }
    }

    #[test]
    fn a_tremolo_fades_by_its_depth() {
        let settings = Settings {
            tremolo: Some(Tremolo {
                depth: 0.7,
                wave: Wave {
                    hertz: 1.0,
                    shape: Shape::Square,
                    smooth: 0.0,
                    width: 0.5,
                },
                output: 1.0,
            }),
            ..Settings::default()
        };
        let mut processor = Processor::new(&settings, 1, 10);
        let out: Vec<f32> = (0..10).map(|_| processor.process(0.5)).collect();
        assert!((out[2] - 0.5).abs() < 1e-5);
        assert!((out[7] - 0.15).abs() < 1e-5);
    }

    #[test]
    fn each_channel_keeps_its_own_filters_and_the_result_is_clamped() {
        let loud = only(
            [band(BandShape::HighPass, 0.0, 100.0, 0.5), None, None],
            40.0,
        );
        let mut processor = Processor::new(&loud, 2, RATE);
        for i in 0..200 {
            let left = processor.process(if i % 2 == 0 { 0.9 } else { -0.9 });
            let right = processor.process(0.0);
            assert!(left.abs() <= 1.0);
            assert_eq!(right, 0.0, "the other channel is silent");
        }
    }

    #[test]
    fn a_radio_cuts_both_ends_and_stays_in_range() {
        let settings = Settings {
            radio: Some(Radio {
                low_cut: 300.0,
                high_cut: 3000.0,
                drive: 0.0,
                mix: 1.0,
            }),
            ..Settings::default()
        };
        assert!(response(&settings, 50.0) < -20.0);
        near(response(&settings, 1000.0), 0.0, 0.5);
        assert!(response(&settings, 12_000.0) < -20.0);
        let mut driven = settings.clone();
        driven.radio.as_mut().unwrap().drive = 1.0;
        let mut processor = Processor::new(&driven, 1, RATE);
        for i in 0..2000 {
            let tone = (TAU * 1000.0 * f64::from(i) / f64::from(RATE)).sin() as f32;
            assert!(processor.process(tone).abs() <= 1.0);
        }
    }
}
