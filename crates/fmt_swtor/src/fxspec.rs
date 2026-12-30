//! Particle and FX specification files (`.prt`, `.fxspec`).
//!
//! Text files starting with `!` comment lines (excluding character
//! specifications) that list dotted `.Property=Value` settings and nested
//! `EmitSpec` / `EmitFXSpec` references.

use std::collections::BTreeMap;

/// A parsed particle or FX specification.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FxSpec {
    pub header: Vec<String>,
    pub properties: BTreeMap<String, String>,
    pub nested_specs: Vec<String>,
}

fn decode_utf16_or_utf8(bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(&[0xff, 0xfe])
        || (bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes[1] == 0)
    {
        let body = bytes.strip_prefix(&[0xff, 0xfe]).unwrap_or(bytes);
        if !body.len().is_multiple_of(2) {
            return Err("UTF-16 file has an odd length".into());
        }
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit))
            .collect();
        return String::from_utf16(&units).map_err(|_| "invalid UTF-16 text".into());
    }
    crate::mat::decode_text(bytes).map_err(|e| e.0)
}

/// Reads a particle or FX specification from raw bytes.
pub fn read(bytes: &[u8]) -> Result<FxSpec, String> {
    let text = decode_utf16_or_utf8(bytes)?;
    parse(&text)
}

/// Parses a particle or FX specification from text.
pub fn parse(text: &str) -> Result<FxSpec, String> {
    let mut lines = text.lines().peekable();
    let first = lines
        .peek()
        .map(|l| l.trim())
        .ok_or_else(|| "empty fxspec".to_string())?;
    if !first.starts_with('!') || first.contains("Character Specification for") {
        return Err("not a particle/fx specification".to_string());
    }

    let mut spec = FxSpec::default();
    let mut saw_dot_prop = false;

    for raw in lines {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix('!') {
            spec.header.push(comment.trim().to_string());
            continue;
        }
        if line.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if key.starts_with('.') {
                saw_dot_prop = true;
            }
            if (key.eq_ignore_ascii_case("EmitSpec")
                || key.eq_ignore_ascii_case("EmitFXSpec")
                || key.eq_ignore_ascii_case(".EmitAtDeathSpec"))
                && !val.is_empty()
                && !spec.nested_specs.iter().any(|s| s == val)
            {
                spec.nested_specs.push(val.to_string());
            }
            spec.properties.insert(key.to_string(), val.to_string());
        }
    }

    if !saw_dot_prop && spec.properties.is_empty() {
        return Err("fxspec has no properties".to_string());
    }
    Ok(spec)
}

/// HeroEngine's linear congruential generator used by `ValueParameter`
/// Gaussian sampling (`seed = seed * 0x343fd + 0x269ec3`).
#[inline]
pub fn lcg_next(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(0x0003_43fd).wrapping_add(0x0026_9ec3);
    ((*seed & 0x7fff) as f32) / 32767.0
}

/// Abramowitz and Stegun 26.2.23 rational approximation to the inverse standard
/// normal CDF (`p` in `(0.0, 1.0)`).
#[inline]
pub fn inv_normal_cdf(p: f32) -> f32 {
    let p = p.clamp(0.001, 0.999);
    let q = p.min(1.0 - p);
    let t = (1.0 / (q * q)).ln().sqrt();
    let num = 2.515517 + 0.802853 * t + 0.010328 * t * t;
    let den = 1.0 + 1.432788 * t + 0.189269 * t * t + 0.001308 * t * t * t;
    let z = t - num / den;
    if p < 0.5 { -z } else { z }
}

/// A HeroEngine numeric range (`<min,max,sigma,bias>`) or fixed scalar.
///
/// The third field (`mid`) stores HeroEngine's Gaussian standard deviation
/// `sigma`, and `bias` shifts the median in `[-1.0, 1.0]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub min: f32,
    pub max: f32,
    pub mid: f32,
    pub bias: f32,
}

impl Range {
    /// Returns a constant range with all bounds set to `value`.
    pub const fn fixed(value: f32) -> Self {
        Self {
            min: value,
            max: value,
            mid: 0.5,
            bias: 0.0,
        }
    }

    /// Returns the midpoint `(min + max) * 0.5`.
    pub fn midpoint(&self) -> f32 {
        (self.min + self.max) * 0.5
    }

    /// Evaluates HeroEngine's `ValueParameter` Gaussian sampler with an LCG
    /// seed, `shift = 0.5 * bias^5`, Abramowitz-Stegun 26.2.23 inverse-normal
    /// CDF, and up to two rejection retries before uniform fallback.
    pub fn sample_gaussian(&self, seed: &mut u32) -> f32 {
        if (self.max - self.min).abs() < 1e-6 {
            return self.min;
        }
        let sigma = self.mid.abs();
        let bias = self.bias.clamp(-1.0, 1.0);
        let shift = 0.5 * bias.powi(5);
        let p_lo = shift.max(0.0);
        let p_hi = (1.0 + shift).min(1.0);
        for _ in 0..3 {
            let r = lcg_next(seed);
            let p = (p_lo + r * (p_hi - p_lo)).clamp(0.001, 0.999);
            let z = inv_normal_cdf(p);
            let x = z * sigma + bias;
            if x > -1.0 && x < 1.0 {
                return self.min + (self.max - self.min) * ((x + 1.0) * 0.5);
            }
        }
        self.min + (self.max - self.min) * lcg_next(seed)
    }

    /// Deterministically samples a value in `[min, max]` for a normalized
    /// probability `u` in `0.0..=1.0` using HeroEngine's Gaussian distribution.
    pub fn sample(&self, u: f32) -> f32 {
        if (self.max - self.min).abs() < 1e-6 {
            return self.min;
        }
        let sigma = self.mid.abs();
        let bias = self.bias.clamp(-1.0, 1.0);
        let shift = 0.5 * bias.powi(5);
        let p_lo = shift.max(0.0);
        let p_hi = (1.0 + shift).min(1.0);
        let p = (p_lo + u.clamp(0.0, 1.0) * (p_hi - p_lo)).clamp(0.001, 0.999);
        let z = inv_normal_cdf(p);
        let x = (z * sigma + bias).clamp(-1.0, 1.0);
        self.min + (self.max - self.min) * ((x + 1.0) * 0.5)
    }

    /// Transforms `min` and `max` by a monotonic mapping function, preserving
    /// `sigma` (`mid`) and `bias`.
    pub fn map(self, f: impl Fn(f32) -> f32) -> Self {
        let a = f(self.min);
        let b = f(self.max);
        let (min, max) = if a <= b { (a, b) } else { (b, a) };
        Self {
            min,
            max,
            mid: self.mid,
            bias: self.bias,
        }
    }
}

/// Three independent scalar Gaussian `ValueParameter` ranges (`X`, `Y`, `Z`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GaussianVectorParameter {
    pub axes: [Range; 3],
}

impl GaussianVectorParameter {
    pub const fn fixed(v: [f32; 3]) -> Self {
        Self {
            axes: [Range::fixed(v[0]), Range::fixed(v[1]), Range::fixed(v[2])],
        }
    }

    pub fn sample_gaussian(&self, seed: &mut u32) -> [f32; 3] {
        [
            self.axes[0].sample_gaussian(seed),
            self.axes[1].sample_gaussian(seed),
            self.axes[2].sample_gaussian(seed),
        ]
    }
}

/// 3D gradient Perlin noise procedural parameter (`PerlinParameter`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PerlinParameter {
    pub octaves: i32,
    pub min: f32,
    pub max: f32,
    pub scale: [f32; 3],
    pub use_time: [bool; 3],
    pub start_time: f32,
}

impl Default for PerlinParameter {
    fn default() -> Self {
        Self {
            octaves: 1,
            min: 0.0,
            max: 1.0,
            scale: [1.0; 3],
            use_time: [true; 3],
            start_time: 0.0,
        }
    }
}

impl PerlinParameter {
    /// Evaluates the parameter at `clock` seconds and optional `world_pos`.
    pub fn get(&self, clock: f32, world_pos: Option<[f32; 3]>) -> f32 {
        let t = clock - self.start_time;
        let wp = world_pos.unwrap_or([0.0; 3]);
        let mut coord = [0.0f32; 3];
        for i in 0..3 {
            coord[i] = if self.use_time[i] {
                t * self.scale[i]
            } else {
                wp[i] * self.scale[i]
            };
        }
        let u = if self.octaves > 0 {
            perlin_fbm_3d(coord, self.octaves as u32) + 0.5
        } else {
            let oct = (-self.octaves).max(1) as u32;
            2.0 * perlin_fbm_3d(coord, oct).abs()
        };
        self.min + (self.max - self.min) * u
    }
}

fn perlin_hash(x: i32, y: i32, z: i32) -> u32 {
    let mut h = (x as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((y as u32).wrapping_mul(668_265_263))
        .wrapping_add((z as u32).wrapping_mul(2_147_483_647));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

fn perlin_grad(hash: u32, x: f32, y: f32, z: f32) -> f32 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if (h & 1) == 0 { u } else { -u }) + (if (h & 2) == 0 { v } else { -v })
}

fn perlin_fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn perlin_noise_3d(p: [f32; 3]) -> f32 {
    let xi = p[0].floor() as i32;
    let yi = p[1].floor() as i32;
    let zi = p[2].floor() as i32;
    let xf = p[0] - xi as f32;
    let yf = p[1] - yi as f32;
    let zf = p[2] - zi as f32;
    let u = perlin_fade(xf);
    let v = perlin_fade(yf);
    let w = perlin_fade(zf);

    let c000 = perlin_grad(perlin_hash(xi, yi, zi), xf, yf, zf);
    let c100 = perlin_grad(perlin_hash(xi + 1, yi, zi), xf - 1.0, yf, zf);
    let c010 = perlin_grad(perlin_hash(xi, yi + 1, zi), xf, yf - 1.0, zf);
    let c110 = perlin_grad(perlin_hash(xi + 1, yi + 1, zi), xf - 1.0, yf - 1.0, zf);
    let c001 = perlin_grad(perlin_hash(xi, yi, zi + 1), xf, yf, zf - 1.0);
    let c101 = perlin_grad(perlin_hash(xi + 1, yi, zi + 1), xf - 1.0, yf, zf - 1.0);
    let c011 = perlin_grad(perlin_hash(xi, yi + 1, zi + 1), xf, yf - 1.0, zf - 1.0);
    let c111 = perlin_grad(
        perlin_hash(xi + 1, yi + 1, zi + 1),
        xf - 1.0,
        yf - 1.0,
        zf - 1.0,
    );

    let x00 = c000 + (c100 - c000) * u;
    let x10 = c010 + (c110 - c010) * u;
    let x01 = c001 + (c101 - c001) * u;
    let x11 = c011 + (c111 - c011) * u;
    let y0 = x00 + (x10 - x00) * v;
    let y1 = x01 + (x11 - x01) * v;
    y0 + (y1 - y0) * w
}

fn perlin_fbm_3d(p: [f32; 3], octaves: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut amp = 0.5f32;
    let mut freq = 1.0f32;
    let mut norm = 0.0f32;
    for _ in 0..octaves.clamp(1, 8) {
        sum += perlin_noise_3d([p[0] * freq, p[1] * freq, p[2] * freq]) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    if norm > 0.0 { sum / norm } else { 0.0 }
}

/// Sinusoidal procedural parameter (`TrigonometricParameter`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrigonometricParameter {
    pub phase: f32,
    pub period: f32,
    pub frequency: f32,
    pub amplitude: f32,
    pub offset: f32,
    pub min: f32,
    pub max: f32,
}

impl Default for TrigonometricParameter {
    fn default() -> Self {
        Self {
            phase: 0.0,
            period: 0.0,
            frequency: 1.0,
            amplitude: 1.0,
            offset: 0.0,
            min: -1.0,
            max: 1.0,
        }
    }
}

impl TrigonometricParameter {
    /// Evaluates `clamp(sin(angle) * amplitude + offset, min, max)`.
    pub fn get(&self, t: f32) -> f32 {
        let mut angle = t * self.frequency * std::f32::consts::TAU;
        if self.period != 0.0 {
            angle /= self.period;
        }
        angle = (angle + self.phase).rem_euclid(std::f32::consts::TAU);
        (angle.sin() * self.amplitude + self.offset).clamp(self.min, self.max)
    }
}

/// Procedural HSB color driven by three Perlin sub-parameters (`HSBPerlinColorParameter`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HsbPerlinColorParameter {
    pub hue: PerlinParameter,
    pub saturation: PerlinParameter,
    pub brightness: PerlinParameter,
}

impl HsbPerlinColorParameter {
    /// Evaluates H, S, B, converts HSB to RGB, and returns `[r, g, b, 1.0]`.
    pub fn get(&self, clock: f32, world_pos: Option<[f32; 3]>) -> [f32; 4] {
        let h = self.hue.get(clock, world_pos).rem_euclid(1.0);
        let s = self.saturation.get(clock, world_pos).clamp(0.0, 1.0);
        let b = self.brightness.get(clock, world_pos).clamp(0.0, 1.0);
        let (r, g, bl) = hsb_to_rgb(h, s, b);
        [r, g, bl, 1.0]
    }
}

fn hsb_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let h6 = h * 6.0;
    let sector = h6.floor() as i32;
    let f = h6 - sector as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match sector.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

/// Interpolation mode for a HeroEngine keyframe (`L`, `H`, `I`, `O`, `S`, `T`, `Q`, `P`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Interp {
    #[default]
    Linear,
    Hold,
    EaseIn,
    EaseOut,
    Smooth,
    Twist,
    Square,
    InvSquare,
}

impl Interp {
    /// Parses either a single-letter HeroEngine abbreviation (`L`, `H`, `I`, `O`,
    /// `S`, `T`, `Q`, `P`) or a named curve string (`LINEAR`, `EASE_IN`, etc.).
    pub fn parse(raw: &str) -> Self {
        let s = raw.trim();
        if s.len() == 1 {
            return match s.chars().next() {
                Some('H' | 'h') => Self::Hold,
                Some('I' | 'i') => Self::EaseIn,
                Some('O' | 'o') => Self::EaseOut,
                Some('S' | 's') => Self::Smooth,
                Some('T' | 't') => Self::Twist,
                Some('Q' | 'q') => Self::Square,
                Some('P' | 'p') => Self::InvSquare,
                _ => Self::Linear,
            };
        }
        let u = s.to_ascii_uppercase();
        if u.contains("HOLD") {
            Self::Hold
        } else if u.contains("EASE_IN") || u.contains("EASEIN") {
            Self::EaseIn
        } else if u.contains("EASE_OUT") || u.contains("EASEOUT") {
            Self::EaseOut
        } else if u.contains("SMOOTH") {
            Self::Smooth
        } else if u.contains("TWIST") {
            Self::Twist
        } else if u.contains("INV_SQUARE") || u.contains("INVSQUARE") || u.contains("INV_SQ") {
            Self::InvSquare
        } else if u.contains("SQUARE") {
            Self::Square
        } else {
            Self::Linear
        }
    }
}

/// Evaluates HeroEngine's exact 8-mode curve interpolation (`EvalCurve`).
///
/// HeroEngine's `EaseIn` (`I`) and `Square` (`Q`) decelerate into `b`, while
/// `EaseOut` (`O`) and `InvSquare` (`P`) accelerate out of `a`.
#[inline]
pub fn eval_curve(mode: Interp, a: f32, b: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let u = 1.0 - t;
    match mode {
        Interp::Linear => a + (b - a) * t,
        Interp::Hold => a,
        Interp::EaseIn => b + (a - b) * u * u * u,
        Interp::EaseOut => a + (b - a) * t * t * t,
        Interp::Smooth => a + (b - a) * (3.0 * t * t - 2.0 * t * t * t),
        Interp::Twist => a * u * u * u + 3.0 * b * u * u * t + 3.0 * a * u * t * t + b * t * t * t,
        Interp::Square => b + (a - b) * u * u,
        Interp::InvSquare => a + (b - a) * t * t,
    }
}

/// Loop mode after the final `]` of a HeroEngine curve (`O`, `L`, `P`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CurveLoopMode {
    #[default]
    Once,
    Loop,
    PingPong,
}

/// A single keyframe in a HeroEngine `[t:val:interp]` curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Keyframe<T> {
    pub t: f32,
    pub value: T,
    pub interp: Interp,
}

/// A HeroEngine curve over normalised time `0.0..=1.0`, with optional loop
/// mode (`O`/`L`/`P`) and explicit cycle period (`;seconds`).
#[derive(Debug, Clone, PartialEq)]
pub struct Curve<T> {
    pub keys: Vec<Keyframe<T>>,
    pub loop_mode: CurveLoopMode,
    pub cycle_duration: Option<f32>,
}

impl<T> Curve<T> {
    /// Creates a constant single-key curve.
    pub fn constant(value: T) -> Self {
        Self {
            keys: vec![Keyframe {
                t: 0.0,
                value,
                interp: Interp::Linear,
            }],
            loop_mode: CurveLoopMode::Once,
            cycle_duration: None,
        }
    }

    /// Maps an elapsed time in seconds to normalised curve time `0.0..=1.0`,
    /// respecting `cycle_duration` and `loop_mode`.
    pub fn normalized_time(&self, elapsed: f32, fallback_duration: f32) -> f32 {
        let period = self
            .cycle_duration
            .filter(|&d| d > 1e-4)
            .unwrap_or_else(|| fallback_duration.max(1e-4));
        let raw = (elapsed / period).max(0.0);
        match self.loop_mode {
            CurveLoopMode::Once => raw.clamp(0.0, 1.0),
            CurveLoopMode::Loop => raw.fract(),
            CurveLoopMode::PingPong => {
                let phase = raw % 2.0;
                if phase <= 1.0 { phase } else { 2.0 - phase }
            }
        }
    }
}

impl Curve<f32> {
    /// Evaluates the scalar curve at normalised time `t` in `0.0..=1.0`.
    pub fn sample(&self, t: f32) -> f32 {
        sample_curve(&self.keys, t, |a, b, u| a + (b - a) * u).unwrap_or(0.0)
    }

    /// Evaluates the scalar curve at `elapsed` seconds, using `cycle_duration`
    /// and `loop_mode` when present or `fallback_duration` otherwise.
    pub fn sample_at(&self, elapsed: f32, fallback_duration: f32) -> f32 {
        self.sample(self.normalized_time(elapsed, fallback_duration))
    }
}

impl Curve<[f32; 4]> {
    /// Evaluates the RGBA colour curve at normalised time `t` in `0.0..=1.0`.
    pub fn sample(&self, t: f32) -> [f32; 4] {
        sample_curve(&self.keys, t, |a, b, u| {
            [
                a[0] + (b[0] - a[0]) * u,
                a[1] + (b[1] - a[1]) * u,
                a[2] + (b[2] - a[2]) * u,
                a[3] + (b[3] - a[3]) * u,
            ]
        })
        .unwrap_or([1.0, 1.0, 1.0, 1.0])
    }

    /// Evaluates the RGBA curve at `elapsed` seconds.
    pub fn sample_at(&self, elapsed: f32, fallback_duration: f32) -> [f32; 4] {
        self.sample(self.normalized_time(elapsed, fallback_duration))
    }
}

fn sample_curve<T: Copy>(keys: &[Keyframe<T>], t: f32, lerp: impl Fn(T, T, f32) -> T) -> Option<T> {
    let first = keys.first()?;
    if keys.len() == 1 || t <= first.t {
        return Some(first.value);
    }
    let last = keys.last()?;
    if t >= last.t {
        return Some(last.value);
    }
    for pair in keys.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t <= b.t {
            let span = b.t - a.t;
            if span <= 0.0 || a.interp == Interp::Hold {
                return Some(a.value);
            }
            let raw_u = ((t - a.t) / span).clamp(0.0, 1.0);
            let w = eval_curve(a.interp, 0.0, 1.0, raw_u);
            return Some(lerp(a.value, b.value, w));
        }
    }
    Some(last.value)
}

/// A HeroEngine 2D curve (`2[t_emit:[t_part:val:interp]...]`) whose outer axis
/// is normalized emitter age and inner axis is normalized particle age.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve2D<T> {
    pub slices: Vec<Keyframe<Curve<T>>>,
    pub loop_mode: CurveLoopMode,
    pub cycle_duration: Option<f32>,
}

impl<T> Curve2D<T> {
    /// Wraps a 1D curve as a constant-over-emitter-age 2D curve.
    pub fn from_1d(inner: Curve<T>) -> Self {
        let loop_mode = inner.loop_mode;
        let cycle_duration = inner.cycle_duration;
        Self {
            slices: vec![Keyframe {
                t: 0.0,
                value: inner,
                interp: Interp::Linear,
            }],
            loop_mode,
            cycle_duration,
        }
    }

    pub fn normalized_emit_time(&self, elapsed: f32, fallback_duration: f32) -> f32 {
        let period = self
            .cycle_duration
            .filter(|&d| d > 1e-4)
            .unwrap_or_else(|| fallback_duration.max(1e-4));
        let raw = (elapsed / period).max(0.0);
        match self.loop_mode {
            CurveLoopMode::Once => raw.clamp(0.0, 1.0),
            CurveLoopMode::Loop => raw.fract(),
            CurveLoopMode::PingPong => {
                let phase = raw % 2.0;
                if phase <= 1.0 { phase } else { 2.0 - phase }
            }
        }
    }
}

impl Curve2D<f32> {
    pub fn sample(&self, emit_t: f32, part_t: f32) -> f32 {
        sample_curve_2d(
            &self.slices,
            emit_t,
            |c| c.sample(part_t),
            |a, b, w| a + (b - a) * w,
        )
        .unwrap_or(0.0)
    }
}

impl Curve2D<[f32; 3]> {
    pub fn sample(&self, emit_t: f32, part_t: f32) -> [f32; 3] {
        sample_curve_2d(
            &self.slices,
            emit_t,
            |c| c.sample(part_t),
            |a, b, w| {
                [
                    a[0] + (b[0] - a[0]) * w,
                    a[1] + (b[1] - a[1]) * w,
                    a[2] + (b[2] - a[2]) * w,
                ]
            },
        )
        .unwrap_or([1.0, 1.0, 1.0])
    }
}

impl Curve2D<[f32; 4]> {
    pub fn sample(&self, emit_t: f32, part_t: f32) -> [f32; 4] {
        sample_curve_2d(
            &self.slices,
            emit_t,
            |c| c.sample(part_t),
            |a, b, w| {
                [
                    a[0] + (b[0] - a[0]) * w,
                    a[1] + (b[1] - a[1]) * w,
                    a[2] + (b[2] - a[2]) * w,
                    a[3] + (b[3] - a[3]) * w,
                ]
            },
        )
        .unwrap_or([1.0, 1.0, 1.0, 1.0])
    }
}

fn sample_curve_2d<T: Copy>(
    slices: &[Keyframe<Curve<T>>],
    emit_t: f32,
    eval_inner: impl Fn(&Curve<T>) -> T,
    lerp: impl Fn(T, T, f32) -> T,
) -> Option<T> {
    let first = slices.first()?;
    if slices.len() == 1 || emit_t <= first.t {
        return Some(eval_inner(&first.value));
    }
    let last = slices.last()?;
    if emit_t >= last.t {
        return Some(eval_inner(&last.value));
    }
    for pair in slices.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if emit_t <= b.t {
            let span = b.t - a.t;
            let va = eval_inner(&a.value);
            if span <= 0.0 || a.interp == Interp::Hold {
                return Some(va);
            }
            let vb = eval_inner(&b.value);
            let raw_u = ((emit_t - a.t) / span).clamp(0.0, 1.0);
            let w = eval_curve(a.interp, 0.0, 1.0, raw_u);
            return Some(lerp(va, vb, w));
        }
    }
    Some(eval_inner(&last.value))
}

/// Parses a `(x,y,z)` or bare `x,y,z` vector string.
pub fn parse_vec3(raw: &str) -> Option<[f32; 3]> {
    let s = raw.trim();
    let inner = s
        .strip_prefix('(')
        .and_then(|v| v.strip_suffix(')'))
        .unwrap_or(s);
    let mut parts = inner.split(',').map(|p| p.trim().parse::<f32>().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

impl Curve<[f32; 3]> {
    /// Evaluates the 3D vector curve at normalised time `t` in `0.0..=1.0`.
    pub fn sample(&self, t: f32) -> [f32; 3] {
        sample_curve(&self.keys, t, |a, b, u| {
            [
                a[0] + (b[0] - a[0]) * u,
                a[1] + (b[1] - a[1]) * u,
                a[2] + (b[2] - a[2]) * u,
            ]
        })
        .unwrap_or([1.0, 1.0, 1.0])
    }

    /// Evaluates the 3D vector curve at `elapsed` seconds.
    pub fn sample_at(&self, elapsed: f32, fallback_duration: f32) -> [f32; 3] {
        self.sample(self.normalized_time(elapsed, fallback_duration))
    }
}

/// Parses trailing HeroEngine curve loop mode (`O`/`L`/`P`) and optional
/// `;seconds` cycle duration after the final `]`.
fn parse_curve_tail(raw: &str) -> (CurveLoopMode, Option<f32>) {
    let Some(last_bracket) = raw.rfind(']') else {
        return (CurveLoopMode::Once, None);
    };
    let tail = raw[last_bracket + 1..].trim();
    if tail.is_empty() {
        return (CurveLoopMode::Once, None);
    }
    let (mode_str, dur_str) = match tail.split_once(';') {
        Some((m, d)) => (m.trim(), Some(d.trim())),
        None => (tail, None),
    };
    let loop_mode = match mode_str.chars().next() {
        Some('L' | 'l') => CurveLoopMode::Loop,
        Some('P' | 'p') => CurveLoopMode::PingPong,
        _ => CurveLoopMode::Once,
    };
    let cycle_duration = dur_str
        .and_then(|d| d.parse::<f32>().ok())
        .filter(|&d| d > 0.0);
    (loop_mode, cycle_duration)
}

/// Parses a HeroEngine 3D vector curve (`[t:(x,y,z):interp]...`) or plain vector.
pub fn parse_vec3_curve(raw: &str) -> Option<Curve<[f32; 3]>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.contains('[') {
        let (loop_mode, cycle_duration) = parse_curve_tail(s);
        let mut keys = Vec::new();
        for tok in split_curve_tokens(s) {
            let mut parts = tok.splitn(3, ':');
            let t = parts.next()?.trim().parse::<f32>().ok()?;
            let val = parse_vec3(parts.next()?)?;
            let interp = parts.next().map(parse_interp).unwrap_or_default();
            keys.push(Keyframe {
                t,
                value: val,
                interp,
            });
        }
        if !keys.is_empty() {
            return Some(Curve {
                keys,
                loop_mode,
                cycle_duration,
            });
        }
    }
    let v = parse_vec3(s)?;
    Some(Curve::constant(v))
}

/// Parses a `#r,g,b,a`, `r,g,b,a`, or `<r,g,b,a>` colour string.
pub fn parse_color(raw: &str) -> Option<[f32; 4]> {
    let s = raw.trim();
    let s = s
        .strip_prefix('<')
        .and_then(|v| v.strip_suffix('>'))
        .unwrap_or(s)
        .trim();
    let s = s.strip_prefix('#').unwrap_or(s);
    let mut parts = s.split(',').map(|p| p.trim().parse::<f32>().ok());
    let r = parts.next()??;
    let g = parts.next()??;
    let b = parts.next()??;
    let a = match parts.next() {
        Some(v) => v?,
        None => 1.0,
    };
    Some([r, g, b, a])
}

/// Parses a HeroEngine `H:MM:SS.mmm` duration or plain seconds string.
pub fn parse_duration(raw: &str) -> Option<f32> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let mut parts = s.split(':');
    let first = parts.next()?;
    let Some(second) = parts.next() else {
        return first.parse::<f32>().ok();
    };
    let hours = first.parse::<f32>().ok()?;
    let mins = second.parse::<f32>().ok()?;
    let secs = parts.next().unwrap_or("0").parse::<f32>().ok()?;
    Some(hours * 3600.0 + mins * 60.0 + secs)
}

/// Parses a `<min,max,mid,bias>` range or plain scalar float.
pub fn parse_range(raw: &str) -> Option<Range> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(inner) = s.strip_prefix('<').and_then(|v| v.strip_suffix('>')) {
        let mut parts = inner.split(',').map(|p| p.trim().parse::<f32>().ok());
        let min = parts.next()??;
        let max = parts.next()??;
        let mid = match parts.next() {
            Some(v) => v?,
            None => (min + max) * 0.5,
        };
        let bias = match parts.next() {
            Some(v) => v?,
            None => 0.0,
        };
        return Some(Range {
            min,
            max,
            mid,
            bias,
        });
    }
    s.parse::<f32>().ok().map(Range::fixed)
}

fn parse_interp(code: &str) -> Interp {
    Interp::parse(code)
}

fn split_curve_tokens(raw: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = None;
    for (i, ch) in raw.char_indices() {
        match ch {
            '[' => {
                if depth == 0 {
                    start = Some(i + 1);
                }
                depth += 1;
            }
            ']' if depth > 0 => {
                depth -= 1;
                if depth == 0
                    && let Some(s) = start.take()
                {
                    out.push(&raw[s..i]);
                }
            }
            _ => {}
        }
    }
    out
}

/// Parses a HeroEngine scalar curve (`[t:val:interp]...`), range, or scalar.
pub fn parse_scalar_curve(raw: &str) -> Option<Curve<f32>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.contains('[') {
        let (loop_mode, cycle_duration) = parse_curve_tail(s);
        let mut keys = Vec::new();
        for tok in split_curve_tokens(s) {
            let mut parts = tok.splitn(3, ':');
            let t = parts.next()?.trim().parse::<f32>().ok()?;
            let val = parts.next()?.trim().parse::<f32>().ok()?;
            let interp = parts.next().map(parse_interp).unwrap_or_default();
            keys.push(Keyframe {
                t,
                value: val,
                interp,
            });
        }
        if !keys.is_empty() {
            return Some(Curve {
                keys,
                loop_mode,
                cycle_duration,
            });
        }
    }
    let r = parse_range(s)?;
    Some(Curve::constant(r.midpoint()))
}

fn parse_curve_2d_with<T>(
    raw: &str,
    parse_1d: impl Fn(&str) -> Option<Curve<T>>,
) -> Option<Curve2D<T>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(body) = s.strip_prefix('2')
        && body.trim_start().starts_with('[')
    {
        let (loop_mode, cycle_duration) = parse_curve_tail(body);
        let mut slices = Vec::new();
        for tok in split_curve_tokens(body) {
            let (t_str, rest) = tok.split_once(':')?;
            let t = t_str.trim().parse::<f32>().ok()?;
            let (inner_str, outer_interp) = if let Some(last_br) = rest.rfind(']') {
                let tail = &rest[last_br + 1..];
                if let Some((inner_tail, interp_str)) = tail.rsplit_once(':') {
                    let combined = format!("{}{}", &rest[..=last_br], inner_tail);
                    (combined, parse_interp(interp_str))
                } else {
                    (rest.to_string(), Interp::Linear)
                }
            } else {
                (rest.to_string(), Interp::Linear)
            };
            let inner = parse_1d(&inner_str)?;
            slices.push(Keyframe {
                t,
                value: inner,
                interp: outer_interp,
            });
        }
        if !slices.is_empty() {
            return Some(Curve2D {
                slices,
                loop_mode,
                cycle_duration,
            });
        }
    }
    parse_1d(s).map(Curve2D::from_1d)
}

/// Parses a HeroEngine 2D scalar curve (`2[t_emit:[t_part:val:interp]...]`) or 1D scalar curve.
pub fn parse_scalar_curve_2d(raw: &str) -> Option<Curve2D<f32>> {
    parse_curve_2d_with(raw, parse_scalar_curve)
}

/// Parses a HeroEngine 2D vec3 curve (`2[t_emit:[t_part:(x,y,z):interp]...]`) or 1D vec3 curve.
pub fn parse_vec3_curve_2d(raw: &str) -> Option<Curve2D<[f32; 3]>> {
    parse_curve_2d_with(raw, parse_vec3_curve)
}

/// Parses a HeroEngine 2D RGBA colour curve (`2[t_emit:[t_part:#r,g,b,a:interp]...]`) or 1D colour curve.
pub fn parse_color_curve_2d(raw: &str) -> Option<Curve2D<[f32; 4]>> {
    parse_curve_2d_with(raw, parse_color_curve_1d)
}

fn parse_color_curve_1d(raw: &str) -> Option<Curve<[f32; 4]>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (loop_mode, cycle_duration) = parse_curve_tail(s);
    if s.contains('[') {
        let mut keys = Vec::new();
        for tok in split_curve_tokens(s) {
            if tok.contains('[') {
                continue;
            }
            let mut parts = tok.splitn(3, ':');
            let t = parts.next()?.trim().parse::<f32>().ok()?;
            let val = parse_color(parts.next()?)?;
            let interp = parts.next().map(parse_interp).unwrap_or_default();
            keys.push(Keyframe {
                t,
                value: val,
                interp,
            });
        }
        if !keys.is_empty() {
            return Some(Curve {
                keys,
                loop_mode,
                cycle_duration,
            });
        }
    }
    let c = parse_color(s)?;
    Some(Curve::constant(c))
}

/// Parses a HeroEngine RGBA colour curve (`[t:#r,g,b,a:interp]...`), two-stage
/// timeline (`2[t_emit:[t_part:#...]]`), or flat `#r,g,b,a` colour.
///
/// For multi-slice `2[...]` timelines, each outer slice becomes a keyframe whose
/// colour is its inner curve sampled at `t = 0.0`, preserving all outer slices.
/// Use [`parse_color_curve_2d`] when both emitter-age and particle-age axes are needed.
pub fn parse_color_curve(raw: &str) -> Option<Curve<[f32; 4]>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(body) = s.strip_prefix('2')
        && body.trim_start().starts_with('[')
    {
        let mut c2 = parse_color_curve_2d(s)?;
        if c2.slices.len() == 1 {
            let mut inner = c2.slices.pop()?.value;
            if inner.cycle_duration.is_none() {
                inner.cycle_duration = c2.cycle_duration;
            }
            return Some(inner);
        }
        let keys = c2
            .slices
            .iter()
            .map(|sl| Keyframe {
                t: sl.t,
                value: sl.value.sample(0.0),
                interp: sl.interp,
            })
            .collect();
        return Some(Curve {
            keys,
            loop_mode: c2.loop_mode,
            cycle_duration: c2.cycle_duration,
        });
    }
    parse_color_curve_1d(s)
}

/// Normalises a `.prt` or texture path from HeroEngine specs (`\` -> `/`,
/// stripping leading `/`, `resources/`, or `art/` variants as needed).
pub fn normalize_fx_path(raw: &str, default_dir: &str) -> Option<String> {
    let trimmed = raw.trim().replace('\\', "/");
    let clean = trimmed.trim_start_matches('/').to_ascii_lowercase();
    if clean.is_empty() {
        return None;
    }
    if clean.starts_with("resources/") {
        Some(format!("/{clean}"))
    } else if clean.starts_with("art/") || clean.starts_with("engine/") {
        Some(format!("/resources/{clean}"))
    } else {
        Some(format!(
            "{}/{}",
            default_dir.trim_end_matches('/').to_ascii_lowercase(),
            clean
        ))
    }
}

/// Where a scene node sits, exactly as an `_FxSpec` node stores it.
///
/// The fields are the client's shared scene-node fields plus the emitter's
/// mover fields. Distances are in world units (10 metres each) and angles
/// in degrees, as in the file. Nothing is interpreted here: see
/// `docs/FX-PLACEMENT-SPEC.md` for how the client uses each field.
#[derive(Debug, Clone, PartialEq)]
pub struct NodePlacement {
    /// `_fxAttachTo`: empty, `DEFAULT`, `NOTHING`, `CASTER`, `TARGET` or
    /// another node's name.
    pub attach_to: String,
    /// `_fxAttachBone`: a bone name or a comma-separated list of them.
    pub attach_bone: String,
    pub attach_position: [f32; 3],
    pub attach_rotation: [f32; 3],
    pub attach_relative: bool,
    pub start_loc: String,
    pub start_loc_bone: String,
    pub start_loc_offset: [f32; 3],
    /// `_fxRotation`.
    pub rotation: [f32; 3],
    /// `_fxScale`.
    pub scale: [f32; 3],
    pub use_body_type_scale: bool,
    pub use_group_scale: bool,
    pub use_expired_position: bool,
    pub expired_position: [f32; 3],
    /// `_fxSpeed` (emitters only): the mover's speed in world units per second.
    pub speed: f32,
    /// `_fxTargetName`: the mover's destination (emitters) or the bolt's end
    /// (lightning).
    pub target_name: String,
    pub target_bone_name: String,
    /// `_fxOffset` (emitters only): the mover's destination offset, in the
    /// destination bone's own space.
    pub offset: [f32; 3],
    pub facing: bool,
    pub tolerance: f32,
}

impl Default for NodePlacement {
    fn default() -> Self {
        Self {
            attach_to: String::new(),
            attach_bone: String::new(),
            attach_position: [0.0; 3],
            attach_rotation: [0.0; 3],
            attach_relative: false,
            start_loc: String::new(),
            start_loc_bone: String::new(),
            start_loc_offset: [0.0; 3],
            rotation: [0.0; 3],
            scale: [1.0; 3],
            use_body_type_scale: false,
            use_group_scale: false,
            use_expired_position: false,
            expired_position: [0.0; 3],
            speed: 0.0,
            target_name: String::new(),
            target_bone_name: String::new(),
            offset: [0.0; 3],
            facing: false,
            tolerance: 0.0,
        }
    }
}

impl NodePlacement {
    /// Reads the placement fields of one node's field map.
    pub fn read(m: &BTreeMap<&str, &str>) -> Self {
        let v3 = |k: &str, d: [f32; 3]| m.get(k).and_then(|s| parse_vec3(s)).unwrap_or(d);
        let f = |k: &str| {
            m.get(k)
                .and_then(|s| s.trim().parse::<f32>().ok())
                .unwrap_or(0.0)
        };
        let b = |k: &str| {
            m.get(k)
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("true"))
        };
        Self {
            attach_to: str_field(m, "_fxAttachTo"),
            attach_bone: str_field(m, "_fxAttachBone"),
            attach_position: v3("_fxAttachPosition", [0.0; 3]),
            attach_rotation: v3("_fxAttachRotation", [0.0; 3]),
            attach_relative: b("_fxAttachRelative"),
            start_loc: str_field(m, "_fxStartLoc"),
            start_loc_bone: str_field(m, "_fxStartLocBone"),
            start_loc_offset: v3("_fxStartLocOffset", [0.0; 3]),
            rotation: v3("_fxRotation", [0.0; 3]),
            scale: v3("_fxScale", [1.0; 3]),
            use_body_type_scale: b("_fxUseBodyTypeScale"),
            use_group_scale: b("_fxUseGroupScale"),
            use_expired_position: b("_fxUseExpiredPosition"),
            expired_position: v3("_fxExpiredPosition", [0.0; 3]),
            speed: f("_fxSpeed"),
            target_name: str_field(m, "_fxTargetName"),
            target_bone_name: str_field(m, "_fxTargetBoneName"),
            offset: v3("_fxOffset", [0.0; 3]),
            facing: b("_fxFacing"),
            tolerance: f("_fxTolerance"),
        }
    }
}

/// An emitter entry in `_fxEmitterList` inside an `_FxSpec` XML file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxEmitter {
    /// The node's placement fields, as stored.
    pub placement: NodePlacement,
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub resource: String,
    pub attach_to: String,
    pub attach_bone: String,
    pub target_name: String,
    pub target_bone_name: String,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub when_to_stop: String,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub speed: f32,
    pub offset: [f32; 3],
    pub attach_position: [f32; 3],
    pub start_loc_offset: [f32; 3],
    pub rotation: [f32; 3],
    pub attach_rotation: [f32; 3],
    pub scale: [f32; 3],
    pub start_loc: String,
    pub start_loc_bone: String,
    pub facing: bool,
    pub attach_relative: bool,
    pub tint_color: Option<[f32; 4]>,
    pub use_hue: Option<bool>,
    pub how_to_stop: String,
    pub hide_on_stop: bool,
    pub lifespan_modifier: f32,
    pub trail_decay_modifier: f32,
    pub draw_order: i32,
    pub collidable: bool,
    pub tolerance: f32,
    pub offset_scale_influence: f32,
    pub particle_scale_influence: f32,
    pub uniform_particle_scale: bool,
    pub uniform_offset_scale: bool,
    pub use_body_type_scale: bool,
    pub use_group_scale: bool,
    pub slow_z_sort: bool,
    pub is_sortable: bool,
}

/// A point-light entry in `_fxLightList` inside an `_FxSpec` XML file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxLight {
    /// The node's placement fields, as stored.
    pub placement: NodePlacement,
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub attach_to: String,
    pub attach_bone: String,
    pub start_loc: String,
    pub start_loc_bone: String,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub when_to_stop: String,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub intensity: Option<Curve<f32>>,
    pub range: f32,
    pub color: Option<Curve<[f32; 4]>>,
    pub light_type: String,
    pub inner_angle: f32,
    pub outer_angle: f32,
    pub fade_in: Option<Curve<f32>>,
    pub fade_out: Option<Curve<f32>>,
    pub how_to_start: String,
    pub how_to_stop: String,
    pub do_caster: bool,
    pub do_target: bool,
    pub do_characters: bool,
    pub do_specular: bool,
    pub do_bump: bool,
    pub do_granny: bool,
    pub do_heightmaps: bool,
    pub do_water: bool,
    pub do_speed_tree: bool,
    pub reflect: bool,
    pub falloff_map: String,
    pub illum_map: String,
    pub ramp_map: String,
    pub use_hue: bool,
}

/// A lightning/arc entry in `_fxLightningList` inside an `_FxSpec` XML file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxLightning {
    /// The node's placement fields, as stored.
    pub placement: NodePlacement,
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub attach_to: String,
    pub attach_bone: String,
    pub start_loc: String,
    pub target_name: String,
    pub target_bone_name: String,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub when_to_stop: String,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    /// The node's look and motion properties.
    pub spec: crate::fxlightning::LightningSpec,
}

/// A 3D `.gr2` model entry in `_fxModelList` inside an `_FxSpec` XML file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxModel {
    /// The node's placement fields, as stored.
    pub placement: NodePlacement,
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub resource: String,
    pub critical: bool,
    pub attach_to: String,
    pub attach_bone: String,
    pub start_loc: String,
    pub start_loc_bone: String,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub when_to_stop: String,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub fade_in_curve: String,
    pub fade_out_curve: String,
    pub how_to_start: String,
    pub how_to_stop: String,
    pub fade_out_on_fx_stop: bool,
    pub offset: [f32; 3],
    pub attach_position: [f32; 3],
    pub start_loc_offset: [f32; 3],
    pub rotation: [f32; 3],
    pub attach_rotation: [f32; 3],
    pub scale: [f32; 3],
    pub facing: bool,
    pub color: Option<Curve<[f32; 4]>>,
    pub ambient_color: Option<[f32; 4]>,
    pub ambient_type: String,
    pub use_hue: Option<bool>,
    pub collidable: bool,
    pub offset_scale_influence: f32,
    pub uniform_offset_scale: bool,
    pub use_body_type_scale: bool,
    pub use_group_scale: bool,
    pub ignore_external_projectors: bool,
    pub cast_shadows: bool,
    pub directional_shadow_casting_style: String,
    pub omni_shadow_casting_style: String,
}

/// Second decal layer (`_layer1`) on a projector in `_fxProjectorList`.
#[derive(Debug, Clone, PartialEq)]
pub struct FxProjectorLayer {
    pub texture: String,
    pub animated_position: Option<Curve<[f32; 3]>>,
    pub animated_scale: Option<Curve<[f32; 3]>>,
    pub animated_rotation: Option<Curve<f32>>,
    pub animated_full_rotation_deg: Option<Curve<[f32; 3]>>,
    pub color: Option<Curve<[f32; 4]>>,
    pub color_intensity: Option<Curve<f32>>,
    pub hue_ramp: Option<Curve<[f32; 4]>>,
    pub use_hueing: bool,
    pub use_external_hue: bool,
    pub fresnel_edge: Option<Curve<f32>>,
    pub fresnel_facing: Option<Curve<f32>>,
    pub falloff_angle_start: Curve<f32>,
    pub falloff_angle_stop: Curve<f32>,
    pub additive: bool,
    pub blend_mode: String,
    pub u_scroll_rate: f32,
    pub v_scroll_rate: f32,
    pub u_tile_rate: f32,
    pub v_tile_rate: f32,
}

impl Default for FxProjectorLayer {
    fn default() -> Self {
        Self {
            texture: String::new(),
            animated_position: None,
            animated_scale: None,
            animated_rotation: None,
            animated_full_rotation_deg: None,
            color: None,
            color_intensity: None,
            hue_ramp: None,
            use_hueing: false,
            use_external_hue: false,
            fresnel_edge: None,
            fresnel_facing: None,
            falloff_angle_start: Curve::constant(180.0),
            falloff_angle_stop: Curve::constant(180.0),
            additive: false,
            blend_mode: String::new(),
            u_scroll_rate: 0.0,
            v_scroll_rate: 0.0,
            u_tile_rate: 0.0,
            v_tile_rate: 0.0,
        }
    }
}

/// A projected decal entry in `_fxProjectorList` inside an `_FxSpec` XML file.
#[derive(Debug, Clone, PartialEq)]
pub struct FxProjector {
    /// The node's placement fields, as stored.
    pub placement: NodePlacement,
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub texture: String,
    pub attach_to: String,
    pub attach_bone: String,
    pub start_loc: String,
    pub start_loc_bone: String,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub when_to_stop: String,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub offset: [f32; 3],
    pub attach_position: [f32; 3],
    pub rotation: [f32; 3],
    pub attach_rotation: [f32; 3],
    pub scale: [f32; 3],
    pub animated_position: Option<Curve<[f32; 3]>>,
    pub animated_scale: Option<Curve<[f32; 3]>>,
    pub animated_rotation: Option<Curve<f32>>,
    pub animated_full_rotation_deg: Option<Curve<[f32; 3]>>,
    pub fade_in: Option<Curve<f32>>,
    pub fade_out: Option<Curve<f32>>,
    pub color: Option<Curve<[f32; 4]>>,
    pub color_intensity: Option<Curve<f32>>,
    pub hue_ramp: Option<Curve<[f32; 4]>>,
    pub use_hueing: bool,
    pub use_external_hue: bool,
    pub use_hue: bool,
    pub how_to_start: String,
    pub how_to_stop: String,
    pub fresnel_edge: Option<Curve<f32>>,
    pub fresnel_facing: Option<Curve<f32>>,
    pub falloff_angle_start: Curve<f32>,
    pub falloff_angle_stop: Curve<f32>,
    pub additive: bool,
    pub projection_type: String,
    pub projection_shape: String,
    pub u_scroll_rate: f32,
    pub v_scroll_rate: f32,
    pub u_tile_rate: f32,
    pub v_tile_rate: f32,
    pub project_on_objects: bool,
    pub project_on_heightmaps: bool,
    pub project_on_models_in_fx_only: bool,
    pub project_on_characters: bool,
    pub project_on_caster: bool,
    pub project_on_target: bool,
    pub project_on_speed_tree: bool,
    pub project_on_water: bool,
    pub project_two_sided: bool,
    pub layer1: Option<FxProjectorLayer>,
}

impl Default for FxProjector {
    fn default() -> Self {
        Self {
            placement: NodePlacement::default(),
            name: String::new(),
            gate: StartGate::default(),
            owner_name: String::new(),
            texture: String::new(),
            attach_to: String::new(),
            attach_bone: String::new(),
            start_loc: String::new(),
            start_loc_bone: String::new(),
            when_to_start: String::new(),
            start_fx_name: String::new(),
            when_to_stop: String::new(),
            stop_fx_name: String::new(),
            start_delay: 0.0,
            stop_delay: 0.0,
            start_tick: 0,
            stop_tick: 0,
            offset: [0.0; 3],
            attach_position: [0.0; 3],
            rotation: [0.0; 3],
            attach_rotation: [0.0; 3],
            scale: [0.0; 3],
            animated_position: None,
            animated_scale: None,
            animated_rotation: None,
            animated_full_rotation_deg: None,
            fade_in: None,
            fade_out: None,
            color: None,
            color_intensity: None,
            hue_ramp: None,
            use_hueing: false,
            use_external_hue: false,
            use_hue: false,
            how_to_start: String::new(),
            how_to_stop: String::new(),
            fresnel_edge: None,
            fresnel_facing: None,
            falloff_angle_start: Curve::constant(180.0),
            falloff_angle_stop: Curve::constant(180.0),
            additive: false,
            projection_type: String::new(),
            projection_shape: String::new(),
            u_scroll_rate: 0.0,
            v_scroll_rate: 0.0,
            u_tile_rate: 0.0,
            v_tile_rate: 0.0,
            project_on_objects: false,
            project_on_heightmaps: false,
            project_on_models_in_fx_only: false,
            project_on_characters: false,
            project_on_caster: false,
            project_on_target: false,
            project_on_speed_tree: false,
            project_on_water: false,
            project_two_sided: false,
            layer1: None,
        }
    }
}

/// An animation transformer in `_fxTransformerList`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxTransformer {
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub asset_name: String,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub start_delay: f32,
    pub tr_delay: f32,
    pub duration: f32,
    pub repeat_count: u32,
    pub reverse: bool,
    pub curve_type: String,
    pub use_one_curve_type: bool,
    pub apply_curve_all: bool,
    pub make_frame_callbacks: bool,
    pub start_loc: String,
    pub start_loc_bone: String,
    pub target_loc: String,
    pub target_loc_bone: String,
    pub curve_pos: [String; 3],
    pub curve_rot: [String; 3],
    pub curve_scale: [String; 3],
    pub use_one_reverse_curve: bool,
    pub reverse_curve_type: String,
    pub apply_reverse_curve_all: bool,
    pub reverse_curve_pos: [String; 3],
    pub reverse_curve_rot: [String; 3],
    pub reverse_curve_scale: [String; 3],
    pub ignore_position: bool,
    pub use_offset_position: bool,
    pub start_position: [f32; 3],
    pub target_position: [f32; 3],
    pub offset_position: [f32; 3],
    pub ignore_rotation: bool,
    pub use_offset_rotation: bool,
    pub start_rotation: [f32; 3],
    pub target_rotation: [f32; 3],
    pub offset_rotation: [f32; 3],
    pub ignore_scale: bool,
    pub use_offset_scale: bool,
    pub start_scale: [f32; 3],
    pub target_scale: [f32; 3],
    pub offset_scale: [f32; 3],
}

/// A parabolic arc transformer in `_fxTransformArcList`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxTransformArc {
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub asset_name: String,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub start_delay: f32,
    pub duration: f32,
    pub start_loc: String,
    pub start_loc_bone: String,
    pub target_loc: String,
    pub target_loc_bone: String,
    pub offset: [f32; 3],
    pub target_offset: [f32; 3],
    pub arc_size: f32,
    pub rotate_with_arc: bool,
}

/// A dynamic re-parenting action in `_fxAttacherList`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxAttacher {
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub attach_this: String,
    pub attach_to: String,
    pub attach_bone: String,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub start_delay: f32,
    pub attach_position: [f32; 3],
    pub attach_rotation: [f32; 3],
    pub attach_relative: bool,
    pub attach_delay: f32,
}

/// A model alpha-fader action in `_fxModelFaderList`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxModelFader {
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub asset_name: String,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub start_delay: f32,
    pub mf_delay: f32,
    pub duration: f32,
    pub start: f32,
    pub target: f32,
    pub repeat_count: u32,
    pub reverse: bool,
    pub curve_type: String,
    pub reverse_curve_type: String,
    pub make_frame_callbacks: bool,
}

/// A lifecycle group in `_fxList` inside an `_FxSpec` XML file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxGroup {
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub resource: String,
    pub critical: bool,
    pub check_dyn_data: bool,
    pub timer_type: String,
    pub fire_rate: f32,
    pub multi_target_behavior: String,
    pub clone_start_method: String,
    pub clone_start_delay: f32,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub when_to_stop: String,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub time_out: f32,
    pub start_anim_note: String,
    pub start_if_note_interrupted: bool,
    pub stop_anim_note: String,
    pub stop_if_note_interrupted: bool,
    pub collide_event: String,
    pub expire_event: String,
    pub use_expired_position: bool,
    pub position: [f32; 3],
    pub start_offset: [f32; 3],
    pub ambient_type: String,
}

/// A sound entry in `_fx3DSoundList` or `_fxSoundList` inside an `_FxSpec`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxSound {
    /// The node's placement fields, as stored.
    pub placement: NodePlacement,
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub resource: String,
    pub audio_start_event: String,
    pub audio_stop_event: String,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub when_to_stop: String,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub volume: f32,
    pub is_3d: bool,
    pub sound_size: String,
    pub listener: String,
    pub fade_in_length: f32,
    pub fade_out_length: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub cutoff_distance: f32,
    pub fade_sound_in: bool,
    pub fade_sound_out: bool,
    pub volume_outside_cones: f32,
}

/// A homing/lazy follower entry in `_fxFollowerList` inside an `_FxSpec`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxFollower {
    pub name: String,
    /// The node's `_fxStartIF` table and `_fxCheckDynData` flag.
    pub gate: StartGate,
    pub owner_name: String,
    pub asset_name: String,
    pub attach_to: String,
    pub attach_bone: String,
    pub start_loc: String,
    pub start_loc_bone: String,
    pub target_name: String,
    pub target_bone_name: String,
    pub speed: f32,
    pub move_speed: [f32; 3],
    pub move_mode: [String; 3],
    pub limit_drift: [bool; 3],
    pub max_drift_distance: [f32; 3],
    pub drift_min: [f32; 3],
    pub drift_max: [f32; 3],
    pub rotation_mode: [String; 3],
    pub use_velocity_curve: [bool; 3],
    pub velocity_curve: [String; 3],
    pub velocity_curve_radius: f32,
    pub velocity_curve_radii: [f32; 3],
    pub rotation_speed: f32,
    pub when_to_start: String,
    pub start_fx_name: String,
    pub when_to_stop: String,
    pub stop_fx_name: String,
    pub start_delay: f32,
    pub stop_delay: f32,
    pub start_tick: u32,
    pub stop_tick: u32,
    pub offset: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub facing: bool,
}

/// How a group or effect clones nodes across multiple targets (`_fxMultiTargetBehavior`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MultiTargetBehavior {
    #[default]
    Normal,
    Chained,
    Sequence,
    Spread,
}

impl MultiTargetBehavior {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "CHAINED" => Self::Chained,
            "SEQUENCE" => Self::Sequence,
            "SPREAD" => Self::Spread,
            _ => Self::Normal,
        }
    }
}

impl FxGroup {
    pub fn multi_target_mode(&self) -> MultiTargetBehavior {
        MultiTargetBehavior::parse(&self.multi_target_behavior)
    }
}

impl FxSpecXml {
    pub fn multi_target_mode(&self) -> MultiTargetBehavior {
        MultiTargetBehavior::parse(&self.master_multi_target_behavior)
    }
}

/// A parsed HeroEngine `_FxSpec` XML file (`/resources/art/fx/fxspec/*.fxspec`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FxSpecXml {
    pub display_name: String,
    pub master_name: String,
    pub master_resource: String,
    pub master_critical: bool,
    pub master_check_dyn_data: bool,
    pub master_timeout: f32,
    /// The master's own stop trigger (`_fxWhenToStop`), the node it waits on
    /// (`_fxStopFxName`), its delay and its tick.
    pub master_when_to_stop: String,
    pub master_stop_fx_name: String,
    pub master_stop_delay: f32,
    pub master_stop_tick: u32,
    pub master_timer_type: String,
    pub master_fire_rate: f32,
    pub master_control_script: String,
    pub master_multi_target_behavior: String,
    pub master_multi_target_chained: bool,
    pub master_clone_start_delay: f32,
    pub master_clone_start_method: String,
    pub emitters: Vec<FxEmitter>,
    pub lights: Vec<FxLight>,
    pub lightning: Vec<FxLightning>,
    pub models: Vec<FxModel>,
    pub projectors: Vec<FxProjector>,
    pub transformers: Vec<FxTransformer>,
    pub arcs: Vec<FxTransformArc>,
    pub attachers: Vec<FxAttacher>,
    pub model_faders: Vec<FxModelFader>,
    pub followers: Vec<FxFollower>,
    pub groups: Vec<FxGroup>,
    pub sounds: Vec<FxSound>,
    /// Retired legacy list; the client has no parser implementation for it and shipped files leave it empty.
    pub animation_cmds: Vec<FxGroup>,
    pub asset_list: Vec<String>,
    pub attach_names: Vec<String>,
    /// Retired legacy list; the client has no parser implementation for it and shipped files leave it empty.
    pub flares: Vec<FxGroup>,
    /// Retired legacy list; the client has no parser implementation for it and shipped files leave it empty.
    pub mirrors: Vec<FxGroup>,
    /// Retired legacy list; the client has no parser implementation for it and shipped files leave it empty.
    pub zaps: Vec<FxGroup>,
}

/// A node's start conditions and play-time bindings, from its `_fxStartIF`
/// table (`<k>` key, `<e>` value pairs) and its `_fxCheckDynData` flag.
///
/// When an effect plays, the caller passes key and value pairs. A key that
/// starts with `@` is a binding: its value is written into the node field
/// that the table names for that key. Every other key is a condition value,
/// stored once for the whole effect, and the first value given for a key is
/// kept. A node with `check_dyn_data` set starts only when every one of its
/// conditions has a stored value that matches exactly, letter case included.
/// A node without the flag ignores both its conditions and its bindings.
///
/// An entry with an empty value is left out, as in the client, which stores
/// an entry only when it reads text for the value. SWTOR's standard blaster
/// bolt lists `WEAPONCOLOR` with no value and starts for every weapon.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StartGate {
    /// `_fxCheckDynData`.
    pub check_dyn_data: bool,
    /// Entries whose key does not start with `@`, as key and required value.
    pub conditions: Vec<(String, String)>,
    /// Entries whose key starts with `@`, as key and the node field it sets.
    pub bindings: Vec<(String, String)>,
}

impl StartGate {
    /// Reads the table and the flag from a node element.
    pub fn read(node: &crate::mat::Element) -> Self {
        let mut out = Self::default();
        for f in &node.children {
            if !f.name.eq_ignore_ascii_case("f") {
                continue;
            }
            match f.attribute("name") {
                Some("_fxCheckDynData") => {
                    out.check_dyn_data = f.text.trim().eq_ignore_ascii_case("true");
                }
                Some("_fxStartIF") => {
                    let mut key: Option<String> = None;
                    for kv in &f.children {
                        if kv.name.eq_ignore_ascii_case("k") {
                            key = Some(kv.text.trim().to_string());
                        } else if kv.name.eq_ignore_ascii_case("e")
                            && let Some(k) = key.take()
                        {
                            let v = kv.text.trim().to_string();
                            if v.is_empty() {
                                continue;
                            }
                            if k.starts_with('@') {
                                out.bindings.push((k, v));
                            } else {
                                out.conditions.push((k, v));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// True when the node may start, given the effect's condition values.
    pub fn passes(&self, values: &[(String, String)]) -> bool {
        if !self.check_dyn_data {
            return true;
        }
        self.conditions.iter().all(|(k, want)| {
            values
                .iter()
                .find(|(vk, _)| vk == k)
                .is_some_and(|(_, v)| v == want)
        })
    }

    /// The node field that this gate's table binds `key` to. Only a node
    /// whose `_fxCheckDynData` flag is set takes bindings. Keys are compared
    /// exactly; the client hashes them without folding case.
    pub fn bound_field(&self, key: &str) -> Option<&str> {
        if !self.check_dyn_data {
            return None;
        }
        self.bindings
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, field)| field.as_str())
            .filter(|field| !field.is_empty())
    }
}

fn field_map(el: &crate::mat::Element) -> BTreeMap<&str, &str> {
    let mut map = BTreeMap::new();
    for child in &el.children {
        if child.name.eq_ignore_ascii_case("f")
            && let Some(name) = child.attribute("name")
        {
            map.insert(name, child.text.trim());
        }
    }
    map
}

fn str_field(map: &BTreeMap<&str, &str>, key: &str) -> String {
    map.get(key).copied().unwrap_or("").to_string()
}

/// Reads a HeroEngine `_FxSpec` XML file from UTF-8 or UTF-16LE bytes.
pub fn read_fxspec_xml(bytes: &[u8]) -> Result<FxSpecXml, String> {
    read_fxspec_xml_with(bytes, &[])
}

/// Writes play-time bindings into the node fields they name, the way the
/// client applies `@` dynamic data. A node takes a value only when its
/// `_fxCheckDynData` flag is set and its `_fxStartIF` table lists the key,
/// matched exactly. The value replaces the field's text, so it goes through
/// the same parsing as an authored value. Returns how many fields were set.
pub fn apply_bindings(root: &mut crate::mat::Element, params: &[(String, String)]) -> usize {
    if !params.iter().any(|(k, _)| k.starts_with('@')) {
        return 0;
    }
    let mut set = 0;
    // Every node in a node list is an `<e>` element whose fields are `<f>`.
    let gate = StartGate::read(root);
    if gate.check_dyn_data {
        for (key, field) in &gate.bindings {
            if field.is_empty() {
                continue;
            }
            let Some((_, value)) = params.iter().find(|(k, _)| k == key) else {
                continue;
            };
            if let Some(f) = root.children.iter_mut().find(|c| {
                c.name.eq_ignore_ascii_case("f") && c.attribute("name") == Some(field.as_str())
            }) {
                f.text = value.clone();
                f.children.clear();
            } else {
                root.children.push(crate::mat::Element {
                    name: "f".to_string(),
                    text: value.clone(),
                    attributes: vec![("name".to_string(), field.clone())],
                    children: vec![],
                });
            }
            set += 1;
        }
    }
    for f in &mut root.children {
        if f.name.eq_ignore_ascii_case("f") && f.attribute("name") != Some("_fxStartIF") {
            for item in &mut f.children {
                if item.name.eq_ignore_ascii_case("e") {
                    set += apply_bindings(item, params);
                }
            }
        }
    }
    set
}

/// Reads a HeroEngine `_FxSpec` XML file, with play-time `@` bindings
/// written into the nodes that list them (see [`apply_bindings`]).
pub fn read_fxspec_xml_with(
    bytes: &[u8],
    params: &[(String, String)],
) -> Result<FxSpecXml, String> {
    let text = decode_utf16_or_utf8(bytes)?;
    let mut root = crate::mat::read_xml(&text).map_err(|e| e.0)?;
    if let Some(node) = root
        .children
        .iter_mut()
        .find(|c| c.name.eq_ignore_ascii_case("marshalData"))
        .and_then(|m| {
            m.children
                .iter_mut()
                .find(|c| c.name.eq_ignore_ascii_case("node"))
        })
    {
        apply_bindings(node, params);
    }
    let node = root
        .child("marshalData")
        .and_then(|m| m.child("node"))
        .ok_or_else(|| "missing marshalData/node in _FxSpec".to_string())?;

    let mut out = FxSpecXml::default();
    for field in &node.children {
        if !field.name.eq_ignore_ascii_case("f") {
            continue;
        }
        let Some(fname) = field.attribute("name") else {
            continue;
        };
        match fname {
            "displayName" => out.display_name = field.text.trim().to_string(),
            "_fxEmitterList" => {
                for e in &field.children {
                    let m = field_map(e);
                    out.emitters.push(FxEmitter {
                        placement: NodePlacement::read(&m),
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        resource: str_field(&m, "_fxResourceName"),
                        attach_to: str_field(&m, "_fxAttachTo"),
                        attach_bone: str_field(&m, "_fxAttachBone"),
                        target_name: str_field(&m, "_fxTargetName"),
                        target_bone_name: str_field(&m, "_fxTargetBoneName"),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        when_to_stop: str_field(&m, "_fxWhenToStop"),
                        stop_fx_name: str_field(&m, "_fxStopFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        stop_delay: m
                            .get("_fxStopDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        start_tick: m
                            .get("_fxStartTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        stop_tick: m
                            .get("_fxStopTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        speed: m
                            .get("_fxSpeed")
                            .and_then(|s| {
                                s.parse::<f32>()
                                    .ok()
                                    .or_else(|| parse_scalar_curve(s).map(|c| c.sample(0.0)))
                            })
                            .unwrap_or(0.0),
                        offset: m
                            .get("_fxOffset")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        attach_position: m
                            .get("_fxAttachPosition")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        start_loc_offset: m
                            .get("_fxStartLocOffset")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        rotation: m
                            .get("_fxRotation")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        attach_rotation: m
                            .get("_fxAttachRotation")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        scale: m
                            .get("_fxScale")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([1.0; 3]),
                        start_loc: str_field(&m, "_fxStartLoc"),
                        start_loc_bone: str_field(&m, "_fxStartLocBone"),
                        facing: m
                            .get("_fxFacing")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        attach_relative: m
                            .get("_fxAttachRelative")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        tint_color: m.get("_fxTintColor").and_then(|s| parse_color(s)),
                        use_hue: m.get("_fxUseHue").and_then(|s| {
                            if s.eq_ignore_ascii_case("true") {
                                Some(true)
                            } else if s.eq_ignore_ascii_case("false") {
                                Some(false)
                            } else {
                                None
                            }
                        }),
                        how_to_stop: str_field(&m, "_fxHowToStop"),
                        hide_on_stop: m
                            .get("_fxHowToStop")
                            .is_some_and(|s| s.eq_ignore_ascii_case("HIDE")),
                        lifespan_modifier: m
                            .get("_fxParticleLifeSpanModifier")
                            .and_then(|s| s.parse::<f32>().ok())
                            .filter(|&v| v > 0.0)
                            .unwrap_or(1.0),
                        trail_decay_modifier: m
                            .get("_fxTrailDecayModifier")
                            .and_then(|s| s.parse::<f32>().ok())
                            .filter(|&v| v > 0.0)
                            .unwrap_or(1.0),
                        draw_order: m
                            .get("_fxDrawOrder")
                            .and_then(|s| s.parse::<i32>().ok())
                            .unwrap_or(0),
                        collidable: m
                            .get("_fxCollidable")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        tolerance: m
                            .get("_fxTolerance")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        offset_scale_influence: m
                            .get("_fxOffsetScaleInfluence")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(1.0),
                        particle_scale_influence: m
                            .get("_fxParticleScaleInfluence")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(1.0),
                        uniform_particle_scale: m
                            .get("_fxUniformParticleScale")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        uniform_offset_scale: m
                            .get("_fxUniformOffsetScale")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        use_body_type_scale: m
                            .get("_fxUseBodyTypeScale")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        use_group_scale: m
                            .get("_fxUseGroupScale")
                            .is_none_or(|s| s.eq_ignore_ascii_case("true")),
                        slow_z_sort: m
                            .get("_fxSlowZSort")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        is_sortable: m
                            .get("_fxIsSortable")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                    });
                }
            }
            "_fxLightList" => {
                for e in &field.children {
                    let m = field_map(e);
                    out.lights.push(FxLight {
                        placement: NodePlacement::read(&m),
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        attach_to: str_field(&m, "_fxAttachTo"),
                        attach_bone: str_field(&m, "_fxAttachBone"),
                        start_loc: str_field(&m, "_fxStartLoc"),
                        start_loc_bone: str_field(&m, "_fxStartLocBone"),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        when_to_stop: str_field(&m, "_fxWhenToStop"),
                        stop_fx_name: str_field(&m, "_fxStopFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        stop_delay: m
                            .get("_fxStopDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        start_tick: m
                            .get("_fxStartTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        stop_tick: m
                            .get("_fxStopTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        intensity: m.get("_fxIntensity").and_then(|s| parse_scalar_curve(s)),
                        range: m
                            .get("_fxRange")
                            .and_then(|s| {
                                s.parse::<f32>()
                                    .ok()
                                    .or_else(|| parse_scalar_curve(s).map(|c| c.sample(0.0)))
                            })
                            .unwrap_or(1.0),
                        color: m.get("_fxColor").and_then(|s| parse_color_curve(s)),
                        light_type: str_field(&m, "_fxLightType"),
                        inner_angle: m
                            .get("_fxInnerAngle")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        outer_angle: m
                            .get("_fxOuterAngle")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        fade_in: m.get("_fxFadeIn").and_then(|s| parse_scalar_curve(s)),
                        fade_out: m.get("_fxFadeOut").and_then(|s| parse_scalar_curve(s)),
                        how_to_start: str_field(&m, "_fxHowToStart"),
                        how_to_stop: str_field(&m, "_fxHowToStop"),
                        do_caster: m
                            .get("_fxDoCaster")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        do_target: m
                            .get("_fxDoTarget")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        do_characters: m
                            .get("_fxDoCharacters")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        do_specular: m
                            .get("_fxDoSpecular")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        do_bump: m
                            .get("_fxDoBump")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        do_granny: m
                            .get("_fxDoGranny")
                            .is_none_or(|s| s.eq_ignore_ascii_case("true")),
                        do_heightmaps: m
                            .get("_fxDoHeightmaps")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        do_water: m
                            .get("_fxDoWater")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        do_speed_tree: m
                            .get("_fxDoSpeedTree")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        reflect: m
                            .get("_fxReflect")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        falloff_map: str_field(&m, "_fxFalloff"),
                        illum_map: str_field(&m, "_fxIllumMap"),
                        ramp_map: str_field(&m, "_fxRampMap"),
                        use_hue: m
                            .get("_fxUseHue")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                    });
                }
            }
            "_fxLightningList" => {
                for e in &field.children {
                    let m = field_map(e);
                    out.lightning.push(FxLightning {
                        placement: NodePlacement::read(&m),
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        attach_to: str_field(&m, "_fxAttachTo"),
                        attach_bone: str_field(&m, "_fxAttachBone"),
                        start_loc: str_field(&m, "_fxStartLoc"),
                        target_name: str_field(&m, "_fxTargetName"),
                        target_bone_name: str_field(&m, "_fxTargetBoneName"),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        when_to_stop: str_field(&m, "_fxWhenToStop"),
                        stop_fx_name: str_field(&m, "_fxStopFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        stop_delay: m
                            .get("_fxStopDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        start_tick: m
                            .get("_fxStartTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        stop_tick: m
                            .get("_fxStopTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        spec: crate::fxlightning::LightningSpec::read(&m),
                    });
                }
            }
            "_fxModelList" => {
                for e in &field.children {
                    let m = field_map(e);
                    out.models.push(FxModel {
                        placement: NodePlacement::read(&m),
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        resource: str_field(&m, "_fxResourceName"),
                        critical: m
                            .get("_fxCritical")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        attach_to: str_field(&m, "_fxAttachTo"),
                        attach_bone: str_field(&m, "_fxAttachBone"),
                        start_loc: str_field(&m, "_fxStartLoc"),
                        start_loc_bone: str_field(&m, "_fxStartLocBone"),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        when_to_stop: str_field(&m, "_fxWhenToStop"),
                        stop_fx_name: str_field(&m, "_fxStopFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        stop_delay: m
                            .get("_fxStopDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        start_tick: m
                            .get("_fxStartTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        stop_tick: m
                            .get("_fxStopTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        fade_in: m
                            .get("_fxFadeInTime")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        fade_out: m
                            .get("_fxFadeOutTime")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        fade_in_curve: str_field(&m, "_fxFadeInCurve"),
                        fade_out_curve: str_field(&m, "_fxFadeOutCurve"),
                        how_to_start: m
                            .get("_fxHowToStartModel")
                            .or_else(|| m.get("_fxHowToStart"))
                            .copied()
                            .unwrap_or("")
                            .to_string(),
                        how_to_stop: m
                            .get("_fxHowToStopModel")
                            .or_else(|| m.get("_fxHowToStop"))
                            .copied()
                            .unwrap_or("")
                            .to_string(),
                        fade_out_on_fx_stop: m
                            .get("_fxFadeOutOnFxStop")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        offset: m
                            .get("_fxOffset")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        attach_position: m
                            .get("_fxAttachPosition")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        start_loc_offset: m
                            .get("_fxStartLocOffset")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        rotation: m
                            .get("_fxRotation")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        attach_rotation: m
                            .get("_fxAttachRotation")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        scale: m
                            .get("_fxScale")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([1.0; 3]),
                        facing: m
                            .get("_fxFacing")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        color: m.get("_fxDiffuseColor").and_then(|s| parse_color_curve(s)),
                        ambient_color: m.get("_fxAmbientColor").and_then(|s| parse_color(s)),
                        ambient_type: str_field(&m, "_fxAmbientType"),
                        use_hue: m.get("_fxUseHue").and_then(|s| {
                            if s.eq_ignore_ascii_case("true") {
                                Some(true)
                            } else if s.eq_ignore_ascii_case("false") {
                                Some(false)
                            } else {
                                None
                            }
                        }),
                        collidable: m
                            .get("_fxCollidable")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        offset_scale_influence: m
                            .get("_fxOffsetScaleInfluence")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(1.0),
                        uniform_offset_scale: m
                            .get("_fxUniformOffsetScale")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        use_body_type_scale: m
                            .get("_fxUseBodyTypeScale")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        use_group_scale: m
                            .get("_fxUseGroupScale")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        ignore_external_projectors: m
                            .get("_fxIgnoreExternalProjectors")
                            .is_none_or(|s| s.eq_ignore_ascii_case("true")),
                        cast_shadows: m
                            .get("_fxDirectionalShadowCastingStyle")
                            .or_else(|| m.get("_fxOmniShadowCastingStyle"))
                            .is_some_and(|s| s.to_ascii_uppercase().contains("ALWAYS")),
                        directional_shadow_casting_style: str_field(
                            &m,
                            "_fxDirectionalShadowCastingStyle",
                        ),
                        omni_shadow_casting_style: str_field(&m, "_fxOmniShadowCastingStyle"),
                    });
                }
            }
            "_fxMasterGroup" => {
                let m = field_map(field);
                out.master_name = str_field(&m, "_fxName");
                out.master_resource = str_field(&m, "_fxResourceName");
                out.master_critical = m
                    .get("_fxCritical")
                    .is_some_and(|s| s.eq_ignore_ascii_case("true"));
                out.master_check_dyn_data = m
                    .get("_fxCheckDynData")
                    .is_some_and(|s| s.eq_ignore_ascii_case("true"));
                out.master_timeout = m
                    .get("_fxTimeOut")
                    .and_then(|s| parse_duration(s))
                    .unwrap_or(0.0);
                out.master_when_to_stop = str_field(&m, "_fxWhenToStop");
                out.master_stop_fx_name = str_field(&m, "_fxStopFxName");
                out.master_stop_delay = m
                    .get("_fxStopDelay")
                    .and_then(|s| parse_duration(s))
                    .unwrap_or(0.0);
                out.master_stop_tick = m
                    .get("_fxStopTick")
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0);
                out.master_timer_type = str_field(&m, "_fxTimerType");
                out.master_fire_rate = m
                    .get("_fxFireRate")
                    .and_then(|s| parse_duration(s))
                    .unwrap_or(0.0);
                let ctrl = str_field(&m, "_fxControlScript");
                if !ctrl.is_empty() && !ctrl.eq_ignore_ascii_case("testingSkippyOKtodelete") {
                    out.master_control_script = ctrl;
                }
                out.master_multi_target_behavior = str_field(&m, "_fxMultiTargetBehavior");
                out.master_multi_target_chained = out
                    .master_multi_target_behavior
                    .eq_ignore_ascii_case("CHAINED");
                out.master_clone_start_delay = m
                    .get("_fxCloneStartDelay")
                    .and_then(|s| parse_duration(s))
                    .unwrap_or(0.0);
                out.master_clone_start_method = str_field(&m, "_fxCloneStartMethod");
            }
            "_fxProjectorList" => {
                for e in &field.children {
                    let m = field_map(e);
                    let texture = m
                        .get("_fxProjectionTexture")
                        .or_else(|| m.get("_fxTextureName"))
                        .or_else(|| m.get("_fxDiffuseTexture"))
                        .copied()
                        .unwrap_or("")
                        .to_string();
                    let use_hueing = m
                        .get("_fxProjectorUseHueing")
                        .is_some_and(|s| s.eq_ignore_ascii_case("true"));
                    out.projectors.push(FxProjector {
                        placement: NodePlacement::read(&m),
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        texture,
                        attach_to: str_field(&m, "_fxAttachTo"),
                        attach_bone: str_field(&m, "_fxAttachBone"),
                        start_loc: str_field(&m, "_fxStartLoc"),
                        start_loc_bone: str_field(&m, "_fxStartLocBone"),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        when_to_stop: str_field(&m, "_fxWhenToStop"),
                        stop_fx_name: str_field(&m, "_fxStopFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        stop_delay: m
                            .get("_fxStopDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        start_tick: m
                            .get("_fxStartTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        stop_tick: m
                            .get("_fxStopTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        offset: m
                            .get("_fxOffset")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        attach_position: m
                            .get("_fxAttachPosition")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        rotation: m
                            .get("_fxRotation")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        attach_rotation: m
                            .get("_fxAttachRotation")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        scale: m
                            .get("_fxScale")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([1.0; 3]),
                        animated_position: m
                            .get("_fxAnimatedPosition")
                            .and_then(|s| parse_vec3_curve(s)),
                        animated_scale: m.get("_fxAnimatedScale").and_then(|s| parse_vec3_curve(s)),
                        animated_rotation: m
                            .get("_fxAnimatedRotation")
                            .and_then(|s| parse_scalar_curve(s)),
                        animated_full_rotation_deg: m
                            .get("_fxAnimatedFullRotationDeg")
                            .and_then(|s| parse_vec3_curve(s)),
                        fade_in: m.get("_fxFadeIn").and_then(|s| parse_scalar_curve(s)),
                        fade_out: m.get("_fxFadeOut").and_then(|s| parse_scalar_curve(s)),
                        color: m
                            .get("_fxProjectionColor")
                            .or_else(|| m.get("_fxDiffuseColor"))
                            .and_then(|s| parse_color_curve(s)),
                        color_intensity: m
                            .get("_fxProjectionColorIntensity")
                            .and_then(|s| parse_scalar_curve(s)),
                        hue_ramp: if use_hueing
                            || m.get("_fxUseExternalHue")
                                .is_some_and(|s| s.eq_ignore_ascii_case("true"))
                        {
                            m.get("_fxProjectorHueRamp")
                                .and_then(|s| parse_color_curve(s))
                        } else {
                            None
                        },
                        use_hueing,
                        use_external_hue: m
                            .get("_fxUseExternalHue")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        use_hue: m
                            .get("_fxUseHue")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        how_to_start: str_field(&m, "_fxHowToStart"),
                        how_to_stop: str_field(&m, "_fxHowToStop"),
                        fresnel_edge: m.get("_fxFresnelEdge").and_then(|s| parse_scalar_curve(s)),
                        fresnel_facing: m
                            .get("_fxFresnelFacing")
                            .and_then(|s| parse_scalar_curve(s)),
                        falloff_angle_start: m
                            .get("_fxFalloffAngleStart")
                            .and_then(|s| parse_scalar_curve(s))
                            .unwrap_or_else(|| Curve::constant(180.0)),
                        falloff_angle_stop: m
                            .get("_fxFalloffAngleStop")
                            .and_then(|s| parse_scalar_curve(s))
                            .unwrap_or_else(|| Curve::constant(180.0)),
                        additive: m
                            .get("_fxProjectionType")
                            .is_some_and(|s| s.eq_ignore_ascii_case("ADDITIVE"))
                            || m.get("_fxDestBlend")
                                .is_some_and(|s| s.eq_ignore_ascii_case("D3DBLEND_ONE")),
                        projection_type: str_field(&m, "_fxProjectionType"),
                        projection_shape: str_field(&m, "_fxProjectionShape"),
                        u_scroll_rate: m
                            .get("_fxUScrollRate")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        v_scroll_rate: m
                            .get("_fxVScrollRate")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        u_tile_rate: m
                            .get("_fxUTileRate")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(1.0),
                        v_tile_rate: m
                            .get("_fxVTileRate")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(1.0),
                        project_on_objects: m
                            .get("_fxProjectOnObjects")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        project_on_heightmaps: m
                            .get("_fxProjectOnHeightmaps")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        project_on_models_in_fx_only: m
                            .get("_fxProjectOnModelsInFxOnly")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        project_on_characters: m
                            .get("_fxProjectOnCharacters")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        project_on_caster: m
                            .get("_fxProjectOnCaster")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        project_on_target: m
                            .get("_fxProjectOnTarget")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        project_on_speed_tree: m
                            .get("_fxProjectOnSpeedTree")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        project_on_water: m
                            .get("_fxProjectOnWater")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        project_two_sided: m
                            .get("_fxProjectTwoSided")
                            .is_none_or(|s| !s.eq_ignore_ascii_case("false")),
                        layer1: m
                            .get("_fxProjectionTexture_layer1")
                            .map(|s| s.trim())
                            .filter(|s| !s.is_empty())
                            .map(|tex1| {
                                let use_hue1 = m
                                    .get("_fxProjectorUseHueing_layer1")
                                    .is_some_and(|s| s.eq_ignore_ascii_case("true"));
                                let additive1 = m.get("_fxBlendMode_layer1").is_some_and(|s| {
                                    s.eq_ignore_ascii_case("ADD")
                                        || s.eq_ignore_ascii_case("ADDITIVE")
                                });
                                FxProjectorLayer {
                                    texture: tex1.to_string(),
                                    animated_position: m
                                        .get("_fxAnimatedPosition_layer1")
                                        .and_then(|s| parse_vec3_curve(s)),
                                    animated_scale: m
                                        .get("_fxAnimatedScale_layer1")
                                        .and_then(|s| parse_vec3_curve(s)),
                                    animated_rotation: m
                                        .get("_fxAnimatedRotation_layer1")
                                        .and_then(|s| parse_scalar_curve(s)),
                                    animated_full_rotation_deg: m
                                        .get("_fxAnimatedFullRotationDeg_layer1")
                                        .and_then(|s| parse_vec3_curve(s)),
                                    color: m
                                        .get("_fxProjectionColor_layer1")
                                        .and_then(|s| parse_color_curve(s)),
                                    color_intensity: m
                                        .get("_fxProjectionColorIntensity_layer1")
                                        .and_then(|s| parse_scalar_curve(s)),
                                    hue_ramp: if use_hue1
                                        || m.get("_fxUseExternalHue_layer1")
                                            .is_some_and(|s| s.eq_ignore_ascii_case("true"))
                                    {
                                        m.get("_fxProjectorHueRamp_layer1")
                                            .and_then(|s| parse_color_curve(s))
                                    } else {
                                        None
                                    },
                                    use_hueing: use_hue1,
                                    use_external_hue: m
                                        .get("_fxUseExternalHue_layer1")
                                        .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                                    fresnel_edge: m
                                        .get("_fxFresnelEdge_layer1")
                                        .and_then(|s| parse_scalar_curve(s)),
                                    fresnel_facing: m
                                        .get("_fxFresnelFacing_layer1")
                                        .and_then(|s| parse_scalar_curve(s)),
                                    falloff_angle_start: m
                                        .get("_fxFalloffAngleStart_layer1")
                                        .and_then(|s| parse_scalar_curve(s))
                                        .unwrap_or_else(|| Curve::constant(180.0)),
                                    falloff_angle_stop: m
                                        .get("_fxFalloffAngleStop_layer1")
                                        .and_then(|s| parse_scalar_curve(s))
                                        .unwrap_or_else(|| Curve::constant(180.0)),
                                    additive: additive1,
                                    blend_mode: str_field(&m, "_fxBlendMode_layer1"),
                                    u_scroll_rate: m
                                        .get("_fxUScrollRate_layer1")
                                        .and_then(|s| s.parse::<f32>().ok())
                                        .unwrap_or(0.0),
                                    v_scroll_rate: m
                                        .get("_fxVScrollRate_layer1")
                                        .and_then(|s| s.parse::<f32>().ok())
                                        .unwrap_or(0.0),
                                    u_tile_rate: m
                                        .get("_fxUTileRate_layer1")
                                        .and_then(|s| s.parse::<f32>().ok())
                                        .unwrap_or(1.0),
                                    v_tile_rate: m
                                        .get("_fxVTileRate_layer1")
                                        .and_then(|s| s.parse::<f32>().ok())
                                        .unwrap_or(1.0),
                                }
                            }),
                    });
                }
            }
            "_fxTransformerList" => {
                for e in &field.children {
                    let m = field_map(e);
                    out.transformers.push(FxTransformer {
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        asset_name: str_field(&m, "_fxAssetName"),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        tr_delay: m
                            .get("_trDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        duration: m
                            .get("_trDuration")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.5),
                        repeat_count: m
                            .get("_trRepeatCount")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(1),
                        reverse: m
                            .get("_trReverse")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        curve_type: str_field(&m, "_trCurveType"),
                        use_one_curve_type: m
                            .get("_trUseOneCurveType")
                            .is_none_or(|s| !s.eq_ignore_ascii_case("false")),
                        apply_curve_all: m
                            .get("_trApplyCurveToAllAxes")
                            .is_none_or(|s| !s.eq_ignore_ascii_case("false")),
                        make_frame_callbacks: m
                            .get("_trMakeFrameCallbacks")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        start_loc: str_field(&m, "_fxStartLoc"),
                        start_loc_bone: str_field(&m, "_fxStartLocBone"),
                        target_loc: str_field(&m, "_fxTargetLoc"),
                        target_loc_bone: str_field(&m, "_fxTargetLocBone"),
                        curve_pos: [
                            str_field(&m, "_trCurvePosition_X"),
                            str_field(&m, "_trCurvePosition_Y"),
                            str_field(&m, "_trCurvePosition_Z"),
                        ],
                        curve_rot: [
                            str_field(&m, "_trCurveRotation_X"),
                            str_field(&m, "_trCurveRotation_Y"),
                            str_field(&m, "_trCurveRotation_Z"),
                        ],
                        curve_scale: [
                            str_field(&m, "_trCurveScale_X"),
                            str_field(&m, "_trCurveScale_Y"),
                            str_field(&m, "_trCurveScale_Z"),
                        ],
                        use_one_reverse_curve: m
                            .get("_trUseOneReverseCurve")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        reverse_curve_type: str_field(&m, "_trReverseCurveType"),
                        apply_reverse_curve_all: m
                            .get("_trApplyReverseCurveToAllAxes")
                            .is_none_or(|s| !s.eq_ignore_ascii_case("false")),
                        reverse_curve_pos: [
                            str_field(&m, "_trReverseCurvePosition_X"),
                            str_field(&m, "_trReverseCurvePosition_Y"),
                            str_field(&m, "_trReverseCurvePosition_Z"),
                        ],
                        reverse_curve_rot: [
                            str_field(&m, "_trReverseCurveRotation_X"),
                            str_field(&m, "_trReverseCurveRotation_Y"),
                            str_field(&m, "_trReverseCurveRotation_Z"),
                        ],
                        reverse_curve_scale: [
                            str_field(&m, "_trReverseCurveScale_X"),
                            str_field(&m, "_trReverseCurveScale_Y"),
                            str_field(&m, "_trReverseCurveScale_Z"),
                        ],
                        ignore_position: m
                            .get("_trIgnorePosition")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        use_offset_position: m
                            .get("_trUseOffsetPosition")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        start_position: m
                            .get("_trStartPosition")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        target_position: m
                            .get("_trTargetPosition")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        offset_position: m
                            .get("_trOffsetPosition")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        ignore_rotation: m
                            .get("_trIgnoreRotation")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        use_offset_rotation: m
                            .get("_trUseOffsetRotation")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        start_rotation: m
                            .get("_trStartRotation")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        target_rotation: m
                            .get("_trTargetRotation")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        offset_rotation: m
                            .get("_trOffsetRotation")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        ignore_scale: m
                            .get("_trIgnoreScale")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        use_offset_scale: m
                            .get("_trUseOffsetScale")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        start_scale: m
                            .get("_trStartScale")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([1.0; 3]),
                        target_scale: m
                            .get("_trTargetScale")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([1.0; 3]),
                        offset_scale: m
                            .get("_trOffsetScale")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                    });
                }
            }
            "_fxTransformArcList" => {
                for e in &field.children {
                    let m = field_map(e);
                    out.arcs.push(FxTransformArc {
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        asset_name: str_field(&m, "_fxAssetName"),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        duration: m
                            .get("_fxDuration")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.5),
                        start_loc: str_field(&m, "_fxStartLoc"),
                        start_loc_bone: str_field(&m, "_fxStartLocBone"),
                        target_loc: str_field(&m, "_fxTargetLoc"),
                        target_loc_bone: str_field(&m, "_fxTargetLocBone"),
                        offset: m
                            .get("_fxOffset")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        target_offset: m
                            .get("_fxTargetOffset")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        arc_size: m
                            .get("_fxArcSize")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        rotate_with_arc: m
                            .get("_fxRotateWithArc")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                    });
                }
            }
            "_fxAttacherList" => {
                for e in &field.children {
                    let m = field_map(e);
                    out.attachers.push(FxAttacher {
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        attach_this: str_field(&m, "_fxAttachThis"),
                        attach_to: str_field(&m, "_fxAttachTo"),
                        attach_bone: str_field(&m, "_fxAttachBone"),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        attach_position: m
                            .get("_fxAttachPosition")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        attach_rotation: m
                            .get("_fxAttachRotation")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        attach_relative: m
                            .get("_fxAttachRelative")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        attach_delay: m
                            .get("_fxAttachDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                    });
                }
            }
            "_fxFollowerList" => {
                for e in &field.children {
                    let m = field_map(e);
                    let mx = m
                        .get("X_Movement_Speed")
                        .and_then(|s| s.parse::<f32>().ok())
                        .unwrap_or(0.0);
                    let my = m
                        .get("Y_Movement_Speed")
                        .and_then(|s| s.parse::<f32>().ok())
                        .unwrap_or(0.0);
                    let mz = m
                        .get("Z_Movement_Speed")
                        .and_then(|s| s.parse::<f32>().ok())
                        .unwrap_or(0.0);
                    let move_spd = mx.max(my).max(mz);
                    let legacy_spd = m
                        .get("_fxSpeed")
                        .and_then(|s| s.parse::<f32>().ok())
                        .unwrap_or(0.0);
                    out.followers.push(FxFollower {
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        asset_name: str_field(&m, "_fxAssetName"),
                        attach_to: str_field(&m, "_fxAttachTo"),
                        attach_bone: str_field(&m, "_fxAttachBone"),
                        start_loc: str_field(&m, "_fxStartLoc"),
                        start_loc_bone: str_field(&m, "_fxStartLocBone"),
                        target_name: m
                            .get("Follow_Target")
                            .or_else(|| m.get("_fxTargetName"))
                            .copied()
                            .unwrap_or("")
                            .to_string(),
                        target_bone_name: m
                            .get("Follow_Target_Bone")
                            .or_else(|| m.get("_fxTargetBoneName"))
                            .copied()
                            .unwrap_or("")
                            .to_string(),
                        speed: if move_spd > 0.0 { move_spd } else { legacy_spd },
                        move_speed: [mx, my, mz],
                        move_mode: [
                            str_field(&m, "X_Movement_Mode"),
                            str_field(&m, "Y_Movement_Mode"),
                            str_field(&m, "Z_Movement_Mode"),
                        ],
                        limit_drift: [
                            m.get("X_Limit_Drift")
                                .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                            m.get("Y_Limit_Drift")
                                .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                            m.get("Z_Limit_Drift")
                                .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        ],
                        max_drift_distance: [
                            m.get("X_Max_Drift_Distance")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                            m.get("Y_Max_Drift_Distance")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                            m.get("Z_Max_Drift_Distance")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                        ],
                        drift_min: [
                            m.get("X_Drift_Min")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                            m.get("Y_Drift_Min")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                            m.get("Z_Drift_Min")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                        ],
                        drift_max: [
                            m.get("X_Drift_Max")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                            m.get("Y_Drift_Max")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                            m.get("Z_Drift_Max")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                        ],
                        rotation_mode: [
                            str_field(&m, "X_Rotation_Mode"),
                            str_field(&m, "Y_Rotation_Mode"),
                            str_field(&m, "Z_Rotation_Mode"),
                        ],
                        use_velocity_curve: [
                            m.get("X_Use_Velocity_Curve")
                                .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                            m.get("Y_Use_Velocity_Curve")
                                .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                            m.get("Z_Use_Velocity_Curve")
                                .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        ],
                        velocity_curve: [
                            str_field(&m, "X_Velocity_Curve"),
                            str_field(&m, "Y_Velocity_Curve"),
                            str_field(&m, "Z_Velocity_Curve"),
                        ],
                        velocity_curve_radius: m
                            .get("Y_Velocity_Curve_Radius")
                            .or_else(|| m.get("X_Velocity_Curve_Radius"))
                            .or_else(|| m.get("Z_Velocity_Curve_Radius"))
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        velocity_curve_radii: [
                            m.get("X_Velocity_Curve_Radius")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                            m.get("Y_Velocity_Curve_Radius")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                            m.get("Z_Velocity_Curve_Radius")
                                .and_then(|s| s.parse::<f32>().ok())
                                .unwrap_or(0.0),
                        ],
                        rotation_speed: m
                            .get("Rotation_Speed")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        when_to_stop: str_field(&m, "_fxWhenToStop"),
                        stop_fx_name: str_field(&m, "_fxStopFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        stop_delay: m
                            .get("_fxStopDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        start_tick: m
                            .get("_fxStartTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        stop_tick: m
                            .get("_fxStopTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        offset: m
                            .get("Position_Offset")
                            .or_else(|| m.get("_fxOffset"))
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        rotation: m
                            .get("Rotation_Offset")
                            .or_else(|| m.get("_fxRotation"))
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        scale: m
                            .get("_fxScale")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([1.0; 3]),
                        facing: m
                            .get("_fxFacing")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                    });
                }
            }
            "_fxModelFaderList" => {
                for e in &field.children {
                    let m = field_map(e);
                    out.model_faders.push(FxModelFader {
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        asset_name: str_field(&m, "_fxAssetName"),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        mf_delay: m
                            .get("_mfDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        duration: m
                            .get("_mfDuration")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.25),
                        start: m
                            .get("_mfStart")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(1.0),
                        target: m
                            .get("_mfTarget")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        repeat_count: m
                            .get("_mfRepeatCount")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(1),
                        reverse: m
                            .get("_mfReverse")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        curve_type: str_field(&m, "_mfCurveType"),
                        reverse_curve_type: str_field(&m, "_mfReverseCurve"),
                        make_frame_callbacks: m
                            .get("_mfMakeFrameCallbacks")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                    });
                }
            }
            // Retired legacy lists: the client has no parser support for them and
            // shipped files leave them empty.
            "_fxAnimationCmdList" | "_fxFlareList" | "_fxMirrorList" | "_fxZapList" => {}
            "_fxList" => {
                let target_vec = &mut out.groups;
                for e in &field.children {
                    let m = field_map(e);
                    target_vec.push(FxGroup {
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        resource: str_field(&m, "_fxResourceName"),
                        critical: m
                            .get("_fxCritical")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        check_dyn_data: m
                            .get("_fxCheckDynData")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        timer_type: str_field(&m, "_fxTimerType"),
                        fire_rate: m
                            .get("_fxFireRate")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        multi_target_behavior: str_field(&m, "_fxMultiTargetBehavior"),
                        clone_start_method: str_field(&m, "_fxCloneStartMethod"),
                        clone_start_delay: m
                            .get("_fxCloneStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        when_to_stop: str_field(&m, "_fxWhenToStop"),
                        stop_fx_name: str_field(&m, "_fxStopFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        stop_delay: m
                            .get("_fxStopDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        start_tick: m
                            .get("_fxStartTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        stop_tick: m
                            .get("_fxStopTick")
                            .and_then(|s| s.parse::<u32>().ok())
                            .unwrap_or(0),
                        time_out: m
                            .get("_fxTimeOut")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        start_anim_note: str_field(&m, "_fxStartAnimNote"),
                        start_if_note_interrupted: m
                            .get("_fxStartIfNoteInterrupted")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        stop_anim_note: str_field(&m, "_fxStopAnimNote"),
                        stop_if_note_interrupted: m
                            .get("_fxStopIfNoteInterrupted")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        collide_event: str_field(&m, "_fxCollideEvent"),
                        expire_event: str_field(&m, "_fxExpireEvent"),
                        use_expired_position: m
                            .get("_fxUseExpiredPosition")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        position: m
                            .get("_fxPosition")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        start_offset: m
                            .get("_fxStartOffset")
                            .and_then(|s| parse_vec3(s))
                            .unwrap_or([0.0; 3]),
                        ambient_type: str_field(&m, "_fxAmbientType"),
                    });
                }
            }
            "_fxAssetList" | "_fxAssetList_DEPRECATED" => {
                for e in &field.children {
                    let s = e.text.trim();
                    if !s.is_empty() {
                        out.asset_list.push(s.to_string());
                    }
                }
            }
            "_fxAttachNameList" => {
                for e in &field.children {
                    let s = e.text.trim();
                    if !s.is_empty() {
                        out.attach_names.push(s.to_string());
                    }
                }
            }
            "_fx3DSoundList" | "_fxSoundList" => {
                for e in &field.children {
                    let m = field_map(e);
                    out.sounds.push(FxSound {
                        placement: NodePlacement::read(&m),
                        gate: StartGate::read(e),
                        name: str_field(&m, "_fxName"),
                        owner_name: str_field(&m, "_fxOwnerName"),
                        resource: str_field(&m, "_fxResourceName"),
                        audio_start_event: str_field(&m, "_fxAudioStartEvent"),
                        audio_stop_event: str_field(&m, "_fxAudioStopEvent"),
                        when_to_start: str_field(&m, "_fxWhenToStart"),
                        start_fx_name: str_field(&m, "_fxStartFxName"),
                        when_to_stop: str_field(&m, "_fxWhenToStop"),
                        stop_fx_name: str_field(&m, "_fxStopFxName"),
                        start_delay: m
                            .get("_fxStartDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        stop_delay: m
                            .get("_fxStopDelay")
                            .and_then(|s| parse_duration(s))
                            .unwrap_or(0.0),
                        volume: m
                            .get("_fxVolume")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(1.0),
                        is_3d: m
                            .get("_fxIs3D")
                            .is_none_or(|s| s.eq_ignore_ascii_case("true")),
                        sound_size: str_field(&m, "_fxSoundSize"),
                        listener: str_field(&m, "_fxListener"),
                        fade_in_length: m
                            .get("_fxFadeInLength")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        fade_out_length: m
                            .get("_fxFadeOutLength")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0),
                        min_distance: m
                            .get("_fxMinDistance")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(1.0),
                        max_distance: m
                            .get("_fxMaxDistance")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(5.0),
                        cutoff_distance: m
                            .get("_fxCutoffDistance")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(6.0),
                        fade_sound_in: m
                            .get("_fxFadeSoundIn")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        fade_sound_out: m
                            .get("_fxFadeSoundOut")
                            .is_some_and(|s| s.eq_ignore_ascii_case("true")),
                        volume_outside_cones: m
                            .get("_fxVolumeOutsideCones")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(1.0),
                    });
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    /// A binding writes its value into the one field the node names, only
    /// on nodes with `_fxCheckDynData` set, and only for an exact key.
    #[test]
    fn bindings_set_the_named_field_on_listing_nodes() {
        let xml = "<nodeWClasses><marshalData><node id='0'><f name='_fxModelList'>\
            <e><f name='_fxName'>a</f><f name='_fxCheckDynData'>true</f>\
            <f name='_fxAttachBone'>old</f>\
            <f name='_fxStartIF'><k>@fxAttachBone</k><e>_fxAttachBone</e></f></e>\
            <e><f name='_fxName'>b</f><f name='_fxCheckDynData'>false</f>\
            <f name='_fxAttachBone'>old</f>\
            <f name='_fxStartIF'><k>@fxAttachBone</k><e>_fxAttachBone</e></f></e>\
            <e><f name='_fxName'>c</f><f name='_fxCheckDynData'>true</f>\
            <f name='_fxAttachBone'>old</f></e>\
            </f></node></marshalData></nodeWClasses>";
        let mut root = crate::mat::read_xml(xml).unwrap();
        let node = root
            .children
            .iter_mut()
            .find(|c| c.name == "marshalData")
            .and_then(|m| m.children.iter_mut().find(|c| c.name == "node"))
            .unwrap();
        let p = |k: &str| vec![(k.to_string(), "bip01_head".to_string())];
        assert_eq!(apply_bindings(&mut node.clone(), &p("@FXATTACHBONE")), 0);
        assert_eq!(apply_bindings(node, &p("@fxAttachBone")), 1);
        let bones: Vec<String> = node.children[0]
            .children
            .iter()
            .map(|e| {
                e.children
                    .iter()
                    .find(|f| f.attribute("name") == Some("_fxAttachBone"))
                    .unwrap()
                    .text
                    .clone()
            })
            .collect();
        assert_eq!(bones, ["bip01_head", "old", "old"]);
    }

    /// The weapon rig's node tables, as the game writes them: a condition
    /// list with `ON`, `TRAILS` and `WEAPONHAND`, plus one binding. The blaster
    /// bolts' `WEAPONCOLOR` entry has no value and sets no condition.
    #[test]
    fn start_gate_reads_pairs_and_matches_exactly() {
        let xml = "<e><f name='_fxCheckDynData'>true</f>\
            <f name='_fxStartIF'><k>ON</k><e>TRUE</e><k>TRAILS</k><e>TRUE</e>\
            <k>WEAPONHAND</k><e>RIGHT</e><k>@Color</k><e>_fxDiffuseColor</e>\
            <k>WEAPONCOLOR</k><e></e></f></e>";
        let el = crate::mat::read_xml(xml).unwrap();
        let g = StartGate::read(&el);
        assert!(g.check_dyn_data);
        assert_eq!(
            g.conditions,
            vec![
                ("ON".to_string(), "TRUE".to_string()),
                ("TRAILS".to_string(), "TRUE".to_string()),
                ("WEAPONHAND".to_string(), "RIGHT".to_string()),
            ]
        );
        assert_eq!(
            g.bindings,
            vec![("@Color".to_string(), "_fxDiffuseColor".to_string())]
        );
        let v = |p: &[(&str, &str)]| -> Vec<(String, String)> {
            p.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        // Weapon active, right hand: every condition matches.
        assert!(g.passes(&v(&[
            ("ON", "TRUE"),
            ("TRAILS", "TRUE"),
            ("WEAPONHAND", "RIGHT")
        ])));
        // Inactive weapon: `ON` is missing.
        assert!(!g.passes(&v(&[("OFF", "TRUE"), ("WEAPONHAND", "RIGHT")])));
        // Offhand weapon.
        assert!(!g.passes(&v(&[
            ("ON", "TRUE"),
            ("TRAILS", "TRUE"),
            ("WEAPONHAND", "LEFT")
        ])));
        // Letter case must match.
        assert!(!g.passes(&v(&[
            ("ON", "true"),
            ("TRAILS", "TRUE"),
            ("WEAPONHAND", "RIGHT")
        ])));
        // No values at all.
        assert!(!g.passes(&[]));
        // Without `_fxCheckDynData` the node ignores its conditions.
        let off = StartGate {
            check_dyn_data: false,
            ..g
        };
        assert!(off.passes(&[]));
    }

    use super::*;

    const SAMPLE: &str = "\
! Particle Specification
!
Version=2
.EmitterRadius=0.5
.EmitFrequency=12.0
.BloomMode=Additive
.EmitAtDeathSpec=fx_sparks_death.prt
EmitSpec=fx_smoke.prt
";

    #[test]
    fn parses_fxspec_properties_and_nested_refs() {
        let s = read(SAMPLE.as_bytes()).unwrap();
        assert_eq!(
            s.properties.get(".BloomMode").map(String::as_str),
            Some("Additive")
        );
        assert_eq!(
            s.nested_specs,
            vec![
                "fx_sparks_death.prt".to_string(),
                "fx_smoke.prt".to_string()
            ]
        );
    }

    #[test]
    fn parses_curves_ranges_durations_and_paths() {
        assert!((parse_duration("0:00:00.080").unwrap() - 0.08).abs() < 1e-6);
        let r = parse_range("<0.3,0.7,0.5,0.5>").unwrap();
        assert!((r.min - 0.3).abs() < 1e-6 && (r.max - 0.7).abs() < 1e-6);

        let sc = parse_scalar_curve("[0:1.2:S][1:2.4:L]O").unwrap();
        assert!((sc.sample(0.0) - 1.2).abs() < 1e-6);
        assert!((sc.sample(0.5) - 1.8).abs() < 1e-6);
        assert!((sc.sample(1.0) - 2.4).abs() < 1e-6);

        let cc = parse_color_curve("2[0:[0:#0.5,0.6,0.8,1:L][1:#0,0,0,0:L]O:O][1:[0:#0,0,0,0:L]]O")
            .unwrap();
        assert_eq!(cc.keys.len(), 2);
        let mid = cc.sample(0.5);
        // Outer slice 0 uses EaseOut (`:O`): `0.5 + (0.0 - 0.5) * 0.5^3 = 0.4375`.
        assert!((mid[0] - 0.4375).abs() < 1e-5 && (mid[3] - 0.875).abs() < 1e-5);

        let cc_multi = parse_color_curve(
            "2[0:[0:#1,0,0,1:L]O:L][0.5:[0:#0,1,0,1:L]O:L][1:[0:#0,0,1,1:L]O:L]O",
        )
        .unwrap();
        assert_eq!(cc_multi.keys.len(), 3);
        assert!((cc_multi.sample(0.5)[1] - 1.0).abs() < 1e-5);
        assert!((cc_multi.sample(1.0)[2] - 1.0).abs() < 1e-5);

        let cc_single_slice = parse_color_curve("2[0:[0:#1,0,0,1:L][1:#0,0,0,0:L]O:L]O").unwrap();
        assert_eq!(cc_single_slice.keys.len(), 2);
        assert!((cc_single_slice.sample(0.5)[0] - 0.5).abs() < 1e-5);

        assert_eq!(
            normalize_fx_path(r"\art\fx\particles\foo.prt", "/resources/art/fx/particles")
                .as_deref(),
            Some("/resources/art/fx/particles/foo.prt")
        );
        assert_eq!(
            normalize_fx_path("foo.prt", "/resources/art/fx/particles").as_deref(),
            Some("/resources/art/fx/particles/foo.prt")
        );
    }

    #[test]
    fn reads_fxspec_xml_lists() {
        let xml = r#"<nodeWClasses><classes><class>_FxSpec</class></classes><marshalData><node id='0'>
            <f name='displayName'>muzzle_test</f>
            <f name='_fxEmitterList'><e>
                <f name='_fxName'>flash</f>
                <f name='_fxResourceName'>\art\fx\particles\muzzle.prt</f>
                <f name='_fxAttachTo'>TARGET</f>
                <f name='_fxAttachBone'>fx_muzzle</f>
                <f name='_fxWhenToStart'>ONFXSTART</f>
                <f name='_fxWhenToStop'>ONFXSTOP</f>
                <f name='_fxStartDelay'>0:00:00.000</f>
                <f name='_fxStopDelay'>0:00:00.000</f>
                <f name='_fxOffset'>(0,0,0)</f>
                <f name='_fxScale'>(1,1,1)</f>
            </e></f>
            <f name='_fxLightList'><e>
                <f name='_fxName'>NewLight</f>
                <f name='_fxAttachTo'>CASTER</f>
                <f name='_fxAttachBone'>rightweapon</f>
                <f name='_fxWhenToStart'>ONFXSTART</f>
                <f name='_fxWhenToStop'>ONFXSTART</f>
                <f name='_fxStopDelay'>0:00:00.080</f>
                <f name='_fxIntensity'>&lt;1.0,3.0,.5,-1.0&gt;</f>
                <f name='_fxRange'>0.5</f>
            </e></f>
        </node></marshalData></nodeWClasses>"#;
        let parsed = read_fxspec_xml(xml.as_bytes()).unwrap();
        assert_eq!(parsed.display_name, "muzzle_test");
        assert_eq!(parsed.emitters.len(), 1);
        assert_eq!(parsed.emitters[0].attach_bone, "fx_muzzle");
        assert_eq!(parsed.lights.len(), 1);
        assert!((parsed.lights[0].stop_delay - 0.08).abs() < 1e-6);
        assert!((parsed.lights[0].range - 0.5).abs() < 1e-6);

        // UTF-16LE without BOM (as shipped in SWTOR .tor archives).
        let utf16_no_bom: Vec<u8> = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let parsed16 = read_fxspec_xml(&utf16_no_bom).unwrap();
        assert_eq!(parsed16.emitters.len(), 1);
        assert_eq!(parsed16.lights.len(), 1);
    }

    #[test]
    fn eval_curve_matches_all_eight_heroengine_modes() {
        let (a, b, t) = (2.0f32, 10.0f32, 0.25f32);
        let u = 1.0 - t;
        assert!((eval_curve(Interp::Linear, a, b, t) - (a + (b - a) * t)).abs() < 1e-6);
        assert!((eval_curve(Interp::Hold, a, b, t) - a).abs() < 1e-6);
        assert!((eval_curve(Interp::EaseIn, a, b, t) - (b + (a - b) * u.powi(3))).abs() < 1e-6);
        assert!((eval_curve(Interp::EaseOut, a, b, t) - (a + (b - a) * t.powi(3))).abs() < 1e-6);
        assert!(
            (eval_curve(Interp::Smooth, a, b, t) - (a + (b - a) * (3.0 * t * t - 2.0 * t.powi(3))))
                .abs()
                < 1e-6
        );
        let expected_twist =
            a * u.powi(3) + 3.0 * b * u * u * t + 3.0 * a * u * t * t + b * t.powi(3);
        assert!((eval_curve(Interp::Twist, a, b, t) - expected_twist).abs() < 1e-6);
        assert!((eval_curve(Interp::Square, a, b, t) - (b + (a - b) * u * u)).abs() < 1e-6);
        assert!((eval_curve(Interp::InvSquare, a, b, t) - (a + (b - a) * t * t)).abs() < 1e-6);
    }

    #[test]
    fn curve_2d_evaluates_emitter_and_particle_axes() {
        let c2 = parse_color_curve_2d(
            "2[0:[0:#1,0,0,1:L][1:#0,1,0,1:L]O:L][1:[0:#0,0,1,1:L][1:#0,0,0,0:L]O:L]O",
        )
        .unwrap();
        assert_eq!(c2.slices.len(), 2);
        let at_start = c2.sample(0.0, 0.5);
        assert!((at_start[0] - 0.5).abs() < 1e-5 && (at_start[1] - 0.5).abs() < 1e-5);
        let at_mid = c2.sample(0.5, 0.0);
        assert!((at_mid[0] - 0.5).abs() < 1e-5 && (at_mid[2] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn procedural_parameters_and_gaussian_sampler_are_bounded() {
        let range = parse_range("<1.0,5.0,0.4,0.2>").unwrap();
        let mut seed = 12345u32;
        for _ in 0..64 {
            let v = range.sample_gaussian(&mut seed);
            assert!((1.0..=5.0).contains(&v), "sample out of range: {v}");
        }
        let gvec = GaussianVectorParameter {
            axes: [range, Range::fixed(2.0), range],
        };
        let s = gvec.sample_gaussian(&mut seed);
        assert!((s[1] - 2.0).abs() < 1e-6);

        let perlin = PerlinParameter {
            octaves: 2,
            min: 0.0,
            max: 10.0,
            scale: [1.0, 1.0, 1.0],
            use_time: [true, false, false],
            start_time: 0.0,
        };
        let p_val = perlin.get(1.25, Some([0.5, 1.5, -0.5]));
        assert!(p_val.is_finite());

        let trig = TrigonometricParameter {
            phase: 0.0,
            period: 2.0,
            frequency: 1.0,
            amplitude: 5.0,
            offset: 2.0,
            min: 0.0,
            max: 6.0,
        };
        assert!((trig.get(0.0) - 2.0).abs() < 1e-5);
        assert!((trig.get(0.5) - 6.0).abs() < 1e-5);

        let hsb = HsbPerlinColorParameter::default();
        let rgba = hsb.get(0.5, Some([0.1, 0.2, 0.3]));
        assert!((rgba[3] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn parses_model_fade_out_projector_fields_and_ignores_retired_lists() {
        let xml = r#"<nodeWClasses><marshalData><node id='0'>
            <f name='_fxMasterGroup'>
                <f name='_fxMultiTargetBehavior'>CHAINED</f>
            </f>
            <f name='_fxModelList'><e>
                <f name='_fxName'>m1</f>
                <f name='_fxFadeOutOnFxStop'>true</f>
                <f name='_fxAmbientType'>STAGE</f>
                <f name='_fxHowToStartModel'>FADEIN</f>
                <f name='_fxHowToStopModel'>FADEOUT</f>
            </e></f>
            <f name='_fxProjectorList'><e>
                <f name='_fxName'>p1</f>
                <f name='_fxProjectionShape'>STATICCUBE_PLANAR</f>
                <f name='_fxProjectionType'>ALPHABLEND</f>
                <f name='_fxHowToStart'>FADEIN</f>
                <f name='_fxHowToStop'>FADEOUT</f>
                <f name='_fxProjectOnModelsInFxOnly'>true</f>
                <f name='_fxProjectionTexture_layer1'>\art\fx\tex\l1.dds</f>
                <f name='_fxBlendMode_layer1'>MULT</f>
            </e></f>
            <f name='_fxList'>
                <e><f name='_fxName'>g_seq</f><f name='_fxMultiTargetBehavior'>SEQUENCE</f></e>
                <e><f name='_fxName'>g_spr</f><f name='_fxMultiTargetBehavior'>SPREAD</f></e>
            </f>
            <f name='_fxAnimationCmdList'><e><f name='_fxName'>retired</f></e></f>
            <f name='_fxFlareList'><e><f name='_fxName'>retired</f></e></f>
            <f name='_fxMirrorList'><e><f name='_fxName'>retired</f></e></f>
            <f name='_fxZapList'><e><f name='_fxName'>retired</f></e></f>
        </node></marshalData></nodeWClasses>"#;
        let parsed = read_fxspec_xml(xml.as_bytes()).unwrap();
        assert_eq!(parsed.multi_target_mode(), MultiTargetBehavior::Chained);
        assert_eq!(parsed.models.len(), 1);
        assert!(parsed.models[0].fade_out_on_fx_stop);
        assert_eq!(parsed.models[0].ambient_type, "STAGE");
        assert_eq!(parsed.models[0].how_to_start, "FADEIN");
        assert_eq!(parsed.models[0].how_to_stop, "FADEOUT");

        assert_eq!(parsed.projectors.len(), 1);
        let p = &parsed.projectors[0];
        assert_eq!(p.projection_shape, "STATICCUBE_PLANAR");
        assert_eq!(p.projection_type, "ALPHABLEND");
        assert!(!p.additive);
        assert_eq!(p.how_to_start, "FADEIN");
        assert_eq!(p.how_to_stop, "FADEOUT");
        assert!(p.project_on_models_in_fx_only);
        assert_eq!(p.layer1.as_ref().unwrap().blend_mode, "MULT");

        assert_eq!(parsed.groups.len(), 2);
        assert_eq!(
            parsed.groups[0].multi_target_mode(),
            MultiTargetBehavior::Sequence
        );
        assert_eq!(
            parsed.groups[1].multi_target_mode(),
            MultiTargetBehavior::Spread
        );

        assert!(parsed.animation_cmds.is_empty());
        assert!(parsed.flares.is_empty());
        assert!(parsed.mirrors.is_empty());
        assert!(parsed.zaps.is_empty());
    }
}
